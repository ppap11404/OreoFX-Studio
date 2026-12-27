// SPDX-License-Identifier: GPL-3.0-only

use super::{
    Emitter, Shape,
    automation::{Settings, Timeline},
};
use crate::{
    field::Field,
    mesh::{Geometry, ORIGIN},
    project::Project,
};
use glam::{Mat4, Vec3};
use std::f32::consts::TAU;

struct Stream(u32);
impl Stream {
    fn bits(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
        let word = ((self.0 >> ((self.0 >> 28) + 4)) ^ self.0).wrapping_mul(277_803_737);
        word ^ (word >> 22)
    }
    fn next(&mut self) -> f32 {
        (self.bits() >> 8) as f32 * (1. / 16_777_216.)
    }
    fn direction(&mut self, y: f32) -> Vec3 {
        let (s, c) = (TAU * self.next()).sin_cos();
        let r = (1. - y * y).max(0.).sqrt();
        Vec3::new(c * r, y, s * r)
    }
    fn around(&mut self, normal: Vec3, degrees: f32) -> Vec3 {
        let min = degrees.to_radians().cos();
        let y = 1. - self.next() * (1. - min);
        let d = self.direction(y);
        let tangent = normal.any_orthonormal_vector();
        normal * y + tangent * d.x + normal.cross(tangent) * d.z
    }
}

/// Uniform surface sampling. Only the current animated mesh sample is held.
/// Pose changes do not change the area distribution (uniform scale).
#[derive(Default)]
struct Surface<'a> {
    last: Option<&'a Geometry>,
    cdf: Vec<f64>,
}
impl<'a> Surface<'a> {
    fn sample(&mut self, geometry: &'a Geometry, rng: &mut Stream) -> Option<([Vec3; 3], Vec3)> {
        let triangle =
            |idx: usize| geometry.faces[idx].map(|v| Vec3::from(geometry.vertices[v as usize]));
        if self.last.is_none_or(|g| !std::ptr::eq(g, geometry)) {
            self.last = Some(geometry);
            self.cdf.clear();
            let mut total = 0.;
            for i in 0..geometry.faces.len() {
                let [a, b, c] = triangle(i);
                total += (b - a).as_dvec3().cross((c - a).as_dvec3()).length();
                self.cdf.push(total);
            }
        }
        let area = *self.cdf.last()?;
        if area <= 0. || !area.is_finite() {
            return None;
        }
        let pick = area * f64::from(rng.next());
        let idx = self.cdf.partition_point(|&area| area <= pick);
        let a = rng.next().sqrt();
        let b = rng.next();
        Some((triangle(idx), Vec3::new(1. - a, a * (1. - b), a * b)))
    }
}

struct Birth {
    id: u32,
    first: usize,
    life: f32,
    age: f32,
    jitter: f32,
    rng: Stream,
}

/// Per-frame data. The history stores world positions oldest to newest,
/// with a clipped fractional tail rather than a snapped integer endpoint.
pub(super) struct Particle<'a> {
    pub path: &'a [Vec3],
    pub age: f32,
    pub life: f32,
    pub scale: f32,
    pub power: f32,
    pub rotation: f32,
}

