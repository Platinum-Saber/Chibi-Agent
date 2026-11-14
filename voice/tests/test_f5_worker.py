"""F5 in its own process (f5_worker.py): the pipe protocol, the parent's Tts around a worker, and the
voice's idle rule. No torch: the worker runs a fake engine."""
import asyncio
import io
import sys
import threading
import time
from concurrent.futures import ThreadPoolExecutor

import numpy as np
import pytest

from chibi_shared.protocol import Ptt
from chibi_voice import f5_worker, main
from chibi_voice.speech import Item
from chibi_voice.tts import Tts, TtsUnloaded


class FakeEngine:
    def __init__(self, ref, ref_text, speed, nfe):
        self.ref, self.ref_text, self.speed, self.nfe = ref, ref_text, speed, nfe
        self.loaded = False

    def load(self):
        self.loaded = True

    def synth(self, text):
        if not self.loaded:
            raise RuntimeError("not loaded")
        return np.full(len(text), self.speed, np.float32), 24000


def frames(*reqs) -> io.BytesIO:
    buf = io.BytesIO()
    for cmd, args in reqs:
        f5_worker._send(buf, {"cmd": cmd, "args": list(args)})
    buf.seek(0)
    return buf


def replies(out: io.BytesIO) -> list:
    out.seek(0)
    got = []
    while True:
        try:
            got.append(f5_worker._recv(out))
        except EOFError:
            return got


def test_serve_answers_in_order_and_reports_errors():
    out = io.BytesIO()
    f5_worker.serve(frames(("set", ("r.wav", "Ref.", 0.9, 8)), ("synth", ("Hi.",)), ("load", ()),
                           ("synth", ("Hello.",)), ("bogus", ()), ("quit", ()), ("ping", ())),
                    out, FakeEngine)
    r = replies(out)
    assert r[0] == ({"status": "ok", "value": None}, b"")
    assert r[1][0]["status"] == "err" and "not loaded" in r[1][0]["error"]  # an error is an answer, not the end
    (head, data) = r[3]
    assert head["value"]["sr"] == 24000 and np.allclose(np.frombuffer(data, "<f4"), 0.9) and len(data) == 6 * 4
    assert r[4][0]["status"] == "err" and r[5][0] == {"status": "ok", "value": None}
    assert len(r) == 6  # nothing after quit


def test_serve_ends_when_the_parent_goes():
    out = io.BytesIO()
    f5_worker.serve(frames(("set", ("r", "t", 1.0, 8))), out, FakeEngine)  # input just ends
    assert replies(out) == [({"status": "ok", "value": None}, b"")]


# A real child process, with the fake engine: the pipe, start-up and exit, the cost per call.
CHILD = [sys.executable, "-c",
         "import sys; sys.path.insert(0, {tests!r}); import test_f5_worker as t; "
         "from chibi_voice import f5_worker as w; import os; "
         "proto = os.fdopen(os.dup(1), 'wb'); os.dup2(2, 1); "
         "w.serve(sys.stdin.buffer, proto, t.FakeEngine)"]


def child_cmd():
    from pathlib import Path
    return [CHILD[0], CHILD[1], CHILD[2].format(tests=str(Path(__file__).parent))]


def test_worker_process_round_trip_and_exit():
    w = f5_worker.F5Worker(child_cmd())
    w.start()
    try:
        w.call("set", "r.wav", "Ref.", 1.0, 8)
        w.call("load")
        t0 = time.perf_counter()
        n = 20
        for _ in range(n):
            value, data = w.request("synth", "x" * 72000)  # ~3 s of 24 kHz audio, 288 KB
            sr = value["sr"]
        per_call = (time.perf_counter() - t0) / n
        assert len(data) == 72000 * 4 and sr == 24000
        assert per_call < 0.05, per_call  # the plan's budget is ~5 ms; CI machines get slack
        with pytest.raises(RuntimeError, match="unknown command"):
            w.call("nope")
        assert w.alive()
    finally:
        proc = w.proc
        w.close()
    assert proc.returncode == 0 and not w.alive()


