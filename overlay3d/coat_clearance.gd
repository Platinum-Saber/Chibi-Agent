extends RefCounted
## Post-animation arm clearance. Distances and transforms are skeleton-local, in metres.
## Convex coat volumes and spherical hand/forearm probes are fitted once, then followed.
var enabled := true
var smoothing_speed := 24.0
var release_speed := 9.0
var max_offset := 0.16
var skeleton: Skeleton3D
var volumes: Array[Dictionary] = []
var arms: Array[Dictionary] = []
var diagnostics := {}
var _nodes: Node3D
var _scale := 1.0
var _ready := false

func setup(sk: Skeleton3D, model: Node3D) -> bool:
	skeleton = sk
	for side in ["Left", "Right"]:
		for suffix in ["UpperArm", "LowerArm", "Hand", "MiddleProximal"]:
			if sk.find_bone(side + suffix) < 0:
				return false
	for name in ["Hips", "Spine", "Chest"]:  # UpperChest is optional (the short-sleeved rig has none)
		if sk.find_bone(name)<0:return false
	var shoulder := sk.get_bone_global_rest(sk.find_bone("LeftUpperArm")).origin
	var elbow := sk.get_bone_global_rest(sk.find_bone("LeftLowerArm")).origin
	_scale = shoulder.distance_to(elbow) / 0.1765752
	if _scale<0.01 or not is_finite(_scale):return false
	var points: Array[Vector3] = []
	# Pants count only above this height (the upper thighs her resting hands hang beside):
	# lower down the legs swing away from the Hips-following volume.
	var leg_floor := -INF
	if sk.find_bone("LeftLowerLeg") >= 0 and sk.find_bone("LeftUpperLeg") >= 0:
		leg_floor = lerpf(sk.get_bone_global_rest(sk.find_bone("LeftLowerLeg")).origin.y,
			sk.get_bone_global_rest(sk.find_bone("LeftUpperLeg")).origin.y, 0.3)
	for item in model.find_children("*", "MeshInstance3D", true, false):
		var mesh := item as MeshInstance3D
		for surface in mesh.mesh.get_surface_count():
			var mat := mesh.mesh.surface_get_material(surface)
			if mat == null:
				continue
			var kind := _cloth_kind(mat.resource_name)
			if kind == "":
				continue
			var arrays := mesh.mesh.surface_get_arrays(surface)
			var vertices: PackedVector3Array = arrays[Mesh.ARRAY_VERTEX]
			var binds: PackedInt32Array = arrays[Mesh.ARRAY_BONES]
			var weights: PackedFloat32Array = arrays[Mesh.ARRAY_WEIGHTS]
			var stride := weights.size() / vertices.size()
			var transform := _relative(mesh, sk)
			for vi in vertices.size():
				var arm_weight := 0.0
				for k in stride:
					var bone := _bind_bone(mesh.skin, binds[vi*stride+k])
					if bone >= 0:
						var bn := String(sk.get_bone_name(bone))
						if "Arm" in bn or "Hand" in bn or "Shoulder" in bn:
							arm_weight += weights[vi*stride+k]
				var p := transform * vertices[vi]
				if arm_weight < 0.35 and absf(p.x) < 0.26 * _scale and (kind == "top" or p.y >= leg_floor):
					points.append(p)
	if points.size() < 30:
		return false
	var low := INF
	for p in points: low = minf(low, p.y)
	var top := shoulder.y - 0.025 * _scale
	var rings: Array[Dictionary] = []
	for ri in 21:
		var y := lerpf(low, top, ri / 20.0)
		var near := points.duplicate()
		near.sort_custom(func(a: Vector3,b: Vector3) -> bool: return absf(a.y-y) < absf(b.y-y))
		var mn := Vector3(INF, y, INF)
		var mx := Vector3(-INF, y, -INF)
		for j in mini(36, near.size()):
			var p: Vector3 = near[j]
			mn.x=minf(mn.x,p.x);mn.z=minf(mn.z,p.z)
			mx.x=maxf(mx.x,p.x);mx.z=maxf(mx.z,p.z)
		rings.append({"y":y,"x":(mn.x+mx.x)*0.5,"z":(mn.z+mx.z)*0.5,
			"rx":maxf((mx.x-mn.x)*0.5,0.04*_scale)+0.003*_scale,
			"rz":maxf((mx.z-mn.z)*0.5,0.035*_scale)+0.003*_scale})
	_nodes=Node3D.new();_nodes.name="CoatArmClearance";sk.add_child(_nodes)
	var spine_y := sk.get_bone_global_rest(sk.find_bone("Spine")).origin.y
	var chest_y := sk.get_bone_global_rest(sk.find_bone("Chest")).origin.y
	var bands := [["Hips", low, spine_y+0.015*_scale], ["Spine", spine_y-0.015*_scale,chest_y+0.015*_scale], ["UpperChest" if sk.find_bone("UpperChest")>=0 else "Chest",chest_y-0.015*_scale,top]]
	for band in bands:
		var index := sk.find_bone(band[0])
		if index < 0:continue
		var subset: Array[Dictionary] = []
		subset.append(_ring(rings,band[1]))
		for ring in rings:
			if ring.y > band[1] and ring.y < band[2]:subset.append(ring)
		subset.append(_ring(rings,band[2]))
		var shape := ConvexPolygonShape3D.new()
		var vertices := PackedVector3Array()
		for ring in subset:
			for i in 24:
				var angle := TAU*i/24.0
				vertices.append(Vector3(ring.x+ring.rx*signf(cos(angle))*sqrt(absf(cos(angle))),ring.y,ring.z+ring.rz*signf(sin(angle))*sqrt(absf(sin(angle)))))
		shape.points=vertices
		var area := Area3D.new();area.name="Coat_"+String(band[0]);area.collision_layer=1<<19;area.collision_mask=0;area.monitoring=false;area.monitorable=false
		var collision := CollisionShape3D.new();collision.shape=shape;area.add_child(collision);_nodes.add_child(area)
		volumes.append({"bone":index,"rest_inverse":sk.get_bone_global_rest(index).affine_inverse(),"rings":subset,"node":area})
	for side in ["Left","Right"]:
		var arm := {"side":side,"upper":sk.find_bone(side+"UpperArm"),"lower":sk.find_bone(side+"LowerArm"),"hand":sk.find_bone(side+"Hand"),"offset":Vector3.ZERO,"pole_offset":Vector3.ZERO,"probes":[]}
		for t in [0.35,0.65,0.9]:arm.probes.append({"type":"forearm","t":t,"radius":0.014*_scale})
		arm.probes.append({"type":"bone","bone":arm.hand,"radius":0.018*_scale})
		arm.probes.append({"type":"palm","bone":sk.find_bone(side+"MiddleProximal"),"radius":0.022*_scale})
		for finger in ["Thumb","Index","Middle","Ring","Little"]:
			for joint in ["Proximal","Intermediate","Distal"]:
				var finger_bone := sk.find_bone(side+finger+joint)
				if finger_bone>=0:arm.probes.append({"type":"bone","bone":finger_bone,"radius":0.009*_scale})
			var suffix := "Distal"
			var bone := sk.find_bone(side+finger+suffix)
			var parent := sk.get_bone_parent(bone) if bone>=0 else -1
			if bone>=0:arm.probes.append({"type":"tip","bone":bone,"parent":parent,"radius":0.009*_scale})
		var bones:={arm.lower:true,arm.hand:true}
		for probe in arm.probes:
			if probe.has("bone"):bones[probe.bone]=true
			if probe.get("parent",-1)>=0:bones[probe.parent]=true
		arm["bones"]=bones.keys()
		for probe in arm.probes:
			var area := Area3D.new();area.name=side+"Probe";area.collision_layer=0;area.collision_mask=1<<19;area.monitoring=false;area.monitorable=false
			var collision:=CollisionShape3D.new();var sphere:=SphereShape3D.new();sphere.radius=probe.radius;collision.shape=sphere;area.add_child(collision);_nodes.add_child(area);probe["node"]=area
		arms.append(arm)
	_ready=true
	_update_volumes()
	_setup_native()
	diagnostics={"fitted_vertices":points.size(),"coat_rings":rings,"volume_count":volumes.size(),"probe_count":arms[0].probes.size()*2}
	return true

