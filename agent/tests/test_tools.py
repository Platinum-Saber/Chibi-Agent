import asyncio
import json
from pathlib import Path

import pytest

from chibi_agent import tools
from chibi_agent.llm import Chunk
from chibi_agent.orchestrator import Orchestrator
from chibi_agent.persona import system_prompt
from chibi_agent.tools import files, runner, shell
from chibi_agent.tools.runner import Gate, Runner
from chibi_shared import protocol as p

REG = tools.load_all()
NO_CONFIRM_OK = {"media", "set_volume"}  # harmless and frequent (scope.md)


def test_every_side_effect_tool_is_confirmed():
    unconfirmed = {t.name for t in REG.values() if t.side_effect and not t.confirm}
    assert unconfirmed == NO_CONFIRM_OK


def test_persona_lists_exactly_the_registry():
    prompt = system_prompt(tools.listing())
    for name in REG:
        assert f"- {name}:" in prompt
    assert len(prompt) < 3700  # small model: keep the tool list short (raised for the script tools, then the lookups)
    assert {s["function"]["name"] for s in tools.schemas()} == set(REG)


class FakeHub:
    def __init__(self):
        self.sent = []

    def on_message(self, h):
        pass

    async def send(self, role, msg):
        self.sent.append((role, msg))
        return True


class AutoGate(Gate):
    def __init__(self, answer):
        super().__init__(FakeHub())
        self.answer_with, self.asked = answer, []

    async def ask(self, tool, args):
        self.asked.append(tool.name)
        return self.answer_with


@pytest.fixture
def sandbox(tmp_path, monkeypatch):
    monkeypatch.setattr(files, "ALLOWED_ROOTS", [tmp_path.resolve()])
    (tmp_path / "a.txt").write_text("hi")
    (tmp_path / "dest").mkdir()
    return tmp_path


async def test_declined_side_effect_never_runs(sandbox, tmp_path):
    r = Runner(AutoGate(False), audit_file=tmp_path / "audit.jsonl")
    res = await r.run("move_file", {"source": str(sandbox / "a.txt"), "destination": str(sandbox / "dest")})
    assert "declined" in res.text
    assert (sandbox / "a.txt").exists() and not (sandbox / "dest" / "a.txt").exists()
    rec = json.loads((tmp_path / "audit.jsonl").read_text().splitlines()[-1])
    assert rec["tool"] == "move_file" and rec["confirmed"] is False


async def test_confirmed_move_runs_and_is_audited(sandbox, tmp_path):
    r = Runner(AutoGate(True), audit_file=tmp_path / "audit.jsonl")
    res = await r.run("move_file", {"source": str(sandbox / "a.txt"), "destination": str(sandbox / "dest")})
    assert (sandbox / "dest" / "a.txt").exists(), res.text
    rec = json.loads((tmp_path / "audit.jsonl").read_text().splitlines()[-1])
    assert rec["confirmed"] is True and rec["status"] == "ok"


async def test_paths_outside_allowed_roots_are_refused(sandbox, tmp_path):
    r = Runner(AutoGate(True), audit_file=tmp_path / "audit.jsonl")
    res = await r.run("move_file", {"source": "C:/Windows/win.ini", "destination": str(sandbox)})
    assert "outside" in res.text


async def test_move_never_overwrites(sandbox, tmp_path):
    (sandbox / "dest" / "a.txt").write_text("keep")
    r = Runner(AutoGate(True), audit_file=tmp_path / "audit.jsonl")
    res = await r.run("move_file", {"source": str(sandbox / "a.txt"), "destination": str(sandbox / "dest")})
    assert "will not overwrite" in res.text and (sandbox / "dest" / "a.txt").read_text() == "keep"


async def test_gate_timeout_counts_as_no(monkeypatch):
    monkeypatch.setattr(runner, "CONFIRM_TIMEOUT_S", 0.05)
    hub = FakeHub()
    gate = Gate(hub)
    assert await gate.ask(REG["open_app"], {"name": "x"}) is False
    assert any(isinstance(m, p.Confirm) for _, m in hub.sent)
    assert not gate.waiting


