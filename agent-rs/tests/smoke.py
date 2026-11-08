"""End-to-end check of raphael-agent.exe against the Python protocol, without touching the running
Raphael: throwaway APPDATA/LOCALAPPDATA, no overlay/voice children, Ollama must be up.
    cd agent && uv run --no-sync python ../agent-rs/tests/smoke.py
A fake overlay and voice connect; every message the Rust agent sends must decode with
shared/chibi_shared/protocol.py (pydantic, extra="forbid")."""
import asyncio
import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
EXE = REPO / "agent-rs" / "target" / "release" / "raphael-agent.exe"
tmp = Path(tempfile.mkdtemp(prefix="rs-agent-"))
os.environ["APPDATA"], os.environ["LOCALAPPDATA"] = str(tmp / "Roaming"), str(tmp / "Local")
(tmp / "Roaming" / "ChibiAgent").mkdir(parents=True)
(tmp / "Roaming" / "ChibiAgent" / "config.toml").write_text(
    "[processes]\noverlay = false\nvoice = false\n[ollama]\nstart_if_down = false\n", encoding="utf-8")
sys.path.insert(0, str(REPO / "shared"))
import websockets  # noqa: E402
from chibi_shared import protocol as p  # noqa: E402

ok = True


def check(cond, what):
    global ok
    print(("PASS " if cond else "FAIL ") + what)
    ok &= bool(cond)


async def client(role, port, token):
    ws = await websockets.connect(f"ws://127.0.0.1:{port}")
    await ws.send(p.encode(p.Hello(role=role, token=token)))
    assert isinstance(p.decode(await ws.recv()), p.Welcome)
    return ws


async def collect(ws, into, stop):
    while not stop.is_set():
        try:
            raw = await asyncio.wait_for(ws.recv(), 0.2)
        except asyncio.TimeoutError:
            continue
        except websockets.ConnectionClosed:
            return
        into.append(p.decode(raw))  # raises if the Rust agent sent anything the protocol rejects


async def wait_for(lst, pred, timeout):
    t = time.monotonic()
    while time.monotonic() - t < timeout:
        hit = next((m for m in lst if pred(m)), None)
        if hit:
            return hit
        await asyncio.sleep(0.1)
    return None


async def main():
    t0 = time.perf_counter()
    proc = subprocess.Popen([str(EXE), "--root", str(REPO)])
    run = tmp / "Local" / "ChibiAgent" / "run.json"
    while not run.exists():
        await asyncio.sleep(0.02)
    print(f"run.json after {time.perf_counter() - t0:.2f} s")
    info = json.loads(run.read_text(encoding="utf-8"))
    ov, vo = await client("overlay", info["port"], info["token"]), await client("voice", info["port"], info["token"])
    to_ov, to_vo, stop = [], [], asyncio.Event()
    tasks = [asyncio.create_task(collect(ov, to_ov, stop)), asyncio.create_task(collect(vo, to_vo, stop))]

    check(await wait_for(to_ov, lambda m: isinstance(m, p.State), 3), "overlay gets state on connect")
    await vo.send(p.encode(p.Lip(rms=0.42)))
    check(await wait_for(to_ov, lambda m: isinstance(m, p.Lip) and m.rms == 0.42, 3), "lip relayed voice -> overlay")

    await vo.send(p.encode(p.Transcript(text="What is the capital of Japan?", ms=200)))
    sp = await wait_for(to_vo, lambda m: isinstance(m, p.Speak), 90)
    check(sp, f"a spoken reply: {sp.text if sp else None!r} (clip {sp.clip if sp else None})")
    check(await wait_for(to_ov, lambda m: isinstance(m, p.Bubble) and m.done, 90), "final bubble")
    check(any(isinstance(m, p.MoodReq) and m.mood == "talking" for m in to_ov), "mood talking")

    await vo.send(p.encode(p.Transcript(text="Remember that my favourite colour is teal.", ms=200)))
    cf = await wait_for(to_ov, lambda m: isinstance(m, p.Confirm), 90)
    check(cf and cf.tool == "remember", f"confirm card: {cf.summary if cf else None!r}")
    if cf:
        await ov.send(p.encode(p.ConfirmResult(call_id=cf.call_id, ok=True)))
        check(await wait_for(to_ov, lambda m: isinstance(m, p.ConfirmResult) and m.call_id == cf.call_id, 5), "gate closes the card")
        await wait_for(to_ov, lambda m: isinstance(m, p.Bubble) and m.done and m.ts > cf.ts, 90)
        import sqlite3
        import sqlite_vec
        db = sqlite3.connect(tmp / "Roaming" / "ChibiAgent" / "memory.db")
        db.enable_load_extension(True)
        sqlite_vec.load(db)
        facts = [r[0] for r in db.execute("SELECT text FROM facts")]
        check(any("teal" in f.lower() for f in facts), f"fact stored: {facts}")

    await vo.send(p.encode(p.Transcript(text="Remind me in 10 minutes to stretch.", ms=200)))
    cf = await wait_for(to_ov, lambda m: isinstance(m, p.Confirm) and m.tool == "set_reminder", 90)
    check(cf, f"reminder confirm: {cf.summary if cf else None!r}")
    if cf:
        await ov.send(p.encode(p.ConfirmResult(call_id=cf.call_id, ok=True)))
        await wait_for(to_ov, lambda m: isinstance(m, p.Bubble) and m.done and m.ts > cf.ts, 90)

    priv = subprocess.run(["powershell", "-NoProfile", "-Command",
                           f"[int]((Get-Process -Id {proc.pid}).PrivateMemorySize64/1MB)"], capture_output=True, text=True).stdout.strip()
    print(f"raphael-agent private memory: {priv} MB")
    await ov.send(p.encode(p.Command(name="quit")))
    try:
        proc.wait(10)
        check(True, "quits on the tray's quit")
    except subprocess.TimeoutExpired:
        proc.kill()
        check(False, "quits on the tray's quit")
    stop.set()
    for t in tasks:
        t.cancel()
    log = (tmp / "Local" / "ChibiAgent" / "logs" / "agent.log").read_text(encoding="utf-8", errors="replace")
    print("--- agent.log (tail)\n" + "\n".join(log.splitlines()[-12:]))
    print("ALL PASS" if ok else "SOME FAILED")


asyncio.run(main())
