"""The Rust toast listing (native/src/toasts.rs) against pywinrt's, on this PC (needs notification
access; skipped otherwise)."""
import pytest

from chibi_agent import notifywatch as nw

pytest.importorskip("chibi_native")
pytestmark = pytest.mark.skipif(nw._rs_list is None, reason="chibi_native without toasts.rs")


def _src():
    s = nw.WinToasts()
    if s._status() != "allowed":
        pytest.skip("notification access isn't allowed on this PC")
    return s


def test_rust_listing_matches_pywinrt():
    s = _src()
    rs, py = s._list(), s._list_py()
    by = {t.id: t for t in py}
    common = [t for t in rs if t.id in by]
    assert len(common) >= len(py) - 2  # a toast may arrive or go between the two calls
    for t in common:
        p = by[t.id]
        assert (t.app, t.title, t.body) == (p.app, p.title, p.body)
        assert abs(t.created - p.created) < 1e-3 and t.key == p.key


def test_skipped_keys_come_back_bare():
    s = _src()
    first = s._list()
    s.skip = {t.key for t in first}
    again = s._list()
    assert {t.key for t in again} >= {t.key for t in first} - {t.key for t in first[-2:]}
    assert all(t.app == "" for t in again if t.key in s.skip)
