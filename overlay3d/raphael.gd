extends Node
## Her body for a VRM imported by godot-vrm: clips with crossfades, and over them breath,
## blinks, gaze, the Live2D-style params the overlay sends, and an expression mixer.
##
## A clip slot (Idle, Talk, Walk...) plays Mixamo motion when clip_sources.cfg names files for
## it that are in anims/mixamo/ (baked onto her skeleton at load, mixamo.gd; several files =
## a random one each time it starts or loops), else the clip keyed in clips.gd. Poses are her
## local bone rotations over the humanoid profile bones only: spring-bone hair and scarf are
## left to their physics.
##
## godot-vrm renames the bones to Godot's humanoid profile (Head, LeftUpperArm, ...),
## faces the model +Z and turns each VRM expression into an animation of blend-shape
## tracks. The mixer reads those tracks once and sets the blend shapes itself, so
## several expressions (a held mood, a blink, a mouth shape) can mix.

const Clips = preload("res://clips.gd")
const Mixamo = preload("res://mixamo.gd")
const CoatClearance = preload("res://coat_clearance.gd")
const AvatarShading = preload("res://avatar_shading.gd")
const SOURCES := "res://clip_sources.cfg"
## Raphael Studio's Animations tab keeps a full copy here (deploy mirrors the app folder, so an edit
## to the shipped file wouldn't survive); when it exists it is read instead of SOURCES.
const USER_SOURCES := "ChibiAgent/clip_sources.cfg"
## The baked takes, kept between starts: the bake took ~1.1 s of every start (2026-11-15). Its name
## carries a hash of everything the bake reads, so any change bakes again.
const BAKE_CACHE := "user://baked-takes-%s.bin"
const BREATH_PERIOD := 4.2
const CROSSFADE := 0.25  # s between clips
const FADE := 8.0  # expression weight change per second

var model: Node3D
## An avatar (res://models/avatars/<id>.vrm, overlay3d/tools/import_avatars.ps1): its own idle clips,
## exported Mixamo-named as anims/mixamo/avatars/<id>/*.glb, replace the Idle slot's takes, and the
## Mixamo takes play without her shoulder fit (_fit_shoulders is for Raphael's rigs).
var avatar := ""
const AVATAR_TAKES := "res://anims/mixamo/avatars/%s"
var skeleton: Skeleton3D
var coat_clearance: CoatClearance
var talking := false  # fake lip sync (standalone key M)
var mouth := -1.0  # 0..1 from the overlay (ParamMouthOpenY); -1: not driven
var eyes_closed := false
var params := {}  # Live2D-style ids from the overlay's Stage.params
var profile := false  # main.gd --seconds: time each part of the frame into `cost` (usec)
var cost := {"pose": 0, "coat": 0, "face": 0}

var _clip := "Idle"
var _clip_t := 0.0
var _src: Mixamo.Baked = null  # the Mixamo take playing now; null: the keyed clip
var _prev_pose := {}  # the pose when the last clip change started, faded out from
var _last_pose := {}
var _extra_bones := {}  # avatars: face/chest bone index -> [rest rotation, rest position] (driven by their idles)
var _fade := 1.0  # 0 -> 1 from _prev_pose to the clip
var _hips_rest := Vector3.ZERO
var _sources := {}  # slot -> {"takes": [Baked...], "loop": bool}
var _profile: Array[String] = []  # her humanoid bones, the only ones poses touch
var _axes := {}  # bone index -> [x, y, z] model axes in the bone's rest frame

var _binds := {}  # expression -> [[MeshInstance3D, shape index, weight], ...]
var _weight := {}  # expression -> current weight
var _target := {}  # expression -> target weight
var _shapes := {}  # "id:index" -> [MeshInstance3D, shape index], every shape we drive
var _held := ""
var _rest := {}  # bone index -> rest rotation
var _gaze := Vector2.ZERO  # degrees: yaw, pitch
var _gaze_goal := Vector2.ZERO
var _t := 0.0
var _next_blink := 2.0
var _blink_t := -1.0
var _bone := {}


