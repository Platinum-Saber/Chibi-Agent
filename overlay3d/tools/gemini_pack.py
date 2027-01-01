"""Turns the sheets drawn from ChibiAgent/gemini-chibis prompts into a sprite pack (chibi_overlay/sprites.py).

    uv run --no-project --with numpy --with pillow python overlay3d/tools/gemini_pack.py FROM_GEMINI PACK
        --face X0,Y0,X1,Y1 --eyes ... --mouth ... --shared CASUAL_COAT

1-master.png is the neutral drawing. A face sheet's heads are laid over it and only a box of them is
taken (the whole face; her eyes for blinks and looks; her mouth for talking), so nothing else shimmers
when she changes. The boxes are 1-master.png pixels. Full-body sheets are scaled by their most upright
head and cut by column. Sheets not drawn yet are skipped.
"""
import argparse
import json
import shutil
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np
from PIL import Image, ImageFilter

from chibi_pack import CANVAS, STORED, gaze

ZOOM = .88            # the main drawing's size on the canvas: raised ears, arms and jumps need the rest
SOLES = 1508 / 1536   # the floor row, x the canvas's height
S, G, P = "states/", "gaze/eyes_look_", "poses/"
VIBE, FAST = "dance-cycles/type-1-vibe/frames/dance_", "dance-cycles/type-2-excited/frames/dance_"
# sheet: columns, rows, and for each drawing its image and the box taken from it
FACES = {
    "2-faces": (4, 2, [("expressions/" + n, "face") for n in
                       "happy surprised pout upset sleepy thinking focused warning".split()]),
    "3-blink-talk": (4, 2, [(S + "blink_half", "eyes"), (S + "blink_closed", "eyes"), (S + "mouth_open_1", "mouth"),
                            (S + "mouth_open_2", "mouth"), (S + "mouth_open_3", "mouth"), (S + "dizzy", "face"),
                            (G + "left", "eyes"), (G + "right", "eyes")]),
    "4-eyes": (3, 2, [(G + n, "eyes") for n in "up down up_left up_right down_left down_right".split()]),
}
# sheet: its drawings in order (a tuple: one drawing under several names), and the one whose head is upright
BODIES = {
    "5-talk": ([P + "talk", P + "wave", P + "point"], 0),
    "6-think": ([P + "notice", P + "think", P + "analyse"], 2),
    "7-stretch": ([P + "stretch", P + "dance", P + "held"], 2),
    "8-fall": ([P + "fall", P + "land_squash", P + "sit"], 2),
    "9-sleep": ([P + "sit_legs", P + "sleep"], 0),
    "10-walk": ([P + "walk_contact_left", P + "walk_pass_left", P + "walk_contact_right", P + "walk_pass_right"], 0),
    "11-vibe": ([VIBE + "01", VIBE + "03", VIBE + "06"], 0),
    # the app plays 01 02 03 04 06 07: three drawings swing there and back
    "12-dance": ([(FAST + "01", FAST + "07"), (FAST + "02", FAST + "06"), (FAST + "03", FAST + "04")], 2),
}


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
    # a gap too small for flat background (between a boot and a coat) comes out tinted: it becomes outline
    tint = np.asarray(Image.fromarray(((much > (.24 if green else .15)) & (cover[..., 0] > .5)).astype(np.uint8) * 255)
                      .filter(ImageFilter.MaxFilter(9))) > 0
    rgb[tint & (much > .07)] = (33, 26, 43)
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


def lay(head, k, dx, dy, shape, ky=None):
    """`head` scaled by k (ky: its height) with its corner at (dx, dy) on a canvas of `shape`."""
    h, w = shape
    ky = ky or k
    inv = (1 / k, 0, -dx / k, 0, 1 / ky, -dy / ky)
    def one(a):
        return np.asarray(Image.fromarray(a).transform((w, h), Image.AFFINE, inv, Image.BICUBIC))
    return one(head) if head.ndim == 2 else np.stack([one(head[..., c]) for c in range(4)], 2).clip(0, 255)


def fit(head, base, face):
    """Scale and place that lay `head` on `base`, judged by the hair and ears (the face differs)."""
    hx0, hy0, hx1, _ = extent(head)
    bx0, by0, bx1, _ = extent(base)
    k0 = (bx1 - bx0) / (hx1 - hx0)
    ref, grey = base.mean(2), head.mean(2)
    judge = np.zeros(ref.shape, bool)
    judge[by0:face[3], bx0:bx1] = True
    judge[face[1]:face[3], face[0]:face[2]] = False

    def miss(k, x, y):
        return np.abs(lay(grey, k, x - hx0 * k, y - hy0 * k, ref.shape) - ref)[judge].mean()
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


