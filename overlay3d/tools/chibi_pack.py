"""Turns chibi_sprites.gd's renders into a sprite pack that chibi_overlay/sprites.py plays.

    uv run --no-project --with numpy --with pillow python overlay3d/tools/chibi_pack.py RENDERS PACK --shared CASUAL_COAT

Each shot gets a drawn silhouette line and the 1024 x 1536 canvas, saved at the 760 px height the overlay
keeps (pack.json's canvas_h says what canvas that stands for). Also written: gaze-map.json (her
eye rectangles, measured), walk.json and cycle.json (each frame's sole offset, measured). --shared is
Raphael's own pack, whose effects, slime seat and orb every character uses.
"""
import argparse
import json
import shutil
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

import numpy as np
from PIL import Image, ImageFilter

CANVAS = (1024, 1536)
STORED = (507, 760)    # sprites.py's STORE_H
UP = CANVAS[1] / STORED[1]
LINE = 3               # canvas px of silhouette line
INK = (33, 26, 43)
FLOOR = 1508           # the canvas row her soles stand on
LOOKS = {"left": (-1, 0), "right": (1, 0), "up": (0, 1), "down": (0, -1), "up_left": (-1, 1), "up_right": (1, 1),
         "down_left": (-1, -1), "down_right": (1, -1)}


def reach(src):
    """How far a shot goes from the canvas's centre line, in canvas px."""
    x0, _, x1, _ = Image.open(src).getchannel("A").point(lambda v: 255 * (v > 20)).getbbox()
    w = Image.open(src).width
    return max(w / 2 - x0, x1 - w / 2) / 1.5


def draw(src, dst, scale, foot):
    """One shot: `scale` x the canvas's size about her soles (`foot`: their row in the
    render), with an ink line round it.
    Returns its lowest solid row and whether it's cut off."""
    im = Image.open(src).convert("RGBA")
    w, h = CANVAS[0] * 1.5 / scale, CANVAS[1] * 1.5 / scale  # what of the render the canvas shows
    x, y = im.width / 2 - w / 2, foot - h * FLOOR / CANVAS[1]
    im = im.transform((round(w), round(h)), Image.AFFINE, (1, 0, x, 0, 1, y), Image.NEAREST)
    a = np.asarray(im).astype(np.float32)
    a[..., :3] *= a[..., 3:] / 255  # premultiplied, or the scaling bleeds the clear pixels' black in
    im = np.stack([np.asarray(Image.fromarray(a[..., c]).resize(CANVAS, Image.LANCZOS)) for c in range(4)], 2).clip(0, 255)
    alpha = Image.fromarray(im[..., 3].astype(np.uint8))
    line = np.asarray(alpha.filter(ImageFilter.MaxFilter(2 * LINE + 1)).filter(ImageFilter.GaussianBlur(.9))).astype(np.float32)
    cover = np.maximum(line, im[..., 3])
    rgb = im[..., :3] + np.array(INK) * (cover - im[..., 3])[..., None] / 255
    out = np.stack([np.asarray(Image.fromarray(c.astype(np.float32)).resize(STORED, Image.LANCZOS))
                    for c in (*rgb.transpose(2, 0, 1), cover)], 2).clip(0, 255)
    out[..., :3] *= 255 / np.maximum(out[..., 3:], 1)
    out = out.clip(0, 255).round().astype(np.uint8)
    out[out[..., 3] < 3] = 0
    dst.parent.mkdir(parents=True, exist_ok=True)
    Image.fromarray(out).save(dst, compress_level=9)
    solid = out[..., 3] > 128
    edge = solid[:, [0, -1]].any() or solid[0].any()
    return round(np.nonzero(solid.any(1))[0].max() * UP), bool(edge)


def rgb(path):
    a = np.asarray(Image.open(path).convert("RGBA")).astype(np.int16)
    return a[..., :3] * (a[..., 3:] > 128)


def gaze(pack):
    """The box round each eye that covers every look; none when her eyes are painted on."""
    base = rgb(pack / "expressions/neutral.png")
    looks = {d: pack / f"gaze/eyes_look_{d}.png" for d in LOOKS}
    if not all(p.exists() for p in looks.values()):
        return
    moved = np.zeros(base.shape[:2], bool)
    for p in looks.values():
        moved |= np.abs(rgb(p) - base).max(2) > 40
    shutil.copyfile(pack / "expressions/neutral.png", pack / "gaze/eyes_look_center.png")
    mid, rects = STORED[0] // 2, []
    for x0, x1 in ((0, mid), (mid, STORED[0])):
        ys, xs = np.nonzero(moved[:, x0:x1])
        lo, hi = (np.percentile(xs, [.5, 99.5]) + x0) * UP, np.percentile(ys, [.5, 99.5]) * UP
        rects.append([int(lo[0]) - 6, int(hi[0]) - 6, int(lo[1] - lo[0]) + 12, int(hi[1] - hi[0]) + 12])
    states = [{"x": 0, "y": 0, "file": "gaze/eyes_look_center.png"}]
    states += [{"x": x, "y": y, "file": f"gaze/eyes_look_{d}.png"} for d, (x, y) in LOOKS.items()]
    write(pack / "gaze-map.json", {"version": 1, "states": states, "selection": {"center_deadzone": 0.15},
                                   "rendering": {"eye_rectangles_xywh": rects}})
    print("  eyes", rects)


def write(path, data):
    path.write_text(json.dumps(data, indent=1) + "\n", encoding="utf-8", newline="\n")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("renders", type=Path)
    ap.add_argument("pack", type=Path)
    ap.add_argument("--shared", type=Path, required=True)
    o = ap.parse_args()
    shots = sorted(o.renders.rglob("*.png"))
    rel = [p.relative_to(o.renders) for p in shots]
    with ThreadPoolExecutor(4) as ex:
        scale = min(1.0, (CANVAS[0] / 2 - 2 * LINE - 2) / max(ex.map(reach, shots)))  # one for all: they line up
        foot = Image.open(o.renders / "expressions/neutral.png").getchannel("A").getbbox()[3] + LINE * 1.5
        done = dict(zip([r.as_posix() for r in rel],
                        ex.map(lambda r: draw(o.renders / r, o.pack / r, scale, foot), rel)))
    print(o.pack, f"scale {scale:.2f},", len(done), "drawings; cut off at an edge:", [k for k, v in done.items() if v[1]] or "none")
    shutil.copyfile(o.pack / "expressions/neutral.png", o.pack / "poses/idle.png")
    write(o.pack / "pack.json", {"version": 1, "canvas_h": CANVAS[1]})
    gaze(o.pack)
    sets = [(o.pack / "walk-cycle", "walk.json", 125, {"facing": "left", "head_lock": False})]
    sets += [(d, "cycle.json", 200, {}) for d in sorted((o.pack / "dance-cycles").glob("type-*"))]
    for folder, name, ms, more in sets:
        frames = [{"file": f"frames/{f.name}", "duration_ms": ms,
                   "draw_offset_xy": [0, FLOOR - done[f.relative_to(o.pack).as_posix()][0]]}
                  for f in sorted((folder / "frames").glob("*.png"))]
        write(folder / name, {"version": 1, "canvas": list(CANVAS), "anchor_xy": [CANVAS[0] // 2, FLOOR], "loop": True,
                              **more, "frames": frames})
    for f in [*o.shared.glob("effects/*.svg"), o.shared / "extras/slime.png", o.shared / "extras/orb.png"]:
        to = o.pack / f.relative_to(o.shared)
        to.parent.mkdir(exist_ok=True)
        shutil.copyfile(f, to)


if __name__ == "__main__":
    main()
