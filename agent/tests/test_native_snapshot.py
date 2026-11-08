"""The Rust process snapshot (native/, chibi_native) against psutil's, on this PC."""
import builtins
import os

import pytest

from chibi_agent import memrelief

native = pytest.importorskip("chibi_native")


def test_native_matches_psutil_for_my_processes():
    py, rs = memrelief.snapshot_psutil(), memrelief.snapshot()
    me = os.getpid()
    assert me in rs and rs[me].mine and "python" in rs[me].name.lower()
    mine = [pid for pid in py.keys() & rs.keys() if py[pid].mine]
    assert len(mine) > 5
    for pid in mine:
        a, b = py[pid], rs[pid]
        assert (a.name, a.ppid, a.mine, a.exe) == (b.name, b.ppid, b.mine, b.exe), pid
    # what own_stack() keys on: this test process's command line
    assert "pytest" in rs[me].cmd


def test_falls_back_to_psutil_without_the_module(monkeypatch):
    real = builtins.__import__

    def no_native(name, *a, **k):
        if name == "chibi_native":
            raise ImportError(name)
        return real(name, *a, **k)

    monkeypatch.setattr(builtins, "__import__", no_native)
    procs = memrelief.snapshot()
    assert os.getpid() in procs and procs[os.getpid()].mine
