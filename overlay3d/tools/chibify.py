"""Reshape a VRM 0.x to chibi proportions: big head and eyes, short limbs.

    uv run --no-project --with numpy python overlay3d/tools/chibify.py in.vrm out.vrm

Works on the T-pose, where VRM 0.x bones have no rotation: every bone gets its own scale about its
joint, joints move with their parent's scale, and each vertex (and its blend shapes) follows its
skin weights. The rig, expressions and materials stay, so the renderer's clips play on the result.
overlay3d/tools/chibi_sprites.gd draws the 2D chibi art from it.
"""
import json
import struct
import sys

import numpy as np

HEAD = 2.95
# humanoid bone -> scale along x, y, z in the T-pose (arms run along x, legs along y)
SCALES = {
    "hips": (1.0, .80, 1.0), "spine": (1.0, .76, 1.0), "chest": (.96, .76, 1.0), "upperChest": (.9, .74, 1.0),
    "neck": (.9, .30, .9), "head": (HEAD,) * 3,
    "Shoulder": (.80, .9, 1.0), "UpperArm": (.92, 1.12, 1.12), "LowerArm": (.92, 1.18, 1.18), "Hand": (1.12,) * 3,
    "UpperLeg": (1.08, .38, 1.08), "LowerLeg": (1.12, .38, 1.12), "Foot": (1.3, 1.2, 1.2), "Toes": (1.3, 1.2, 1.2),
}
EYE = (1.65, 1.6)  # the eyes grow by up to this much more (across, up); across stops before they meet
CHIN = .84         # the face below her eyes keeps this much of its height
NP = {5120: "i1", 5121: "u1", 5122: "<i2", 5123: "<u2", 5125: "<u4", 5126: "<f4"}
WIDTH = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}


class Glb:
    def __init__(self, path):
        b = open(path, "rb").read()
        n = struct.unpack_from("<I", b, 12)[0]
        self.j = json.loads(b[20:20 + n])
        self.bin = bytearray(b[20 + n + 8:])

    def view(self, i):
        """A writable numpy view of an accessor."""
        a = self.j["accessors"][i]
        v = self.j["bufferViews"][a["bufferView"]]
        t, w = np.dtype(NP[a["componentType"]]), WIDTH[a["type"]]
        off = v.get("byteOffset", 0) + a.get("byteOffset", 0)
        return np.ndarray((a["count"], w), t, self.bin, off, (v.get("byteStride") or t.itemsize * w, t.itemsize))

    def add_colors(self, grey):
        c = np.ones((len(grey), 4), "<f4")
        c[:, :3] = grey[:, None]
        self.bin = bytearray(self.bin + b"\0" * (-len(self.bin) % 4))
        self.j["bufferViews"].append({"buffer": 0, "byteOffset": len(self.bin), "byteLength": c.nbytes})
        self.bin = self.bin + bytearray(c.tobytes())
        self.j["buffers"][0]["byteLength"] = len(self.bin)
        self.j["accessors"].append({"bufferView": len(self.j["bufferViews"]) - 1, "componentType": 5126,
                                    "count": len(c), "type": "VEC4"})
        return len(self.j["accessors"]) - 1

    def bounds(self, i):
        a, x = self.j["accessors"][i], self.view(i)
        a["min"], a["max"] = x.min(0).tolist(), x.max(0).tolist()

    def save(self, path):
        js = json.dumps(self.j, separators=(",", ":")).encode()
        js += b" " * (-len(js) % 4)
        body = bytes(self.bin)
        with open(path, "wb") as f:
            f.write(struct.pack("<4sII", b"glTF", 2, 28 + len(js) + len(body)) + struct.pack("<I4s", len(js), b"JSON") + js
                    + struct.pack("<I4s", len(body), b"BIN\0") + body)