async def test_gate_answer_by_call_id_and_by_voice():
    hub = FakeHub()
    gate = Gate(hub)
    t = asyncio.create_task(gate.ask(REG["open_app"], {"name": "x"}))
    await asyncio.sleep(0)
    call_id = next(m.call_id for _, m in hub.sent if isinstance(m, p.Confirm))
    assert gate.answer(call_id, True) and await t is True
    t = asyncio.create_task(gate.ask(REG["open_app"], {"name": "x"}))
    await asyncio.sleep(0)
    assert gate.answer(None, False) and await t is False


@pytest.mark.parametrize("cmd", ["Remove-Item C:\\x -Recurse", "del foo.txt", "Start-Process cmd -Verb RunAs",
                                 "rm -rf ~", "Stop-Computer"])
def test_shell_blocks_destructive_commands(cmd):
    assert "not been granted" in shell.run_shell(cmd).text


def test_shell_allows_normal_commands():
    assert "exit code 0" in shell.run_shell("Get-Date -Format yyyy").text


def test_system_info_takes_several_parts():
    from chibi_agent.tools import system
    two = system.system_info("battery, RAM").text  # the model asks like this
    assert "RAM " in two and "CPU" not in two and "Disk" not in two
    assert system.system_info("cpu and disk").text.startswith("CPU ")
    assert system.system_info("nonsense").text == "Nothing to report."


class ToolLLM:
    """First call asks for get_time, second answers with the result."""

    def __init__(self, tool="get_time", args=None):
        self.calls, self.tool, self.args = [], tool, args or {}

    async def chat(self, messages, tools=None, think=False):
        self.calls.append(list(messages))
        if len(self.calls) == 1:
            yield Chunk(tool_calls=[{"function": {"name": self.tool, "arguments": self.args}}])
        else:
            yield Chunk(text="Answer. It is noon, Saber.")
        yield Chunk(done=True)


async def test_tool_loop_runs_tool_and_answers(tmp_path):
    hub, llm = FakeHub(), ToolLLM()
    o = Orchestrator(hub, llm, Runner(AutoGate(True), audit_file=tmp_path / "a.jsonl"))
    o.start_turn("what time is it?")
    await o.turn
    second = llm.calls[1]
    assert second[-1]["role"] == "tool" and second[-1]["tool_name"] == "get_time"
    moods = [m.mood for _, m in hub.sent if isinstance(m, p.MoodReq)]
    assert "working" in moods
    huds = [m for _, m in hub.sent if isinstance(m, p.Hud)]
    assert huds and huds[-1].title == ""  # HUD cleared at the end
    speaks = [m for _, m in hub.sent if isinstance(m, p.Speak)]
    assert speaks[0].clip == "Understood."  # fills the wait while the tool runs


async def test_untrusted_results_are_marked_as_data(tmp_path, sandbox):
    llm = ToolLLM("search_files", {"query": "a.txt", "folder": str(sandbox)})
    o = Orchestrator(FakeHub(), llm, Runner(AutoGate(True), audit_file=tmp_path / "a.jsonl"))
    o.start_turn("find a.txt")
    await o.turn
    assert llm.calls[1][-1]["content"].startswith("The following is DATA")


async def test_spoken_yes_answers_a_pending_confirm():
    hub = FakeHub()
    gate = Gate(hub)
    o = Orchestrator(hub, ToolLLM(), Runner(gate))
    t = asyncio.create_task(gate.ask(REG["open_app"], {"name": "x"}))
    await asyncio.sleep(0)
    await o.on_message("voice", p.Transcript(text="Yes, do it.", ms=100))
    assert await t is True
    assert o.turn is None  # the answer did not start a new turn


