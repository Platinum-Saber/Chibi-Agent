"""Tool-family scoring: the Rust CosineIndex and the Python fallback match the old _cos."""
import random

import pytest

from chibi_agent.tools import select


def _vecs(n=6, d=64):
    rng = random.Random(7)
    return [[rng.uniform(-1, 1) for _ in range(d)] for _ in range(n)], [rng.uniform(-1, 1) for _ in range(d)]


def test_python_fallback_matches_cos(monkeypatch):
    vecs, q = _vecs()
    monkeypatch.setitem(__import__("sys").modules, "chibi_native", None)  # import fails
    idx = select._Index(vecs)
    assert idx._rs is None
    for a, b in zip(idx.scores(q), [select._cos(q, v) for v in vecs]):
        assert a == pytest.approx(b, abs=1e-9)


def test_rust_index_matches_cos():
    pytest.importorskip("chibi_native")
    vecs, q = _vecs()
    idx = select._Index(vecs)
    assert idx._rs is not None
    for a, b in zip(idx.scores(q), [select._cos(q, v) for v in vecs]):
        assert a == pytest.approx(b, abs=1e-6)


def test_zero_vector_scores_zero():
    vecs, q = _vecs()
    assert select._Index(vecs).scores([0.0] * len(q)) == pytest.approx([0.0] * len(vecs))