## The Rust query (overlay3d/native, CoatQuery) when its extension is loaded: the same math as
## _request/_push/_probe_position. parity: also run the GDScript query and track the largest
## difference (main.gd --coat-parity prints it).
var _native: RefCounted = null
var parity := false
var parity_max := 0.0
const KINDS := {"forearm": 0, "bone": 1, "palm": 2, "tip": 3}

## Which clothing a material is: "top" (the VRoid coat, or the short-sleeved model's shirt),
## "legs" (the short-sleeved model's baggy pants), else "".
static func _cloth_kind(material_name: String) -> String:
	if "Tops_01_CLOTH_01" in material_name or material_name.ends_with(".Shirt"):
		return "top"
	if material_name.ends_with(".Pants"):
		return "legs"
	return ""

func _setup_native() -> void:
	if not ClassDB.class_exists(&"CoatQuery"):
		return
	_native = ClassDB.instantiate(&"CoatQuery")
	_native.set_scale(_scale)
	for volume in volumes:
		_native.add_volume(volume.ys, volume.xs, volume.zs, volume.rxs, volume.rzs)
	for arm in arms:
		var slot:={}
		for i in arm.bones.size():slot[arm.bones[i]]=i
		var kinds:=PackedInt32Array();var bones:=PackedInt32Array();var parents:=PackedInt32Array()
		var ts:=PackedFloat32Array();var radii:=PackedFloat32Array()
		for probe in arm.probes:
			kinds.append(KINDS[probe.type]);bones.append(slot.get(probe.get("bone",-1),0))
			parents.append(slot.get(probe.get("parent",-1),-1));ts.append(probe.get("t",1.0));radii.append(probe.radius)
		arm["native"]=_native.add_arm(slot[arm.lower],slot[arm.hand],arm.side=="Left",kinds,bones,parents,ts,radii)
	_native_transforms()

