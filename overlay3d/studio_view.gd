extends Node
## Raphael Studio's 3D viewport (`--studio-preview`, plan B step 6): a perspective camera orbiting her
## like Blender's or Splat to Model's viewer (three.js OrbitControls), a floor grid and an axis gizmo.
## The studio embeds this window in its Character viewport; the mouse lands here:
##   left or middle drag: orbit    right drag: pan    wheel: zoom    double-click: frame her
## The studio still sends frames (her clip, expression and Turn) and `view` messages (wireframe,
## MSAA, grid, frame).

const FOV := 48.0  # degrees, as Splat to Model's viewer
const ORBIT_DEG_PER_PX := 0.4
const ZOOM_STEP := 0.9  # per wheel notch
const PITCH_LIMIT := 89.0
const GRID_SIZE := 8.0  # metres, as Splat to Model's GridHelper(8, 32)
const GRID_DIVISIONS := 32
const GRID_CENTRE := Color8(0x73, 0x8d, 0xa2)
const GRID_LINE := Color8(0x34, 0x49, 0x5b)

var eye: Camera3D
var box: SubViewportContainer
var height_m := 1.5
var target := Vector3.ZERO
var yaw := 25.0  # degrees about Y; 0 looks at her front
var pitch := 8.0  # degrees above the horizon
var dist := 3.0
var _drag := 0  # the button orbiting (left/middle) or panning (right), 0 when none
var _moved := false  # the mouse moved the camera: a resize no longer reframes her
var _framed_for := Vector2.ZERO  # the view size she was last framed for
var _grid: MeshInstance3D
var _gizmo: Control


func setup(e: Camera3D, b: SubViewportContainer, h: float) -> void:
	eye = e
	box = b
	height_m = h
	eye.projection = Camera3D.PROJECTION_PERSPECTIVE
	eye.fov = FOV
	eye.near = 0.01
	eye.far = 200.0
	box.set_anchors_preset(Control.PRESET_FULL_RECT)
	box.position = Vector2.ZERO
	_grid = _make_grid()
	get_parent().add_child(_grid)
	_gizmo = Gizmo.new()
	_gizmo.view = self
	var layer := CanvasLayer.new()
	layer.layer = 2
	layer.add_child(_gizmo)
	add_child(layer)
	frame_her()


## Her whole height in view, from a little to her right and above (the Splat viewer frames from
## (1, 0.85, 1.3); a figure reads better nearer the front).
func frame_her() -> void:
	target = Vector3(0, height_m * 0.5, 0)
	yaw = 25.0
	pitch = 8.0
	var size := get_viewport().get_visible_rect().size
	var aspect := maxf(size.x / maxf(size.y, 1.0), 0.1)
	var half_v := deg_to_rad(FOV) / 2.0
	var half_h := atan(tan(half_v) * aspect)
	var r := height_m * 0.62  # half her height plus room for hair, arms and the grid around her feet
	dist = r / sin(minf(half_v, half_h))


func set_grid(on: bool) -> void:
	_grid.visible = on


func update() -> void:
	var view := get_viewport().get_visible_rect().size
	if box.size != view:
		box.size = view
	# framed at setup the window had no size yet: frame her for the real one (until the mouse takes over)
	if not _moved and view != _framed_for and view.x > 1.0 and view.y > 1.0:
		frame_her()
		_framed_for = view
	var b := Basis.from_euler(Vector3(deg_to_rad(-pitch), deg_to_rad(yaw), 0))
	eye.position = target + b * Vector3(0, 0, dist)
	eye.look_at(target, Vector3.UP)
	_gizmo.queue_redraw()


