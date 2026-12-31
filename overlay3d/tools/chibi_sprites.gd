extends Node
## Draws a character's 2D chibi art: poses a chibi VRM (overlay3d/tools/chibify.py) and saves each shot
## as a transparent PNG at 1.5 x the sprite canvas, and wider; chibi_pack.py fits, inks and packs them.
##   Godot --path overlay3d --fixed-fps 60 --disable-vsync res://tools/chibi_sprites.tscn -- --model=res://models/chibi/kit.vrm --out=DIR [--only=a,b]

const Body = preload("res://raphael.gd")
const Clips = preload("res://clips.gd")
const SIZE := Vector2i(2304, 2304)
const HEIGHT := 0.92       # her height standing, x the canvas (raised arms and jumps need the rest)
const THIGH_UP := 10.0     # degrees, at most, that a thigh comes forward...
const THIGH_OUT := 4.0     # ...or sideways
const FLOOR := 0.02        # her soles above the canvas's bottom, x the canvas

const INK := """
shader_type spatial;
render_mode unshaded, cull_front, shadows_disabled;
uniform sampler2D tex : source_color, hint_default_white, filter_linear_mipmap;
uniform float width = 0.0045;
uniform vec4 ink : source_color = vec4(0.13, 0.10, 0.17, 1.0);
void vertex() { VERTEX += NORMAL * width * COLOR.r; }
void fragment() {
	ALBEDO = ink.rgb;
	if (texture(tex, UV).a < 0.5 || COLOR.r < 0.05) discard;
}
"""

var args := {}
var body
var model: Node3D
var view: SubViewport
var turn_node: Node3D
var cam: Camera3D
var phones: Node3D


func _ready() -> void:
	for a in OS.get_cmdline_user_args():
		var kv := a.trim_prefix("--").split("=", true, 1)
		args[kv[0]] = kv[1] if kv.size() > 1 else ""
	view = SubViewport.new()
	view.size = SIZE
	view.transparent_bg = true
	view.msaa_3d = Viewport.MSAA_4X
	view.render_target_update_mode = SubViewport.UPDATE_DISABLED  # drawn once a shot, when she's still
	view.own_world_3d = true
	add_child(view)
	var key := DirectionalLight3D.new()
	key.rotation_degrees = Vector3(-22, 22, 0)
	view.add_child(key)
	cam = Camera3D.new()
	cam.projection = Camera3D.PROJECTION_ORTHOGONAL
	view.add_child(cam)
	turn_node = Node3D.new()
	view.add_child(turn_node)
	model = load(args["model"]).instantiate()
	body = Body.new()
	body.attach(model, true, false)
	turn_node.add_child(model)
	add_child(body)
	body.set_process(false)  # after it's in the tree, which turns it on
	_fit()
	_materials()
	_rest_smile()
	_headphones()
	var shots := _shots()
	for s in shots:
		if args.has("only") and not s in args["only"].split(","):
			continue
		if shots[s].has("copy"):
			DirAccess.copy_absolute("%s/%s.png" % [args["out"], shots[s]["copy"]], "%s/%s.png" % [args["out"], s])
		else:
			await _shoot(s, shots[s])
	get_tree().quit()


## The canvas fits her: from her soles to the top of her head (ears included) is HEIGHT of it.
func _fit() -> void:
	var top := 0.0
	for mesh in model.find_children("*", "MeshInstance3D", true, false):
		top = maxf(top, (mesh.mesh as Mesh).get_aabb().end.y)
	cam.size = top / HEIGHT
	cam.position = Vector3(0, cam.size * (0.5 - FLOOR), 5)
	_width = cam.size * 0.0021


const TOON := """
shader_type spatial;
render_mode unshaded, cull_disabled;
uniform sampler2D tex : source_color, hint_default_white, filter_linear_mipmap_anisotropic;
uniform vec3 light = vec3(-0.35, 0.45, 0.82);
uniform float shade = 1.0;
uniform float bright = 1.0;
uniform vec4 tint : source_color = vec4(1.0);
void fragment() {
	vec4 t = texture(tex, UV) * tint;
	if (t.a < 0.5) discard;
	vec3 n = normalize((INV_VIEW_MATRIX * vec4(NORMAL, 0.0)).xyz);
	float d = max(1.0 - shade, smoothstep(-0.12, 0.02, dot(n, normalize(light))));
	ALBEDO = mix(t.rgb * vec3(0.76, 0.70, 0.86), min(t.rgb * bright, vec3(1.0)), d);
}
"""
## The painted planes on a VRoid face, back to front.
const PLANE := """
shader_type spatial;
render_mode unshaded, cull_disabled, blend_mix, depth_draw_never;
uniform sampler2D tex : source_color, hint_default_white, filter_linear_mipmap_anisotropic;
uniform vec4 tint : source_color = vec4(1.0);
void fragment() { vec4 t = texture(tex, UV) * tint; ALBEDO = t.rgb; ALPHA = t.a; }
"""
const PLANES := ["EyeWhite", "EyeIris", "EyeHighlight", "FaceEyeline", "FaceEyelash", "FaceBrow"]
var _width := 0.0045
var _last_pose := ""


