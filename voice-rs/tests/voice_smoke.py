"""End-to-end check of raphael-voice.exe (the Rust voice process) against the Python protocol, with a fake agent:
throwaway APPDATA/LOCALAPPDATA (Saber's [voice] settings copied in), a WebSocket hub that plays the agent,
every message from the voice decoded with shared/chibi_shared/protocol.py (pydantic, extra="forbid").
It speaks a few lines through the speakers. --python drives the Python voice (voice/chibi_voice in the
app's venv) through the same steps, to compare; one JSON line of measurements is printed either way.
    cd agent && uv run --no-sync python ../voice-rs/tests/voice_smoke.py [--app <app folder with voice\\.venv>]
"""
import asyncio
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
APP = Path(sys.argv[sys.argv.index("--app") + 1]) if "--app" in sys.argv else REPO.parent / "Deployments" / "Raphael"
EXE = Path(sys.argv[sys.argv.index("--exe") + 1]) if "--exe" in sys.argv else REPO / "voice-rs" / "target" / "release" / "raphael-voice.exe"
SABER_CFG = REPO.parent / "ChibiAgent" / "config-saber.toml"
sys.path.insert(0, str(REPO / "shared"))
import websockets  # noqa: E402
from chibi_shared import protocol as p  # noqa: E402

tmp = Path(tempfile.mkdtemp(prefix="rs-voice-"))
(tmp / "Roaming" / "ChibiAgent").mkdir(parents=True)
(tmp / "Local" / "ChibiAgent").mkdir(parents=True)
shutil.copy(SABER_CFG, tmp / "Roaming" / "ChibiAgent" / "config.toml")
env = dict(os.environ, APPDATA=str(tmp / "Roaming"), LOCALAPPDATA=str(tmp / "Local"))
ok = True
PY = "--python" in sys.argv


def tree_mb(pid):
    """Private MB per process: the voice, its children (F5 worker, a venv python's real interpreter) and theirs."""
    ps = (f"$p = @({pid}) + @(Get-CimInstance Win32_Process -Filter 'ParentProcessId={pid}' | % ProcessId);"
          "$p += @($p | % { Get-CimInstance Win32_Process -Filter \"ParentProcessId=$_\" | % ProcessId });"
          "($p | Select-Object -Unique | % { $q = Get-Process -Id $_ -ErrorAction SilentlyContinue; "
          "if ($q) { \"$($q.ProcessName)=$([int]($q.PrivateMemorySize64/1MB))\" } }) -join ' '")
    return subprocess.run(["powershell", "-NoProfile", "-Command", ps], capture_output=True, text=True).stdout.strip()


def check(cond, what):
    global ok
    print(("PASS " if cond else "FAIL ") + what, flush=True)
    ok &= bool(cond)


