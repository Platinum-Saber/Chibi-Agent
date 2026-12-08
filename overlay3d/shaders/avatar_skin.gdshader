// Ported from Game Asset Analysis (godot/studio_render/skin_lut.gdshader) for the avatars; avatar_shading.gd sets it.
// Skin with the game's pre-integrated LUT (Pinkcore/Heros/Skin, docs/problems-and-solutions.md P-33).
// direct = C * LUT(u = N.L*0.5+0.5, v = curvature*lut_curve) * (albedo + fresnel translucency) + GGX spec.
// N.L for the LUT uses the bump normal only; spec and fresnel use bump + pore detail, as in the game.
// Curvature (MGAC.a) rides in the ORM map's alpha (gaa/studio.py Textures.orm).
shader_type spatial;
render_mode cull_back;

uniform sampler2D albedo_tex : source_color, filter_linear_mipmap_anisotropic, repeat_enable;
uniform vec3 tint = vec3(1.0);
uniform sampler2D normal_tex : hint_normal, filter_linear_mipmap_anisotropic, repeat_enable;
uniform float normal_scale = 1.0;
uniform sampler2D orm_tex : hint_default_white, filter_linear_mipmap, repeat_enable;
uniform sampler2D detail_tex : hint_normal, filter_linear_mipmap_anisotropic, repeat_enable;
uniform vec2 detail_scale = vec2(1.0);
uniform float detail_strength = 0.4;
uniform bool has_detail = false;
uniform sampler2D lut_tex : filter_linear, repeat_disable;  // linear data, clamped
uniform float lut_curve = 1.0;
uniform vec3 translucent = vec3(0.66, 0.0, 0.0);
uniform float trans_power = 1.0;
uniform float trans_curve = 1.0;

varying float curv;
varying vec3 base_n;

void fragment() {
	ALBEDO = texture(albedo_tex, UV).rgb * tint;
	vec4 orm = texture(orm_tex, UV);
	AO = orm.r;
	AO_LIGHT_AFFECT = 0.0;  // the game applies occlusion to ambient light only
	ROUGHNESS = orm.g;
	METALLIC = orm.b;
	curv = orm.a;
	vec3 n = texture(normal_tex, UV).xyz * 2.0 - 1.0;
	n.xy *= normal_scale;
	base_n = normalize(TANGENT * n.x + BINORMAL * n.y + NORMAL * n.z);
	if (has_detail) {
		vec3 d = texture(detail_tex, UV * detail_scale).xyz * 2.0 - 1.0;
		d.xy *= detail_strength;
		n = normalize(vec3(n.xy + d.xy, n.z * d.z));
	}
	NORMAL_MAP = n * 0.5 + 0.5;
}

void light() {
	vec3 c = LIGHT_COLOR * ATTENUATION / PI;  // Godot's LIGHT_COLOR carries a PI factor
	float nl_b = dot(base_n, LIGHT);
	vec3 lut = texture(lut_tex, vec2(nl_b * 0.5 + 0.5, curv * lut_curve)).rgb;
	float omv = 1.0 - clamp(dot(NORMAL, VIEW), 0.0, 1.0);
	float fres = omv <= 0.0 ? 0.04 : pow(omv, trans_power) * 0.96 + 0.04;
	vec3 trans = fres * translucent * (curv * trans_curve);
	DIFFUSE_LIGHT += c * lut;              // Godot multiplies by albedo afterwards
	SPECULAR_LIGHT += c * lut * trans;     // translucency is not scaled by albedo
	// GGX (URP-like) on the detailed normal
	float nl = clamp(dot(NORMAL, LIGHT), 0.0, 1.0);
	vec3 h = normalize(LIGHT + VIEW);
	float nh = clamp(dot(NORMAL, h), 0.0, 1.0);
	float lh = clamp(dot(LIGHT, h), 0.0, 1.0);
	float r = max(ROUGHNESS * ROUGHNESS, 0.0078125);
	float r2 = r * r;
	float dd = nh * nh * (r2 - 1.0) + 1.00001;
	float spec = r2 / (dd * dd * max(0.1, lh * lh) * (r * 4.0 + 2.0));
	vec3 f0 = mix(vec3(0.04), ALBEDO, METALLIC);
	SPECULAR_LIGHT += LIGHT_COLOR * ATTENUATION / PI * spec * f0 * nl;
}