static func _blank() -> Texture2D:
	var im := Image.create(2, 2, false, Image.FORMAT_RGBA8)
	im.fill(Color(1, 1, 1, 0))
	return ImageTexture.create_from_image(im)


static func _shader(code: String) -> Shader:
	var sh := Shader.new()
	sh.code = code
	return sh


## Drawn-looking surfaces: two flat tones of the model's own textures, and ink lines round them.
func _materials() -> void:
	var toon := _shader(TOON)
	var plane := _shader(PLANE)
	var ink := _shader(INK)
	for mesh in model.find_children("*", "MeshInstance3D", true, false):
		var bare: bool = (mesh.mesh.surface_get_format(0) & Mesh.ARRAY_FORMAT_COLOR) == 0
		for s in mesh.mesh.get_surface_count():
			var old: Material = mesh.get_active_material(s)
			if old == null:
				continue
			var tex: Texture2D = old.albedo_texture if old is BaseMaterial3D else old.get_shader_parameter("_MainTex")
			if old.resource_name.contains("EyeExtra"):  # the ">_<" eyes, hidden until a special face
				tex = _blank()
			var layer := 0 if old.resource_name.contains("EyeExtra") else -1
			for k in PLANES.size():
				if old.resource_name.contains(PLANES[k]):
					layer = k
			var mat := ShaderMaterial.new()
			mat.shader = plane if layer >= 0 else toon
			mat.set_shader_parameter("tex", tex)
			if old is ShaderMaterial and old.get_shader_parameter("_Color") != null:
				mat.set_shader_parameter("tint", old.get_shader_parameter("_Color"))
			if layer >= 0:
				mat.render_priority = layer + 1
			else:
				var face: bool = old.resource_name.contains("_Face") or String(mesh.name) == "Mouth"
				mat.set_shader_parameter("shade", 0.0 if face else 1.0)
				mat.set_shader_parameter("bright", 1.14 if old.resource_name.begins_with("tripo") else 1.0)
				if String(mesh.name) != "Mouth" and not old.resource_name.contains("FaceMouth"):
					var line := ShaderMaterial.new()
					line.shader = ink
					line.set_shader_parameter("tex", tex)
					line.set_shader_parameter("width", _width)
					mat.next_pass = line
			mesh.set_surface_override_material(s, mat)
		if bare and args.has("list"):
			print("no vertex colours: ", mesh.name)


## A small closed smile at rest (VRoid's "fun" mouth): the plain mouth looks glum this small.
func _rest_smile() -> void:
	if not body._binds.has("happy"):
		return
	var face: MeshInstance3D = body._binds["happy"][0][0]
	var idx: int = Body._shape_ending(face, "Fcl_MTH_Fun")
	if idx >= 0:
		body._binds["rest"] = [[face, idx, 1.0]]
		body._weight["rest"] = 0.0
		body._target["rest"] = 0.0
		body._shapes["%d:%d" % [face.get_instance_id(), idx]] = [face, idx]


## The dance frames wear her headphones, grown with her head.
func _headphones() -> void:
	phones = load("res://props/scenes/headphones.tscn").instantiate()
	phones.set("microphone_visible", false)
	model.add_child(phones)
	phones.set("_skeleton", body.skeleton)
	phones.set("_head", body._bone["Head"])
	phones.set("mount_adjustment", Transform3D(Basis.from_scale(Vector3.ONE * float(args.get("phones", "2.95"))), Vector3.ZERO))
	phones.visible = false
	var toon := _shader(TOON)
	var ink := ShaderMaterial.new()
	ink.shader = _shader(INK)
	ink.set_shader_parameter("width", _width / 2.95)
	for mesh in phones.find_children("*", "MeshInstance3D", true, false):
		for s in mesh.mesh.get_surface_count():
			var old: Material = mesh.get_active_material(s)
			if old is BaseMaterial3D:
				var mat := ShaderMaterial.new()
				mat.shader = toon
				mat.set_shader_parameter("tint", old.albedo_color)
				mat.set_shader_parameter("tex", old.albedo_texture)
				mat.next_pass = ink
				mesh.set_surface_override_material(s, mat)