async def main():
    got: list = []
    conn: dict = {}
    connected = asyncio.Event()

    async def handler(ws):
        hello = json.loads(await ws.recv())
        check(hello["t"] == "hello" and hello["role"] == "voice" and hello["version"] == p.VERSION, f"hello: {hello.get('role')}")
        p.decode(json.dumps(hello))
        await ws.send(p.encode(p.Welcome()))
        conn["ws"] = ws
        connected.set()
        async for raw in ws:
            got.append(p.decode(raw))  # raises if the Rust voice sent anything the protocol rejects

    server = await websockets.serve(handler, "127.0.0.1", 0)
    port = server.sockets[0].getsockname()[1]
    (tmp / "Local" / "ChibiAgent" / "run.json").write_text(json.dumps({"port": port, "token": "t0k"}))
    log = open(tmp / "voice.log", "w", encoding="utf-8")
    if PY:
        cmd, cwd = [str(APP / "voice" / ".venv" / "Scripts" / "python.exe"), "-m", "chibi_voice"], str(APP / "voice")
    else:
        cmd, cwd = [str(EXE), "--root", str(APP)], None
    proc = subprocess.Popen(cmd, env=env, stdout=log, stderr=subprocess.STDOUT, cwd=cwd)
    M = {"engine": "python" if PY else "rust"}
    t0 = time.perf_counter()
    await asyncio.wait_for(connected.wait(), 30)
    M["connect_s"] = round(time.perf_counter() - t0, 2)
    check(True, f"connected in {M['connect_s']}s")
    ws = conn["ws"]

    async def wait_for(pred, timeout):
        t = time.monotonic()
        while time.monotonic() - t < timeout:
            hit = next((m for m in got if pred(m)), None)
            if hit:
                return hit
            await asyncio.sleep(0.05)
        return None

    def states(utt):
        return [m.state for m in got if isinstance(m, p.SpeakState) and m.utt_id == utt]

    # 1. a sentence (F5 may still be loading: Kokoro speaks it then)
    await ws.send(p.encode(p.Speak(utt_id="u1", text="Testing the Rust voice, one two.")))
    end = await wait_for(lambda m: isinstance(m, p.SpeakState) and m.utt_id == "u1" and m.state in ("end", "cancel"), 90)
    check(end and end.state == "end" and states("u1")[0] == "start", f"a sentence is spoken: {states('u1')}")
    check(any(isinstance(m, p.Lip) and m.rms > 0.05 for m in got), "lip levels while she speaks")

    # 2. wait for F5 and her clips, then a clip and a cached reaction
    await asyncio.sleep(25)
    # all 38 clips rendered (both voices render them after F5 loads, holding the TTS), then quiet
    cdir = tmp / "Local" / "ChibiAgent" / "clips"
    t = time.monotonic()
    while time.monotonic() - t < 90 and (len(list(cdir.glob("*.wav"))) if cdir.exists() else 0) < 38:
        await asyncio.sleep(0.5)
    await asyncio.sleep(2)
    M["private_after_load"] = tree_mb(proc.pid)
    lat = []
    for i, line in enumerate(["Notice. The second sentence is synthesised live.", "Understood. Your meeting starts at ten.",
                              "Warning. The battery is below twenty percent."]):
        t2 = time.time() * 1000
        await ws.send(p.encode(p.Speak(utt_id=f"live{i}", text=line)))
        st = await wait_for(lambda m, i=i: isinstance(m, p.SpeakState) and m.utt_id == f"live{i}" and m.state == "start", 60)
        lat.append(round(st.ts - t2) if st else None)
        await wait_for(lambda m, i=i: isinstance(m, p.SpeakState) and m.utt_id == f"live{i}" and m.state in ("end", "cancel"), 60)
    M["live_sentence_start_ms"] = lat
    await ws.send(p.encode(p.Speak(utt_id="u2", text="Answer.", clip="Answer.")))
    await ws.send(p.encode(p.Speak(utt_id="react-1", text="Hm?", clip="Hm?", only_cached=True)))
    e2 = await wait_for(lambda m: isinstance(m, p.SpeakState) and m.utt_id == "u2" and m.state == "end", 60)
    e3 = await wait_for(lambda m: isinstance(m, p.SpeakState) and m.utt_id == "react-1" and m.state in ("end", "cancel"), 30)
    check(e2, f"a clip plays: {states('u2')}")
    check(e3, f"a cached reaction ends or is skipped: {states('react-1')}")
    clips = sorted(f.name for f in (tmp / "Local" / "ChibiAgent" / "clips").glob("*.wav")) if (tmp / "Local" / "ChibiAgent" / "clips").exists() else []
    check(any(c.startswith("answer-") for c in clips), f"clips rendered: {len(clips)}")

    # 3. barge-in: stop cancels the sentence playing and the ones queued
    await ws.send(p.encode(p.Speak(utt_id="u3", text="This is a long sentence that should be cut off before it has finished playing.")))
    await ws.send(p.encode(p.Speak(utt_id="u4", text="And this one never plays.")))
    await wait_for(lambda m: isinstance(m, p.SpeakState) and m.utt_id == "u3" and m.state == "start", 60)
    await ws.send(p.encode(p.Stop()))
    c4 = await wait_for(lambda m: isinstance(m, p.SpeakState) and m.utt_id == "u4" and m.state == "cancel", 10)
    check(c4 and "cancel" in states("u3"), f"stop cancels: u3 {states('u3')}, u4 {states('u4')}")

    # 4. push-to-talk: a short take gives a transcript (empty or not)
    t = time.time() * 1000
    await ws.send(p.encode(p.Ptt(down=True)))
    await asyncio.sleep(1.0)
    await ws.send(p.encode(p.Ptt(down=False)))
    tr = await wait_for(lambda m: isinstance(m, p.Transcript) and m.ts > t, 30)
    check(tr is not None, f"a transcript after push-to-talk ({tr.ms if tr else '-'} ms)")

    # 5. a voice switch to Kokoro, then speech in it
    await ws.send(p.encode(p.VoiceTune(engine="kokoro", voice="bf_emma", speed=1.0, nfe=8)))
    await asyncio.sleep(4)
    await ws.send(p.encode(p.Speak(utt_id="u5", text="Now in Kokoro.")))
    e5 = await wait_for(lambda m: isinstance(m, p.SpeakState) and m.utt_id == "u5" and m.state == "end", 60)
    saved = json.loads((tmp / "Local" / "ChibiAgent" / "voice_tune.json").read_text()) if (tmp / "Local" / "ChibiAgent" / "voice_tune.json").exists() else {}
    check(e5 and saved.get("engine") == "kokoro", f"voice switch: spoken, saved {saved}")

    # 6. gaming mode's unload and reload
    await ws.send(p.encode(p.Load(t="unload", what="all")))
    await asyncio.sleep(3)
    await ws.send(p.encode(p.Load(t="load", what="all")))
    await asyncio.sleep(5)
    await ws.send(p.encode(p.Speak(utt_id="u6", text="Back again.")))
    e6 = await wait_for(lambda m: isinstance(m, p.SpeakState) and m.utt_id == "u6" and m.state == "end", 60)
    check(e6, "speaks after unload and load")

    # 6b. after an unload of Whisper, push-to-talk still gives a transcript (the Rust voice loads the CPU
    # copy then, not at the unload); the memory held before and after says what the CPU copy costs
    await ws.send(p.encode(p.Load(t="unload", what="stt")))
    await asyncio.sleep(4)
    M["private_stt_unloaded"] = tree_mb(proc.pid)
    t = time.time() * 1000
    await ws.send(p.encode(p.Ptt(down=True)))
    await asyncio.sleep(1.0)
    await ws.send(p.encode(p.Ptt(down=False)))
    tr = await wait_for(lambda m: isinstance(m, p.Transcript) and m.ts > t, 30)
    M["stt_after_unload_ms"] = round(time.time() * 1000 - t - 1000) if tr else None
    M["private_stt_cpu"] = tree_mb(proc.pid)
    check(tr is not None, f"a transcript after Whisper's unload ({M['stt_after_unload_ms']} ms after release)")
    await ws.send(p.encode(p.Load(t="load", what="stt")))
    await asyncio.sleep(5)

    M["private_end"] = tree_mb(proc.pid)
    print(json.dumps(M))

    # 7. quit
    await ws.send(p.encode(p.Quit()))
    try:
        proc.wait(15)
        check(True, "quits on quit")
    except subprocess.TimeoutExpired:
        proc.kill()
        check(False, "quits on quit")
    server.close()
    log.close()
    print("--- voice.log (tail)")
    print("\n".join((tmp / "voice.log").read_text(encoding="utf-8", errors="replace").splitlines()[-25:]))
    print("ALL PASS" if ok else "SOME FAILED")


asyncio.run(main())
sys.exit(0 if ok else 1)
