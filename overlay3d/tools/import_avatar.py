"""Turn one Rise of Eros studio persona (GAA's studio export) into a VRM 1.0 avatar for Raphael.

    X:\\Blender\\blender.exe -b --factory-startup --python overlay3d/tools/import_avatar.py -- PERSONA_DIR OUT.vrm

PERSONA_DIR is `<GAA library>/<id>/` with `<id>.glb` and `studio.json` (materials rebuilt from
`tex/*.png`). The GLB is a 3ds Max Biped rig (`Bip001 ...`) in a T-pose with no textures inside; the
VRM gets the textures packed, a humanoid map Bip001 -> VRM (so godot-vrm and three-vrm drive it
with Raphael's Mixamo takes and keyed clips), spring bones on hair / skirt chains, and personal-use
meta. The game's own clips are dropped. Run by import_avatars.ps1; README: overlay3d/README.md -> Avatars.
After the export the alpha modes are patched in the file (Blender's glTF exporter only knows BLEND
from a plain alpha link) and the VRM is imported again to print a check line.
"""
import json
import re
import struct
import sys
from pathlib import Path

import addon_utils
import bpy

argv = sys.argv[sys.argv.index("--") + 1:]
src = Path(argv[0])
out = Path(argv[1])
pid = src.name
info = json.loads((src / "studio.json").read_text(encoding="utf-8"))
mats = info.get("materials", {})

glb = str(src / info.get("glb", f"{pid}.glb"))
# Her own idles go where raphael.gd looks for an avatar's Idle takes: anims/mixamo/avatars/<id>/.
idle_dir = Path(argv[2]) if len(argv) > 2 else out.parent.parent.parent / "anims" / "mixamo" / "avatars" / pid

# Biped -> Mixamo names, so the idles bake through mixamo.gd / three-vrm's Mixamo retarget like any take
MIXAMO_NAMES = {"Bip001 Pelvis": "Hips", "Bip001 Spine": "Spine", "Bip001 Spine1": "Spine1",
                "Bip001 Spine2": "Spine2", "Bip001 Neck": "Neck", "Bip001 Head": "Head"}
for s, side in (("L", "Left"), ("R", "Right")):
    MIXAMO_NAMES |= {f"Bip001 {s} Clavicle": f"{side}Shoulder", f"Bip001 {s} UpperArm": f"{side}Arm",
                     f"Bip001 {s} Forearm": f"{side}ForeArm", f"Bip001 {s} Hand": f"{side}Hand",
                     f"Bip001 {s} Thigh": f"{side}UpLeg", f"Bip001 {s} Calf": f"{side}Leg",
                     f"Bip001 {s} Foot": f"{side}Foot", f"Bip001 {s} Toe0": f"{side}ToeBase"}
    for k, f in (("0", "Thumb"), ("1", "Index"), ("2", "Middle"), ("3", "Ring"), ("4", "Pinky")):
        for j in range(3):
            MIXAMO_NAMES[f"Bip001 {s} Finger{k}{'' if j == 0 else j}"] = f"{side}Hand{f}{j + 1}"