func _shoot(name: String, shot: Dictionary) -> void:
	turn_node.rotation_degrees = Vector3(0, shot.get("turn", 0.0), 0)
	_pose(shot)
	if body._bone.has("LeftEye"):
		var look: Vector2 = shot.get("look", Vector2.ZERO)
		for e in ["LeftEye", "RightEye"]:
			var i: int = body._bone[e]
			body.skeleton.set_bone_pose_rotation(i, body._rest[i] * body._turn(i, Vector3(-look.y * 9.0, look.x * 13.0, 0)))
	elif shot.has("look") and shot["look"] != Vector2.ZERO:
		return  # painted eyes: they can't look round
	if phones != null:
		phones.visible = shot.get("phones", false)
	var face: Dictionary = shot.get("face", {})
	for key in body._target:
		body._target[key] = face.get(key, 0.0)
		if key == "rest" and not (face.has("happy") or face.has("smile") or face.has("sad") or face.has("angry") or face.has("surprised")):
			body._target[key] = 0.7
		body._weight[key] = body._target[key]
	body._apply_expressions(0.0)
	# hair and skirts come to rest; the standing drawings share one pose, so there they already are
	var still := str(shot["pose"]) + str(shot.get("turn", 0.0))
	for i in (4 if still == _last_pose else 150):
		await get_tree().process_frame
	_last_pose = still
	view.render_target_update_mode = SubViewport.UPDATE_ONCE
	await get_tree().process_frame
	await RenderingServer.frame_post_draw
	var path := "%s/%s.png" % [args["out"], name]
	DirAccess.make_dir_recursive_absolute(path.get_base_dir())
	view.get_texture().get_image().save_png(path)


func _pose(shot: Dictionary) -> void:
	var p: Dictionary = shot["pose"]
	for bone in body._profile:
		var i: int = body._bone[bone]
		var q: Quaternion = body._rest[i]
		if p.has(bone):
			q = q * body._turn(i, p[bone])
		if body._shoulder_turn.has(i):
			var sk: Skeleton3D = body.skeleton
			var pg := sk.get_bone_global_pose(sk.get_bone_parent(i)).basis.get_rotation_quaternion()
			q = (pg.inverse() * body._shoulder_turn[i] * pg * q).normalized()
		body.skeleton.set_bone_pose_rotation(i, q)
	body.skeleton.set_bone_pose_position(body._bone["Hips"], body._hips_rest - Vector3(0, p.get("_drop", 0.0), 0))


# --- the drawings --------------------------------------------------------------------------

static func _m(v: Vector3) -> Vector3:
	return Vector3(v.x, -v.y, -v.z)


## Her stance with changes: "L_UpperArm" / "R_UpperArm" one side (given as if left), "UpperArm" both.
static func _p(d := {}) -> Dictionary:
	var p := Clips.stance()
	var base := {"UpperArm": Vector3(0, 0, -52), "LowerArm": Vector3(0, -14, 0)}
	base.merge(d, true)
	for k in base:
		var v = base[k]
		if k in ["UpperArm", "LowerArm", "Hand", "UpperLeg", "LowerLeg", "Foot"]:
			p["Left" + k] = v
			p["Right" + k] = _m(v)
	for k in d:
		var v = d[k]
		if k.begins_with("L_"):
			p["Left" + k.substr(2)] = v
		elif k.begins_with("R_"):
			p["Right" + k.substr(2)] = _m(v)
		elif not k in ["UpperArm", "LowerArm", "Hand", "UpperLeg", "LowerLeg", "Foot"]:
			p[k] = v
	return p


