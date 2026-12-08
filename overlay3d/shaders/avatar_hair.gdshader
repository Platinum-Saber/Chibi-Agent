// Ported from Game Asset Analysis (godot/studio_render/hair.gdshader) for the avatars; avatar_shading.gd sets it.
// Hair with the game's Kajiya-Kay dual lobe (Pinkcore/Heros/KajiyaKayHair, docs/problems-and-solutions.md P-33).
// strand B = bitangent; Bi = normalize(B + N * (noise*strength + shift)); lobe = smoothstep((Bi.H+1)/2) * sin^e,
// e = shrink^2; spec tint = (1 - 0.954*albedo)*0.5; diffuse = 0.954*albedo*mix(N.L, 1-|B.L|, 0.33).
// Not ported: the game's ambient lobe (L = V) — Godot's ambient light stays diffuse only (SPECULAR = 0).
shader_type spatial;
render_mode cull_disabled;

uniform sampler2D albedo_tex : source_color, filter_linear_mipmap_anisotropic, repeat_enable;
uniform vec3 tint = vec3(1.0);
uniform float alpha_cut = 0.5;
uniform sampler2D normal_tex : hint_normal, filter_linear_mipmap_anisotropic, repeat_enable;
uniform float normal_scale = 1.0;
uniform bool has_normal = false;
uniform sampler2D orm_tex : hint_default_white, filter_linear_mipmap, repeat_enable;
uniform sampler2D shift_tex : filter_linear_mipmap, repeat_enable;
uniform bool has_shift = false;
uniform vec3 kk_p = vec3(0.02, 0.0, 225.0);   // shift, noise strength, exponent
uniform vec3 kk_s = vec3(-0.06, 0.0, 166.0);
uniform vec3 kk_pc = vec3(1.0);
uniform vec3 kk_sc = vec3(1.0);

varying vec3 strand;
varying float noise;

float kk_lobe(vec3 b, vec3 h, float e) {
	float bh = dot(b, h);
	float s = max(sqrt(max(1.0 - bh * bh, 0.0)), 1e-4);
	float g = clamp((bh + 1.0) * 0.5, 0.0, 1.0);
	return g * g * (3.0 - 2.0 * g) * pow(s, e);
}

void fragment() {
	vec4 a = texture(albedo_tex, UV);
	ALBEDO = a.rgb * tint;
	ALPHA = a.a;
	ALPHA_SCISSOR_THRESHOLD = alpha_cut;
	ALPHA_ANTIALIASING_EDGE = alpha_cut;
	ALPHA_TEXTURE_COORDINATE = UV * vec2(textureSize(albedo_tex, 0));
	AO = texture(orm_tex, UV).r;
	AO_LIGHT_AFFECT = 0.0;
	ROUGHNESS = 1.0;
	METALLIC = 0.0;
	SPECULAR = 0.0;
	if (has_normal) {
		vec3 n = texture(normal_tex, UV).xyz * 2.0 - 1.0;
		n.xy *= normal_scale;
		NORMAL_MAP = n * 0.5 + 0.5;
	}
	// Unity's bitangent cross(N, T) * w; glTF flips V, so Godot's binormal points the other way (as in the viewer)
	strand = -normalize(BINORMAL);
	noise = has_shift ? texture(shift_tex, UV).r : 0.5;
}

void light() {
	vec3 c = LIGHT_COLOR * ATTENUATION / PI;
	vec3 h = normalize(LIGHT + VIEW);
	float n = noise - 0.5;
	vec3 b1 = normalize(strand + NORMAL * (n * kk_p.y + kk_p.x));
	vec3 b2 = normalize(strand + NORMAL * (n * kk_s.y + kk_s.x));
	vec3 spec = (1.0 - ALBEDO * 0.954) * 0.5 * (kk_lobe(b1, h, kk_p.z) * kk_pc + kk_lobe(b2, h, kk_s.z) * kk_sc);
	float nl = clamp(dot(NORMAL, LIGHT), 0.0, 1.0);
	float wrap = mix(nl, 1.0 - abs(dot(strand, LIGHT)), 0.33);
	DIFFUSE_LIGHT += c * 0.954 * wrap;
	SPECULAR_LIGHT += c * nl * spec;
}
