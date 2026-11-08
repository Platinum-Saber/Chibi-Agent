"""Memory relief's Rust helpers (native/src/win.rs) against the Python versions, on this PC."""
import os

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
