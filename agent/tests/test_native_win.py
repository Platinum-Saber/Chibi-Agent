"""Memory relief's Rust helpers (native/src/win.rs) against the Python versions, on this PC
and on synthetic process trees."""
import os
import random

import pytest

from chibi_agent import memrelief as m

pytest.importorskip("chibi_native")
pytestmark = pytest.mark.skipif(m._rs is None, reason="chibi_native without win.rs")


def test_live_helpers_match():
    assert abs(m.ram_percent() - m._ram_percent_py()) < 2.0  # RAM moves between the two reads
    assert abs(m.available_mb() - m._available_mb_py()) < 300
    assert m.window_pids() == m._window_pids_py()
    assert m.foreground_pid() == m._foreground_pid_py()
    me = os.getpid()
    assert abs(m.ws_mb(me) - m._ws_mb_py(me)) < 20
    assert m.ws_mb(999_999_999) is None and m._ws_mb_py(999_999_999) is None
    assert m.trim(999_999_999) is False


def _tree(seed):
    r = random.Random(seed)
    names = ["python.exe", "pythonw.exe", "claude.exe", "msedge.exe", "ollama.exe", "Godot_v4.exe", "svchost.exe",
             "explorer.exe", "code.exe", "MemCompression", "llama-server.exe", "notepad.exe"]
    procs = {0: m.Proc(0, "System Idle Process", "", "", 0, 0.0, 0.0, 0.0, False),
             4: m.Proc(4, "System", "", "", 0, 0.0, 0.0, 0.0, False)}
    for pid in r.sample(range(8, 4000), r.randint(10, 60)):
        ppid = r.choice(list(procs))  # parents come first, as on Windows: no cycles
        name = r.choice(names)
        exe = r.choice(["", r"C:\Program Files\WindowsApps\Claude_1.0\claude.exe", rf"C:\x\{name}"])
        cmd = r.choice(["", "python -m chibi_voice", "chibi.py", "pythonw -m chibi_agent", "edge --type=renderer"])
        procs[pid] = m.Proc(pid, name, exe, cmd, ppid, 10.0, 10.0, 0.0, r.random() < 0.7)
    return procs, r


def test_own_stack_and_protected_match():
    for seed in range(400):
        procs, r = _tree(seed)
        me = r.choice(list(procs))
        fg = r.choice(list(procs) + [123456])
        assert m.own_stack(procs, me) == m._own_stack_py(procs, me), seed
        assert m.protected(procs, fg) == m._protected_py(procs, fg), seed