def export_idles() -> list[str]:
    """Each `idle*` clip of the GLB as a Mixamo-named FBX (armature only, T-pose rest)."""
    def fresh():
        bpy.ops.wm.read_factory_settings(use_empty=True)
        bpy.ops.import_scene.gltf(filepath=glb)
        arm = next(o for o in bpy.data.objects if o.type == "ARMATURE")
        for o in [o for o in bpy.data.objects if o.type != "ARMATURE"]:
            bpy.data.objects.remove(o)
        return arm

    arm = fresh()
    idles = [a.name for a in bpy.data.actions if a.name.lower().split("_pc")[0].startswith("idle")]
    idle_dir.mkdir(parents=True, exist_ok=True)
    for f in idle_dir.glob("*.fbx"):
        f.unlink()
    done = []
    for name in idles:
        # a fresh import per clip, the clip assigned BEFORE the bones are renamed: Blender renames
        # the F-curve paths of assigned actions only
        arm = fresh()
        a = bpy.data.actions[name]
        sc = bpy.context.scene  # keep the fps the importer keyed at, or the clip changes speed
        clip = re.sub(r"[^A-Za-z0-9_]+", "_", name.split("|")[-1]).strip("_")
        clip = re.sub(r"_?pc_\w+$", "", clip) or clip  # the importer appends the object name
        if not arm.animation_data:
            arm.animation_data_create()
        arm.animation_data.action = a
        if hasattr(arm.animation_data, "action_slot") and getattr(a, "slots", None):
            arm.animation_data.action_slot = a.slots[0]
        for t in list(arm.animation_data.nla_tracks):  # the importer may stash the clips in NLA
            arm.animation_data.nla_tracks.remove(t)
        names = {b.name.lower(): b.name for b in arm.data.bones}
        for old, new in MIXAMO_NAMES.items():
            if old.lower() in names:
                arm.data.bones[names[old.lower()]].name = f"mixamorig:{new}"
        # A tiny triangle skinned to every bone: without a skinned mesh the FBX has no bind pose,
        # and Godot then takes the skeleton's rest from the first frame (the T-pose is lost).
        me = bpy.data.meshes.new("bind")
        me.from_pydata([(0, 0, 0), (0.001, 0, 0), (0, 0.001, 0)], [], [(0, 1, 2)])
        bind = bpy.data.objects.new("bind", me)
        sc.collection.objects.link(bind)
        bind.parent = arm
        bind.modifiers.new("Armature", "ARMATURE").object = arm
        for b in arm.data.bones:
            bind.vertex_groups.new(name=b.name).add([0, 1, 2], 0.001, "REPLACE")
        lo, hi = a.frame_range
        sc.frame_start, sc.frame_end = int(lo), int(round(hi))
        bpy.ops.object.select_all(action="DESELECT")
        arm.select_set(True)
        bind.select_set(True)
        bpy.context.view_layer.objects.active = arm
        path = idle_dir / f"{clip}.fbx"
        bpy.ops.export_scene.fbx(filepath=str(path), use_selection=True, object_types={"ARMATURE", "MESH"},
                                 add_leaf_bones=False, bake_anim=True, bake_anim_use_all_actions=False,
                                 bake_anim_use_nla_strips=False, bake_anim_force_startend_keying=True,
                                 bake_anim_simplify_factor=0.0)
        done.append(path.name)
    print(f"AVATAR idles {pid}: {', '.join(done) or 'none'} -> {idle_dir}")
    return done


addon_utils.enable("bl_ext.system.vrm", default_set=True)
idle_files = export_idles()
bpy.ops.wm.read_factory_settings(use_empty=True)
addon_utils.enable("bl_ext.system.vrm", default_set=True)
bpy.ops.import_scene.gltf(filepath=glb)

arm = next(o for o in bpy.data.objects if o.type == "ARMATURE")
meshes = [o for o in bpy.data.objects if o.type == "MESH"]
for a in list(bpy.data.actions):  # the game's clips: she plays Raphael's
    bpy.data.actions.remove(a)
if arm.animation_data:
    arm.animation_data_clear()
for o in meshes:
    if o.data.shape_keys:
        o.shape_key_clear()

# --- materials from studio.json ---------------------------------------------------------------
def image(rel: str, color: bool):
    if not rel:
        return None
    p = src / rel
    if not p.exists():
        print(f"AVATAR missing texture {rel}")
        return None
    img = bpy.data.images.load(str(p), check_existing=True)
    img.colorspace_settings.name = "sRGB" if color else "Non-Color"
    img.pack()
    return img