fn spawn<'a>(
    emitter: &Emitter,
    e: &Settings,
    camera: &'a Project,
    particle: &mut Birth,
    surface: &mut Surface<'a>,
) -> Option<(Vec3, Vec3, f32)> {
    let b = particle;
    let rng = &mut b.rng;
    let branched = emitter.branches > 0 && emitter.shape != Shape::Mesh;
    let mut family = if branched {
        Stream(
            camera.seed.wrapping_mul(11_417)
                ^ ((b.id % emitter.branches).wrapping_mul(2_654_435_761)),
        )
    } else {
        Stream(rng.bits())
    };
    let shell = 1. - e.thickness;
    let y = family.next();
    let (p, axis, strength) = match emitter.shape {
        Shape::Point => (
            Vec3::ZERO,
            if branched {
                family.around(Vec3::Y, e.spread)
            } else {
                Vec3::Y
            },
            1.,
        ),
        Shape::Sphere | Shape::Hemisphere => {
            let n = family.direction(if emitter.shape == Shape::Hemisphere {
                y
            } else {
                y * 2. - 1.
            });
            // Uniform *volume* between inner/outer shells, not uniform radius.
            let r = (1. - rng.next() * (1. - shell.powi(3))).cbrt() * e.radius;
            (n * r, n, 1.)
        }
        Shape::Ring => {
            let n = family.direction(0.);
            let r = (1. - rng.next() * (1. - shell * shell)).sqrt() * e.radius;
            (n * r, n, 1.)
        }
        Shape::Cone => {
            let n = family.direction(0.);
            let r = (1. - rng.next() * (1. - shell * shell)).sqrt() * e.radius;
            let axis = n * r + Vec3::Y * e.height;
            (
                axis * rng.next().cbrt(),
                axis.try_normalize().unwrap_or(Vec3::Y),
                1.,
            )
        }
        Shape::Mesh => {
            let object = camera.scene.all().nth(emitter.mesh)?;
            if !object.enabled {
                return None;
            }
            let pose = object.pose(b.first);
            if pose.power <= 0. {
                return None;
            }
            let data = object.geometry(b.first, camera.fps);
            let (face, t) = surface.sample(data, rng)?;
            let transform = pose.transform();
            let [a, v, c] = face.map(|vertex| transform(vertex.to_array()) - Vec3::from(ORIGIN));
            let n = (v - a).cross(c - a).try_normalize()?;
            (a * t.x + v * t.y + c * t.z, n, pose.power)
        }
    };
    let spread = if branched && emitter.shape == Shape::Point {
        e.spread * 0.15
    } else {
        e.spread
    };
    let dir = rng.around(axis, spread);
    let velocity = dir * e.speed * (1. - rng.next() * e.speed_spread) + Vec3::Y * e.lift;
    Some((p, velocity, strength))
}

struct Forces<'a> {
    timeline: &'a Timeline,
    field: &'a Field,
    model: Mat4,
    inv: Mat4,
    axis: Vec3,
    center: Vec3,
    phase: Vec3,
}
impl Forces<'_> {
    fn step(&self, p: &mut Vec3, v: &mut Vec3, frame: usize, local: usize, dt: f32) -> Vec3 {
        let e = self.timeline.at(local);
        let mut accel = e.bias;
        let radial = *p - self.center;
        let r2 = radial.length_squared();
        let falloff = e.range.powi(2) / (e.range.powi(2) + r2);
        if e.attraction != 0. {
            accel -= radial * (e.attraction * falloff / (r2 + 0.0016).sqrt());
        }
        if e.turbulence > 0. {
            // Solenoidal field: each component depends on the other two
            // coordinates only. Nearby particles roll together rather than
            // jittering independently at each frame.
            let q = *p * e.frequency + self.phase + Vec3::new(0.071, -0.088, 0.065) * local as f32;
            let (sx, cx) = q.x.sin_cos();
            let (sy, cy) = q.y.sin_cos();
            let (sz, cz) = q.z.sin_cos();
            accel += Vec3::new(sy + cz, sz + cx, sx + cy) * e.turbulence;
        }
        let mut advect = Vec3::ZERO;
        if e.flow > 0. {
            let world = self.model.transform_point3(*p);
            advect = self
                .inv
                .transform_vector3(self.field.velocity(frame, world))
                * e.flow;
        }
        *v = (*v + accel * dt) * (1. - e.drag * dt);
        *p += (*v + advect) * dt;
        if e.vortex != 0. {
            let (s, c) = (e.vortex * falloff * dt).sin_cos();
            let rotate = |a: Vec3| {
                a * c + self.axis.cross(a) * s + self.axis * (self.axis.dot(a) * (1. - c))
            };
            *p = self.center + rotate(*p - self.center);
            *v = rotate(*v);
        }
        let mut world = self.model.transform_point3(*p);
        if e.bounce > 0. && world.y < -0.385 {
            // Ground stays horizontal in world space even with a rotated emitter.
            world.y = -0.385;
            *p = self.inv.transform_point3(world);
            let mut velocity = self.model.transform_vector3(*v);
            if velocity.y < 0. {
                velocity *= Vec3::new(0.84, -e.bounce, 0.84);
                *v = self.inv.transform_vector3(velocity);
            }
        }
        world
    }
}