func attach(m: Node3D, keyed := false, clearance_enabled := true) -> void:
	model = m
	skeleton = m.find_children("*", "Skeleton3D", true, false)[0]
	for i in skeleton.get_bone_count():  # profile names: Hips, LeftUpperArm, RightIndexDistal, ...
		_bone[skeleton.get_bone_name(i)] = i
		_rest[i] = skeleton.get_bone_rest(i).basis.get_rotation_quaternion()
		var to_local := skeleton.get_bone_global_rest(i).basis.orthonormalized().inverse()
		_axes[i] = [(to_local * Vector3.RIGHT).normalized(), (to_local * Vector3.UP).normalized(),
				(to_local * Vector3.BACK).normalized()]
	var profile := SkeletonProfileHumanoid.new()
	for k in profile.bone_size:
		if _bone.has(profile.get_bone_name(k)):
			_profile.append(profile.get_bone_name(k))
	_hips_rest = skeleton.get_bone_rest(_bone["Hips"]).origin
	_fit_shoulders()
	_read_expressions(m)
	_fix_alpha(m)
	if avatar != "":  # GAA's skin and hair shaders, from the avatar's shading sidecar
		AvatarShading.apply(m, avatar)
	else:
		_fill_light(m)
	load_sources(keyed)
	coat_clearance = CoatClearance.new()
	if not coat_clearance.setup(skeleton, model):
		push_warning("Coat clearance unavailable: expected coat/arm bones not found")
		coat_clearance = null
	elif not clearance_enabled:
		coat_clearance.enabled = false
	_pose(0.0)
	process_priority = -10  # pose before the spring bones read it


## Rigs whose shoulder joints sit in front of the spine (the short-sleeved Rimuru: ~4 cm) play
## every clip with her shoulders rolled forward, and her hands hang into her legs. Turn each
## Shoulder about the vertical so the UpperArm joint comes back in line with the Neck; a rig
## whose shoulders are already in line (the VRoid models) gets 0.
var _shoulder_turn := {}  # bone index -> Quaternion, skeleton space
const ARM_PITCH := 6.0  # degrees the UpperArm swings back on such rigs

func _fit_shoulders() -> void:
	if avatar != "":  # a game rig: the Mixamo takes play as they are (Saber, 2026-12-08)
		return
	if not (_bone.has("Neck") and _bone.has("LeftShoulder") and _bone.has("RightShoulder")):
		return
	var neck_z := skeleton.get_bone_global_rest(_bone["Neck"]).origin.z
	for side in ["Left", "Right"]:
		if not _bone.has(side + "UpperArm"):
			continue
		var s := skeleton.get_bone_global_rest(_bone[side + "Shoulder"]).origin
		var v := skeleton.get_bone_global_rest(_bone[side + "UpperArm"]).origin - s
		var r := Vector2(v.x, v.z).length()
		var zt := neck_z - s.z
		if r < 0.01 or absf(zt) >= r:
			continue
		# rotating (x, z) by a about +Y gives z' = r sin(psi - a)
		var psi := atan2(v.z, v.x)
		var target := asin(zt / r) if v.x > 0.0 else PI - asin(zt / r)
		var a := wrapf(psi - target, -PI, PI)
		if absf(a) < deg_to_rad(2.0):
			continue
		a = clampf(a, -deg_to_rad(25.0), deg_to_rad(25.0))
		_shoulder_turn[_bone[side + "Shoulder"]] = Quaternion(Vector3.UP, a)
		# and the arm hangs back under the shoulder (Mixamo idles hold it forward, which a coat hides)
		var fwd := signf(s.z - neck_z)
		_shoulder_turn[_bone[side + "UpperArm"]] = Quaternion(Vector3.RIGHT, fwd * deg_to_rad(ARM_PITCH))
		print("RAPHAEL3D shoulders: %s turned back %.1f deg, arm %.0f deg" % [side, rad_to_deg(absf(a)), ARM_PITCH])


