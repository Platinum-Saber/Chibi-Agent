"""The Python agent (agent/chibi_agent) and the Rust agent (agent-rs, raphael-agent.exe) side by side,
on the same machine, model and settings: a throwaway profile each, no overlay or voice (a fake
overlay and voice connect over the hub), memory relief off. Quit Raphael first: both agents take
the same single-instance mutex.

    cd agent && uv run --no-sync python ../spikes/perf/compare_agents.py [--idle 180] [--turns 5]

Per agent: start -> run.json -> the hub answers (State on connect); idle CPU, private memory and
working set over --idle seconds; then turns sent as transcripts, timed from the transcript to her
first Speak (the agent's work plus the model's first sentence) and to the final bubble.
"""
import argparse
import asyncio
import json
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import psutil

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "shared"))
import websockets  # noqa: E402
from chibi_shared import protocol as p  # noqa: E402

RUST = REPO / "agent-rs" / "target" / "release" / "raphael-agent.exe"
PY = REPO / "agent" / ".venv" / "Scripts" / "python.exe"
QUESTIONS = ["What is the capital of Japan?", "How many legs does a spider have?", "What colour is the sky on a clear day?",
             "What is two plus three?", "Name a planet in our solar system."]
TOOL_TURNS = ["What's my battery level?", "What time is it?", "Which apps are open?"]


async def drain(ws, sink, stop):
    while not stop.is_set():
        try:
            sink.append((time.perf_counter(), p.decode(await asyncio.wait_for(ws.recv(), 0.2))))
        except asyncio.TimeoutError:
            continue
        except websockets.ConnectionClosed:
            return


async def turn(vo, to_ov, to_vo, text):
    t0 = time.perf_counter()
    n_ov, n_vo = len(to_ov), len(to_vo)
    await vo.send(p.encode(p.Transcript(text=text, ms=200)))
    first = done = None
    while time.perf_counter() - t0 < 120:
        await asyncio.sleep(0.02)
        if first is None:
            first = next((t for t, m in to_vo[n_vo:] if isinstance(m, p.Speak)), None)
        for t, m in to_ov[n_ov:]:
            if isinstance(m, p.Confirm):
                await ov_ref[0].send(p.encode(p.ConfirmResult(call_id=m.call_id, ok=True)))
        done = next((t for t, m in to_ov[n_ov:] if isinstance(m, p.Bubble) and m.done), None)
        if done:
            break
    await asyncio.sleep(1.5)  # her speech "ends" (no voice here): the next turn starts clean
    return (first - t0 if first else None), (done - t0 if done else None)


ov_ref = [None]