func _native_transforms() -> void:
	var transforms: Array[Transform3D] = []
	for volume in volumes:transforms.append(volume.transform)
	_native.set_transforms(transforms)

func _relative(node: Node3D, sk: Skeleton3D) -> Transform3D:
	# setup also runs before the model enters the SceneTree.
	var a:=Transform3D.IDENTITY;var n:Node=node
	while n!=null:
		if n is Node3D:a=(n as Node3D).transform*a
		n=n.get_parent()
	var b:=Transform3D.IDENTITY;n=sk
	while n!=null:
		if n is Node3D:b=(n as Node3D).transform*b
		n=n.get_parent()
	return b.affine_inverse()*a

func _bind_bone(skin: Skin, index: int) -> int:
	if skin==null or index<0 or index>=skin.get_bind_count():return -1
	var bn:=skin.get_bind_name(index)
	return skeleton.find_bone(bn) if bn!=&"" else skin.get_bind_bone(index)

func _ring(rings: Array[Dictionary], y: float) -> Dictionary:
	if y<=rings[0].y:return rings[0].duplicate()
	for i in range(1,rings.size()):
		if y<=rings[i].y:
			var a:Dictionary=rings[i-1];var b:Dictionary=rings[i];var t:=inverse_lerp(a.y,b.y,y);var out:Dictionary={}
			for key in ["y","x","z","rx","rz"]:out[key]=lerpf(a[key],b[key],t)
			return out
	return rings[-1].duplicate()

## The Area3D volumes and probes are for looking at in the editor; moving ~50 of them every frame
## cost physics updates for nothing, so they follow only while this is on.
var debug_nodes := false

func _update_volumes() -> void:
	for volume in volumes:
		volume["transform"]=skeleton.get_bone_global_pose(volume.bone)*volume.rest_inverse
		volume["inverse"]=volume.transform.affine_inverse()
		if debug_nodes:volume.node.transform=volume.transform
		if not volume.has("ys"):_pack_rings(volume)
	if _native != null:_native_transforms()

## The rings as packed arrays, so a query interpolates without building dictionaries (2026-11-08:
## the dictionary version was most of coat clearance's ~2.8 ms per frame).
func _pack_rings(volume: Dictionary) -> void:
	var ys:=PackedFloat32Array();var xs:=PackedFloat32Array();var zs:=PackedFloat32Array()
	var rxs:=PackedFloat32Array();var rzs:=PackedFloat32Array()
	for ring in volume.rings:
		ys.append(ring.y);xs.append(ring.x);zs.append(ring.z);rxs.append(ring.rx);rzs.append(ring.rz)
	volume["ys"]=ys;volume["xs"]=xs;volume["zs"]=zs;volume["rxs"]=rxs;volume["rzs"]=rzs

## _ring(volume.rings, y) as (x, z, rx, rz).
func _ring_at(volume: Dictionary, y: float) -> Vector4:
	var ys:PackedFloat32Array=volume.ys;var xs:PackedFloat32Array=volume.xs;var zs:PackedFloat32Array=volume.zs
	var rxs:PackedFloat32Array=volume.rxs;var rzs:PackedFloat32Array=volume.rzs
	var last:=ys.size()-1
	if y<=ys[0]:return Vector4(xs[0],zs[0],rxs[0],rzs[0])
	for i in range(1,ys.size()):
		if y<=ys[i]:
			var t:=inverse_lerp(ys[i-1],ys[i],y)
			return Vector4(lerpf(xs[i-1],xs[i],t),lerpf(zs[i-1],zs[i],t),lerpf(rxs[i-1],rxs[i],t),lerpf(rzs[i-1],rzs[i],t))
	return Vector4(xs[last],zs[last],rxs[last],rzs[last])

