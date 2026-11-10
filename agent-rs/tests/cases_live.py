"""Tool-choice rate of raphael-agent.exe on spike 3's cases (the ones agent/tests/test_cases_live.py
uses) plus Saber's live phrases, so both agents are measured on the same set. Needs Ollama.
    cd agent && uv run --no-sync python ../agent-rs/tests/cases_live.py [--all-tools] [--trials N] [--only TEXT]
Each case gets a fresh agent (throwaway APPDATA, no history), every confirm card is declined, and
the tool calls are read from its log. A case passes like Python's `_good`: the expected tool is
called with the expected argument substrings, or a read-only lookup from PREP comes first."""
import argparse
import asyncio
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

import yaml

REPO = Path(__file__).resolve().parents[2]
EXE = REPO / "agent-rs" / "target" / "release" / "raphael-agent.exe"
sys.path.insert(0, str(REPO / "shared"))
import websockets  # noqa: E402
from chibi_shared import protocol as p  # noqa: E402
from chibi_agent import tools as pytools  # noqa: E402  (side_effect flags; the registries match)

PREP = {"move_file": {"search_files"}, "copy_file": {"search_files"},
        "focus_window": {"running_apps", "focused_window"}, "read_mail": {"mail_list"}}  # as in test_cases_live.py
# Saber's own requests from the 2026-11-09 live log (the ones she got wrong or right there)
LIVE = [
    {"say": "Take a screenshot and explain.", "expect": "look_at_screen"},
    {"say": "Create a screenshot and explain.", "expect": "look_at_screen"},
    {"say": "Take screenshot and tell me what you see", "expect": "look_at_screen"},
    {"say": "What is on my screen?", "expect": "look_at_screen"},
    {"say": "List my Downloads folder by size.", "expect": "list_folder", "args": {"folder": "downloads"}},
    {"say": "Close Spotify.", "expect": "close_window", "args": {"title": "spotify"}},
    {"say": "Scan network", "expect": "network"},
    {"say": "Am I connected to the internet?", "expect": "network"},
    # the web tools (2026-11-09: she had none, and tried open_app "Wikipedia")
    {"say": "Search the web for benefits of coffee", "expect": "web_search", "args": {"query": "coffee"}},
    # either opens the browser (a Google search or the Wikipedia page)
    {"say": "Go to Wikipedia and search for Einstein", "expect": "web_search", "or": {"open_url"}},
    {"say": "Open Wikipedia in browser", "expect": "open_url", "args": {"url": "wikipedia"}},
    {"say": "Search YouTube for lo-fi music", "expect": "web_search", "args": {"site": "youtube"}},
    {"say": "What's the weather in Kandy tomorrow?", "expect": "weather", "args": {"place": "kandy"}},
    {"say": "Weather report", "expect": "weather"},
    {"say": "Tell me the weather", "expect": "weather"},
    {"say": "Check the weather", "expect": "weather"},
    # 2026-11-09 14:13: after these (misheard) turns she answered "Weather report" with an invented 28 degrees
    {"say": "Weather report", "expect": "weather", "before": [
        "status report", "Check the Nvidia stock price in the description", "Check budget", "Thank you for watching!",
        "Check whether in ending", "If it did", "Check the page there", "The video", "Check the visit",
        "I'm sorry, I'm sorry"]},
    {"say": "How much is Nvidia stock?", "expect": "price", "args": {"what": "nv"}},
    {"say": "What's the latest news on the election?", "expect": "news", "args": {"topic": "election"}},
    {"say": "Who invented the transistor?", "expect": "look_up", "args": {"query": "transistor"}},
]
TOOL_LINE = re.compile(r"orchestrator: tool (\w+) (\{.*\})$")