func handle(event: InputEvent) -> void:
	if event is InputEventMouseButton:
		match event.button_index:
			MOUSE_BUTTON_LEFT, MOUSE_BUTTON_MIDDLE, MOUSE_BUTTON_RIGHT:
				if event.pressed:
					if event.double_click and event.button_index == MOUSE_BUTTON_LEFT:
						frame_her()
						_moved = false
					_drag = event.button_index
				elif event.button_index == _drag:
					_drag = 0
			MOUSE_BUTTON_WHEEL_UP:
				if event.pressed:
					dist = maxf(dist * ZOOM_STEP, 0.2)
					_moved = true
			MOUSE_BUTTON_WHEEL_DOWN:
				if event.pressed:
					dist = minf(dist / ZOOM_STEP, 40.0)
					_moved = true
	elif event is InputEventMouseMotion and _drag != 0:
		var d: Vector2 = event.relative
		_moved = true
		if _drag == MOUSE_BUTTON_RIGHT:
			# pan: move the target in the view plane, a pixel matching a pixel at the target's depth
			var per_px := 2.0 * dist * tan(deg_to_rad(FOV) / 2.0) / maxf(box.size.y, 1.0)
			target += (-eye.global_basis.x * d.x + eye.global_basis.y * d.y) * per_px
		else:
			yaw -= d.x * ORBIT_DEG_PER_PX
			pitch = clampf(pitch + d.y * ORBIT_DEG_PER_PX, -PITCH_LIMIT, PITCH_LIMIT)


func _make_grid() -> MeshInstance3D:
	var m := ImmediateMesh.new()
	m.surface_begin(Mesh.PRIMITIVE_LINES)
	var half := GRID_SIZE / 2.0
	var step := GRID_SIZE / GRID_DIVISIONS
	for i in GRID_DIVISIONS + 1:
		var k := -half + i * step
		var c := GRID_CENTRE if is_zero_approx(k) else GRID_LINE
		for seg in [[Vector3(k, 0, -half), Vector3(k, 0, half)], [Vector3(-half, 0, k), Vector3(half, 0, k)]]:
			m.surface_set_color(c)
			m.surface_add_vertex(seg[0])
			m.surface_set_color(c)
			m.surface_add_vertex(seg[1])
	m.surface_end()
	var mat := StandardMaterial3D.new()
	mat.shading_mode = BaseMaterial3D.SHADING_MODE_UNSHADED
	mat.vertex_color_use_as_albedo = true
	var g := MeshInstance3D.new()
	g.name = "StudioGrid"
	g.mesh = m
	g.material_override = mat
	g.cast_shadow = GeometryInstance3D.SHADOW_CASTING_SETTING_OFF
	return g


## The axis gizmo in the top-right corner, as Splat to Model's: each axis a dot 36 px from the
## centre in the camera's view, positive ones filled and lettered, negative ones as rings, far ones
## drawn first.
class Gizmo extends Control:
	const COLOURS := {"x": Color8(0xe8, 0x4a, 0x5f), "y": Color8(0x8c, 0xc1, 0x3a), "z": Color8(0x3a, 0x8f, 0xe8)}
	const AXES := {"x": Vector3.RIGHT, "y": Vector3.UP, "z": Vector3.BACK}
	var view: Node

	func _ready() -> void:
		mouse_filter = Control.MOUSE_FILTER_IGNORE
		set_anchors_preset(Control.PRESET_FULL_RECT)

	func _draw() -> void:
		if view == null or view.eye == null:
			return
		var inv: Basis = view.eye.global_basis.inverse()
		var c := Vector2(get_viewport_rect().size.x - 64.0, 64.0)
		var dots := []
		for a in AXES:
			for s in [1, -1]:
				var d: Vector3 = inv * (AXES[a] * s)
				dots.append({"a": a, "s": s, "p": c + Vector2(d.x, -d.y) * 36.0, "z": d.z})
		dots.sort_custom(func(p, q): return p["z"] < q["z"])
		var font := ThemeDB.fallback_font
		for d in dots:
			var col: Color = COLOURS[d["a"]]
			if d["s"] > 0:
				draw_line(c, d["p"], col, 2.0, true)
				draw_circle(d["p"], 11.0, col)
				draw_string(font, d["p"] + Vector2(-4.5, 5.0), d["a"].to_upper(), HORIZONTAL_ALIGNMENT_LEFT, -1, 13, Color.WHITE)
			else:
				draw_arc(d["p"], 10.0, 0.0, TAU, 24, col.darkened(0.2), 1.5, true)