/// Advance from birth to this frame. No particle lives longer than 240
/// steps. Per-layer seed and low-discrepancy times keep existing births
/// stable when a count key is dragged, even on a 20,480-frame timeline.
pub(super) fn visit(
    e: &Emitter,
    camera: &Project,
    frame: usize,
    start: usize,
    model: Mat4,
    field: &Field,
    timeline: &Timeline,
    count: u32,
    mut draw: impl FnMut(Particle<'_>),
) {
    let mut seed = Stream(camera.seed.wrapping_add(5_780_401));
    let phase = Vec3::new(seed.next(), seed.next(), seed.next()) * TAU;
    let scramble = seed.bits();
    let total = camera.frames.max(1);
    let window = if e.periodic || e.duration == 0 {
        total
    } else {
        (e.duration as usize).min(total)
    };
    let mut live = Vec::new();
    for id in 0..count {
        let born = (((id.reverse_bits() ^ scramble) as u64 * window as u64) >> 32) as usize;
        let whole = if e.periodic {
            (frame + total - born) % total
        } else if let Some(age) = frame.checked_sub(born) {
            age
        } else {
            continue;
        };
        if whole >= 240 {
            continue;
        }
        let birth = timeline.at(born);
        if id >= birth.count || whole as f32 >= birth.life {
            continue;
        }
        let mut rng =
            Stream(camera.seed.wrapping_mul(1_013_904_223) ^ id.wrapping_mul(2_654_435_761));
        let jitter = rng.next();
        let age = whole as f32 + jitter;
        let life = (birth.life * (1. - rng.next() * birth.life_spread)).max(1.);
        let life = if e.periodic {
            life.min(total as f32)
        } else {
            life
        };
        if age < life {
            live.push(Birth {
                id,
                first: born,
                age,
                life,
                jitter,
                rng,
            });
        }
    }
    if e.shape == Shape::Mesh {
        live.sort_unstable_by_key(|b| (b.first, b.id));
    }
    let forces = Forces {
        timeline,
        field,
        model,
        inv: model.inverse(),
        center: e.center.into(),
        axis: Vec3::from(e.axis).try_normalize().unwrap_or(Vec3::Y),
        phase,
    };
    let mut path = [Vec3::ZERO; 34];
    let mut surface = Surface::default();
    for mut b in live {
        let Some((mut pos, mut vel, power)) =
            spawn(e, timeline.at(b.first), camera, &mut b, &mut surface)
        else {
            continue;
        };
        let scale = 1. - b.rng.next() * timeline.at(b.first).size_spread;
        let rotation = e.rotation.to_radians()
            + e.spin.to_radians() * b.age
            + if e.random_angle {
                b.rng.next() * TAU
            } else {
                0.
            };
        let tail = timeline.at(frame).trail.min(b.age);
        let whole = (b.age - b.jitter).round() as usize;
        let keep = tail.ceil() as usize;
        let mut n = 0;
        if keep > whole {
            path[n] = model.transform_point3(pos);
            n += 1;
        }
        for step in 0..=whole {
            let local = if e.periodic {
                (b.first + step) % total
            } else {
                b.first + step
            };
            let dt = if step == 0 { b.jitter } else { 1. };
            let world = forces.step(&mut pos, &mut vel, start + local, local, dt);
            if step + keep >= whole {
                path[n] = world;
                n += 1;
            }
        }
        if n > 1 && tail.fract() > 0. && keep <= whole {
            path[0] = path[0].lerp(path[1], 1. - tail.fract());
        }
        draw(Particle {
            path: &path[..n],
            age: b.age,
            life: b.life,
            scale,
            power,
            rotation,
        });
    }
}
