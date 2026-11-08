"""Rust text helpers (native/src/text.rs) against Python's re and the Python splitter."""
import random
import re

import pytest

from chibi_agent import llm, orchestrator as o, rx

pytest.importorskip("chibi_native")
R = random.Random(5)
WORDS = ["I", "paused", "opened", "the", "music", "Saber", "can't", "open", "it", "smoke", "test", "smoking", "fire",
         "alarm", "burning", "yes", "Yeah,", "no", "don't", "cancel", "serious", "mode", "chibi", "form", "status",
         "report", "briefing", "please", "what", "needs", "my", "attention", "Answer.", "Notice.", "Warning.", "Done!",
         "Really?", "ok", "…", "café", "", "\n", "  ", "3.5", "e.g.", "no such tool", "don't have access", "gas", "leak"]


def _text():
    return " ".join(R.choice(WORDS) for _ in range(R.randint(0, 14)))


@pytest.mark.parametrize("name", ["FORM_COMMAND", "BRIEFING", "YES", "NO", "CLAIM", "CANT", "URGENT", "LEAD_MARKER"])
def test_patterns_match_python_re(name):
    pat = getattr(o, name)
    assert isinstance(pat, rx._Rust), name  # really running in Rust
    py = re.compile(pat.pattern, re.I if name not in ("LEAD_MARKER",) else 0)
    for _ in range(4000):
        t = _text()
        a, b = pat.search(t), py.search(t)
        assert (a is None) == (b is None), (name, t)
        if a is not None:
            assert a._g == [b.group(0), *b.groups()], (name, t)
        assert pat.sub("", t, count=1) == py.sub("", t, count=1), (name, t)


def test_splitter_matches_python():
    for _ in range(1500):
        max_chars = R.choice([20, 40, 160])
        rs, py = llm.SentenceSplitter(max_chars=max_chars), llm._SentenceSplitterPy(max_chars=max_chars)
        assert type(rs) is not llm._SentenceSplitterPy
        text = _text() * R.randint(1, 4)
        pieces, i = [], 0
        while i < len(text):  # streamed in random chunks, like tokens
            n = R.randint(1, 9)
            pieces.append(text[i:i + n])
            i += n
        for p in pieces:
            assert rs.feed(p) == py.feed(p), text
        assert rs.flush() == py.flush(), text