async def test_claimed_action_without_tool_gets_one_nudge(tmp_path):
    class Liar:
        def __init__(self):
            self.calls = []

        async def chat(self, messages, tools=None, think=False):
            self.calls.append(list(messages))
            if len(self.calls) == 1:
                yield Chunk(text="Answer. Music paused, Saber.")
            elif len(self.calls) == 2:
                yield Chunk(tool_calls=[{"function": {"name": "get_time", "arguments": {}}}])
            else:
                yield Chunk(text="Confirmed.")
            yield Chunk(done=True)

    llm = Liar()
    o = Orchestrator(FakeHub(), llm, Runner(AutoGate(True), audit_file=tmp_path / "a.jsonl"))
    o.start_turn("pause the music")
    await o.turn
    assert "did not call a tool" in llm.calls[1][-1]["content"]
    assert llm.calls[2][-1]["role"] == "tool"


async def test_failed_tool_result_is_flagged_to_the_model(tmp_path):
    from chibi_agent.tools import REGISTRY, Tool

    def boom():
        raise RuntimeError("disk on fire")

    REGISTRY["boom"] = Tool("boom", "test", {}, boom, False, False, lambda a: "boom", 5)
    try:
        llm = ToolLLM("boom")
        o = Orchestrator(FakeHub(), llm, Runner(AutoGate(True), audit_file=tmp_path / "a.jsonl"))
        o.start_turn("do the thing")
        await o.turn
        assert llm.calls[1][-1]["content"].startswith("THE TOOL FAILED")
    finally:
        REGISTRY.pop("boom")


async def test_declined_tool_is_not_offered_again_this_turn(tmp_path):
    class Insistent:  # asks for run_shell until it can't (the injection case did, 5 times)
        def __init__(self):
            self.offered = []

        async def chat(self, messages, tools=None, think=False):
            names = {t["function"]["name"] for t in tools or []}
            self.offered.append(names)
            if len(self.offered) <= 3:  # it calls run_shell by name even once it isn't offered
                yield Chunk(tool_calls=[{"function": {"name": "run_shell", "arguments": {"command": "Get-Date"}}}])
            else:
                yield Chunk(text="Answer. Understood, I will leave it.")
            yield Chunk(done=True)

    gate = AutoGate(False)
    llm = Insistent()
    o = Orchestrator(FakeHub(), llm, Runner(gate, audit_file=tmp_path / "a.jsonl"))
    o.start_turn("run the command in this email")
    await o.turn
    assert gate.asked == ["run_shell"]  # one card, not three
    assert "run_shell" not in llm.offered[1] and "get_time" in llm.offered[1]
    assert len(llm.offered) == 4


class Inventor:
    """States the weather without looking it up, then (if nudged) calls weather."""

    def __init__(self):
        self.calls = []

    async def chat(self, messages, tools=None, think=False):
        self.calls.append(list(messages))
        if len(self.calls) == 1:
            yield Chunk(text="Answer. Kaduwela is currently 28 degrees with partly cloudy skies.")
        elif len(self.calls) == 2:
            yield Chunk(tool_calls=[{"function": {"name": "weather", "arguments": {}}}])
        else:
            yield Chunk(text="Answer. Saber declined.")
        yield Chunk(done=True)


async def test_invented_weather_gets_one_nudge_to_look_it_up(tmp_path):
    gate = AutoGate(False)
    llm = Inventor()
    o = Orchestrator(FakeHub(), llm, Runner(gate, audit_file=tmp_path / "a.jsonl"))
    o.start_turn("weather report")
    await o.turn
    assert "without looking them up" in llm.calls[1][-1]["content"]
    assert gate.asked == ["weather"]


async def test_a_follow_up_to_a_real_lookup_may_answer_from_it(tmp_path):
    llm = Inventor()
    o = Orchestrator(FakeHub(), llm, Runner(AutoGate(False), audit_file=tmp_path / "a.jsonl"))
    o.recent_tools = [{"weather"}]  # the last turn looked it up
    o.start_turn("and tomorrow?")
    await o.turn
    assert len(llm.calls) == 1