def main(src, dst):
    g = Glb(src)
    nodes = g.j["nodes"]
    vrm = g.j["extensions"]["VRM"]
    parent = {c: i for i, n in enumerate(nodes) for c in n.get("children", [])}
    human = {h["node"]: h["bone"] for h in vrm["humanoid"]["humanBones"]}
    order, seen = [], set()

    def visit(i):
        order.append(i)
        seen.add(i)
        for c in nodes[i].get("children", []):
            visit(c)
    for r in (i for i in range(len(nodes)) if i not in parent):
        visit(r)

    old, new, scale = {}, {}, {}
    for i in order:
        t = np.array(nodes[i].get("translation", [0, 0, 0]), float)
        p = parent.get(i)
        old[i] = t + (old[p] if p is not None else 0)
        s = scale[p] if p is not None else np.ones(3)
        new[i] = (new[p] if p is not None else 0) + t * s
        name = human.get(i, "")
        key = name if name in SCALES else name.removeprefix("left").removeprefix("right")
        scale[i] = np.array(SCALES[key], float) if key in SCALES else s
    # feet back on the floor: the soles sit (foot height x its scale) below the ankle
    foot = next(i for i, b in human.items() if b == "leftFoot")
    hips = next(i for i, b in human.items() if b == "hips")
    lift = old[foot][1] * scale[foot][1] - new[foot][1]
    sub = set()

    def under(i):
        sub.add(i)
        for c in nodes[i].get("children", []):
            under(c)
    under(hips)
    for i in sub:
        new[i] = new[i] + np.array([0, lift, 0])
    for i in order:
        p = parent.get(i)
        nodes[i]["translation"] = (new[i] - (new[p] if p is not None else 0)).tolist()

    head = next(i for i, b in human.items() if b == "head")
    sub = set()
    under(head)
    skull = sub
    done = {}
    for n in nodes:
        if "mesh" not in n or "skin" not in n:
            continue
        joints = g.j["skins"][n["skin"]]["joints"]
        S = np.array([scale[k] for k in joints])
        T = np.array([new[k] - scale[k] * old[k] for k in joints])
        is_head = np.array([k in skull for k in joints])
        for prim in g.j["meshes"][n["mesh"]]["primitives"]:
            at = prim["attributes"]
            if at["POSITION"] in done:
                continue
            w = g.view(at["WEIGHTS_0"]).astype(float)
            if g.j["accessors"][at["WEIGHTS_0"]]["componentType"] != 5126:
                w /= np.iinfo(NP[g.j["accessors"][at["WEIGHTS_0"]]["componentType"]]).max
            w /= np.maximum(w.sum(1, keepdims=True), 1e-9)
            jn = g.view(at["JOINTS_0"])
            # her head is one solid piece: a chin or nape vertex half on the neck would stretch
            h = (w * is_head[jn]).sum(1)
            to = np.clip((h - .15) / .35, 0, 1)
            w = np.where(is_head[jn], w * (to / np.maximum(h, 1e-9))[:, None], w * ((1 - to) / np.maximum(1 - h, 1e-9))[:, None])
            s = (w[:, :, None] * S[jn]).sum(1)
            t = (w[:, :, None] * T[jn]).sum(1)
            pos = g.view(at["POSITION"])
            pos[:] = pos * s + t
            nr = g.view(at["NORMAL"])
            m = nr / s
            nr[:] = m / np.maximum(np.linalg.norm(m, axis=1, keepdims=True), 1e-9)
            done[at["POSITION"]] = True
            for tg in prim.get("targets", []):
                if tg["POSITION"] not in done:
                    d = g.view(tg["POSITION"])
                    d[:] = d * s
                    done[tg["POSITION"]] = True

    eyes(g, vrm, new[head])
    for a in done:
        g.bounds(a)
    for sk in g.j["skins"]:
        ibm = g.view(sk["inverseBindMatrices"])
        for k, i in enumerate(sk["joints"]):
            ibm[k, 12:15] = -new[i]
    sec = vrm.get("secondaryAnimation", {})
    for c in sec.get("colliderGroups", []):
        s = scale[c["node"]]
        for x in c["colliders"]:
            x["radius"] *= float(s.mean())
            for k, ax in enumerate("xyz"):
                x["offset"][ax] *= float(s[k])
    for b in sec.get("boneGroups", []):
        if b.get("bones"):
            b["hitRadius"] *= float(scale[b["bones"][0]].mean())
    for m in vrm.get("materialProperties", []):
        if m.get("floatProperties", {}).get("_OutlineWidth"):
            m["floatProperties"]["_OutlineWidth"] *= 2.2
    vrm["meta"]["title"] = (vrm["meta"].get("title") or "") + " (chibi)"
    g.save(dst)
    top = max(g.j["accessors"][a]["max"][1] for a in done if "max" in g.j["accessors"][a])
    print(dst, "height %.2f  head joint %.2f" % (top, new[head][1]))


