"""The Rust sprite decode (native/src/sprites.rs) gives the same Sprite as Qt + numpy, on the
deployed casual-coat pack (skipped when it isn't on this PC)."""
from pathlib import Path

import pytest

PACK = Path(r"D:\Projects\Chibi-Agent-Project\Deployments\Raphael\assets\chibi\casual-coat\v01")
pytest.importorskip("chibi_native")
pytestmark = pytest.mark.skipif(not PACK.is_dir(), reason="the sprite pack isn't on this PC")


@pytest.fixture(scope="module")
def app():
    from PySide6.QtGui import QGuiApplication
    return QGuiApplication.instance() or QGuiApplication([])


def test_rust_sprites_match_qt(app):
    from PySide6.QtGui import QImage

    from chibi_overlay import sprites as sp
    assert sp._rs_decode is not None
    p = sp.Pack(PACK)
    keys = [f.relative_to(PACK).with_suffix("").as_posix() for f in sorted(PACK.rglob("*.png"))]
    for key in keys:
        rs = p._load(key)
        img = QImage(str(PACK / f"{key}.png"))
        py = sp.Pack._make(img, not key.startswith("extras/"))
        assert (rs.k, rs.feet, rs.top, rs.box, rs.head) == (py.k, py.feet, py.top, py.box, py.head), key
        assert rs.image == py.image, key  # pixel for pixel


def test_rust_walk_matches_numpy(app):
    from chibi_overlay import sprites as sp
    rs = sp.Pack(PACK)
    rs.use_walk()
    rs._build_walk()
    saved = sp._rs_walk
    sp._rs_walk = None
    try:
        py = sp.Pack(PACK)
        py.use_walk()
        py._build_walk()
    finally:
        sp._rs_walk = saved
    keys = [k for k in rs.sprites if k.startswith(sp.WALK_LOCK)]
    assert keys and keys == [k for k in py.sprites if k.startswith(sp.WALK_LOCK)]
    for k in keys:
        a, b = rs.sprites[k], py.sprites[k]
        assert (a.k, a.feet, a.top, a.box, a.head) == (b.k, b.feet, b.top, b.box, b.head), k
        assert a.image == b.image, k
        assert rs.anchors[k] == py.anchors[k], k