func _shots() -> Dictionary:
	var out := {}
	var add := func(name: String, f: Dictionary, pose := {}, turn := 0.0, more := {}) -> void:
		var p := _p(pose)
		for side in ["Left", "Right"]:  # her thighs stay low: a raised knee pushes the skirt up
			var t: Vector3 = p.get(side + "UpperLeg", Vector3.ZERO)
			p[side + "UpperLeg"] = t.clamp(Vector3(-THIGH_UP, -10, -THIGH_OUT), Vector3(30, 10, THIGH_OUT))
		out[name] = {"pose": p, "face": f, "turn": turn}
		out[name].merge(more)
	# standing faces: one body, so they register pixel for pixel
	add.call("expressions/neutral", {})
	add.call("expressions/happy", {"happy": 1.0})
	add.call("expressions/surprised", {"surprised": 1.0})
	add.call("expressions/pout", {"angry": 0.7})
	add.call("expressions/warning", {"angry": 1.0})
	add.call("expressions/focused", {"angry": 0.35})
	add.call("expressions/thinking", {"sad": 0.25, "ou": 0.2})
	add.call("expressions/upset", {"sad": 1.0})
	add.call("expressions/sleepy", {"blink": 0.75})
	add.call("states/blink_half", {"blink": 0.55})
	add.call("states/blink_closed", {"blink": 1.0})
	add.call("states/mouth_open_1", {"aa": 0.3})
	add.call("states/mouth_open_2", {"aa": 0.6})
	add.call("states/mouth_open_3", {"aa": 1.0})
	for d in {"left": Vector2(-1, 0), "right": Vector2(1, 0), "up": Vector2(0, 1), "down": Vector2(0, -1),
			"up_left": Vector2(-.75, .75), "up_right": Vector2(.75, .75), "down_left": Vector2(-.75, -.75),
			"down_right": Vector2(.75, -.75)}.keys():
		var x := -1.0 if "left" in d else (1.0 if "right" in d else 0.0)
		var y := 1.0 if "up" in d else (-1.0 if "down" in d else 0.0)
		add.call("gaze/eyes_look_" + d, {}, {}, 0.0, {"look": Vector2(x, y) * (0.75 if x and y else 1.0)})
	# poses
	add.call("states/dizzy", {"blink": 1.0, "oh": 0.45}, {"Head": Vector3(4, 0, 7), "Spine": Vector3(0, 0, -4)})
	add.call("poses/idle_breath", {}, {"Spine": Vector3(-1.5, 0, 0), "UpperArm": Vector3(0, 0, -49)})
	add.call("poses/talk", {"aa": 0.7}, {"L_UpperArm": Vector3(-30, 0, -38), "L_LowerArm": Vector3(0, -48, 0), "Head": Vector3(0, 0, 3)})
	add.call("poses/wave", {"smile": 1.0}, {"R_UpperArm": Vector3(-30, 0, 0), "R_LowerArm": Vector3(-10, 0, 60), "R_Hand": Vector3.ZERO, "Head": Vector3(0, 0, 5)})
	add.call("poses/point", {"aa": 0.4}, {"L_UpperArm": Vector3(-20, -28, -6), "L_LowerArm": Vector3(0, -14, 0),
		"LeftIndexProximal": Vector3.ZERO, "LeftIndexIntermediate": Vector3.ZERO, "LeftIndexDistal": Vector3.ZERO,
		"R_UpperArm": Vector3(-20, 0, -48), "R_LowerArm": Vector3(0, -60, 0), "Head": Vector3(0, 8, 0)})
	add.call("poses/notice", {"surprised": 0.8}, {"UpperArm": Vector3(-34, 0, -32), "LowerArm": Vector3(0, -52, 0), "Spine": Vector3(-4, 0, 0), "Head": Vector3(-3, 0, -4)}, -10.0)
	add.call("poses/think", {"sad": 0.2}, {"R_UpperArm": Vector3(-48, -14, -50), "R_LowerArm": Vector3(0, -92, 0),
		"L_UpperArm": Vector3(-22, -40, -56), "L_LowerArm": Vector3(0, -80, 0), "Head": Vector3(-3, 0, 7)})
	add.call("poses/analyse", {"angry": 0.25}, {"UpperArm": Vector3(-42, -8, -48), "LowerArm": Vector3(0, -62, 0), "Head": Vector3(5, 0, 0)})
	add.call("poses/stretch", {"happy": 1.0}, {"UpperArm": Vector3(-12, 0, 32), "LowerArm": Vector3(0, 0, 16), "Spine": Vector3(-5, 0, 0), "Head": Vector3(-4, 0, 4)})
	add.call("poses/dance", {"happy": 1.0}, {"L_UpperArm": Vector3(-20, 0, 20), "L_LowerArm": Vector3(0, 0, 50), "R_UpperArm": Vector3(-10, 0, -30),
		"R_LowerArm": Vector3(0, -40, 0), "R_UpperLeg": Vector3(-20, 0, 0), "R_LowerLeg": Vector3(70, 0, 0), "Hips": Vector3(0, 0, 5), "Head": Vector3(0, 0, -8)})
	add.call("poses/held", {"surprised": 0.8}, {"UpperArm": Vector3(-30, 0, -8), "LowerArm": Vector3(-10, 0, 66), "L_UpperLeg": Vector3(-18, 0, 8),
		"R_UpperLeg": Vector3(10, 0, 8), "LowerLeg": Vector3(24, 0, 0), "Head": Vector3(4, 0, -5)}, -12.0)
	add.call("poses/fall", {"surprised": 1.0}, {"UpperArm": Vector3(-30, 0, 0), "LowerArm": Vector3(-10, 0, 64), "L_UpperLeg": Vector3(-34, 0, 16),
		"R_UpperLeg": Vector3(-6, 0, 18), "LowerLeg": Vector3(38, 0, 0), "Spine": Vector3(0, 0, 8), "Head": Vector3(-4, 0, 6)})
	add.call("poses/land_squash", {"blink": 1.0}, {"_drop": 0.01, "UpperLeg": Vector3(-34, 0, -1), "LowerLeg": Vector3(30, 0, 0), "Foot": Vector3(-20, 0, 0),
		"UpperArm": Vector3(-6, 0, -34), "Spine": Vector3(12, 0, 0), "Head": Vector3(2, 0, 0)})
	var sit := {"UpperLeg": Vector3(-36, 0, -2), "LowerLeg": Vector3(30, 0, 0), "UpperArm": Vector3(-6, 0, -46)}
	add.call("poses/sit", {}, sit)
	var kick := sit.duplicate()
	kick.merge({"L_LowerLeg": Vector3(2, 0, 0), "Head": Vector3(0, 0, 4)}, true)
	add.call("poses/sit_legs", {"smile": 0.6}, kick)
	var nap := sit.duplicate()
	nap.merge({"Head": Vector3(12, 0, 9), "Spine": Vector3(5, 0, 3), "UpperArm": Vector3(-34, -20, -58), "LowerArm": Vector3(0, -58, 0)}, true)
	add.call("poses/sleep", {"blink": 1.0}, nap)
	# the walk: eight frames toward the viewer's left, one head on all of them
	for i in 8:
		add.call("walk-cycle/frames/walk_%02d" % (i + 1), {}, _step(i / 8.0), -48.0)
	for w in [["walk_contact_left", 0], ["walk_pass_left", 2], ["walk_contact_right", 4], ["walk_pass_right", 6]]:
		out["poses/" + w[0]] = {"copy": "walk-cycle/frames/walk_%02d" % (w[1] + 1)}
	for i in 8:
		var a := i * TAU / 8.0
		var s := sin(a)
		add.call("dance-cycles/type-1-vibe/frames/dance_%02d" % (i + 1), {"blink": 1.0, "smile": 0.35}, {"Hips": Vector3(0, 0, 4 * s), "Spine": Vector3(0, 0, -6 * s),
			"Head": Vector3(3 * absf(s), 0, 10 * s), "UpperArm": Vector3(-24, -10, -44), "LowerArm": Vector3(0, -52 + 8 * s, 0)}, 0.0, {"phones": true})
		var up := 0.5 + 0.5 * s
		var dn := 0.5 - 0.5 * s
		add.call("dance-cycles/type-2-excited/frames/dance_%02d" % (i + 1), {"happy": 1.0}, {"Hips": Vector3(0, 0, 7 * s), "Spine": Vector3(0, 0, -5 * s), "Head": Vector3(0, 0, -7 * s),
			"L_UpperArm": Vector3(-30, 0, -34 + 34 * up), "L_LowerArm": Vector3(-10 * up, -64 * dn, 74 * up), "R_UpperArm": Vector3(-30, 0, -34 + 34 * dn), "R_LowerArm": Vector3(-10 * dn, -64 * up, 74 * dn),
			"L_UpperLeg": Vector3(-26 * up, 0, 0), "L_LowerLeg": Vector3(56 * up, 0, 0), "R_UpperLeg": Vector3(-26 * dn, 0, 0), "R_LowerLeg": Vector3(56 * dn, 0, 0)}, 0.0, {"phones": true})
	return out


## One walking step, t 0..1: left foot forward at 0, right foot forward at 0.5.
static func _step(t: float) -> Dictionary:
	var c := cos(t * TAU)
	var lift_r := maxf(0.0, sin(t * TAU))      # the right leg swings through in the first half
	var lift_l := maxf(0.0, -sin(t * TAU))
	return {"L_UpperLeg": Vector3(-30 * c - 16 * lift_l, 0, 0), "R_UpperLeg": Vector3(30 * c - 16 * lift_r, 0, 0),
		"L_LowerLeg": Vector3(8 + 54 * lift_l, 0, 0), "R_LowerLeg": Vector3(8 + 54 * lift_r, 0, 0),
		"L_UpperArm": Vector3(26 * c, 0, -58), "R_UpperArm": Vector3(-26 * c, 0, -58), "LowerArm": Vector3(0, -24, 0),
		"Head": Vector3(0, 22, 0)}