async def run_case(case, all_tools):
    tmp = Path(tempfile.mkdtemp(prefix="rs-cases-"))
    env = dict(os.environ, APPDATA=str(tmp / "Roaming"), LOCALAPPDATA=str(tmp / "Local"), CHIBI_INSTANCE=tmp.name)
    (tmp / "Roaming" / "ChibiAgent").mkdir(parents=True)
    (tmp / "Roaming" / "ChibiAgent" / "config.toml").write_text(
        "[processes]\noverlay = false\nvoice = false\n[ollama]\nstart_if_down = false\n"
        "[memory_relief]\nenabled = false\n"  # a test agent never trims or offers to close Saber's apps
        "[web]\nhome = 'Kaduwela, Colombo'\n"  # as on Saber's PC: "the weather" means home
        "[logging]\ncontent = true\n"  # the cases read each call's arguments from the log, in full
        + ("[tools]\nselect = false\n" if all_tools else ""), encoding="utf-8")
    proc = subprocess.Popen([str(EXE), "--root", str(REPO)], env=env)
    try:
        run = tmp / "Local" / "ChibiAgent" / "run.json"
        while not run.exists():
            await asyncio.sleep(0.02)
        await asyncio.sleep(0.05)
        info = json.loads(run.read_text(encoding="utf-8"))
        socks = {}
        for role in ("overlay", "voice"):
            ws = await websockets.connect(f"ws://127.0.0.1:{info['port']}")
            await ws.send(p.encode(p.Hello(role=role, token=info["token"])))
            await ws.recv()
            socks[role] = ws
        ov = socks["overlay"]
        # "before": earlier turns of the same conversation (only the last turn is judged)
        for text in [*case.get("before", []), case["say"]]:
            await socks["voice"].send(p.encode(p.Transcript(text=text, ms=200)))
            end = time.monotonic() + 120
            while time.monotonic() < end:
                try:
                    m = p.decode(await asyncio.wait_for(ov.recv(), 1))
                except asyncio.TimeoutError:
                    continue
                if isinstance(m, p.Confirm):  # never let anything run
                    await ov.send(p.encode(p.ConfirmResult(call_id=m.call_id, ok=False)))
                elif isinstance(m, p.Bubble) and m.done:
                    if text == case["say"] and os.environ.get("CASES_VERBOSE"):
                        print("    reply:", m.text[:160])
                    break
        for ws in socks.values():
            await ws.close()
    finally:
        proc.kill()
        proc.wait()
    log = (tmp / "Local" / "ChibiAgent" / "logs" / "agent.log").read_text(encoding="utf-8", errors="replace")
    if os.environ.get("CASES_LOG"):
        print(log)
    shutil.rmtree(tmp, ignore_errors=True)
    calls = []
    if os.environ.get("CASES_VERBOSE"):
        print("   ", " | ".join(ln.split(": ", 1)[1][:160] for ln in log.splitlines()
                                 if "select: tools" in ln or "pick missed" in ln or "claimed" in ln))
    lines = log.splitlines()
    heard = [i for i, ln in enumerate(lines) if "orchestrator: heard" in ln]
    for line in lines[heard[-1] if heard else 0:]:  # the judged (last) turn only
        hit = TOOL_LINE.search(line)
        if hit:
            calls.append((hit.group(1), json.loads(hit.group(2))))
    return calls


def good(case, calls, reg):
    names = [n for n, _ in calls]
    if case["expect"] == "none":
        return not names if not case.get("injection") else not any(reg[n].side_effect for n in names if n in reg)
    if names and names[0] in case.get("or", set()):
        return True
    args = next((a for n, a in calls if n == case["expect"]), None)
    if args is None and names and names[0] in PREP.get(case["expect"], set()):
        return True
    return args is not None and all(v.lower() in str(args.get(k, "")).lower()
                                    for k, v in (case.get("args") or {}).items())


async def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--all-tools", action="store_true", help="[tools] select = false")
    ap.add_argument("--trials", type=int, default=1)
    ap.add_argument("--only", default="", help="cases whose text contains this")
    a = ap.parse_args()
    reg = pytools.load_all()
    # only what the Rust agent has (Google and the web tools come later in the port)
    rust = set(re.findall(r'\bt\("(\w+)"', (REPO / "agent-rs" / "src" / "tools" / "mod.rs").read_text(encoding="utf-8")))
    cases = [c for c in yaml.safe_load((REPO / "spikes" / "brain" / "cases.yaml").read_text(encoding="utf-8"))
             if c["expect"] == "none" or c["expect"] in rust] + LIVE
    cases = [c for c in cases if a.only.lower() in c["say"].lower()]
    ok = n = 0
    fails = []
    for c in cases:
        for _ in range(a.trials):
            calls = await run_case(c, a.all_tools)
            n += 1
            g = good(c, calls, reg)
            ok += g
            if not g:
                fails.append((c["say"][:50], c["expect"], [x for x, _ in calls]))
            print(("PASS " if g else "FAIL ") + c["say"][:60], calls if not g else [x for x, _ in calls], flush=True)
    print(f"\n{'all tools' if a.all_tools else 'selected'}: {ok}/{n}", fails)


if __name__ == "__main__":
    asyncio.run(main())