def test_a_killed_worker_is_worker_gone():
    w = f5_worker.F5Worker(child_cmd())
    w.start()
    w.call("set", "r", "t", 1.0, 8)
    w.kill()
    w.proc.wait(5)
    with pytest.raises(f5_worker.WorkerGone):
        w.call("load")
    w.close()


# --- Tts in the voice process, with a fake worker handle ------------------------------------

class FakeWorker:
    started: list = []

    def __init__(self, gate: threading.Event | None = None, die_on_synth=False):
        self.gate, self.die_on_synth = gate, die_on_synth
        self.calls, self.closed, self.killed, self.pid = [], False, False, 4242
        self.engine = None

    def start(self):
        FakeWorker.started.append(self)

    def call(self, cmd, *args):
        self.calls.append((cmd, args))
        if self.killed:
            raise f5_worker.WorkerGone("killed")
        if cmd == "set":
            self.engine = FakeEngine(*args)
        elif cmd == "load":
            if self.gate is not None:
                self.gate.wait(5)
            if self.killed:
                raise f5_worker.WorkerGone("killed while loading")
            self.engine.load()
        elif cmd == "synth":
            if self.die_on_synth:
                raise f5_worker.WorkerGone("crashed")
            wav, sr = self.engine.synth(args[0])
            return {"sr": sr, "secs": 0.01}, wav.astype("<f4").tobytes()

    def request(self, cmd, *args):
        r = self.call(cmd, *args)
        return r if cmd == "synth" else (r, b"")

    def kill(self):
        self.killed = True
        if self.gate is not None:
            self.gate.set()

    def close(self):
        self.closed = True


def make_tts(tmp_path, monkeypatch, factory, **vcfg):
    import importlib.util
    real = importlib.util.find_spec
    monkeypatch.setattr(importlib.util, "find_spec",
                        lambda name, *a: object() if name == "f5_tts" else real(name, *a))
    (tmp_path / "ref.txt").write_text("Reference.", encoding="utf-8")
    (tmp_path / "ref.wav").write_bytes(b"")
    return Tts({"reference": str(tmp_path / "ref.wav"), "reference_text": str(tmp_path / "ref.txt"),
                "speed": 0.9, **vcfg}, worker_factory=factory)


def test_tts_runs_f5_in_the_worker_and_unload_ends_it(tmp_path, monkeypatch):
    workers = []
    t = make_tts(tmp_path, monkeypatch, lambda: workers.append(FakeWorker()) or workers[-1])
    t.load()
    assert t.loaded and t.model is workers[0]
    assert workers[0].calls[0] == ("set", (str(tmp_path / "ref.wav"), "Reference.", 0.9, 8))
    wav, sr = t.synth("Hello.")
    assert sr == 24000 and np.allclose(wav, 0.9) and wav.flags.writeable
    t.tune("f5", "", 1.1, 8)  # a loaded worker takes the new voice at once
    assert workers[0].calls[-1] == ("set", (str(tmp_path / "ref.wav"), "Reference.", 1.1, 8))
    t.unload_f5()
    assert not t.loaded and workers[0].closed
    with pytest.raises(TtsUnloaded):
        t.synth("Hello.")


def test_unload_during_a_load_cancels_it(tmp_path, monkeypatch):
    gate = threading.Event()
    w = FakeWorker(gate)
    t = make_tts(tmp_path, monkeypatch, lambda: w)
    errors = []

    def load():
        try:
            t.load()
        except Exception as e:
            errors.append(e)

    th = threading.Thread(target=load)
    th.start()
    for _ in range(100):
        if t.loading:
            break
        time.sleep(0.01)
    assert t.loading and not t.loaded
    t.unload_f5()  # gaming mode comes on while F5 loads
    th.join(5)
    assert w.killed and w.closed and not t.loaded and not t.loading
    assert isinstance(errors[0], TtsUnloaded)


def test_a_crashed_worker_marks_the_tts_crashed(tmp_path, monkeypatch):
    w = FakeWorker(die_on_synth=True)
    t = make_tts(tmp_path, monkeypatch, lambda: w)
    t.load()
    with pytest.raises(TtsUnloaded):
        t.synth("Hello.")
    assert t.crashed and not t.loaded and w.closed


# --- the voice's idle rule and the Kokoro fallback --------------------------------------------

