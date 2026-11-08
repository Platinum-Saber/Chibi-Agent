"""Lip-sync levels: Rust (native/src/lib.rs) against numpy."""
import numpy as np
import pytest

from chibi_voice import lipsync

pytest.importorskip("chibi_native")


def test_rust_levels_match_numpy():
    assert lipsync._rs_levels is not None
    rng = np.random.default_rng(1)
    for sr in (16000, 22050, 24000, 44100):
        for secs in (0.0, 0.01, 1.0, 4.3):
            a = (rng.standard_normal(int(sr * secs)) * rng.uniform(0, 0.5)).astype(np.float32)
            rs, py = lipsync.levels(a, sr), lipsync._levels_py(a, sr)
            assert rs.dtype == py.dtype and rs.shape == py.shape
            np.testing.assert_allclose(rs, py, atol=1e-6)
    assert lipsync.levels(np.zeros(800, np.float32), 24000).max() == 0.0
