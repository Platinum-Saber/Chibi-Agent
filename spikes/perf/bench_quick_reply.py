"""Times a simple tool turn ("Open Calculator") end to end through raphael-agent.exe, with a fake
overlay and voice like agent-rs/tests/smoke.py (throwaway APPDATA/LOCALAPPDATA, Ollama must be up).
    cd agent && uv run --no-sync python ../spikes/perf/bench_quick_reply.py [--runs 5] [--off]
--off sets [tools] quick_replies = false (the second model call, as before plan step 5).
The confirmation card is accepted at once. Prints per run: ms from the transcript to her first line,
and from the click to her first line after the tool and to the final bubble. Calculator is closed afterwards
(only if it wasn't open before)."""
import argparse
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
sys.path.insert(0, str(REPO / "shared"))
import websockets  # noqa: E402
from chibi_shared import protocol as p  # noqa: E402

ap = argparse.ArgumentParser()
ap.add_argument("--runs", type=int, default=5)
ap.add_argument("--off", action="store_true")
args = ap.parse_args()

tmp = Path(tempfile.mkdtemp(prefix="rs-quick-"))
os.environ["APPDATA"], os.environ["LOCALAPPDATA"] = str(tmp / "Roaming"), str(tmp / "Local")
os.environ["CHIBI_INSTANCE"] = tmp.name
(tmp / "Roaming" / "ChibiAgent").mkdir(parents=True)
(tmp / "Roaming" / "ChibiAgent" / "config.toml").write_text(
    "[processes]\noverlay = false\nvoice = false\n[ollama]\nstart_if_down = false\n"
    "[memory_relief]\nenabled = false\n[memory]\nenabled = false\n"
    f"[tools]\nquick_replies = {'false' if args.off else 'true'}\n", encoding="utf-8")
LOG = tmp / "Local" / "ChibiAgent" / "logs" / "agent.log"


def calc_running():
    out = subprocess.run(["tasklist", "/fi", "imagename eq CalculatorApp.exe", "/nh"], capture_output=True, text=True).stdout
    return "CalculatorApp.exe" in out


async def client(role, port, token):
    ws = await websockets.connect(f"ws://127.0.0.1:{port}")
    await ws.send(p.encode(p.Hello(role=role, token=token)))
    assert isinstance(p.decode(await ws.recv()), p.Welcome)
    return ws


async def collect(ws, into):
    try:
        async for raw in ws:
            into.append((time.perf_counter(), p.decode(raw)))
    except websockets.ConnectionClosed:
        pass


async def main():
    if calc_running():
        sys.exit("Calculator is open: close it first (this script closes the one it opens)")
    proc = subprocess.Popen([str(EXE), "--root", str(REPO)])
    run = tmp / "Local" / "ChibiAgent" / "run.json"
    while not run.exists():
        await asyncio.sleep(0.02)
    info = json.loads(run.read_text(encoding="utf-8"))
    ov, vo = await client("overlay", info["port"], info["token"]), await client("voice", info["port"], info["token"])
    to_ov, to_vo = [], []
    tasks = [asyncio.create_task(collect(ov, to_ov)), asyncio.create_task(collect(vo, to_vo))]
    rows = []
    for i in range(args.runs + 1):  # run 0 warms Ollama and the embedder and is not reported
        n_ov, n_vo = len(to_ov), len(to_vo)
        t0 = time.perf_counter()
        await vo.send(p.encode(p.Transcript(text="Open Calculator", ms=200)))
        tc = None  # open_app is confirmed: the times after the tool count from the click
        while not any(isinstance(m, p.Bubble) and m.done for _, m in to_ov[n_ov:]):
            cf = next((m for _, m in to_ov[n_ov:] if isinstance(m, p.Confirm)), None)
            if cf and tc is None:
                tc = time.perf_counter()
                await ov.send(p.encode(p.ConfirmResult(call_id=cf.call_id, ok=True)))
            if time.perf_counter() - t0 > 60:
                proc.terminate()
                sys.exit("no final bubble in 60 s")
            await asyncio.sleep(0.005)
        tc = tc or t0
        await asyncio.sleep(0.3)
        speaks = [(t, m) for t, m in to_vo[n_vo:] if isinstance(m, p.Speak)]
        done = next(t for t, m in to_ov[n_ov:] if isinstance(m, p.Bubble) and m.done)
        bubble = next(m.text for t, m in to_ov[n_ov:] if isinstance(m, p.Bubble) and m.done)
        for _, m in speaks:
            await vo.send(p.encode(p.SpeakState(utt_id=m.utt_id, state="end")))
        after = [t for t, m in speaks if t > tc and m.text != "Understood."]
        row = {"run": i, "first_line_ms": round((speaks[0][0] - t0) * 1000) if speaks else None,
               "after_tool_ms": round((after[0] - tc) * 1000) if after else None,
               "bubble_done_ms": round((done - tc) * 1000), "said": [m.text for _, m in speaks], "bubble": bubble}
        if i:
            rows.append(row)
            print(json.dumps(row))
        subprocess.run(["taskkill", "/im", "CalculatorApp.exe", "/f"], capture_output=True)
        await asyncio.sleep(1.5)
    for t in tasks:
        t.cancel()
    proc.terminate()
    med = lambda k: sorted(r[k] for r in rows if r[k] is not None)[len(rows) // 2] if rows else None  # noqa: E731
    print(json.dumps({"quick_replies": not args.off, "median_after_tool_ms": med("after_tool_ms"), "median_bubble_done_ms": med("bubble_done_ms")}))


asyncio.run(main())
