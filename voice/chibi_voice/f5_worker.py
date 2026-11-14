"""F5 in its own process. The voice process never imports torch: F5, torch and the CUDA runtime
live here, and ending this process gives all of it back (`Tts.unload_f5` used to free the model
but leave torch's ~3 GB private in the voice process).

Two halves:
- `F5Worker`: the voice process's handle. Starts `python -m chibi_voice.f5_worker` and talks to
  it over the child's stdin/stdout, one request at a time (callers are serialised by the voice
  process's pools). Frames are a 4-byte length plus a pickle; both ends are this package.
- `serve()`: the child. It answers `set`, `load`, `synth` and `quit`, and exits when its stdin
  closes (the voice process ended), so it is never left behind.
"""
from __future__ import annotations

import logging
import os
import pickle
import struct
import subprocess
import sys
import threading
import time
from typing import BinaryIO

log = logging.getLogger(__name__)

NO_WINDOW = 0x08000000  # CREATE_NO_WINDOW: the voice process may run without a console


class WorkerGone(RuntimeError):
    """The worker process ended (crashed, killed or asked to quit)."""


def _send(f: BinaryIO, obj) -> None:
    data = pickle.dumps(obj, protocol=pickle.HIGHEST_PROTOCOL)
    f.write(struct.pack("<I", len(data)) + data)
    f.flush()


def _recv(f: BinaryIO):
    head = f.read(4)
    if len(head) < 4:
        raise EOFError
    (n,) = struct.unpack("<I", head)
    data = f.read(n)
    if len(data) < n:
        raise EOFError
    return pickle.loads(data)


class F5Worker:
    """Handle on one worker process. Not thread-safe: one call at a time (the tts pool's thread,
    or the load thread before the handle is published)."""

    def __init__(self, cmd: list[str] | None = None):
        self._cmd = cmd or [sys.executable, "-m", "chibi_voice.f5_worker"]
        self.proc: subprocess.Popen | None = None
        self._lock = threading.Lock()

    def start(self) -> None:
        # stderr is inherited: the worker's log lines land in voice.log beside the parent's.
        # The worker imports this same chibi_voice (a dev checkout run over the deployed venv too).
        from pathlib import Path
        env = dict(os.environ)
        here = str(Path(__file__).resolve().parents[1])
        env["PYTHONPATH"] = os.pathsep.join(p for p in (here, env.get("PYTHONPATH", "")) if p)
        self.proc = subprocess.Popen(self._cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, env=env,
                                     creationflags=NO_WINDOW if os.name == "nt" else 0)
        log.info("f5 worker started (pid %d)", self.proc.pid)

    @property
    def pid(self) -> int | None:
        return self.proc.pid if self.proc else None

    def alive(self) -> bool:
        return self.proc is not None and self.proc.poll() is None

    def call(self, cmd: str, *args):
        with self._lock:
            p = self.proc
            if p is None or p.poll() is not None:
                raise WorkerGone(f"f5 worker is not running (exit {p.returncode if p else None})")
            try:
                _send(p.stdin, (cmd, args))
                status, value = _recv(p.stdout)
            except (EOFError, OSError) as e:
                raise WorkerGone(f"f5 worker ended during {cmd!r} (exit {p.poll()})") from e
        if status == "err":
            raise RuntimeError(f"f5 worker: {value}")
        return value

    def kill(self) -> None:
        """End it now, without waiting for a call in progress (a load being cancelled)."""
        p = self.proc
        if p is not None and p.poll() is None:
            p.kill()

    def close(self, timeout: float = 5.0) -> None:
        p, self.proc = self.proc, None
        if p is None:
            return
        try:
            if p.poll() is None:
                with self._lock:
                    _send(p.stdin, ("quit", ()))
            p.wait(timeout)
        except (OSError, subprocess.TimeoutExpired):
            p.kill()
            p.wait(5)
        log.info("f5 worker ended (pid %d, exit %s)", p.pid, p.returncode)


# --- the child process ---------------------------------------------------------------------

def serve(inp: BinaryIO, out: BinaryIO, engine_factory=None) -> None:
    """Answer requests until `quit` or end of input. `engine_factory` is for tests."""
    if engine_factory is None:
        from .tts import F5Engine as engine_factory
    engine = None
    while True:
        try:
            cmd, args = _recv(inp)
        except EOFError:
            return
        try:
            if cmd == "quit":
                _send(out, ("ok", None))
                return
            if cmd == "set":  # ref, ref_text, speed, nfe
                if engine is None:
                    engine = engine_factory(*args)
                else:
                    engine.ref, engine.ref_text, engine.speed, engine.nfe = args
                value = None
            elif cmd == "load":
                engine.load()
                value = None
            elif cmd == "synth":
                t0 = time.perf_counter()
                wav, sr = engine.synth(args[0])
                value = (wav.tobytes(), sr, time.perf_counter() - t0)
            elif cmd == "ping":
                value = os.getpid()
            elif cmd == "stats":  # for benchmarks: VRAM as torch sees it
                torch = sys.modules.get("torch")
                value = {"pid": os.getpid()}
                if torch is not None and torch.cuda.is_available():
                    value |= {"vram_reserved_mb": round(torch.cuda.memory_reserved() / 2**20),
                              "vram_peak_mb": round(torch.cuda.max_memory_reserved() / 2**20)}
            else:
                raise ValueError(f"unknown command {cmd!r}")
            _send(out, ("ok", value))
        except Exception as e:
            log.exception("f5 worker: %s failed", cmd)
            _send(out, ("err", f"{type(e).__name__}: {e}"))


def main() -> None:
    # The protocol owns the real stdout. Everything else that prints (F5 prints the reference
    # and text on every call, downloads print progress) goes to stderr, at the fd level too.
    proto = os.fdopen(os.dup(1), "wb")
    os.dup2(2, 1)
    sys.stdout = sys.stderr
    logging.basicConfig(level=logging.INFO, stream=sys.stderr,
                        format="%(asctime)s %(levelname)s %(name)s[f5 worker]: %(message)s")
    serve(sys.stdin.buffer, proto)
    sys.stderr.flush()
    os._exit(0)  # don't wait on torch's threads


if __name__ == "__main__":
    main()