## The scarf's Blender shader is unlit (texture -> emission, alpha from the texture). glTF
## exports that as a black base colour plus an emissive texture and drops the alpha, so its
## transparent fringe turns black. Rebuild such materials as an unlit texture cut at its alpha.
func _fix_alpha(m: Node3D) -> void:
	for mesh in m.find_children("*", "MeshInstance3D", true, false):
		for s in mesh.mesh.get_surface_count():
			var mat := mesh.mesh.surface_get_material(s) as StandardMaterial3D
			if mat == null or mat.albedo_texture or not mat.emission_texture or mat.albedo_color.v > 0.01:
				continue
			mat.albedo_texture = mat.emission_texture
			mat.albedo_color = Color.WHITE
			mat.emission_enabled = false
			mat.shading_mode = BaseMaterial3D.SHADING_MODE_UNSHADED
			mat.transparency = BaseMaterial3D.TRANSPARENCY_ALPHA_SCISSOR
			mat.alpha_scissor_threshold = 0.4
			mat.cull_mode = BaseMaterial3D.CULL_DISABLED
			print("RAPHAEL3D unlit alpha-cut material: ", mat.resource_name)


## A plain PBR model (Kit) under the scene's single key light: its shaded side would be black, since
## there's no ambient. Let it give back part of its own colour, as the toon models' shade colour does.
func _fill_light(m: Node3D) -> void:
	for mesh in m.find_children("*", "MeshInstance3D", true, false):
		for s in mesh.mesh.get_surface_count():
			var mat := mesh.mesh.surface_get_material(s) as StandardMaterial3D
			if mat == null or mat.shading_mode == BaseMaterial3D.SHADING_MODE_UNSHADED or mat.emission_enabled:
				continue
			mat.emission_enabled = true
			mat.emission = Color.BLACK if mat.albedo_texture else mat.albedo_color
			mat.emission_texture = mat.albedo_texture
			mat.emission_energy_multiplier = FILL
			mat.albedo_color = mat.albedo_color.darkened(FILL * 0.5)


const FILL := 0.45


func _read_expressions(m: Node3D) -> void:
	var player: AnimationPlayer = m.get_node_or_null("AnimationPlayer")
	if player == null:
		push_warning("No AnimationPlayer: expressions off")
		return
	var root := player.get_node(player.root_node)
	for anim_name in player.get_animation_list():
		if anim_name == "RESET":
			continue
		var anim := player.get_animation(anim_name)
		var binds := []
		for t in anim.get_track_count():
			if anim.track_get_type(t) != Animation.TYPE_BLEND_SHAPE or anim.track_get_key_count(t) == 0:
				continue
			var path := anim.track_get_path(t)
			var mesh := root.get_node_or_null(NodePath(path.get_concatenated_names())) as MeshInstance3D
			if mesh == null:
				continue
			var idx := mesh.find_blend_shape_by_name(path.get_concatenated_subnames())
			if idx < 0:
				continue
			var w := 0.0
			for k in anim.track_get_key_count(t):
				w = maxf(w, anim.track_get_key_value(t, k))
			binds.append([mesh, idx, w])
			_shapes["%d:%d" % [mesh.get_instance_id(), idx]] = [mesh, idx]
		if not binds.is_empty():
			var key := String(anim_name).to_lower()
			_binds[key] = binds
			_weight[key] = 0.0
			_target[key] = 0.0
	_add_smile()
	_add_stand_ins()
	print("RAPHAEL3D expressions: ", ", ".join(_binds.keys()))


## "smile": happy's brows and mouth with her eyes open (VRoid's happy, Fcl_ALL_Joy, shuts them),
## for the dances: her eyes stay open while she moves.
func _add_smile() -> void:
	if not _binds.has("happy"):
		return
	var face: MeshInstance3D = _binds["happy"][0][0]
	var binds := []
	for shape in ["Fcl_BRW_Joy", "Fcl_MTH_Joy"]:
		var idx := _shape_ending(face, shape)
		if idx >= 0:
			binds.append([face, idx, 1.0])
			_shapes["%d:%d" % [face.get_instance_id(), idx]] = [face, idx]
	if not binds.is_empty():
		_binds["smile"] = binds
		_weight["smile"] = 0.0
		_target["smile"] = 0.0