## Each bone's skeleton-space origin a request needs, read once per request.
func _origins(arm: Dictionary) -> Dictionary:
	var out:={}
	for bone in arm.bones:out[bone]=skeleton.get_bone_global_pose(bone).origin
	return out

func _probe_position(arm: Dictionary, probe: Dictionary, at: Dictionary={}) -> Vector3:
	if at.is_empty():at=_origins(arm)
	var w:Vector3=at[arm.hand]
	if probe.type=="forearm":return (at[arm.lower] as Vector3).lerp(w,probe.t)
	var p:Vector3=at[probe.bone]
	if probe.type=="palm":return w.lerp(p,0.65)
	if probe.type=="tip" and probe.parent>=0:
		var previous:Vector3=at[probe.parent]
		return p+(p-previous).normalized()*0.013*_scale
	return p

# Rounded-rectangular (power4 superellipse) cross-sections enclose the visible coat.
# Queries are analytic for deterministic post-pose solving; the matching Area3D shapes
# provide inspectable/debuggable volumes, not callbacks that fight animation playback.
func _push(point: Vector3, radius: float, side: String) -> Vector3:
	var best:=Vector3.ZERO
	for volume in volumes:
		var p:Vector3=volume.inverse*point;var ys:PackedFloat32Array=volume.ys
		if p.y<ys[0]-radius or p.y>ys[ys.size()-1]+radius:continue
		var ring:=_ring_at(volume,p.y);var rx:float=ring.z+radius+0.002*_scale;var rz:float=ring.w+radius+0.002*_scale
		var dx:float=p.x-ring.x;var dz:float=p.z-ring.y
		var ax:=dx/rx;var az:=dz/rz;ax*=ax;az*=az
		var norm:=sqrt(sqrt(ax*ax+az*az))
		if norm>=1:continue
		var displacement:Vector3
		if norm<0.0001:displacement=Vector3(rx if side=="Left" else -rx,0,0)
		else:displacement=Vector3(dx/norm-dx,0,dz/norm-dz)
		var result:Vector3=volume.transform.basis*displacement
		if result.length_squared()>best.length_squared():best=result
	return best

func penetration_report() -> Dictionary:
	if not _ready:return {"count":0,"max_m":0.0}
	_update_volumes();var count:=0;var deepest:=0.0
	for arm in arms:
		for probe in arm.probes:
			var p:=_probe_position(arm,probe);var depth:=_push(p,probe.radius,arm.side).length()
			if depth>0.0002*_scale:count+=1;deepest=maxf(deepest,depth)
	return {"count":count,"max_m":deepest}

func apply(delta: float) -> void:
	if not _ready:return
	for child in skeleton.get_children():
		if child is PhysicalBoneSimulator3D and child.is_simulating_physics():
			for arm in arms:arm.offset=Vector3.ZERO;arm.pole_offset=Vector3.ZERO
			return
	if not enabled:
		for arm in arms:arm.offset=Vector3.ZERO;arm.pole_offset=Vector3.ZERO
		return
	_update_volumes()
	for arm in arms:
		var u:int=arm.upper;var l:int=arm.lower;var h:int=arm.hand
		var rotations: Array[Quaternion]=[skeleton.get_bone_pose_rotation(u),skeleton.get_bone_pose_rotation(l),skeleton.get_bone_pose_rotation(h)]
		var shoulder:=skeleton.get_bone_global_pose(u).origin
		var elbow:=skeleton.get_bone_global_pose(l).origin
		var wrist:=skeleton.get_bone_global_pose(h).origin
		var hand_rotation:=skeleton.get_bone_global_pose(h).basis.get_rotation_quaternion()
		var desired:=Vector3.ZERO;var pole:=Vector3.ZERO
		for iteration in 8:
			var request:=_request(arm)
			if request.push.length()<0.0003*_scale:break
			desired=(desired+request.push).limit_length(max_offset*_scale)
			pole=(pole+request.pole).limit_length(0.08*_scale)
			_solve(arm,shoulder,elbow,wrist+desired,hand_rotation,pole)
		for i in 3:skeleton.set_bone_pose_rotation([u,l,h][i],rotations[i])
		var speed:=smoothing_speed if desired.length()>arm.offset.length() else release_speed
		var weight:=1.0 if delta<=0 else 1.0-exp(-maxf(delta,0.0)*speed)
		arm.offset=arm.offset.lerp(desired,weight);arm.pole_offset=arm.pole_offset.lerp(pole,weight)
		if arm.offset.length()<0.00001 and arm.pole_offset.length()<0.00001:
			continue
		_solve(arm,shoulder,elbow,wrist+arm.offset,hand_rotation,arm.pole_offset)
		# Project the blended pose back onto the safe side; release smoothing cannot re-enter cloth.
		for iteration in 8:
			var request:=_request(arm)
			if request.push.length()<0.0003*_scale:break
			arm.offset=(arm.offset+request.push).limit_length(max_offset*_scale)
			arm.pole_offset=(arm.pole_offset+request.pole).limit_length(0.08*_scale)
			_solve(arm,shoulder,elbow,wrist+arm.offset,hand_rotation,arm.pole_offset)
		if debug_nodes:
			var at:=_origins(arm)
			for probe in arm.probes:probe.node.position=_probe_position(arm,probe,at)

