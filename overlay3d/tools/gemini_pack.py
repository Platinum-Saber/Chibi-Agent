"""Turns the sheets drawn from ChibiAgent/gemini-chibis prompts into a sprite pack (chibi_overlay/sprites.py).

    uv run --no-project --with numpy --with pillow python overlay3d/tools/gemini_pack.py FROM_GEMINI PACK

1-master.png is the neutral drawing; a face sheet's heads are laid over it, and only the face inside
the hair is taken, so nothing else can shimmer when her expression changes.
"""
import argparse
import json
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np
from PIL import Image, ImageFilter

CANVAS = (1024, 1536)
STORED = (507, 760)  # sprites.py's STORE_H
SHEETS = {"2-faces": (4, 2, ["expressions/" + n for n in
                             "happy surprised pout upset sleepy thinking focused warning".split()])}


def keyed(im):
    """RGBA without the flat background: its edge pixels get back the colour and cover they had."""
    a = np.asarray(im.convert("RGB")).astype(np.float32)
    rim = np.concatenate([a[:4].reshape(-1, 3), a[-4:].reshape(-1, 3), a[:, :4].reshape(-1, 3), a[:, -4:].reshape(-1, 3)])
    key = np.median(rim, 0)
    green = key[1] > 128
    much = (a[..., 1] - np.maximum(a[..., 0], a[..., 2])) if green else (np.minimum(a[..., 0], a[..., 2]) - a[..., 1])
    much = (much / 255).clip(0, 1)
    near = np.asarray(Image.fromarray((much > .35).astype(np.uint8) * 255).filter(ImageFilter.MaxFilter(7))) > 0
    cover = np.where(near, 1 - ((much - .04) / .88).clip(0, 1), 1)[..., None]
    rgb = ((a - (1 - cover) * key) / np.maximum(cover, .05)).clip(0, 255)
    return np.concatenate([rgb, cover * 255], 2)


def sized(a, size, box=None):
    """`a` (RGBA floats) scaled to `size`, from `box` of it; premultiplied, so clear pixels don't bleed in."""
    p = a.copy()
    p[..., :3] *= p[..., 3:] / 255
    p = np.stack([np.asarray(Image.fromarray(p[..., c]).resize(size, Image.LANCZOS, box)) for c in range(4)], 2).clip(0, 255)
    p[..., :3] = (p[..., :3] * 255 / np.maximum(p[..., 3:], 1)).clip(0, 255)
    return p


def extent(a):
    solid = a[..., 3] > 128
    ys, xs = np.nonzero(solid.any(1))[0], np.nonzero(solid.any(0))[0]
    return xs[0], ys[0], xs[-1] + 1, ys[-1] + 1


def lay(head, k, dx, dy, shape):
    """`head` scaled by k with its corner at (dx, dy) on a canvas of `shape`."""
    h, w = shape
    inv = (1 / k, 0, -dx / k, 0, 1 / k, -dy / k)
    return np.stack([np.asarray(Image.fromarray(head[..., c]).transform((w, h), Image.AFFINE, inv, Image.BICUBIC))
                     for c in range(4)], 2).clip(0, 255)


def fit(head, base, face):
    """Scale and place that lay `head` on `base`, judged by the hair and ears (the face differs)."""
    hx0, hy0, hx1, _ = extent(head)
    bx0, by0, bx1, _ = extent(base)
    k0 = (bx1 - bx0) / (hx1 - hx0)
    ref = base.mean(2)
    judge = np.zeros(ref.shape, bool)
    judge[by0:face[3], bx0:bx1] = True
    judge[face[1]:face[3], face[0]:face[2]] = False

    def miss(k, x, y):
        return np.abs(lay(head, k, x - hx0 * k, y - hy0 * k, ref.shape).mean(2) - ref)[judge].mean()
    best = (miss(k0, bx0, by0), k0, float(bx0), float(by0))
    for step in (4, 2, 1, .5):
        moved = True
        while moved:
            moved = False
            for dk, dx, dy in ((1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)):
                t = best[1] + dk * step * .002, best[2] + dx * step, best[3] + dy * step
                m = miss(*t)
                if m < best[0] - 1e-4:
                    best, moved = (m, *t), True
    m, k, x, y = best
    return lay(head, k, x - hx0 * k, y - hy0 * k, ref.shape), m, k


def save(a, path):
    out = a.round().astype(np.uint8)
    out[out[..., 3] < 3] = 0
    path.parent.mkdir(parents=True, exist_ok=True)
    Image.fromarray(out).save(path, compress_level=9)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("sheets", type=Path)
    ap.add_argument("pack", type=Path)
    ap.add_argument("--face", default="", help="x0,y0,x1,y1 of her face in 1-master.png (eyes, brows, mouth)")
    o = ap.parse_args()
    master = Image.open(o.sheets / "1-master.png")
    base = sized(keyed(master), STORED)
    k = STORED[0] / master.width
    face = [round(float(v) * k) for v in o.face.split(",")]
    save(base, o.pack / "expressions/neutral.png")
    save(base, o.pack / "poses/idle.png")
    (o.pack / "pack.json").write_text(json.dumps({"version": 1, "canvas_h": CANVAS[1]}) + "\n", encoding="utf-8")
    h, w = base.shape[:2]
    soft = np.zeros((h, w), np.uint8)
    soft[face[1]:face[3], face[0]:face[2]] = 255
    soft = np.asarray(Image.fromarray(soft).filter(ImageFilter.GaussianBlur(5))).astype(np.float32)[..., None] / 255
    for name, (cols, rows, keys) in SHEETS.items():
        sheet = keyed(Image.open(o.sheets / f"{name}.png"))
        ch, cw = sheet.shape[0] / rows, sheet.shape[1] / cols

        def one(i):
            r, c = divmod(i, cols)
            cell = sheet[round(r * ch):round((r + 1) * ch), round(c * cw):round((c + 1) * cw)]
            head, miss, grow = fit(cell, base, face)
            out = base.copy()
            out[..., :3] = base[..., :3] * (1 - soft) + head[..., :3] * soft
            save(out, o.pack / f"{keys[i]}.png")
            return f"{keys[i]}: enlarged {grow:.2f}x, hair off by {miss:.1f}/255"
        with ThreadPoolExecutor(4) as ex:
            print(*ex.map(one, range(len(keys))), sep="\n")


if __name__ == "__main__":
    main()