## A shape by the end of its name: VRoid's beta exports prefix them ("Face.M_F00_000_00_Fcl_BRW_Joy").
static func _shape_ending(mesh: MeshInstance3D, ending: String) -> int:
	for i in mesh.mesh.get_blend_shape_count():
		if String(mesh.mesh.get_blend_shape_name(i)).ends_with(ending):
			return i
	return -1


## Moods the model has no shape for borrow one it has, so her face still moves
## (the Almighty models have only happy and sad): [mood, borrowed, how much of it].
const STAND_INS := [["smile", "happy", 1.0], ["relaxed", "happy", 0.12], ["angry", "sad", 0.6],
		["surprised", "oh", 0.6]]


func _add_stand_ins() -> void:
	for s in STAND_INS:
		if _binds.has(s[0]) or not _binds.has(s[1]):
			continue
		_binds[s[0]] = _binds[s[1]].map(func(b): return [b[0], b[1], b[2] * s[2]])
		_weight[s[0]] = 0.0
		_target[s[0]] = 0.0


## The clip_sources.cfg in use: the studio's copy in %APPDATA%\ChibiAgent, else the shipped one.
static func sources_path() -> String:
	var user := OS.get_environment("APPDATA").path_join(USER_SOURCES)
	return user if OS.get_environment("APPDATA") != "" and FileAccess.file_exists(user) else SOURCES


## Bake the Mixamo takes named in clip_sources.cfg (skipped with `keyed`: clips.gd only). Called
## again on `clips_reload` (the studio changed the takes): a changed cfg or take bakes again.
func load_sources(keyed := false) -> void:
	_sources = {}
	if keyed:
		return
	var cfg := ConfigFile.new()
	var src := sources_path()
	if cfg.load(src) != OK:
		push_warning("No %s: keyed clips only" % src)
		return
	if src != SOURCES:
		print("RAPHAEL3D clips: reading the studio's %s" % src)
	_avatar_idles(cfg)
	var t0 := Time.get_ticks_msec()
	var cache := BAKE_CACHE % _bake_key(cfg)
	if _load_baked(cache):
		print("RAPHAEL3D clips: Mixamo for %s; keyed for the rest; from the bake cache in %d ms" % [
			", ".join(_sources.keys()), Time.get_ticks_msec() - t0])
		_src = _take(_clip)
		return
	var used := []
	for slot in cfg.get_sections():
		var takes := []
		var per_file: Dictionary = cfg.get_value(slot, "per_file", {})
		for f in cfg.get_value(slot, "files", []):
			var path := "res://anims/mixamo/%s" % f
			if not ResourceLoader.exists(path):
				continue
			var o := {}  # the slot's settings, then this file's own on top
			for key in ["start", "end", "lift", "keep_height", "cover"]:
				if cfg.has_section_key(slot, key):
					o[key] = cfg.get_value(slot, key)
			o.merge(per_file.get(f, {}), true)
			var b := Mixamo.bake(path, skeleton, o.get("start", 0.0), o.get("end", 0.0),
					o.get("lift", 0.0), o.get("keep_height", false), avatar != "")
			if b:
				b.meta = o
				takes.append(b)
		if not takes.is_empty():
			_sources[slot] = {"takes": takes, "loop": cfg.get_value(slot, "loop", Clips.LOOPING.get(slot, true)),
					"vary": cfg.get_value(slot, "vary", true)}
			used.append("%s(%d)" % [slot, takes.size()])
	print("RAPHAEL3D clips: Mixamo for %s; keyed for the rest; baked in %d ms" % [
		", ".join(used), Time.get_ticks_msec() - t0])
	if avatar != "" and _sources.has("Idle"):
		print("RAPHAEL3D clips: avatar %s face/chest bones in its idle: %s" % [avatar, ", ".join(_sources["Idle"]["takes"][0].extra.keys())])
	_save_baked(cache)
	_src = _take(_clip)