def build(mat, d: dict):
    mat.use_nodes = True
    nt = mat.node_tree
    nt.nodes.clear()
    outn = nt.nodes.new("ShaderNodeOutputMaterial")
    bsdf = nt.nodes.new("ShaderNodeBsdfPrincipled")
    nt.links.new(bsdf.outputs["BSDF"], outn.inputs["Surface"])
    col = d.get("color", [1, 1, 1])
    bsdf.inputs["Base Color"].default_value = (*col[:3], 1)
    bsdf.inputs["Roughness"].default_value = float(d.get("roughness", 0.8))
    bsdf.inputs["Metallic"].default_value = float(d.get("metalness", 0))
    alpha = d.get("recipe") in ("hair", "alpha_blend") or bool(d.get("alphaTest")) or bool(d.get("transparent"))
    if img := image(d.get("map"), True):
        t = nt.nodes.new("ShaderNodeTexImage"); t.image = img
        if col[:3] != [1, 1, 1]:  # glTF multiplies baseColorFactor by the texture: keep the factor
            mix = nt.nodes.new("ShaderNodeMix"); mix.data_type = "RGBA"; mix.blend_type = "MULTIPLY"
            mix.inputs["Factor"].default_value = 1.0
            mix.inputs[7].default_value = (*col[:3], 1)
            nt.links.new(t.outputs["Color"], mix.inputs[6])
            nt.links.new(mix.outputs[2], bsdf.inputs["Base Color"])
        else:
            nt.links.new(t.outputs["Color"], bsdf.inputs["Base Color"])
        if alpha:
            nt.links.new(t.outputs["Alpha"], bsdf.inputs["Alpha"])
    if img := image(d.get("normalMap"), False):
        t = nt.nodes.new("ShaderNodeTexImage"); t.image = img
        nm = nt.nodes.new("ShaderNodeNormalMap"); nm.inputs["Strength"].default_value = float(d.get("normalScale", 1))
        nt.links.new(t.outputs["Color"], nm.inputs["Color"])
        nt.links.new(nm.outputs["Normal"], bsdf.inputs["Normal"])
    if img := image(d.get("ormMap"), False):  # glTF: G roughness, B metallic
        t = nt.nodes.new("ShaderNodeTexImage"); t.image = img
        sep = nt.nodes.new("ShaderNodeSeparateColor")
        nt.links.new(t.outputs["Color"], sep.inputs["Color"])
        nt.links.new(sep.outputs["Green"], bsdf.inputs["Roughness"])
        nt.links.new(sep.outputs["Blue"], bsdf.inputs["Metallic"])
    if img := image(d.get("emissiveMap"), True):
        t = nt.nodes.new("ShaderNodeTexImage"); t.image = img
        nt.links.new(t.outputs["Color"], bsdf.inputs["Emission Color"])
        bsdf.inputs["Emission Strength"].default_value = min(float(d.get("emissiveIntensity", 1)), 3.0)
    mat.use_backface_culling = d.get("recipe") != "hair" and not d.get("alphaTest")


def recipe(name: str):
    """studio.json's entry; Blender renames a repeated material to `<name>.001`."""
    return mats.get(name) or mats.get(re.sub(r"\.\d{3}$", "", name))


for o in meshes:  # vertex colours would tint the albedo in Godot (it multiplies COLOR_0 in)
    for a in list(o.data.color_attributes):
        o.data.color_attributes.remove(a)

invisible = set()
for m in bpy.data.materials:
    d = recipe(m.name)
    if d is None:
        continue
    if d.get("recipe") == "invisible":
        invisible.add(m.name)
    else:
        build(m, d)

# drop invisible faces (tears) so nothing draws them
for o in meshes:
    idx = [i for i, s in enumerate(o.material_slots) if s.material and s.material.name in invisible]
    if not idx:
        continue
    bpy.context.view_layer.objects.active = o
    bpy.ops.object.mode_set(mode="EDIT")
    bpy.ops.mesh.select_all(action="DESELECT")
    for i in idx:
        o.active_material_index = i
        bpy.ops.object.material_slot_select()
    bpy.ops.mesh.delete(type="FACE")
    bpy.ops.object.mode_set(mode="OBJECT")

# --- humanoid ---------------------------------------------------------------------------------
lower = {b.name.lower(): b.name for b in arm.data.bones}