def eyes(g, vrm, head):
    """Grow her eyes about their centres, which are where the blink shape moves the face."""
    blink = next(b for b in vrm["blendShapeMaster"]["blendShapeGroups"] if b["presetName"] == "blink")["binds"]
    if not blink:
        return
    mesh = g.j["meshes"][blink[0]["mesh"]]
    moved = []
    for prim in mesh["primitives"]:
        p, d = g.view(prim["attributes"]["POSITION"]), g.view(prim["targets"][blink[0]["index"]]["POSITION"])
        moved.append(np.c_[p, np.linalg.norm(d, axis=1)])
    moved = np.concatenate(moved)
    moved = moved[moved[:, 3] > .3 * moved[:, 3].max(), :3]  # the lids, not the cheeks
    mids = [np.array([(q[:, k].min() + q[:, k].max()) / 2 for k in range(3)])
            for q in (moved[moved[:, 0] < 0], moved[moved[:, 0] > 0])]
    half = [np.ptp(moved[(moved[:, 0] < 0) == left][:, 0]) / 2 for left in (True, False)]
    print("eyes at", [m.round(3).tolist() for m in mids], "half width", [round(float(h), 3) for h in half])
    gap = mids[1][0] - mids[0][0]
    grow = np.array([min(EYE[0], .47 * gap / max(half)), EYE[1]])
    eye_y, face_z = (mids[0][1] + mids[1][1]) / 2, min(m[2] for m in mids)
    chin_h = gap * 1.25   # how far under her eyes the face goes, about
    print("eye growth", grow.round(2).tolist())

    def reach(x, c, h):
        """1 on an eye, easing to 0 well outside it (a steep edge would fold the lids over)."""
        e = x[:, :2] - c[:2]
        e = np.c_[e[:, 0], np.where((e[:, 1] < 0) & (h > gap * .3), 1.8, 1) * e[:, 1]]  # wide eyes: not down to her mouth
        k = np.clip((1 - np.hypot(e[:, 0], e[:, 1]) / (h * 2.5)) / .72, 0, 1)
        return k * k * (3 - 2 * k) * np.clip((c[2] + gap * .55 - x[:, 2]) / (gap * .2), 0, 1)  # VRM 0.x faces -z

    def warp(x):
        y = x.copy()
        ks = [reach(x, c, h) for c, h in zip(mids, half)]
        both = np.maximum(sum(ks), 1)
        for c, k in zip(mids, ks):
            y[:, :2] += (x[:, :2] - c[:2]) * (grow - 1) * (k / both)[:, None]
        # the chin comes up to her eyes, on the front of the face only
        below = np.clip(eye_y - y[:, 1], 0, None)
        front = np.clip((face_z + gap * 1.9 - x[:, 2]) / (gap * 1.2), 0, 1)
        side = np.clip((gap * 1.7 - np.abs(x[:, 0])) / (gap * 1.2), 0, 1)
        y[:, 1] += np.minimum(below, chin_h) * (1 - CHIN) * front * side
        return y

    done = set()
    for m in g.j["meshes"]:
        for prim in m["primitives"]:
            a = prim["attributes"]["POSITION"]
            if a in done or "hair" in m.get("name", "").lower() or "body" in m.get("name", "").lower():
                continue  # the face mesh (and a mouth's inside)
            done.add(a)
            src = g.view(a).astype(float).copy()
            ends = {i: src + g.view(i) for i in {t["POSITION"] for t in prim.get("targets", [])} if i not in done}
            # no ink lines round the eyes, nose and mouth: the renderer reads this off the vertex colour
            clear = np.maximum.reduce([np.clip(1.6 - np.hypot(src[:, 0] - c[0], src[:, 1] - c[1]) / (h * 1.5), 0, 1)
                                       for c, h in zip(mids, half)])
            low = (np.abs(src[:, 0]) < gap * .42) & (src[:, 1] < eye_y) & (src[:, 1] > eye_y - gap * .95)
            clear = np.maximum(clear, low) * (src[:, 2] < face_z + gap * .5)
            prim["attributes"]["COLOR_0"] = g.add_colors(1 - clear)
            pos = g.view(a)
            pos[:] = warp(src)
            for i, end in ends.items():
                g.view(i)[:] = warp(end) - pos
                done.add(i)


if __name__ == "__main__":
    main(*sys.argv[1:3])