## "pc_a01_hd" for res://models/avatars/pc_a01_hd.vrm, else "" (Raphael's own models).
static func avatar_of(model_path: String) -> String:
	return model_path.get_file().get_basename() if model_path.get_base_dir().ends_with("/avatars") else ""


## An avatar plays its own idles in the Idle slot (the game's clips, not Raphael's takes).
func _avatar_idles(cfg: ConfigFile) -> void:
	if avatar == "":
		return
	var dir := AVATAR_TAKES % avatar
	var files := []
	for f in ResourceLoader.list_directory(dir) if ResourceLoader.has_method("list_directory") else DirAccess.get_files_at(dir):
		if f.to_lower().ends_with(".glb"):
			files.append("avatars/%s/%s" % [avatar, f])
	if files.is_empty():
		return
	for key in ["start", "end", "lift", "keep_height", "per_file"]:
		if cfg.has_section_key("Idle", key):
			cfg.erase_section_key("Idle", key)
	cfg.set_value("Idle", "files", files)
	print("RAPHAEL3D clips: avatar %s idles with its own %s" % [avatar, ", ".join(files)])


## What the bake reads: the take list and settings, each take file (size, time), the bake code and
## her skeleton (bone names, parents, rests).
func _bake_key(cfg: ConfigFile) -> String:
	var parts := PackedStringArray([cfg.encode_to_text(), FileAccess.get_md5("res://mixamo.gd")])
	for slot in cfg.get_sections():
		for f in cfg.get_value(slot, "files", []):
			var path := "res://anims/mixamo/%s" % f
			if ResourceLoader.exists(path):
				parts.append("%s %d %d" % [f, FileAccess.get_modified_time(path), FileAccess.get_size(path)])
				parts.append(str(FileAccess.get_modified_time(path + ".import")))
	for j in skeleton.get_bone_count():
		parts.append("%s %d %s" % [skeleton.get_bone_name(j), skeleton.get_bone_parent(j), skeleton.get_bone_rest(j)])
	return "|".join(parts).md5_text()


func _save_baked(path: String) -> void:
	var data := {}
	for slot in _sources:
		var takes := []
		for b in _sources[slot]["takes"]:
			takes.append({"name": b.name, "meta": b.meta, "frames": b.frames, "length": b.length, "bones": b.bones, "drop": b.drop, "extra": b.extra})
		data[slot] = {"takes": takes, "loop": _sources[slot]["loop"], "vary": _sources[slot]["vary"]}
	for old in DirAccess.get_files_at("user://"):  # one cache: an older bake is stale
		if old.begins_with("baked-takes-"):
			DirAccess.remove_absolute("user://" + old)
	var f := FileAccess.open(path, FileAccess.WRITE)
	if f == null:
		push_warning("bake cache: can't write %s" % path)
		return
	f.store_var(data)


func _load_baked(path: String) -> bool:
	if not FileAccess.file_exists(path):
		return false
	var f := FileAccess.open(path, FileAccess.READ)
	var data = f.get_var() if f else null
	if not data is Dictionary or data.is_empty():
		return false
	for slot in data:
		var takes := []
		for t in data[slot]["takes"]:
			var b := Mixamo.Baked.new()
			b.name = t["name"]
			b.meta = t["meta"]
			b.frames = t["frames"]
			b.length = t["length"]
			b.bones = t["bones"]
			b.drop = t["drop"]
			b.extra = t.get("extra", {})
			takes.append(b)
		_sources[slot] = {"takes": takes, "loop": data[slot]["loop"], "vary": data[slot]["vary"]}
	return true


## Play a clip slot (clips.gd names; unknown names play Idle). The same name keeps running.
func play(clip: String) -> void:
	if clip == _clip:
		return
	_restart(clip)


