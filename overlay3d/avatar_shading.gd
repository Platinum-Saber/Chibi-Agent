extends RefCounted
## GAA's skin and hair shaders for the avatars (ported from Game Asset Analysis, godot/studio_render).
## A VRM holds plain PBR, so the avatar's skin and hair materials come back flat. import_avatars.ps1
## writes models/avatars/<id>.shading.json: the persona's studio.json entries for its skin (pre-integrated
## LUT, curvature in the ORM alpha, fresnel translucency, pore detail) and hair (Kajiya-Kay dual lobe)
## materials, keyed by material name. Each matching surface becomes a ShaderMaterial that reuses the
## textures the VRM import made and loads the shared LUT / shift / detail maps from models/avatars/tex/.
## Parameters convert as GAA's render.gd _material does. No sidecar: nothing changes.

const SKIN := preload("res://shaders/avatar_skin.gdshader")
const HAIR := preload("res://shaders/avatar_hair.gdshader")
const DIR := "res://models/avatars/"

var _tex := {}


static func apply(model: Node3D, avatar: String) -> int:
	var path := DIR + avatar + ".shading.json"
	if not FileAccess.file_exists(path):
		return 0
	var defs = JSON.parse_string(FileAccess.get_file_as_string(path))
	if not defs is Dictionary or defs.is_empty():
		return 0
	var me = new()
	var done := {}  # imported material -> its ShaderMaterial (surfaces share materials)
	var n := 0
	for mesh in model.find_children("*", "MeshInstance3D", true, false):
		for s in mesh.mesh.get_surface_count():
			var mat := mesh.mesh.surface_get_material(s) as BaseMaterial3D
			if mat == null:
				continue
			if not done.has(mat):
				var key := _key(mat.resource_name)
				done[mat] = me._material(defs[key], mat) if defs.has(key) else null
			if done[mat] != null:
				mesh.set_surface_override_material(s, done[mat])
				n += 1
	print("RAPHAEL3D GAA shading: %d surfaces (%s)" % [n, avatar])
	return n


static func _key(name: String) -> String:  # Blender's ".001" duplicates share the persona's material
	var m := RegEx.create_from_string("\\.[0-9]{3}$").search(name)
	return name.substr(0, m.get_start()) if m else name


func _material(def: Dictionary, mat: BaseMaterial3D) -> Material:
	var color: Array = def.get("color", [1, 1, 1])
	var tint := Vector3(color[0], color[1], color[2])
	var orm: Texture2D = mat.roughness_texture if mat.roughness_texture else mat.ao_texture
	var sl = def.get("skinLut")
	if def.get("recipe") == "skin" and sl is Dictionary and sl.get("lutMap") != null and orm != null:
		var m := ShaderMaterial.new()
		m.shader = SKIN
		m.resource_name = mat.resource_name + " (GAA skin)"
		m.set_shader_parameter("albedo_tex", mat.albedo_texture)
		m.set_shader_parameter("tint", tint)
		m.set_shader_parameter("normal_tex", mat.normal_texture)
		m.set_shader_parameter("normal_scale", float(def.get("normalScale", 1.0)))
		m.set_shader_parameter("orm_tex", orm)
		var det := _texture(def.get("detailNormalMap"))
		m.set_shader_parameter("detail_tex", det)
		m.set_shader_parameter("has_detail", det != null)
		var ds: Array = def.get("detailScale", [1, 1])
		m.set_shader_parameter("detail_scale", Vector2(ds[0], ds[1]))
		m.set_shader_parameter("detail_strength", float(def.get("detailStrength", 0.4)))
		m.set_shader_parameter("lut_tex", _texture(sl.lutMap, false))
		m.set_shader_parameter("lut_curve", float(sl.get("lutCurve", 1.0)))
		m.set_shader_parameter("translucent", _linear(def.get("translucent", [0.66, 0.0, 0.0])))
		m.set_shader_parameter("trans_power", float(sl.get("translucentPower", 1.0)))
		m.set_shader_parameter("trans_curve", float(sl.get("translucentCurve", 1.0)))
		return m
	var kk = def.get("kajiya")
	if def.get("recipe") == "hair" and kk is Dictionary:
		var m := ShaderMaterial.new()
		m.shader = HAIR
		m.resource_name = mat.resource_name + " (GAA hair)"
		m.set_shader_parameter("albedo_tex", mat.albedo_texture)
		m.set_shader_parameter("tint", tint)
		m.set_shader_parameter("alpha_cut", float(def.get("alphaTest", 0.5)))
		m.set_shader_parameter("normal_tex", mat.normal_texture)
		m.set_shader_parameter("has_normal", mat.normal_texture != null)
		m.set_shader_parameter("normal_scale", float(def.get("normalScale", 1.0)))
		m.set_shader_parameter("orm_tex", orm)
		var st := _texture(kk.get("shiftMap"))
		m.set_shader_parameter("shift_tex", st)
		m.set_shader_parameter("has_shift", st != null)
		var ps := float(kk.get("primaryShrink", 10.0))
		var ss := float(kk.get("secondaryShrink", 10.0))
		m.set_shader_parameter("kk_p", Vector3(float(kk.get("primaryShift", 0.0)), float(kk.get("primaryNoise", 0.0)), ps * ps))
		m.set_shader_parameter("kk_s", Vector3(float(kk.get("secondaryShift", 0.0)), float(kk.get("secondaryNoise", 0.0)), ss * ss))
		m.set_shader_parameter("kk_pc", _linear(kk.get("primaryColor", [1, 1, 1])))
		m.set_shader_parameter("kk_sc", _linear(kk.get("secondaryColor", [1, 1, 1])))
		return m
	return null


## The shared maps are plain files beside the VRMs (not imported resources): load them as GAA does.
## LUTs stay single-level: mips would blur rows of the lookup together.
func _texture(rel, mipmaps := true) -> Texture2D:
	if rel == null or str(rel) == "":
		return null
	var path := ProjectSettings.globalize_path(DIR + str(rel))
	if _tex.has(path):
		return _tex[path]
	var img := Image.load_from_file(path)
	if img == null:
		push_warning("GAA shading: missing texture " + path)
		return null
	if mipmaps:
		img.generate_mipmaps()
	var t := ImageTexture.create_from_image(img)
	_tex[path] = t
	return t


static func _linear(c: Array) -> Vector3:  # Unity colours are sRGB
	var k := Color(float(c[0]), float(c[1]), float(c[2])).srgb_to_linear()
	return Vector3(k.r, k.g, k.b)
