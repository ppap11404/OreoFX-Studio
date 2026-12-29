// SPDX-License-Identifier: GPL-3.0-only
//! Small world-space velocity history for particle advection and per-pixel
//! transmittance profiles for transparent effects intersecting the smoke.
use crate::layers::Strip;
use glam::{Mat4, Vec3};
use std::collections::VecDeque;

mod channels;
mod provenance;
pub(crate) use channels::hash_value;
pub(crate) use channels::{
    CHANNEL_BUDGET, Channels, GridChannel, GridKey, INJECTION_BYTES, Injection, gas_signature,
    sample, signature, valid_name,
};
pub(crate) use provenance::{info, source_stamp};

// 40³ stays indexable in an unsigned 16-bit exchange packet. Both gas
// advection and liquid feedback use this independently of the render grid.
pub const RES: usize = 40;
pub const HISTORY: usize = 256;
pub const VELOCITY_BYTES: u64 = (RES * RES * RES * 16) as u64;

// Keep velocity samples in solver coordinates. Transform and retime at
// consumption, so a camera/pose edit can safely reuse the solver cache.
#[derive(Clone, Copy)]
struct Mapping {
    source: usize,
    model: Mat4,
    to_local: Mat4,
    gain: f32,
}
impl Mapping {
    fn new(source: usize, model: Mat4, gain: f32) -> Self {
        Self {
            source,
            model,
            to_local: model.inverse(),
            gain,
        }
    }
}
struct Flow {
    mapping: Mapping,
    data: Vec<[f32; 4]>,
}
impl Flow {
    fn at(&self, world: Vec3, mapping: &Mapping) -> Vec3 {
        let p = mapping.to_local.transform_point3(world);
        if p.abs().max_element() > 1. {
            return Vec3::ZERO;
        }
        let uv =
            ((p + 1.) * (RES as f32 * 0.5) - 0.5).clamp(Vec3::ZERO, Vec3::splat((RES - 1) as f32));
        let lo = uv.floor().as_uvec3();
        let hi = (lo + glam::UVec3::ONE).min(glam::UVec3::splat((RES - 1) as u32));
        let w = uv.fract();
        let read = |x: u32, y: u32, z: u32| {
            Vec3::from_slice(&self.data[(z as usize * RES + y as usize) * RES + x as usize])
        };
        let row = |y, z| read(lo.x, y, z).lerp(read(hi.x, y, z), w.x);
        let slice = |z| row(lo.y, z).lerp(row(hi.y, z), w.y);
        mapping
            .model
            .transform_vector3(slice(lo.z).lerp(slice(hi.z), w.z))
            * mapping.gain
    }
}

// Particle integration visits at most 240 prior source frames. Map each
// one to a scene instant, then into the corresponding solver time. No
// projection depends on which frame happened to be rendered previously.
#[derive(Default)]
struct Binding {
    start: usize,
    frame: usize,
    period: usize,
    entries: Vec<Option<Mapping>>,
}
impl Binding {
    fn get(&self, t: usize) -> Option<&Mapping> {
        let local = t.checked_sub(self.start)?;
        if local >= self.period {
            return None;
        }
        let age = (self.frame + self.period - local) % self.period;
        self.entries.get(age)?.as_ref()
    }
}

struct Profile {
    side: usize,
    offset: f32,
    scale: f32,
    opacity: f32,
    data: Vec<u8>,
}