func _restart(clip: String) -> void:
	_prev_pose = _last_pose
	_fade = 0.0
	_clip = clip
	_clip_t = 0.0
	_src = _take(clip)


func _take(slot: String) -> Mixamo.Baked:
	var s = _sources.get(slot)
	return null if s == null else s["takes"].pick_random()


func _looping(slot: String) -> bool:
	var s = _sources.get(slot)
	return s["loop"] if s != null else Clips.LOOPING.get(slot, true)


## Play this take of the current slot (preview checks): its file name without .fbx.
func force_take(take: String) -> bool:
	var s = _sources.get(_clip)
	for b in (s["takes"] if s != null else []):
		if b.name == take:
			_src = b
			_clip_t = 0.0
			return true
	return false


## The playing Mixamo take's clip_sources.cfg settings ({} for a keyed clip).
func take_meta() -> Dictionary:
	return _src.meta if _src else {}


func clip_name() -> String:
	return _clip


## Hold one expression ("" or "neutral" clears). Unknown names are ignored with a warning.
func hold(expr: String) -> void:
	expr = expr.to_lower()
	if expr == "neutral":
		expr = ""
	if expr == _held:
		return
	if _held != "":
		_target[_held] = 0.0
	_held = expr if _binds.has(expr) else ""
	if expr != "" and _held == "":
		push_warning("No expression '%s' (have: %s)" % [expr, ", ".join(_binds.keys())])
	if _held != "":
		_target[_held] = 1.0
		if expr == "blink":
			_next_blink = INF


## Screen-space offset in px from her head to what she should look at.
func look_toward(offset: Vector2) -> void:
	_gaze_goal = Vector2(clampf(offset.x / 700.0, -1, 1) * 22.0, clampf(offset.y / 700.0, -1, 1) * 14.0)


func head_position() -> Vector3:
	return skeleton.global_transform * skeleton.get_bone_global_pose(_bone["Head"]).origin


## Points that outline her: every bone (hair and scarf chains included, so their swing
## counts), the top of her head and the floor under her feet.
func outline_points() -> Array[Vector3]:
	var out: Array[Vector3] = []
	for i in skeleton.get_bone_count():
		out.append(skeleton.global_transform * skeleton.get_bone_global_pose(i).origin)
	out.append(head_position() + model.global_basis.y * 0.28)
	out.append(model.global_position)
	return out


func _process(delta: float) -> void:
	if skeleton == null:
		return
	_t += delta
	var t0 := Time.get_ticks_usec() if profile else 0
	_pose(delta)
	var t1 := Time.get_ticks_usec() if profile else 0
	_blink(delta)
	_mouth()
	_apply_expressions(delta)
	if profile:
		cost["pose"] += t1 - t0
		cost["face"] += Time.get_ticks_usec() - t1