class AppTts:
    """Tts stand-in for VoiceApp: F5 loads slowly (gated), Kokoro is the fallback."""

    def __init__(self):
        self.engine, self.model, self.kokoro, self.crashed = "f5", None, None, False
        self.loads, self.unloads, self.fallbacks = 0, 0, []
        self.gate = threading.Event()
        self.gate.set()
        self.last_used = time.monotonic()
        self.loading = False

    @property
    def loaded(self):
        return self.model is not None

    def load(self):
        self.loads += 1
        self.loading = True
        self.gate.wait(5)
        self.loading = False
        self.model = object()
        self.last_used = time.monotonic()

    def unload_f5(self):
        self.unloads += 1
        self.model = None

    def can_fallback(self):
        return True

    def synth_fallback(self, text):
        self.fallbacks.append(text)
        return np.full(4, 0.1, np.float32), 24000

    def synth(self, text):
        if self.model is None:
            raise TtsUnloaded("tts is unloaded")
        self.last_used = time.monotonic()
        return np.full(4, 0.2, np.float32), 24000


class Idle:
    busy = False


def voice_app(tts) -> main.VoiceApp:
    a = main.VoiceApp.__new__(main.VoiceApp)
    a.tts, a._bg = tts, set()
    a.clips = type("C", (), {"lookup": lambda self, t: None})()
    a._ensure_clips = lambda: []
    a._tts_pool, a._load_pool = ThreadPoolExecutor(1), ThreadPoolExecutor(1)
    a._tts_task, a._tts_failed_at, a._tts_lazy = None, None, False
    a._render_reactions = lambda: asyncio.sleep(0)
    a.queue = Idle()
    a.f5_idle_s = 0.2
    return a


async def test_idle_f5_ends_and_push_to_talk_brings_it_back():
    tts = AppTts()
    a = voice_app(tts)
    await a.load_tts()
    assert tts.loaded
    dropper = asyncio.create_task(a._drop_idle_f5(every=0.05))
    await asyncio.sleep(0.4)
    dropper.cancel()
    assert not tts.loaded and tts.unloads == 1 and a._tts_lazy

    a.recorder = type("R", (), {"start": lambda self: None, "recording": False})()
    a._reopen_output = lambda: None
    await a.handle(Ptt(down=True))  # Saber starts talking: F5 starts loading at once
    await a._tts_task
    assert tts.loads == 2 and tts.loaded and not a._tts_lazy


async def test_busy_or_kokoro_voice_is_not_dropped():
    tts = AppTts()
    a = voice_app(tts)
    await a.load_tts()
    a.queue = type("Q", (), {"busy": True})()
    t = asyncio.create_task(a._drop_idle_f5(every=0.05))
    await asyncio.sleep(0.4)
    assert tts.loaded  # mid-reply
    a.queue, tts.engine = Idle(), "kokoro"
    await asyncio.sleep(0.2)
    t.cancel()
    assert tts.unloads == 0


async def test_kokoro_speaks_while_f5_reloads():
    tts = AppTts()
    a = voice_app(tts)
    a._tts_lazy = True  # F5 left while she was idle
    tts.gate.clear()    # and takes a while to come back
    audio, sr = await a._render(Item("u1", "Notice.", None))
    assert tts.fallbacks == ["Notice."] and float(audio[0]) == pytest.approx(0.1)
    audio, sr = await a._render(Item("u2", "Second.", None))  # same load, not a second one
    assert tts.fallbacks == ["Notice.", "Second."]
    tts.gate.set()
    await a._tts_task
    audio, sr = await a._render(Item("u3", "Back.", None))
    assert float(audio[0]) == pytest.approx(0.2) and tts.loads == 1


async def test_a_crash_mid_sentence_reloads_and_falls_back():
    tts = AppTts()
    a = voice_app(tts)
    await a.load_tts()
    real = tts.synth

    def crash(text):
        tts.model, tts.crashed = None, True
        raise TtsUnloaded("the F5 worker ended")

    tts.synth = crash
    audio, sr = await a._render(Item("u1", "Hello.", None))
    assert tts.fallbacks == ["Hello."] and not tts.crashed
    tts.synth = real
    await a._tts_task
    assert tts.loads == 2 and tts.loaded
