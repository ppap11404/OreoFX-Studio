// SPDX-License-Identifier: GPL-3.0-only
//! Solver obstacles use the same transforms as world contact queries.
//! Convex primitives are intersected a row at a time, without a 3D float
//! staging volume. Neither sampling precision nor space depends on a camera.
use super::{Collider, Shape, watertight};
use crate::{
    bench::Stage,
    mesh::{self, Mask},
    project::Project,
};
use glam::{EulerRot, Mat4, Quat, Vec3};
use sha2::{Digest, Sha256};
use std::sync::Arc;

pub(crate) type ObstaclePair = (Option<Obstacles>, Option<Obstacles>);
#[derive(Clone, Debug)]
pub(crate) struct Obstacles(Arc<Source>);
#[derive(Debug)]
struct Source {
    bodies: Vec<(Collider, Option<mesh::Collider>)>,
    stage: Option<Arc<Stage>>,
    fps: u16,
    animated: bool,
    stamp: [u8; 32],
}
impl PartialEq for Obstacles {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.stamp() == other.stamp()
    }
}
impl Project {
    pub(crate) fn retain_obstacles(&mut self) {
        if self.solver_obstacles.is_none() && self.simulation.is_some() {
            let pair = (Obstacles::gas(self), Obstacles::liquid(self));
            if pair.0.is_some() || pair.1.is_some() {
                self.solver_obstacles = Some(Arc::new(pair))
            }
        }
    }
}

// Stage assets are shared through Arcs. Only rigid transforms and animation
// can alter world occupancy. Ignore scene lighting, output and holdout.
pub(crate) fn stage_key(stage: &Arc<Stage>) -> [u8; 32] {
    type Key = (std::sync::Weak<Stage>, [u8; 32]);
    thread_local! {static LAST:std::cell::RefCell<Option<Key>>=const{std::cell::RefCell::new(None)};}
    LAST.with(|cache| {
        let weak = Arc::downgrade(stage);
        let mut last = cache.borrow_mut();
        if let Some((w, k)) = &*last
            && w.ptr_eq(&weak)
        {
            return *k;
        }
        // Dissolve and emissive phase editing is purely a render operation.
        // It does not move a socket, even while an object is invisible.
        let mut objects = std::borrow::Cow::Borrowed(&stage.objects);
        if objects.values().any(|o| o.phase.is_some()) {
            for o in objects.to_mut().values_mut() {
                o.phase = None;
            }
        }
        let bytes = serde_json::to_vec(&(
            &stage.model,
            &stage.actor,
            objects.as_ref(),
            &stage.mount,
            &stage.mounts,
        ))
        .expect("serializable stage");
        let key = Sha256::digest(bytes).into();
        *last = Some((weak, key));
        key
    })
}