func _pose(delta: float) -> void:
	_clip_t += delta
	_fade = minf(1.0, _fade + delta / CROSSFADE)
	var loop := _looping(_clip)
	if _src and loop and _clip_t >= _src.length and _sources[_clip]["takes"].size() > 1 			and _sources[_clip]["vary"]:
		_restart(_clip)  # another take of the same slot (variety while she talks or idles)
	var p := _src.sample(_clip_t, loop) if _src else _keyed(_clip, _clip_t)
	if _fade < 1.0 and not _prev_pose.is_empty():
		p = _blend(_prev_pose, p, smoothstep(0.0, 1.0, _fade))
	_last_pose = p

	# layers over the clip, in degrees about the model axes: breath, the overlay's params, gaze
	var breath := sin(_t * TAU / BREATH_PERIOD)
	_gaze = _gaze.lerp(_gaze_goal, 1.0 - exp(-delta * 4.0))
	var lay := {}
	_add(lay, "Spine", Vector3(breath * 0.6, 0, 0))
	_add(lay, "Chest", Vector3(breath * 0.9, 0, 0))
	_add(lay, "LeftUpperArm", Vector3(0, 0, breath * 0.8))
	_add(lay, "RightUpperArm", Vector3(0, 0, -breath * 0.8))
	# the overlay's dance sway is for the 2D art and the keyed dances: a Mixamo take moves by itself
	var own_moves: bool = _src != null and _clip.begins_with("Dance")
	var tilt: float = 0.0 if own_moves else params.get("ParamBodyAngleX", 0.0)
	var roll: float = 0.0 if own_moves else params.get("ParamAngleZ", 0.0)
	_add(lay, "Hips", Vector3(0, 0, tilt))  # dance sway, held tilt
	_add(lay, "Head", Vector3(-params.get("ParamAngleY", 0.0) - breath * 0.4,
			params.get("ParamAngleX", 0.0), -roll))
	_add(lay, "Neck", Vector3(_gaze.y * 0.4, _gaze.x * 0.4, 0))
	_add(lay, "Head", Vector3(_gaze.y * 0.6, _gaze.x * 0.6, 0))
	if _bone.has("LeftEye"):
		lay["LeftEye"] = Vector3(_gaze.y * 0.5, _gaze.x * 0.5, 0)
		lay["RightEye"] = lay["LeftEye"]
	elif _binds.has("lookleft"):
		_target["lookleft"] = clampf(_gaze.x / 22.0, 0, 1)
		_target["lookright"] = clampf(-_gaze.x / 22.0, 0, 1)
		_target["lookdown"] = clampf(_gaze.y / 14.0, 0, 1)
		_target["lookup"] = clampf(-_gaze.y / 14.0, 0, 1)

	for bone in _profile:  # every humanoid bone each frame, so nothing from the last clip sticks
		var i: int = _bone[bone]
		var q: Quaternion = p.get(bone, _rest[i])
		if lay.has(bone):
			q = q * _turn(i, lay[bone])
		if _shoulder_turn.has(i):  # in skeleton space: local' = parent^-1 * turn * parent * local
			var pg := skeleton.get_bone_global_pose(skeleton.get_bone_parent(i)).basis.get_rotation_quaternion()
			q = (pg.inverse() * _shoulder_turn[i] * pg * q).normalized()
		skeleton.set_bone_pose_rotation(i, q)
	skeleton.set_bone_pose_position(_bone["Hips"], _hips_rest - Vector3(0, p.get("_drop", 0.0), 0))
	_pose_extras(p.get("_extra", {}))
	# Last humanoid layer: preserve Mixamo/keyed motion while keeping hands outside the coat.
	# Spring-bone hair/scarf run later, and read this final arm pose.
	if coat_clearance != null:
		var tc := Time.get_ticks_usec() if profile else 0
		coat_clearance.apply(delta)
		if profile:
			cost["coat"] += Time.get_ticks_usec() - tc


## An avatar's face and chest bones from its own idle (blinks, lips, brows, breathing); every bone
## its idles ever drove goes back to rest when the clip has none, so nothing sticks.
func _pose_extras(ex: Dictionary) -> void:
	for b in ex:
		var i := skeleton.find_bone(b)
		if i >= 0 and not _extra_bones.has(i):
			_extra_bones[i] = [skeleton.get_bone_rest(i).basis.get_rotation_quaternion(), skeleton.get_bone_rest(i).origin]
	for i in _extra_bones:
		var v = ex.get(skeleton.get_bone_name(i), _extra_bones[i])
		skeleton.set_bone_pose_rotation(i, v[0])
		skeleton.set_bone_pose_position(i, v[1])


## A keyed clip (clips.gd degrees) as local rotations.
func _keyed(clip: String, t: float) -> Dictionary:
	var deg := Clips.pose(clip, t)
	var out := {"_drop": deg.get("_drop", 0.0)}
	for bone in deg:
		if bone != "_drop" and _bone.has(bone):
			var i: int = _bone[bone]
			out[bone] = _rest[i] * _turn(i, deg[bone])
	return out