def seam(head, base, boxes, reach=9):
    """`head` (already laid on `base`) nudged, its width and height apart, until the drawings agree along the
    border of `boxes`, where one is joined to the other: a sheet's heads can be drawn a little flatter."""
    x0, y0, x1, y1 = boxes[0]
    cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
    near = np.zeros(base.shape[:2], bool)
    for a, b, c, d in boxes:
        ring = np.zeros_like(near)
        ring[b - reach:d + reach, a - reach:c + reach] = True
        ring[b + reach:d - reach, a + reach:c - reach] = False
        near |= ring
    m = 40  # only this far round the face is looked at
    part = np.s_[y0 - m:y1 + m, x0 - m:x1 + m]
    grey = (head[..., :3] * head[..., 3:] / 255).mean(2)[part]
    ref = (base[..., :3] * base[..., 3:] / 255).mean(2)[part]
    near, cx, cy = near[part], cx - x0 + m, cy - y0 + m

    def miss(kx, ky, x, y):
        return np.abs(lay(grey, kx, cx + x - cx * kx, cy + y - cy * ky, ref.shape, ky) - ref)[near].mean()
    found = []
    for y in (-8, 0, 8):
        best = (miss(1, 1, 0, y), 1, 1, 0, y)
        for step in (4, 2, 1, .5):
            moved = True
            while moved:
                moved = False
                for dx, dy, x, y in ((1, 0, 0, 0), (0, 1, 0, 0), (0, 0, 1, 0), (0, 0, 0, 1), (0, 1, 0, 1), (0, 1, 0, -1)):
                    for s in (step, -step):
                        t = best[1] + dx * s * .005, best[2] + dy * s * .005, best[3] + x * s, best[4] + y * s
                        if max(abs(t[0] - 1), abs(t[1] - 1)) > .1:
                            continue
                        v = miss(*t)
                        if v < best[0] - 1e-4:
                            best, moved = (v, *t), True
        found.append(best)
    _, kx, ky, x, y = min(found)
    cx, cy = (x0 + x1) / 2, (y0 + y1) / 2
    return lay(head, kx, cx + x - cx * kx, cy + y - cy * ky, base.shape[:2], ky), min(found)[0], ky / kx


def save(a, path):
    out = a.round().astype(np.uint8)
    out[out[..., 3] < 3] = 0
    path.parent.mkdir(parents=True, exist_ok=True)
    Image.fromarray(out).save(path, compress_level=9)


def turned(a, degrees):
    return np.stack([np.asarray(Image.fromarray(a[..., c]).rotate(degrees, Image.BICUBIC)) for c in range(4)], 2).clip(0, 255)


def columns(a, n):
    """`a` cut into n drawings at the emptiest column near each even split; says if one is touched there."""
    ink = (a[..., 3] > 128).sum(0)
    w, cuts, touch = a.shape[1] / n, [0], False
    for i in range(1, n):
        lo, hi = int((i - .12) * w), int((i + .12) * w)
        empty = np.nonzero(ink[lo:hi] == ink[lo:hi].min())[0] + lo
        cuts.append(int(empty[np.abs(empty - i * w).argmin()]))
        touch |= bool(ink[cuts[-1]])
    return list(zip(cuts, [*cuts[1:], a.shape[1]])), touch