async def measure(kind, idle_s, n_turns):
    tmp = Path(tempfile.mkdtemp(prefix=f"cmp-{kind}-"))
    (tmp / "Roaming" / "ChibiAgent").mkdir(parents=True)
    (tmp / "Roaming" / "ChibiAgent" / "config.toml").write_text(
        "[processes]\noverlay = false\nvoice = false\n[ollama]\nstart_if_down = false\n[memory_relief]\nenabled = false\n",
        encoding="utf-8")
    env = dict(os.environ, APPDATA=str(tmp / "Roaming"), LOCALAPPDATA=str(tmp / "Local"))
    if kind == "rust":
        argv, cwd = [str(RUST), "--root", str(REPO)], REPO
    else:
        argv, cwd = [str(PY), "-m", "chibi_agent"], REPO / "agent"
    run = tmp / "Local" / "ChibiAgent" / "run.json"
    t0 = time.perf_counter()
    proc = subprocess.Popen(argv, cwd=cwd, env=env, creationflags=0x08000000)
    out = {"agent": kind}
    try:
        while not run.exists():
            await asyncio.sleep(0.01)
            if proc.poll() is not None:
                raise RuntimeError(f"{kind} agent exited ({proc.returncode})")
        out["run.json s"] = time.perf_counter() - t0
        await asyncio.sleep(0.05)
        info = json.loads(run.read_text(encoding="utf-8"))
        socks = {}
        for role in ("overlay", "voice"):
            ws = await websockets.connect(f"ws://127.0.0.1:{info['port']}")
            await ws.send(p.encode(p.Hello(role=role, token=info["token"])))
            await ws.recv()
            socks[role] = ws
        ov, vo = socks["overlay"], socks["voice"]
        ov_ref[0] = ov
        to_ov, to_vo, stop = [], [], asyncio.Event()
        tasks = [asyncio.create_task(drain(ov, to_ov, stop)), asyncio.create_task(drain(vo, to_vo, stop))]
        while not any(isinstance(m, p.State) for _, m in to_ov):
            await asyncio.sleep(0.01)
        out["hub ready s"] = to_ov[0][0] - t0 if to_ov else None
        # the agent and every process it started (Ollama is shared and not counted)
        ps = psutil.Process(proc.pid)
        await asyncio.sleep(30)  # her start-up loads settle
        # the agent's whole process tree: uv's python.exe in a venv is a launcher that starts the real
        # interpreter as its child, so the Python agent is two processes (both counted)
        tree = lambda: [x for x in [ps, *ps.children(recursive=True)] if "ollama" not in x.name().lower()]  # noqa: E731
        cpu0 = sum(sum(x.cpu_times()[:2]) for x in tree())
        priv, ws_ = [], []
        for _ in range(int(idle_s // 10)):
            await asyncio.sleep(10)
            mis = [x.memory_full_info() for x in tree()]
            priv.append(sum(m.private for m in mis) / 2**20)
            ws_.append(sum(m.rss for m in mis) / 2**20)
        cpu1 = sum(sum(x.cpu_times()[:2]) for x in tree())
        out["idle CPU ms/s"] = (cpu1 - cpu0) * 1000 / idle_s
        out["private MB"] = statistics.median(priv)
        out["working set MB"] = statistics.median(ws_)
        out["processes"] = len(tree())
        out["threads"] = sum(x.num_threads() for x in tree())
        out["handles"] = sum(x.num_handles() for x in tree())
        await turn(vo, to_ov, to_vo, "Hello.")  # warms the chat and embedding models
        firsts, dones = [], []
        for q in QUESTIONS[:n_turns]:
            f, d = await turn(vo, to_ov, to_vo, q)
            firsts.append(f)
            dones.append(d)
        tf, td = [], []
        for q in TOOL_TURNS:
            f, d = await turn(vo, to_ov, to_vo, q)
            tf.append(f)
            td.append(d)
        ok = lambda v: [x for x in v if x is not None]  # noqa: E731
        out["question: first speech s (median)"] = statistics.median(ok(firsts))
        out["question: final bubble s (median)"] = statistics.median(ok(dones))
        out["tool turn: first speech s (median)"] = statistics.median(ok(tf))
        out["tool turn: final bubble s (median)"] = statistics.median(ok(td))
        out["private MB after turns"] = sum(x.memory_full_info().private for x in tree()) / 2**20
        stop.set()
        for t in tasks:
            t.cancel()
        await ov.send(p.encode(p.Command(name="quit")))
        t1 = time.perf_counter()
        try:
            proc.wait(60)
            out["quit s"] = time.perf_counter() - t1
        except subprocess.TimeoutExpired:
            out["quit s"] = None
    finally:
        if proc.poll() is None:
            proc.kill()
        shutil.rmtree(tmp, ignore_errors=True)
    return out


async def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--idle", type=int, default=180)
    ap.add_argument("--turns", type=int, default=5)
    ap.add_argument("--json", default="")
    a = ap.parse_args()
    results = []
    for kind in ("python", "rust"):
        r = await measure(kind, a.idle, a.turns)
        print(json.dumps(r, indent=1), flush=True)
        results.append(r)
    keys = [k for k in results[0] if k != "agent"]
    print(f"\n{'':40} {'Python':>10} {'Rust':>10}")
    for k in keys:
        f = lambda v: "-" if v is None else (f"{v:.2f}" if isinstance(v, float) else str(v))  # noqa: E731
        print(f"{k:40} {f(results[0][k]):>10} {f(results[1].get(k)):>10}")
    if a.json:
        Path(a.json).write_text(json.dumps(results, indent=1), encoding="utf-8")


if __name__ == "__main__":
    asyncio.run(main())