#[derive(Default)]
pub struct Field {
    // Set once per render invocation. Mid-frame flow cache resets must not
    // discard the projected geometry that also occludes transparent layers.
    pub(crate) stage_clip: Option<std::sync::Arc<crate::bench::ClipDepth>>,
    profiles: Vec<Profile>,
    flows: Vec<Option<Flow>>,
    order: VecDeque<usize>,
    binding: Option<Binding>,
    needed: std::collections::BTreeSet<usize>,
}
impl Field {
    pub fn has_profiles(&self) -> bool {
        self.stage_clip.is_some() || !self.profiles.is_empty()
    }
    pub fn clear(&mut self) {
        self.begin();
        self.flows.clear();
        self.order.clear();
    }
    pub fn begin(&mut self) {
        self.profiles.clear();
        self.binding = None;
        self.needed.clear();
    }
    pub fn record(&mut self, frame: usize, data: Vec<[f32; 4]>, model: Mat4) {
        debug_assert_eq!(data.len(), RES.pow(3));
        if frame >= self.flows.len() {
            self.flows.resize_with(frame + 1, || None);
        }
        if self.has(frame) {
            self.order.retain(|&f| f != frame);
        }
        self.flows[frame] = Some(Flow {
            mapping: Mapping::new(frame, model, 1.),
            data,
        });
        self.order.push_back(frame);
        while self.order.len() > HISTORY {
            if let Some(pos) = self.order.iter().position(|f| !self.needed.contains(f)) {
                let f = self.order.remove(pos).unwrap();
                self.flows[f] = None;
            } else {
                break;
            }
        }
    }
    pub(crate) fn samples(&self, i: usize) -> Option<&[[f32; 4]]> {
        self.flows.get(i)?.as_ref().map(|f| f.data.as_slice())
    }
    pub(crate) fn history_frames(&self) -> usize {
        self.order.len()
    }
    pub fn has(&self, frame: usize) -> bool {
        self.flows.get(frame).is_some_and(Option::is_some)
    }
    pub fn velocity(&self, frame: usize, world: Vec3) -> Vec3 {
        if let Some(binding) = &self.binding {
            let Some(m) = binding.get(frame) else {
                return Vec3::ZERO;
            };
            return self
                .flows
                .get(m.source)
                .and_then(Option::as_ref)
                .map_or(Vec3::ZERO, |f| f.at(world, m));
        }
        self.flows
            .get(frame)
            .and_then(Option::as_ref)
            .map_or(Vec3::ZERO, |f| f.at(world, &f.mapping))
    }
    pub(crate) fn bind(
        &mut self,
        base: &Strip,
        particle: &Strip,
        scene: usize,
        len: usize,
        period: usize,
        periodic: bool,
    ) -> Option<(usize, usize)> {
        let elapsed = particle.elapsed(scene);
        let frame = particle.sample_time(elapsed, period);
        let n = if periodic { period } else { frame + 1 }.min(240);
        let mut entries = Vec::with_capacity(n);
        self.needed.clear();
        let mut t = scene;
        let end = particle.last(len);
        let delta = |s: &Strip, t| {
            (if s.reverse { -s.speed } else { s.speed })
                * s.rate.sample(s.local(t) as f32 + 0.5)
                * 0.01
        };
        // Handle the held last value at the end of a non-looping strip.
        let start = if particle.repeat {
            elapsed
        } else {
            elapsed.min((period - 1).saturating_sub(particle.trim) as f32)
        };
        for age in 0..n {
            let target = start
                + if particle.reverse {
                    age as f32
                } else {
                    -(age as f32)
                };
            if particle.reverse {
                while t < end && particle.elapsed(t) < target - 0.5 {
                    t += 1;
                }
            } else {
                while t > particle.start && particle.elapsed(t) > target + 0.5 {
                    t -= 1;
                }
            }
            // Pre-roll before a trim uses the first available scene instant.
            // At a frozen speed retain a finite field contribution.
            if base.covers(t, len) {
                let source = base.source_time(t, len);
                let speed = delta(particle, t);
                let gain = if speed.abs() > 0.0001 {
                    (delta(base, t) / speed).clamp(-8., 8.)
                } else {
                    1.
                };
                let model = base.pose_at(base.local(t)).model();
                self.needed.insert(source);
                entries.push(Some(Mapping::new(source, model, gain)));
            } else {
                entries.push(None);
            }
        }
        self.binding = Some(Binding {
            start: particle.start,
            frame,
            period,
            entries,
        });
        let mut missing = self.needed.iter().copied().filter(|&f| !self.has(f));
        let first = missing.next()?;
        Some((first, missing.next_back().unwrap_or(first)))
    }
    pub(crate) fn wants(&self, i: usize) -> bool {
        self.needed.contains(&i) && !self.has(i)
    }
    pub fn profile(&mut self, side: u32, offset: f32, scale: f32, opacity: f32, data: Vec<u8>) {
        debug_assert_eq!(data.len(), side as usize * side as usize * 16);
        self.profiles.push(Profile {
            side: side as usize,
            offset,
            scale,
            opacity,
            data,
        });
    }
    pub fn transmission(&self, x: usize, y: usize, depth: f32) -> f32 {
        if self
            .stage_clip
            .as_ref()
            .is_some_and(|clip| clip.blocked(x, y, depth))
        {
            return 0.;
        }
        let mut transmission = 1.;
        for profile in &self.profiles {
            if x >= profile.side || y >= profile.side {
                continue;
            }
            let t = 7.5 - (depth - profile.offset) * 4.5 / profile.scale;
            if t <= -1. {
                continue;
            }
            let start = (y * profile.side + x) * 16;
            let k = (t.floor() as i32).min(15);
            let a = if k < 0 {
                0.
            } else {
                profile.data[start + k as usize] as f32
            };
            let b = profile.data[start + ((k + 1).min(15) as usize)] as f32;
            transmission *=
                1. - (a + (b - a) * (t - k as f32).clamp(0., 1.)) * (profile.opacity / 255.);
        }
        transmission
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mapped_motion_uses_solver_clock_and_current_pose() {
        let mut field = Field::default();
        let mut base = Strip {
            start: 5,
            trim: 3,
            speed: 2.,
            ..Default::default()
        };
        let particles = Strip {
            start: 6,
            ..Default::default()
        };
        for k in 0..20 {
            field.record(k, vec![[k as f32, 0., 0., 0.]; RES.pow(3)], Mat4::IDENTITY);
        }
        assert_eq!(field.bind(&base, &particles, 9, 32, 20, false), None);
        assert_eq!(field.velocity(8, Vec3::ZERO).x, 18.);
        assert_eq!(field.velocity(9, Vec3::ZERO).x, 22.);
        base.pose.position = [2., 0., 0.];
        field.bind(&base, &particles, 9, 32, 20, false);
        assert_eq!(field.velocity(8, Vec3::ZERO), Vec3::ZERO);
        assert_eq!(field.velocity(8, Vec3::X * 2.).x, 18.);
        base.reverse = true;
        assert_eq!(
            field.bind(&base, &particles, 9, 32, 20, false),
            Some((20, 26))
        );
        field.record(20, vec![[20., 0., 0., 0.]; RES.pow(3)], Mat4::IDENTITY);
        assert_eq!(field.velocity(9, Vec3::X * 2.).x, -40.);
        let mut fast = particles.clone();
        fast.speed = 2.;
        base.reverse = false;
        field.bind(&base, &fast, 9, 32, 20, false);
        assert_eq!(field.velocity(12, Vec3::X * 2.).x, 11.);
        assert_eq!(field.velocity(10, Vec3::X * 2.).x, 9.);
        assert_eq!(field.velocity(5, Vec3::X * 2.), Vec3::ZERO);
    }
    #[test]
    fn grid_and_visibility() {
        let mut v = Field::default();
        let mut data = vec![[0.; 4]; RES.pow(3)];
        for (i, f) in data.iter_mut().enumerate() {
            f[0] = (i % RES) as f32;
        }
        v.record(5, data, Mat4::from_scale(Vec3::splat(2.)));
        assert_eq!(
            v.velocity(5, Vec3::ZERO),
            Vec3::new((RES - 1) as f32, 0., 0.)
        );
        assert_eq!(v.velocity(4, Vec3::ZERO), Vec3::ZERO);
        let mut profile = vec![0; 16];
        profile[8..].fill(255);
        v.profile(1, 0., 1., 1., profile);
        assert_eq!(v.transmission(0, 0, 1.), 1.);
        assert_eq!(v.transmission(0, 0, 0.), 0.5);
        assert_eq!(v.transmission(0, 0, -1.), 0.);
    }
}