def bodies(sheet, names, upright, base, face, pack):
    """The drawings of a full-body sheet at the main drawing's scale, her soles on its floor row."""
    spans, touch = columns(sheet, len(names))
    x0, x1 = spans[upright]
    cell = sheet[:, x0:x1]
    tries = []
    for deg in (0, -4, 4, -8, 8):
        _, miss, grow = fit(turned(cell, deg) if deg else cell, base, face)
        tries.append((miss, grow))
    grow = min(tries)[1]
    h, w = base.shape[:2]
    floor = extent(base)[3]
    sizes = [extent(sheet[:, x0:x1]) for x0, x1 in spans]  # a wide or high pose makes its whole sheet smaller
    room = min(grow, *((w - 4) / (b[2] - b[0]) for b in sizes), *((floor - 2) / (b[3] - b[1]) for b in sizes))
    shrunk, grow = room / grow, room
    for i, (name, (x0, x1)) in enumerate(zip(names, spans)):
        cell = sheet[:, x0:x1]
        mid = (i + .5) * sheet.shape[1] / len(names) - x0  # the middle of its even share of the sheet
        b = extent(cell)
        left, right = (b[0] - mid) * grow + w / 2, (b[2] - mid) * grow + w / 2
        slide = max(0, 2 - left) - max(0, right - (w - 2))  # a reaching arm stays on the canvas
        out = lay(cell, grow, w / 2 - mid * grow + slide, floor - b[3] * grow, (h, w))
        for n in name if isinstance(name, tuple) else (name,):
            save(out, pack / f"{n}.png")
    return f"enlarged {grow:.2f}x" + (", drawings touch" if touch else "") + (f", shrunk to {shrunk:.0%} to fit" if shrunk < 1 else "")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("sheets", type=Path)
    ap.add_argument("pack", type=Path)
    for box, what in (("face", "brows, eyes and mouth"), ("eyes", "eyes and lashes"), ("mouth", "mouth")):
        ap.add_argument(f"--{box}", required=True, help=f"x0,y0,x1,y1 round her {what} in 1-master.png")
    ap.add_argument("--shared", type=Path, required=True, help="Raphael's pack: effects, slime and orb")
    o = ap.parse_args()
    master = Image.open(o.sheets / "1-master.png")
    drawn = sized(keyed(master), (round(STORED[0] * ZOOM), round(STORED[0] * ZOOM * master.height / master.width)))
    w, h = STORED
    k, left, top = ZOOM * w / master.width, w * (1 - ZOOM) / 2, round(h * SOLES) - extent(drawn)[3]
    base = np.zeros((h, w, 4), np.float32)
    x, y = round(left), max(0, -top)
    part = drawn[y:y + h]
    base[max(0, top):, x:x + drawn.shape[1]][:part.shape[0]] = part[:h - max(0, top)]
    boxes, soft = {}, {}
    for box, feather in (("face", 5), ("eyes", 3), ("mouth", 3)):
        x0, y0, x1, y1 = boxes[box] = [
            round(float(v) * k + (top if i % 2 else left)) for i, v in enumerate(getattr(o, box).split(","))]
        m = np.zeros((h, w), np.uint8)
        m[y0:y1, x0:x1] = 255
        soft[box] = np.asarray(Image.fromarray(m).filter(ImageFilter.GaussianBlur(feather))).astype(np.float32)[..., None] / 255
    for name in ("expressions/neutral", "poses/idle", "poses/idle_breath"):
        save(base, o.pack / f"{name}.png")
    x0, y0, x1, y1 = boxes["mouth"]  # a little wider when it's laid over another expression: smiles are wide
    talk = [round(v, 4) for v in ((x0 - 11) / w, (y0 - 5) / h, (x1 - x0 + 22) / w, (y1 - y0 + 13) / h)]
    (o.pack / "pack.json").write_text(json.dumps({"version": 1, "canvas_h": CANVAS[1], "mouth": talk}) + "\n", encoding="utf-8")

    def face(cell, key, box):
        head, _, grow = fit(cell, base, boxes["face"])
        head, miss, tall = seam(head, base, [boxes["face"]] + [boxes[box]] * (box == "eyes"))
        out = base.copy()
        take = soft[box] * (head[..., 3:] > 250)  # between locks of hair the sheet's head has no colour
        out[..., :3] = base[..., :3] * (1 - take) + head[..., :3] * take
        save(out, o.pack / f"{key}.png")
        return f"{key}: enlarged {grow:.2f}x, {tall:.2f} as tall, border off by {miss:.1f}/255"

    with ThreadPoolExecutor(6) as ex:
        jobs = {}
        for name in [*FACES, *BODIES]:
            path = o.sheets / f"{name}.png"
            if not path.exists():
                print(f"{name}: not drawn yet")
                continue
            sheet = keyed(Image.open(path))
            if name in BODIES:
                jobs[name] = ex.submit(bodies, sheet, *BODIES[name], base, boxes["face"], o.pack)
                continue
            cols, rows, cells = FACES[name]
            ch, cw = sheet.shape[0] / rows, sheet.shape[1] / cols
            for i, (key, box) in enumerate(cells):
                r, c = divmod(i, cols)
                cell = sheet[round(r * ch):round((r + 1) * ch), round(c * cw):round((c + 1) * cw)]
                jobs[key] = ex.submit(face, cell, key, box)
        for name, job in jobs.items():
            print(job.result() if name not in BODIES else f"{name}: {job.result()}")
    gaze(o.pack)
    for f in [*o.shared.glob("effects/*.svg"), o.shared / "extras/slime.png", o.shared / "extras/orb.png"]:
        to = o.pack / f.relative_to(o.shared)
        to.parent.mkdir(exist_ok=True)
        shutil.copyfile(f, to)


if __name__ == "__main__":
    main()