def bone(*names):
    for n in names:
        if n.lower() in lower:
            return lower[n.lower()]
    return None


FINGER = {"0": "thumb", "1": "index", "2": "middle", "3": "ring", "4": "little"}
SEG = {"thumb": ("metacarpal", "proximal", "distal")}
hb = {
    "hips": bone("Bip001 Pelvis"), "spine": bone("Bip001 Spine"), "chest": bone("Bip001 Spine1"),
    "upper_chest": bone("Bip001 Spine2"), "neck": bone("Bip001 Neck"), "head": bone("Bip001 Head"),
    "left_eye": bone("Bip001 eyeball_L", "Bip001 Eyeball_L", "eyeball_L"),
    "right_eye": bone("Bip001 eyeball_R", "Bip001 Eyeball_R", "eyeball_R"),
}
for side, s in (("left", "L"), ("right", "R")):
    hb |= {
        f"{side}_shoulder": bone(f"Bip001 {s} Clavicle"), f"{side}_upper_arm": bone(f"Bip001 {s} UpperArm"),
        f"{side}_lower_arm": bone(f"Bip001 {s} Forearm"), f"{side}_hand": bone(f"Bip001 {s} Hand"),
        f"{side}_upper_leg": bone(f"Bip001 {s} Thigh"), f"{side}_lower_leg": bone(f"Bip001 {s} Calf"),
        f"{side}_foot": bone(f"Bip001 {s} Foot"), f"{side}_toes": bone(f"Bip001 {s} Toe0"),
    }
    for k, f in FINGER.items():
        segs = SEG.get(f, ("proximal", "intermediate", "distal"))
        for j, seg in enumerate(segs):
            hb[f"{side}_{f}_{seg}"] = bone(f"Bip001 {s} Finger{k}{'' if j == 0 else j}")
if not hb["chest"]:
    hb["chest"], hb["upper_chest"] = hb["upper_chest"], None

# VRM wants shoulders under the chest and legs under the hips; some Bipeds hang the clavicles
# off the neck or the thighs off the spine. Re-parenting keeps the rest pose and the skin weights.
bpy.context.view_layer.objects.active = arm
bpy.ops.object.mode_set(mode="EDIT")
eb = arm.data.edit_bones
chest_top = hb["upper_chest"] or hb["chest"]
for side in ("left", "right"):
    for k, parent in ((f"{side}_shoulder", chest_top), (f"{side}_upper_leg", hb["hips"])):
        if hb[k] and parent and eb[hb[k]].parent and eb[hb[k]].parent.name != parent:
            print(f"AVATAR reparent {hb[k]}: {eb[hb[k]].parent.name} -> {parent}")
            eb[hb[k]].parent = eb[parent]
bpy.ops.object.mode_set(mode="OBJECT")

ext = arm.data.vrm_addon_extension
ext.spec_version = "1.0"
human = ext.vrm1.humanoid
human.pose = "restPositionPose"  # the GLB is already in a T-pose
for k, name in hb.items():
    if name:
        getattr(human.human_bones, k).node.bone_name = name
print("AVATAR humanoid " + ", ".join(f"{k}={v}" for k, v in hb.items() if v and not re.search("intermediate|distal|proximal|metacarpal", k)))

# --- meta -------------------------------------------------------------------------------------
meta = ext.vrm1.meta
meta.vrm_name = f"{info.get('name') or pid} ({pid})"
meta.authors.clear()
meta.authors.add().value = "Rise of Eros (extracted with GAA), personal use only"
meta.allow_redistribution = False
meta.commercial_usage = "personalNonProfit"
meta.copyright_information = "Game asset: personal use, never redistributed or published"

