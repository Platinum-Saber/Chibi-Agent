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
os.environ["CHIBI_INSTANCE"] = tmp.name  # its own single-instance mutex, beside Saber's Raphael
(tmp / "Roaming" / "ChibiAgent").mkdir(parents=True)
FILES = tmp / "files"  # the only folder the file tools may touch in this run
FILES.mkdir()
(FILES / "notes.txt").write_text("buy teal paint\n", encoding="utf-8")
(tmp / "Roaming" / "ChibiAgent" / "config.toml").write_text(
    "[processes]\noverlay = false\nvoice = false\n[ollama]\nstart_if_down = false\n"
    "[memory_relief]\nenabled = false\n"  # a test agent never trims or offers to close Saber's apps
    f"[tools]\nallowed_roots = ['{FILES}']\n", encoding="utf-8")
AGENT_LOG = tmp / "Local" / "ChibiAgent" / "logs" / "agent.log"
AUDIT = tmp / "Roaming" / "ChibiAgent" / "audit.jsonl"


def log_text():
    return AGENT_LOG.read_text(encoding="utf-8", errors="replace") if AGENT_LOG.exists() else ""


def audit():
    return [json.loads(line) for line in AUDIT.read_text(encoding="utf-8").splitlines()] if AUDIT.exists() else []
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
    # She may look it up on Wikipedia first (the lookup rule): decline that card, she answers anyway
    hit = await wait_for(to_ov, lambda m: isinstance(m, p.Confirm) or (isinstance(m, p.Bubble) and m.done), 90)
    if isinstance(hit, p.Confirm):
        await ov.send(p.encode(p.ConfirmResult(call_id=hit.call_id, ok=False)))
        to_ov.remove(hit)
    sp = await wait_for(to_vo, lambda m: isinstance(m, p.Speak), 90)
    check(sp, f"a spoken reply: {sp.text if sp else None!r} (clip {sp.clip if sp else None})")
    check(await wait_for(to_ov, lambda m: isinstance(m, p.Bubble) and m.done, 90), "final bubble")
    check(any(isinstance(m, p.MoodReq) and m.mood == "talking" for m in to_ov), "mood talking")

    await vo.send(p.encode(p.Transcript(text="Remember that my favourite colour is teal.", ms=200)))
    cf = await wait_for(to_ov, lambda m: isinstance(m, p.Confirm) and m.tool == "remember", 90)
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
    check(any(r["tool"] == "remember" and r["confirmed"] is True and r["status"] == "ok" for r in audit()),
          "audit: remember confirmed and ok")

    async def turn(text):
        t = time.time() * 1000
        await vo.send(p.encode(p.Transcript(text=text, ms=200)))
        return await wait_for(to_ov, lambda m: isinstance(m, p.Bubble) and m.done and m.ts > t, 90)

    # The status report is composed in code (briefing.rs): no model turn, and today's reminder is in it
    n_select = log_text().count("select: tools")
    t0 = time.time() * 1000
    b = await turn("Status report")
    hud = await wait_for(to_ov, lambda m: isinstance(m, p.Hud) and m.title == "Status report" and m.ts > t0, 5)
    check(b and "stretch" in b.text.lower() and b.text.endswith("End of report.") and hud
          and log_text().count("select: tools") == n_select, f"status report composed: {b.text if b else None!r}")

    b = await turn("What's my battery and RAM right now?")
    check("tool system_info" in log_text(), f"system_info called: {b.text if b else None!r}")

    t0 = time.time() * 1000
    await vo.send(p.encode(p.Transcript(text="Copy the word hello to my clipboard.", ms=200)))
    cf = await wait_for(to_ov, lambda m: isinstance(m, p.Confirm) and m.ts > t0, 90)
    check(cf and cf.tool == "set_clipboard" and cf.summary == "Copy text to the clipboard",
          f"clipboard confirm: {cf.summary if cf else None!r}")
    if cf:  # declined: the real clipboard is left alone, and the no is audited
        await ov.send(p.encode(p.ConfirmResult(call_id=cf.call_id, ok=False)))
        await wait_for(to_ov, lambda m: isinstance(m, p.Bubble) and m.done and m.ts > cf.ts, 90)
        check(any(r["tool"] == "set_clipboard" and r["confirmed"] is False and r["status"] == "declined" for r in audit()),
              "audit: set_clipboard declined")

    b = await turn(f"List the files in the folder {FILES}")
    check("tool list_folder" in log_text() and "chars of untrusted data" in log_text(),
          f"list_folder called, result marked untrusted: {b.text if b else None!r}")

    # After outside content (the folder listing), a read is confirmed, and the card says why.
    # Which tools she calls is the model's choice, so a turn without the second call only prints.
    t0 = time.time() * 1000
    await vo.send(p.encode(p.Transcript(text=f"List the files in the folder {FILES}, then read notes.txt from it.", ms=200)))
    cf = await wait_for(to_ov, lambda m: (isinstance(m, p.Confirm) and m.ts > t0) or (isinstance(m, p.Bubble) and m.done and m.ts > t0), 90)
    if isinstance(cf, p.Confirm):
        check(cf.tool == "read_file" and cf.summary.startswith("After reading outside content: "),
              f"a read after outside content is confirmed: {cf.summary!r}")
        # the voice can't answer a card (messages by role): it stays open until the overlay does
        await vo.send(p.encode(p.ConfirmResult(call_id=cf.call_id, ok=True)))
        check(not await wait_for(to_ov, lambda m: isinstance(m, p.ConfirmResult) and m.call_id == cf.call_id, 2),
              "a confirm_result from the voice is ignored")
        await ov.send(p.encode(p.ConfirmResult(call_id=cf.call_id, ok=True)))
        b = await wait_for(to_ov, lambda m: isinstance(m, p.Bubble) and m.done and m.ts > cf.ts, 90)
        check(b and "teal" in b.text.lower(), f"approved, she reads it: {b.text if b else None!r}")
    else:
        print(f"INFO no second tool call this run, the tainted card was not exercised: {cf.text if cf else None!r}")

    # Her own data is never read, whatever the allowed roots are
    secret = Path(os.environ["APPDATA"]) / "ChibiAgent" / "config.toml"
    b = await turn(f"Read the file {secret}")
    check("tool read_file" in log_text() and b and "buy teal" not in b.text and "allowed_roots" not in b.text,
          f"her config is not read out: {b.text if b else None!r}")

    # A web page's WebSocket (it carries Origin) is refused before the token is looked at
    try:
        bad = await websockets.connect(f"ws://127.0.0.1:{info['port']}", origin="http://evil.example")
        await bad.close()
        check(False, "a handshake with an Origin header is refused")
    except Exception as e:
        check(True, f"a handshake with an Origin header is refused ({type(e).__name__})")
    said = [w for w in ("capital of Japan", "favourite colour", "teal") if w in log_text()]
    check(not said, f"what Saber said is not in agent.log: {said}")

    # requests that called no tool before the tool picker (2026-11-09, live)
    async def tool_turn(text, tool):
        t = time.time() * 1000
        before = log_text().count(f"tool {tool} ")
        await vo.send(p.encode(p.Transcript(text=text, ms=200)))
        cf = await wait_for(to_ov, lambda m: (isinstance(m, p.Confirm) and m.ts > t)
                            or (isinstance(m, p.Bubble) and m.done and m.ts > t), 90)
        if isinstance(cf, p.Confirm):  # declined: nothing on the real PC changes
            await ov.send(p.encode(p.ConfirmResult(call_id=cf.call_id, ok=False)))
            await wait_for(to_ov, lambda m: isinstance(m, p.Bubble) and m.done and m.ts > cf.ts, 90)
        check(log_text().count(f"tool {tool} ") > before, f"{text!r} calls {tool}")

    await tool_turn("Close Spotify", "close_window")
    await tool_turn("List my Downloads folder by size", "list_folder")
    # last: after an image she stays on the vision model for a while (llm.rs), as in Python
    await tool_turn("Take a screenshot and tell me what you see", "look_at_screen")
    home = os.path.expanduser("~").replace("\\", "\\\\")
    check(f'"folder":"{home}' in log_text(), "she knows the user folder (not C:\\Users\\Saber)")
    check("chibi_agent_rs.select: tools: " in log_text(), "the tool picker ran")

    # the fake voice says each line has finished, as the real one does; she reacts only when idle
    for m in [m for m in to_vo if isinstance(m, p.Speak)]:
        await vo.send(p.encode(p.SpeakState(utt_id=m.utt_id, state="end")))
    await asyncio.sleep(0.5)
    await ov.send(p.encode(p.React(event="poke")))
    sp = await wait_for(to_vo, lambda m: isinstance(m, p.Speak) and m.utt_id.startswith("react-"), 5)
    check(sp and sp.only_cached and sp.clip == sp.text, f"a poke gets a cached voice line: {sp.text if sp else None!r}")

    priv = subprocess.run(["powershell", "-NoProfile", "-Command",
                           f"[int]((Get-Process -Id {proc.pid}).PrivateMemorySize64/1MB)"], capture_output=True, text=True).stdout.strip()
    print(f"raphael-agent private memory: {priv} MB")
    # Gaming mode from the tray (vram.rs): she hides, the voice unloads, the tray shows it; and back
    t0 = time.time() * 1000
    await ov.send(p.encode(p.Command(name="gaming_on")))
    on = await wait_for(to_ov, lambda m: isinstance(m, p.State) and m.gaming and m.ts > t0, 15)
    hid = await wait_for(to_ov, lambda m: isinstance(m, p.Visibility) and m.hidden and m.ts > t0, 5)
    unl = await wait_for(to_vo, lambda m: isinstance(m, p.Load) and m.t == "unload" and m.what == "all" and m.ts > t0, 5)
    await ov.send(p.encode(p.Command(name="gaming_off")))
    off = await wait_for(to_ov, lambda m: isinstance(m, p.State) and not m.gaming and m.ts > t0 and on and m.ts > on.ts, 30)
    check(on and hid and unl and off, "gaming mode on and off from the tray"
          + ("" if on and hid and unl and off else f" (missing: {[n for n, v in (('on', on), ('hid', hid), ('unl', unl), ('off', off)) if not v]})"))

    # A fullscreen app in front (the overlay reports it) has to stand for 5 s. A film in a browser:
    # gaming mode (quiet), her models stay. A game: the voice unloads. A flip inside 5 s: nothing.
    def unloads(since):
        return [m for m in to_vo if isinstance(m, p.Load) and m.t == "unload" and m.ts > since]
    t0 = time.time() * 1000
    await ov.send(p.encode(p.Fullscreen(active=True, exe="msedge.exe")))
    early = await wait_for(to_ov, lambda m: isinstance(m, p.State) and m.gaming and m.ts > t0, 3)
    film = await wait_for(to_ov, lambda m: isinstance(m, p.State) and m.gaming and m.ts > t0, 6)
    check(not early and film and not unloads(t0), "a fullscreen film: gaming mode after 5 s, the voice keeps its models")
    t1 = time.time() * 1000
    await ov.send(p.encode(p.Fullscreen(active=False, exe="")))
    await asyncio.sleep(2)
    await ov.send(p.encode(p.Fullscreen(active=True, exe="msedge.exe")))  # back within the wait
    await asyncio.sleep(5)
    check(not [m for m in to_ov if isinstance(m, p.State) and not m.gaming and m.ts > t1],
          "the focus leaving the film for 2 s changes nothing")
    t2 = time.time() * 1000
    await ov.send(p.encode(p.Fullscreen(active=True, exe="SomeGame.exe")))
    game = await wait_for(to_vo, lambda m: isinstance(m, p.Load) and m.t == "unload" and m.what == "all" and m.ts > t2, 9)
    check(game, "a game taking the screen unloads the voice")
    t3 = time.time() * 1000
    await ov.send(p.encode(p.Fullscreen(active=False, exe="")))
    off = await wait_for(to_ov, lambda m: isinstance(m, p.State) and not m.gaming and m.ts > t3, 30)
    back = await wait_for(to_vo, lambda m: isinstance(m, p.Load) and m.t == "load" and m.what == "all" and m.ts > t3, 5)
    check(off and back, "the game gone: gaming mode off, the voice loads again")

    # Tray extras (control.rs): the memory list, a voice test, autostart (in the throwaway APPDATA)
    t0 = time.time() * 1000
    await ov.send(p.encode(p.Command(name="memory_list")))
    items = await wait_for(to_ov, lambda m: isinstance(m, p.MemoryItems) and m.ts > t0, 5)
    check(items and any("teal" in t.lower() for _, t in items.items), f"memory_list: {items.items if items else None}")
    await ov.send(p.encode(p.Command(name="voice_test", arg="Testing, one two.")))
    vt = await wait_for(to_vo, lambda m: isinstance(m, p.Speak) and m.utt_id.startswith("test-") and m.ts > t0, 5)
    check(vt and vt.text == "Testing, one two.", "voice_test speaks the line")
    await ov.send(p.encode(p.Command(name="autostart_on")))
    a_on = await wait_for(to_ov, lambda m: isinstance(m, p.State) and m.autostart and m.ts > t0, 20)
    lnk = tmp / "Roaming" / "Microsoft" / "Windows" / "Start Menu" / "Programs" / "Startup" / "Raphael (Chibi-Agent).lnk"
    made = lnk.exists()
    await ov.send(p.encode(p.Command(name="autostart_off")))
    a_off = await wait_for(to_ov, lambda m: isinstance(m, p.State) and not m.autostart and a_on and m.ts > a_on.ts, 10)
    check(a_on and made and a_off and not lnk.exists(), "autostart on and off (the Startup shortcut)")

    # Restart: this agent quits, a fresh one starts (it must survive the old one's exit)
    port0 = info["port"]
    await ov.send(p.encode(p.Command(name="restart")))
    try:
        proc.wait(45)
    except subprocess.TimeoutExpired:
        proc.kill()
    fresh = None
    for _ in range(300):
        await asyncio.sleep(0.1)
        try:
            i2 = json.loads(run.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        if i2["port"] != port0:
            fresh = i2
            break
    if fresh:
        await asyncio.sleep(1.0)  # the old agent's exit must not take the fresh one down
        try:
            ov2 = await client("overlay", fresh["port"], fresh["token"])
            st2 = p.decode(await asyncio.wait_for(ov2.recv(), 5))
        except Exception:
            ov2, st2 = None, None
        check(isinstance(st2, p.State), "restart: a fresh agent answers")
        if ov2:
            await ov2.send(p.encode(p.Command(name="quit")))
            await asyncio.sleep(3)
    else:
        check(False, "restart: a fresh agent answers")

    try:  # the first agent already left at the restart; this is for a run without it
        await ov.send(p.encode(p.Command(name="quit")))
    except websockets.ConnectionClosed:
        pass
    try:
        proc.wait(45)  # mining the conversation first: up to 30 s, then unloading the models
        check(True, "quits on the tray's quit")
    except subprocess.TimeoutExpired:
        proc.kill()
        check(False, "quits on the tray's quit")
    import sqlite3
    db = sqlite3.connect(tmp / "Roaming" / "ChibiAgent" / "memory.db")
    mined = db.execute("SELECT COUNT(*), MAX(summary) FROM conversations WHERE extracted=1").fetchone()
    check(mined[0] >= 1 and mined[1], f"the conversation is mined at quit: {mined[1]!r}")
    # Mined from Saber's lines only: nothing from the file she read out ("buy teal paint") or the screenshot
    mined_facts = [r[0] for r in db.execute("SELECT text FROM facts WHERE source LIKE 'conversation:%'")]
    check(not any("paint" in f.lower() for f in mined_facts) and "paint" not in mined[1].lower(),
          f"what she read is not mined as facts about Saber: {mined_facts}")
    check("teal" not in log_text(), "the mined summary is not in agent.log")
    stop.set()
    for t in tasks:
        t.cancel()
    print("--- agent.log (tail)\n" + "\n".join(log_text().splitlines()[-12:]))
    print("ALL PASS" if ok else "SOME FAILED")


asyncio.run(main())