func _request(arm: Dictionary) -> Dictionary:
	if _native != null:
		var origins:=PackedVector3Array()
		for bone in arm.bones:origins.append(skeleton.get_bone_global_pose(bone).origin)
		var r:PackedVector3Array=_native.request(arm.native,origins)
		if parity:
			var g:=_request_gd(arm)
			parity_max=maxf(parity_max,maxf((g.push-r[0]).length(),(g.pole-r[1]).length()))
		return {"push":r[0],"pole":r[1]}
	return _request_gd(arm)

func _request_gd(arm: Dictionary) -> Dictionary:
	var best:=Vector3.ZERO;var pole:=Vector3.ZERO
	var at:=_origins(arm)
	for probe in arm.probes:
		var push:=_push(_probe_position(arm,probe,at),probe.radius,arm.side)
		var t:float=probe.get("t",1.0)
		var request:=push/maxf(t,0.45)
		if request.length_squared()>best.length_squared():best=request;pole=push*(1.0-t)*1.5
	return {"push":best,"pole":pole}

# Analytical two-bone IK changes rotations only, keeping bone lengths intact.
# The animation elbow supplies the bend plane and the wrist keeps its world orientation.
func _solve(arm: Dictionary, shoulder: Vector3, elbow: Vector3, target: Vector3, hand_rotation: Quaternion, pole_offset: Vector3) -> void:
	var u:int=arm.upper;var l:int=arm.lower;var h:int=arm.hand
	var first:=skeleton.get_bone_rest(l).origin.length()
	var second:=skeleton.get_bone_rest(h).origin.length()
	var ray:=target-shoulder
	if ray.length()<0.00001:return
	var distance:=clampf(ray.length(),absf(first-second)+0.00001,first+second-0.00001)
	var direction:=ray.normalized();var along:=(first*first-second*second+distance*distance)/(2.0*distance)
	var height:=sqrt(maxf(first*first-along*along,0.0))
	var bend:=elbow+pole_offset-shoulder;var pole:=bend-direction*bend.dot(direction)
	if pole.length()<0.00001:pole=direction.cross(Vector3.FORWARD)
	if pole.length()<0.00001:pole=direction.cross(Vector3.UP)
	var wanted_elbow:=shoulder+direction*along+pole.normalized()*height
	_aim(u,skeleton.get_bone_global_pose(l).origin-shoulder,wanted_elbow-shoulder)
	var actual_elbow:=skeleton.get_bone_global_pose(l).origin
	_aim(l,skeleton.get_bone_global_pose(h).origin-actual_elbow,shoulder+direction*distance-actual_elbow)
	_set_global_rotation(h,hand_rotation)

func _aim(index: int, from: Vector3, to: Vector3) -> void:
	if from.length_squared()<1e-10 or to.length_squared()<1e-10:return
	var rotation:=skeleton.get_bone_global_pose(index).basis.get_rotation_quaternion()
	_set_global_rotation(index,(Quaternion(from.normalized(),to.normalized())*rotation).normalized())

func _set_global_rotation(index: int, rotation: Quaternion) -> void:
	var parent:=skeleton.get_bone_parent(index)
	var parent_rotation:=skeleton.get_bone_global_pose(parent).basis.get_rotation_quaternion() if parent>=0 else Quaternion.IDENTITY
	skeleton.set_bone_pose_rotation(index,(parent_rotation.inverse()*rotation).normalized())