impl Obstacles {
    pub(crate) fn gas(p: &Project) -> Option<Self> {
        if let Some(pair) = &p.solver_obstacles {
            return pair.0.clone();
        }
        Self::capture(p, |c| c.gas)
    }
    pub(crate) fn liquid(p: &Project) -> Option<Self> {
        if let Some(pair) = &p.solver_obstacles {
            return pair.1.clone();
        }
        Self::capture(p, |c| c.liquid)
    }
    fn capture(p: &Project, keep: fn(&Collider) -> bool) -> Option<Self> {
        let s = p.simulation.as_ref()?;
        if !s.colliders.iter().any(keep) {
            return None;
        }
        let mut bodies = vec![];
        let mut stage = None;
        let mut animated = false;
        let mut h = Sha256::new();
        h.update(b"oreo-solid-v1");
        for collider in &s.colliders {
            if !keep(collider) {
                continue;
            }
            let mut c = collider.clone();
            // These only affect contacts or select a different consumer.
            c.gas = false;
            c.liquid = false;
            c.material = 0;
            c.water = false;
            c.bounce = 1.;
            c.friction = 0.;
            c.stick = 0.;
            let m = if c.shape == Shape::Mesh {
                let m = p.scene.all().nth(c.mesh)?;
                if !m.enabled {
                    continue;
                }
                // The stamp includes the actual motion and immutable geometry;
                // it stays stable across changes to numeric mesh slots.
                let mut source = Project::default();
                let mut geometry = m.clone();
                geometry.role = mesh::Role::Solid;
                geometry.base.power = 1.;
                for k in geometry.keys.values_mut() {
                    k.power = 1.;
                }
                source.fps = p.fps;
                source.scene.collider = Some(geometry.clone());
                h.update(super::signature(&source).to_le_bytes());
                animated |= m.animated();
                Some(geometry)
            } else {
                None
            };
            c.mesh = 0;
            if !matches!(c.marker.as_str(), "" | "center") {
                stage = p.stage.clone();
                animated = true;
            }
            animated |= c.start > 0 || c.end.is_some() || c.velocity != [0.; 3];
            h.update(serde_json::to_vec(&c).expect("serializable collider"));
            bodies.push((c, m));
        }
        if bodies.is_empty() {
            return None;
        }
        if let Some(st) = &stage {
            h.update(p.fps.to_le_bytes());
            h.update(stage_key(st));
        }
        Some(Self(Arc::new(Source {
            bodies,
            stage,
            fps: p.fps,
            animated,
            stamp: h.finalize().into(),
        })))
    }
    pub(crate) fn animated(&self) -> bool {
        self.0.animated
    }
    pub(crate) fn stamp(&self) -> [u8; 32] {
        self.0.stamp
    }
    pub(crate) fn raster(&self, mask: &mut Mask, frame: usize) -> Result<(), String> {
        let marks = if self.0.stage.is_some() {
            let p = Project {
                stage: self.0.stage.clone(),
                fps: self.0.fps,
                ..Default::default()
            };
            Some(crate::bench::world_markers(&p, frame)?)
        } else {
            None
        };
        let mut triangles = 0;
        for (c, m) in &self.0.bodies {
            if frame < c.start || c.end.is_some_and(|end| frame > end) {
                continue;
            }
            let marker = if matches!(c.marker.as_str(), "" | "center") {
                Mat4::IDENTITY
            } else {
                *marks
                    .as_ref()
                    .and_then(|m| m.get(&c.marker))
                    .ok_or_else(|| format!("Missing obstacle marker {}", c.marker))?
            };
            let center = marker.transform_point3(
                Vec3::from(c.origin()) + Vec3::from(c.velocity) * (frame - c.start) as f32,
            );
            let [x, y, z] = c.rotation.map(f32::to_radians);
            let rot = marker.to_scale_rotation_translation().1.normalize()
                * Quat::from_euler(EulerRot::YXZ, y, x, z);
            if let Some(m) = m {
                let g = m.geometry(frame, self.0.fps);
                triangles += g.faces.len();
                if triangles > 500_000 {
                    return Err("Volume obstacles exceed 500,000 faces".into());
                }
                let pose = m.pose(frame);
                let local = pose.transform();
                let pivot = Vec3::from(mesh::ORIGIN) + Vec3::from(pose.offset);
                mask.solid_geometry(
                    g,
                    |v| {
                        if c.marker.is_empty() {
                            center + pivot + rot * (local(v) - pivot)
                        } else {
                            center + rot * (local(v) - Vec3::from(mesh::ORIGIN))
                        }
                    },
                    m.fill && watertight(g),
                );
            } else {
                raster_primitive(mask, c, center, rot)
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Span(f32, f32);
impl Span {
    fn line() -> Self {
        Self(-1., 1.)
    }
    fn clip(mut self, o: f32, v: f32, limit: f32) -> Option<Self> {
        if v.abs() < 1.0e-8_f32 {
            return (o.abs() <= limit).then_some(self);
        }
        let a = (-limit - o) / v;
        let b = (limit - o) / v;
        self.0 = self.0.max(a.min(b));
        self.1 = self.1.min(a.max(b));
        (self.0 <= self.1).then_some(self)
    }
    fn ball(o: Vec3, v: Vec3, r: f32) -> Option<Self> {
        let a = v.length_squared();
        if a < 1.0e-16_f32 {
            return (o.length_squared() <= r * r).then_some(Self::line());
        }
        let t = -o.dot(v) / a;
        let q = r * r - (o + v * t).length_squared();
        if q < 0. {
            return None;
        }
        let dx = (q / a).sqrt();
        Some(Self(t - dx, t + dx))
    }
    fn hit(c: &Collider, o: Vec3, d: Vec3, pad: f32) -> Option<Self> {
        let r = c.radius + pad;
        match c.shape {
            Shape::Plane | Shape::Water => {
                let normal = Vec3::from(c.normal).normalize();
                let value = normal.dot(o);
                let step = normal.dot(d);
                if step.abs() < 1.0e-8_f32 {
                    return (value <= 0.).then_some(Self::line());
                }
                let x = -value / step;
                Some(if step > 0. { Self(-1., x) } else { Self(x, 1.) })
            }
            Shape::Box => {
                let h = Vec3::from(c.half) + pad;
                Self::line()
                    .clip(o.x, d.x, h.x)?
                    .clip(o.y, d.y, h.y)?
                    .clip(o.z, d.z, h.z)
            }
            Shape::Sphere => Self::ball(o, d, r),
            Shape::Capsule => {
                let h = c.half[1];
                let cap = Vec3::Y * h;
                let flat = Vec3::new(1., 0., 1.);
                let cylinder = Self::ball(o * flat, d * flat, r).and_then(|u| u.clip(o.y, d.y, h));
                [
                    cylinder,
                    Self::ball(o - cap, d, r),
                    Self::ball(o + cap, d, r),
                ]
                .into_iter()
                .flatten()
                .reduce(|a, b| Self(a.0.min(b.0), a.1.max(b.1)))
            }
            Shape::Mesh => unreachable!(),
        }
    }
}
fn raster_primitive(mask: &mut Mask, c: &Collider, center: Vec3, rot: Quat) {
    let n = mask.grid();
    let world = |k: usize| (2. * k as f32 + 1.) / n as f32 - 1.;
    let grid = |x: f32| (x + 1.) * (n as f32 * 0.5) - 0.5;
    let inv = rot.conjugate();
    let dir = inv * Vec3::X;
    // Keep half a voxel of coverage so a thin rotating surface cannot
    // disappear between cell centres. Plane offsets already describe a volume.
    let pad = 1. / n as f32;
    let bound = match c.shape {
        Shape::Sphere => c.radius + pad,
        Shape::Capsule => c.radius + c.half[1] + pad,
        Shape::Box => (Vec3::from(c.half) + pad).length(),
        _ => f32::INFINITY,
    };
    let range = |u: f32| {
        let a = (grid(u - bound).ceil() as usize).min(n);
        let b = ((grid(u + bound).floor() + 1.) as usize).min(n);
        a..b
    };
    for z in range(center.z) {
        for y in range(center.y) {
            let o = inv * (Vec3::new(0., world(y), world(z)) - center);
            let Some(Span(left, right)) = Span::hit(c, o, dir, pad) else {
                continue;
            };
            if left > 1. || right < -1. {
                continue;
            }
            let a = grid(left).ceil() as i32;
            let b = grid(right).floor() as i32;
            if a <= b && a < n as i32 && b >= 0 {
                mask.solid_run(y, z, a.max(0) as usize, b.min(n as i32 - 1) as usize);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::colliders::World;
    use serde_json::json;
    fn test_scene(c: serde_json::Value) -> Project {
        let mut p = Project::preset(0);
        p.simulation = Some(Arc::new(
            serde_json::from_value(json!({"emitters":[{"name":"a"}],"colliders":[c]})).unwrap(),
        ));
        p
    }
    fn occupied(m: &Mask, i: usize) -> bool {
        m.words[1 + i / 32] & (1 << (i % 32)) != 0
    }
    #[test]
    fn analytic_spans_match_continuous_contacts_within_one_voxel() -> Result<(), String> {
        let n = 39;
        for shape in ["box", "plane", "water", "sphere", "capsule"] {
            let p = test_scene(
                json!({"gas":true,"shape":shape,"center":[-0.18,-0.07,-0.04],"half":[0.25,0.35,0.13],
                    "radius":0.18,"velocity":[0.021,0.01,-0.013],"rotation":[-27,42,64],"start":2,"end":19}),
            );
            let gas = Obstacles::gas(&p).unwrap();
            assert!(Obstacles::liquid(&p).is_none());
            assert!(gas.animated());
            for t in [0, 2, 15, 20] {
                let mut mask = Mask::bake(None, n, t, p.fps);
                gas.raster(&mut mask, t)?;
                let w = World::build(&p, t)?;
                for i in 0..n * n * n {
                    let pos = (Vec3::new((i % n) as f32, (i / n % n) as f32, (i / n / n) as f32)
                        + 0.5)
                        * 2.
                        / n as f32
                        - 1.;
                    let d = w.sample(pos).0;
                    if occupied(&mask, i) {
                        assert!(d < 1.76 / n as f32, "{shape} {t}: {pos}, {d}")
                    } else {
                        assert!(d > -1e-5, "{shape} missed {pos} at {t}, {d}")
                    }
                }
            }
        }
        Ok(())
    }
    #[test]
    fn emitter_is_not_a_barrier_and_new_barriers_do_not_inject_fuel() -> Result<(), String> {
        let mut p = test_scene(
            json!({"shape":"box","gas":true,"center":[0.60,0.,0.],"half":[0.1,0.1,0.1]}),
        );
        let mut m = mesh::Mesh::load(std::path::Path::new("tests/wall.obj"), 30)?;
        m.role = mesh::Role::Emit;
        m.base.power = 1.;
        p.scene.insert(m.clone(), false)?;
        let n = 64_usize;
        let mut mask = Mask::composite(&[m], n, 0, 30, true);
        assert_eq!(mask.words[0], 6);
        let offset = 1 + n.pow(3).div_ceil(32);
        let strengths = mask.words[offset..].to_vec();
        assert!(strengths.iter().any(|v| *v > 0));
        assert!(mask.words[1..offset].iter().all(|v| *v == 0));
        Obstacles::gas(&p).unwrap().raster(&mut mask, 0)?;
        assert_eq!(mask.words[0], 7);
        assert_eq!(&mask.words[offset..], &strengths);
        assert!(mask.words[1..offset].iter().any(|v| *v > 0));
        let mut shifted =
            test_scene(json!({"shape":"mesh","gas":true,"liquid":true,"velocity":[0.,0.025,0.]}));
        shifted.scene = p.scene.clone();
        let solids = Obstacles::gas(&shifted).unwrap();
        let mut a = Mask::bake(None, n, 0, 30);
        let mut b = Mask::bake(None, n, 0, 30);
        solids.raster(&mut a, 0)?;
        solids.raster(&mut b, 9)?;
        assert_ne!(a.words, b.words);
        assert_eq!(Some(solids.clone()), Obstacles::liquid(&shifted));
        shifted.yaw += 30.;
        shifted.retain_obstacles();
        shifted.simulation = None;
        assert_eq!(Some(solids.clone()), Obstacles::gas(&shifted));
        assert_eq!(Some(solids), Obstacles::liquid(&shifted));
        Ok(())
    }
    #[test]
    fn wall_pose_participates_in_solver_identity_but_light_and_contact_coefficients_do_not() {
        let p = test_scene(json!({"shape":"box","gas":true,"center":[0.,0.,0.]}));
        let mut q = p.clone();
        q.yaw = 128.;
        q.light = 0.5;
        Arc::make_mut(q.simulation.as_mut().unwrap()).colliders[0].friction = 0.66;
        assert!(p.same_simulation(&q));
        let solo = q.solo_export(0).unwrap();
        assert!(solo.simulation.is_none());
        assert_eq!(Obstacles::gas(&p), Obstacles::gas(&solo));
        Arc::make_mut(q.simulation.as_mut().unwrap()).colliders[0].rotation[1] = 39.;
        assert!(!p.same_simulation(&q));
    }
    #[test]
    #[ignore = "GPU"]
    fn native_gas_grid_clears_a_shared_box_and_invalidates_warm_seek() -> Result<(), String> {
        let mut p = test_scene(
            json!({"shape":"box","gas":true,"center":[0.,-0.20,0.],"half":[0.25,0.31,0.23]}),
        );
        p.grid = 128;
        p.fluid.profile("burst")?;
        let mut q = p.clone();
        Arc::make_mut(q.simulation.as_mut().unwrap()).colliders[0].gas = false;
        let gpu = crate::gpu::Gpu::new(p.grid)?;
        let points = [Vec3::new(0., -0.36, 0.), Vec3::new(0.1, -0.21, 0.04)];
        let scan = |s: &Project| gpu.sample_gas(s, 11, &points, &mut || true);
        let baseline = scan(&q)?;
        assert!(baseline.iter().any(|row| row[4] > 0.));
        let blocked = scan(&p)?;
        assert!(blocked.iter().all(|row| row[4].abs() < 1e-6), "{blocked:?}");
        assert_eq!(scan(&q)?, baseline);
        Ok(())
    }
}