# --- spring bones: hair, bangs and skirt chains ------------------------------------------------
SPRING = re.compile(r"hair|bangs|skirt|tassel|ribbon|tail|braid|ponytail", re.I)
bones = arm.data.bones
roots = [b for b in bones if SPRING.search(b.name) and not (b.parent and SPRING.search(b.parent.name))]
sb = ext.spring_bone1
colliders = []
for k in ("left_upper_leg", "right_upper_leg", "left_lower_leg", "right_lower_leg", "hips"):
    if not hb.get(k):
        continue
    c = sb.colliders.add()
    c.node.bone_name = hb[k]
    c.shape_type = "Capsule"
    b = bones[hb[k]]
    c.shape.capsule.radius = 0.075 if k == "hips" else 0.06
    c.shape.capsule.tail = (0, b.length, 0)
    colliders.append(c)
group = None
if colliders:
    group = sb.collider_groups.add()
    group.vrm_name = "legs"
    for c in colliders:
        group.colliders.add().collider_uuid = c.uuid
chains = 0
for r in roots:
    chain, b = [r], r
    while b.children:
        nxt = [c for c in b.children if SPRING.search(c.name)] or list(b.children)
        b = nxt[0]
        chain.append(b)
    if len(chain) < 2:
        continue
    skirt = "skirt" in r.name.lower()
    s = sb.springs.add()
    s.vrm_name = r.name
    for b in chain:
        j = s.joints.add()
        j.node.bone_name = b.name
        j.stiffness = 1.6 if skirt else 0.9
        j.gravity_power = 0.15 if skirt else 0.1
        j.drag_force = 0.6
        j.hit_radius = 0.02
    if skirt and group:
        s.collider_groups.add().collider_group_uuid = group.uuid
    chains += 1

# --- export -----------------------------------------------------------------------------------
out.parent.mkdir(parents=True, exist_ok=True)
bpy.ops.export_scene.vrm(filepath=str(out), armature_object_name=arm.name)


def patch(path: Path):
    """Set alphaMode / cutoff / doubleSided from studio.json's recipes."""
    data = path.read_bytes()
    jl = struct.unpack("<I", data[12:16])[0]
    j = json.loads(data[20:20 + jl])
    rest = data[20 + jl:]
    for m in j.get("materials", []):
        d = recipe(m.get("name", "")) or {}
        r = d.get("recipe")
        if r == "hair" or d.get("alphaTest"):
            m["alphaMode"] = "MASK"; m["alphaCutoff"] = float(d.get("alphaTest", 0.5)); m["doubleSided"] = True
        elif r == "alpha_blend" or d.get("transparent"):
            m["alphaMode"] = "BLEND"
        else:
            m.pop("alphaMode", None); m.pop("alphaCutoff", None)
    js = json.dumps(j, separators=(",", ":")).encode()
    js += b" " * (-len(js) % 4)
    body = struct.pack("<II", len(js), 0x4E4F534A) + js + rest
    path.write_bytes(data[:8] + struct.pack("<I", 12 + len(body)) + body)


patch(out)
print(f"AVATAR exported {out} from {pid}: {chains} spring chains, {len(colliders)} colliders")

# --- check: a fresh import of the file --------------------------------------------------------
bpy.ops.wm.read_factory_settings(use_empty=True)
addon_utils.enable("bl_ext.system.vrm", default_set=True)
bpy.ops.import_scene.vrm(filepath=str(out))
a2 = next(o for o in bpy.data.objects if o.type == "ARMATURE")
h2 = a2.data.vrm_addon_extension.vrm1.humanoid.human_bones
need = ("hips", "spine", "head", "left_upper_arm", "right_upper_arm", "left_hand", "right_hand",
        "left_upper_leg", "right_upper_leg", "left_foot", "right_foot")
gone = [k for k in need if not getattr(h2, k).node.bone_name]
ms = [o for o in bpy.data.objects if o.type == "MESH"]
zs = [(o.matrix_world @ v.co).z for o in ms for v in o.data.vertices]
print(f"AVATAR check {pid} bones={len(a2.data.bones)} meshes={len(ms)} height_m={max(zs) - min(zs):.3f} "
      f"images={len(bpy.data.images)} missing_humanoid={gone or 'none'} size_mb={out.stat().st_size / 1e6:.1f}")
if gone:
    sys.exit(2)