static func _add(p: Dictionary, bone: String, v: Vector3) -> void:
	p[bone] = p.get(bone, Vector3.ZERO) + v


func _blend(a: Dictionary, b: Dictionary, w: float) -> Dictionary:
	var out := {"_drop": lerpf(a.get("_drop", 0.0), b.get("_drop", 0.0), w)}
	for bone in _profile:
		if a.has(bone) or b.has(bone):
			var r: Quaternion = _rest[_bone[bone]]
			out[bone] = (a.get(bone, r) as Quaternion).slerp(b.get(bone, r), w)
	var ea: Dictionary = a.get("_extra", {})
	var eb: Dictionary = b.get("_extra", {})
	if not ea.is_empty() or not eb.is_empty():
		var ex := {}
		for bone in ea.keys() + eb.keys():
			if ex.has(bone):
				continue
			var i := skeleton.find_bone(bone)
			var r: Array = [skeleton.get_bone_rest(i).basis.get_rotation_quaternion(), skeleton.get_bone_rest(i).origin]
			var x: Array = ea.get(bone, r)
			var y: Array = eb.get(bone, r)
			ex[bone] = [(x[0] as Quaternion).slerp(y[0], w), (x[1] as Vector3).lerp(y[1], w)]
		out["_extra"] = ex
	return out


## Degrees about the model axes at rest, Z first, then Y, then X (see clips.gd).
func _turn(i: int, deg: Vector3) -> Quaternion:
	var ax: Array = _axes[i]
	return Quaternion(ax[0], deg_to_rad(deg.x)) * Quaternion(ax[1], deg_to_rad(deg.y)) \
			* Quaternion(ax[2], deg_to_rad(deg.z))


func _blink(delta: float) -> void:
	if not _binds.has("blink") or _held == "blink":
		return
	if eyes_closed:  # asleep (ParamEyeL/ROpen = 0)
		_weight["blink"] = move_toward(_weight["blink"], 1.0, delta * 4.0)
		_target["blink"] = _weight["blink"]
		_blink_t = -1.0
		return
	_next_blink -= delta
	if _next_blink <= 0.0 and _blink_t < 0.0:
		_blink_t = 0.0
		_next_blink = randf_range(2.0, 6.0)
	if _blink_t >= 0.0:
		_blink_t += delta
		# close 60 ms, hold 40 ms, open 110 ms
		var w := 0.0
		if _blink_t < 0.06:
			w = _blink_t / 0.06
		elif _blink_t < 0.10:
			w = 1.0
		elif _blink_t < 0.21:
			w = 1.0 - (_blink_t - 0.10) / 0.11
		else:
			_blink_t = -1.0
		_weight["blink"] = w
		_target["blink"] = w
	else:  # awake between blinks: open (after sleep the weight is still at 1)
		_weight["blink"] = move_toward(_weight["blink"], 0.0, delta * 4.0)
		_target["blink"] = _weight["blink"]


func _mouth() -> void:
	# The overlay's lip level (voice RMS) opens her mouth, cycling vowels so it isn't one shape;
	# standalone, key M fakes it.
	var vowels := ["aa", "ih", "ou", "ee", "oh"]
	var open := mouth if mouth >= 0.0 else (maxf(0.0, sin(_t * 11.0)) if talking else 0.0)
	var current: String = vowels[int(_t * 3.0) % vowels.size()]
	for v in vowels:
		if _binds.has(v):
			_target[v] = open if v == current else 0.0


func _apply_expressions(delta: float) -> void:
	var value := {}
	for key in _binds:
		if key != "blink":
			_weight[key] = move_toward(_weight[key], _target[key], FADE * delta)
		var w: float = _weight[key]
		if w <= 0.0:
			continue
		for b in _binds[key]:
			var id := "%d:%d" % [b[0].get_instance_id(), b[1]]
			value[id] = minf(1.0, value.get(id, 0.0) + w * b[2])
	for id in _shapes:
		var s: Array = _shapes[id]
		s[0].set_blend_shape_value(s[1], value.get(id, 0.0))
