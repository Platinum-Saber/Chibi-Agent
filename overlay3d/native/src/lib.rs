//! Rust hot paths for the Godot renderer (2026-11-08). `CoatQuery` answers coat_clearance.gd's
//! per-frame question: how far must this arm's probes move to be outside the coat? The GDScript
//! version took 1.3-1.6 ms a frame (150 probe-volume tests in a loop); coat_clearance.gd uses
//! this class when it's loaded and its own code otherwise.

use godot::prelude::*;

struct ChibiGodot;

#[gdextension]
unsafe impl ExtensionLibrary for ChibiGodot {}

struct Volume {
    ys: Vec<f32>,
    xs: Vec<f32>,
    zs: Vec<f32>,
    rxs: Vec<f32>,
    rzs: Vec<f32>,
    transform: Transform3D,
    inverse: Transform3D,
}

#[derive(Clone, Copy)]
enum Kind {
    Forearm,
    Bone,
    Palm,
    Tip,
}

struct Probe {
    kind: Kind,
    bone: usize,           // slot in the origins array
    parent: Option<usize>, // tips: the previous joint's slot
    t: f32,                // forearm position 0..1 (1 for the rest)
    radius: f32,
}

struct Arm {
    lower: usize,
    hand: usize,
    left: bool,
    probes: Vec<Probe>,
}

#[derive(GodotClass)]
#[class(base = RefCounted, init)]
pub struct CoatQuery {
    scale: f32,
    volumes: Vec<Volume>,
    arms: Vec<Arm>,
}

fn floats(a: &PackedFloat32Array) -> Vec<f32> {
    a.as_slice().to_vec()
}

#[godot_api]
impl CoatQuery {
    #[func]
    fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
    }

    /// One coat volume's rings (y, centre x/z, radii x/z), bottom to top. Returns its index.
    #[func]
    fn add_volume(&mut self, ys: PackedFloat32Array, xs: PackedFloat32Array, zs: PackedFloat32Array,
                  rxs: PackedFloat32Array, rzs: PackedFloat32Array) -> i64 {
        self.volumes.push(Volume {
            ys: floats(&ys), xs: floats(&xs), zs: floats(&zs), rxs: floats(&rxs), rzs: floats(&rzs),
            transform: Transform3D::IDENTITY, inverse: Transform3D::IDENTITY,
        });
        self.volumes.len() as i64 - 1
    }

    /// This frame's skeleton-space transform of each volume, in add_volume order.
    #[func]
    fn set_transforms(&mut self, transforms: Array<Transform3D>) {
        for (v, t) in self.volumes.iter_mut().zip(transforms.iter_shared()) {
            v.transform = t;
            v.inverse = t.affine_inverse();
        }
    }

    /// An arm's probes. kinds: 0 forearm, 1 bone, 2 palm, 3 tip; bones/parents are slots in
    /// the origins array request() gets (parent -1: none). Returns the arm's index.
    #[func]
    fn add_arm(&mut self, lower: i64, hand: i64, left: bool, kinds: PackedInt32Array, bones: PackedInt32Array,
               parents: PackedInt32Array, ts: PackedFloat32Array, radii: PackedFloat32Array) -> i64 {
        let (k, b, p, t, r) = (kinds.as_slice(), bones.as_slice(), parents.as_slice(), ts.as_slice(), radii.as_slice());
        let probes = (0..k.len())
            .map(|i| Probe {
                kind: match k[i] { 0 => Kind::Forearm, 2 => Kind::Palm, 3 => Kind::Tip, _ => Kind::Bone },
                bone: b[i].max(0) as usize,
                parent: if p[i] >= 0 { Some(p[i] as usize) } else { None },
                t: t[i],
                radius: r[i],
            })
            .collect();
        self.arms.push(Arm { lower: lower as usize, hand: hand as usize, left, probes });
        self.arms.len() as i64 - 1
    }

    /// coat_clearance.gd _request: [push, pole] for this arm, given its bones' origins.
    #[func]
    fn request(&self, arm: i64, origins: PackedVector3Array) -> PackedVector3Array {
        let (push, pole) = self.request_of(&self.arms[arm as usize], origins.as_slice());
        PackedVector3Array::from(&[push, pole][..])
    }
}

impl CoatQuery {
    fn probe_position(&self, arm: &Arm, probe: &Probe, at: &[Vector3]) -> Vector3 {
        let w = at[arm.hand];
        match probe.kind {
            Kind::Forearm => at[arm.lower].lerp(w, probe.t),
            Kind::Palm => w.lerp(at[probe.bone], 0.65),
            Kind::Tip => {
                let p = at[probe.bone];
                match probe.parent {
                    Some(q) => p + (p - at[q]).normalized() * (0.013 * self.scale),
                    None => p,
                }
            }
            Kind::Bone => at[probe.bone],
        }
    }

    /// coat_clearance.gd _push: the largest move that takes this sphere out of every volume.
    fn push(&self, point: Vector3, radius: f32, left: bool) -> Vector3 {
        let mut best = Vector3::ZERO;
        for v in &self.volumes {
            let p = v.inverse * point;
            let last = v.ys.len() - 1;
            if p.y < v.ys[0] - radius || p.y > v.ys[last] + radius {
                continue;
            }
            let (x, z, rx0, rz0) = ring_at(v, p.y);
            let rx = rx0 + radius + 0.002 * self.scale;
            let rz = rz0 + radius + 0.002 * self.scale;
            let (dx, dz) = (p.x - x, p.z - z);
            let (ax, az) = ((dx / rx) * (dx / rx), (dz / rz) * (dz / rz));
            let norm = (ax * ax + az * az).sqrt().sqrt();
            if norm >= 1.0 {
                continue;
            }
            let displacement = if norm < 0.0001 {
                Vector3::new(if left { rx } else { -rx }, 0.0, 0.0)
            } else {
                Vector3::new(dx / norm - dx, 0.0, dz / norm - dz)
            };
            let result = v.transform.basis * displacement;
            if result.length_squared() > best.length_squared() {
                best = result;
            }
        }
        best
    }

    fn request_of(&self, arm: &Arm, at: &[Vector3]) -> (Vector3, Vector3) {
        let (mut best, mut pole) = (Vector3::ZERO, Vector3::ZERO);
        for probe in &arm.probes {
            let push = self.push(self.probe_position(arm, probe, at), probe.radius, arm.left);
            let request = push / probe.t.max(0.45);
            if request.length_squared() > best.length_squared() {
                best = request;
                pole = push * ((1.0 - probe.t) * 1.5);
            }
        }
        (best, pole)
    }
}

/// The ring at height y, linearly between the two around it: (x, z, rx, rz).
fn ring_at(v: &Volume, y: f32) -> (f32, f32, f32, f32) {
    let last = v.ys.len() - 1;
    if y <= v.ys[0] {
        return (v.xs[0], v.zs[0], v.rxs[0], v.rzs[0]);
    }
    for i in 1..v.ys.len() {
        if y <= v.ys[i] {
            let t = (y - v.ys[i - 1]) / (v.ys[i] - v.ys[i - 1]);
            let l = |a: &[f32]| a[i - 1] + (a[i] - a[i - 1]) * t;
            return (l(&v.xs), l(&v.zs), l(&v.rxs), l(&v.rzs));
        }
    }
    (v.xs[last], v.zs[last], v.rxs[last], v.rzs[last])
}