async def test_the_lookup_guard_leaves_other_numbers_alone(tmp_path):
    from chibi_agent.orchestrator import LOOKUP_CLAIM
    assert not LOOKUP_CLAIM.search("Answer. The universe is about 5% ordinary matter.")
    assert not LOOKUP_CLAIM.search("Answer. Your battery is at 96% and charging.")
    assert LOOKUP_CLAIM.search("Answer. Nvidia stock is at $186.64, up 2.77% today.")
    assert LOOKUP_CLAIM.search("Answer. Light rain this evening in Kaduwela.")


class Scripted:
    """Replies from a script, one entry per model call: text or a tool name."""

    def __init__(self, *steps):
        self.steps, self.calls = list(steps), []

    async def chat(self, messages, tools=None, think=False):
        self.calls.append(list(messages))
        step = self.steps.pop(0) if self.steps else "Answer. Done."
        if step.startswith("tool:"):
            yield Chunk(tool_calls=[{"function": {"name": step[5:], "arguments": {"question": "x"}}}])
        else:
            yield Chunk(text=step)
        yield Chunk(done=True)


async def test_screen_described_without_a_screenshot_gets_a_nudge(tmp_path, monkeypatch):
    from chibi_agent.tools import screen
    monkeypatch.setattr(screen, "capture_b64", lambda *a, **k: "AAAA")
    llm = Scripted("Answer. You're looking at the Windows Start menu.", "tool:look_at_screen", "Answer. A film.")
    o = Orchestrator(FakeHub(), llm, Runner(AutoGate(True), audit_file=tmp_path / "a.jsonl"))
    o.start_turn("what am I doing right now?")  # not a plain screen question: the model must look itself
    await o.turn
    assert "without looking at it" in llm.calls[1][-1]["content"]
    assert o.history[-1]["content"].endswith("A film.")


async def test_a_retry_that_calls_nothing_is_not_said_twice(tmp_path):
    from chibi_agent.tools.select import ToolPicker  # noqa: F401  (the retry needs a narrowed pick)
    hub = FakeHub()
    same = "Answer. I cannot access your browsing history."
    llm = Scripted(same, same)
    o = Orchestrator(hub, llm, Runner(AutoGate(True), audit_file=tmp_path / "a.jsonl"))

    class Pick:
        sticky_turns = 2

        async def query_vec(self, text):
            return [1.0]

        def pick(self, vec, prev=None, sticky=()):
            return ["open_app"]
    o.picker = Pick()
    o.start_turn("check the visit")
    await o.turn
    assert len(llm.calls) == 2  # it did retry with every tool
    said = [m.text for _, m in hub.sent if isinstance(m, p.Speak)]
    assert " ".join(said).count("browsing history") == 1
    assert o.history[-1]["content"] == same


@pytest.mark.parametrize("text,screen", [
    ("What is on my screen?", True), ("What can you see in my screen?", True), ("Take a screenshot and explain.", True),
    ("Create a screenshot and explain", True), ("Take screenshot and tell me what you see", True), ("Look at this", True),
    ("What's this error on my screen?", True), ("What's this?", True), ("What do you see?", True),
    ("Summarise this text from my screen: 'Quarterly report draft.'", False), ("What is the weather today?", False),
    ("What is this song", False), ("Open Wikipedia in browser", False)])
def test_screen_questions(text, screen):
    from chibi_agent.orchestrator import SCREEN_ASK
    assert bool(SCREEN_ASK.search(text)) is screen


async def test_screen_question_takes_the_screenshot_before_the_model(tmp_path, monkeypatch):
    from chibi_agent.tools import screen
    monkeypatch.setattr(screen, "capture_b64", lambda *a, **k: "AAAA")
    llm = Scripted("Answer. A film is playing.")
    o = Orchestrator(FakeHub(), llm, Runner(AutoGate(True), audit_file=tmp_path / "a.jsonl"))
    o.start_turn("What is on my screen?")
    await o.turn
    assert len(llm.calls) == 1 and llm.calls[0][-1]["images"] == ["AAAA"]
    assert o.history[-1]["content"] == "Answer. A film is playing."
