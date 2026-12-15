// SPDX-License-Identifier: GPL-3.0-only
//! Seeded, world-space discharges. Geometry is sampled independently of output
//! resolution and camera. Only the antialiased core and bloom are screen-space.
use crate::project::Project;
use glam::{Vec2, Vec3};
use std::f32::consts::TAU;

#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Electric {
    pub enabled: bool,
    pub color: [u8; 3],
    pub power: f32,
    pub ring: f32,
    pub radial: f32,
    pub shell: f32,
    pub radius: f32,
    pub height: f32,
    pub shell_radius: f32,
    pub width: f32,
    pub roughness: f32,
    pub branches: f32,
    pub glow: f32,
    pub speed: f32,
    pub count: f32,
    pub cloud: f32,
    pub occlusion: f32,
    pub scatter: f32,
    pub white_flash: f32,
    pub black_flash: f32,
}
impl Default for Electric {
    fn default() -> Self {
        Self {
            enabled: false,
            color: [50, 158, 255],
            power: 1.,
            ring: 1.,
            radial: 0.8,
            shell: 0.9,
            radius: 0.62,
            height: 0.32,
            shell_radius: 0.24,
            width: 1.2,
            roughness: 1.,
            branches: 1.,
            glow: 1.,
            speed: 1.,
            count: 12.,
            cloud: 0.,
            occlusion: 1.,
            scatter: 1.,
            white_flash: 0.,
            black_flash: 0.,
        }
    }
}
impl Electric {
    pub fn valid(&self) -> bool {
        (0.0..=8.).contains(&self.power)
            && (0.0..=3.).contains(&self.ring)
            && (0.0..=3.).contains(&self.radial)
            && (0.0..=3.).contains(&self.shell)
            && (0.0..=3.).contains(&self.radius)
            && (0.0..=2.).contains(&self.height)
            && (0.0..=2.).contains(&self.shell_radius)
            && (0.1..=6.).contains(&self.width)
            && (0.0..=3.).contains(&self.roughness)
            && (0.0..=3.).contains(&self.branches)
            && (0.0..=6.).contains(&self.glow)
            && (0.0..=5.).contains(&self.speed)
            && (1.0..=32.).contains(&self.count)
            && (0.0..=3.).contains(&self.cloud)
            && (0.0..=4.).contains(&self.occlusion)
            && (0.0..=6.).contains(&self.scatter)
            && (0.0..=1.).contains(&self.white_flash)
            && (0.0..=1.).contains(&self.black_flash)
    }
    pub fn insert_flash(&mut self, tracks: &mut [crate::animation::Track], start: usize) {
        use crate::animation::Ease;
        use crate::project::MAX_FRAMES;
        if start + 2 >= MAX_FRAMES {
            return;
        }
        self.enabled = true;
        if self.white_flash == 0. {
            self.white_flash = 1.;
        }
        if self.black_flash == 0. {
            self.black_flash = 1.;
        }
        for (idx, white) in [(59, true), (60, false)] {
            let t = &mut tracks[idx];
            if start > 0 && t.frames().next().is_none_or(|f| f >= start) {
                t.set(0, 0, Ease::Hold);
            }
            let resume = if t.frames().next().is_none() {
                0
            } else {
                t.sample((start + 3) as f32).round() as u16
            };
            t.set(start, if white { 100 } else { 0 }, Ease::Hold);
            t.remove(start + 1);
            t.set(start + 2, if white { 0 } else { 100 }, Ease::Hold);
            if start + 3 < MAX_FRAMES && !t.has(start + 3) {
                t.set(start + 3, resume, Ease::Hold);
            }
        }
    }
    pub fn active(&self) -> bool {
        self.enabled
            && self.power > 0.
            && self.width > 0.
            && self.count > 0.
            && (self.ring > 0. || self.radial > 0. || self.shell > 0. || self.cloud > 0.)
    }
}
struct Random(u32);
impl Random {
    fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.0 >> 8) as f32 / 16777216.
    }
    fn jitter(&mut self) -> Vec3 {
        Vec3::new(self.unit(), self.unit(), self.unit()) * 2. - Vec3::ONE
    }
}
// Two distinct ray depths keep a bright rear arc from erasing a nearer one.
// The grid stores a square-root encoded world-space light field.
pub const LIGHT_SIZE: u32 = 64;
pub struct Discharge {
    pub strands: Vec<[f32; 4]>,
    pub field: Vec<u8>,
}
impl Discharge {
    fn new(n: usize) -> Self {
        Self {
            strands: vec![[0.; 4]; n * n],
            field: vec![0; LIGHT_SIZE.pow(3) as usize],
        }
    }
    fn insert(&mut self, i: usize, z: f32, strength: f32) {
        let pair = &mut self.strands[i];
        if strength > pair[0] {
            if (z - pair[1]).abs() > 0.025 {
                pair[2] = pair[0];
                pair[3] = pair[1];
            }
            pair[0] = strength;
            pair[1] = z;
        } else if strength > pair[2] && (z - pair[1]).abs() > 0.025 {
            pair[2] = strength;
            pair[3] = z;
        }
    }
    fn light(&mut self, v: Vec3, power: f32) {
        if power < 0.002 {
            return;
        }
        let n = LIGHT_SIZE as usize;
        let center = (v + Vec3::ONE) * (n as f32 * 0.5) - Vec3::splat(0.5);
        let lo = (center - Vec3::splat(7.)).ceil().max(Vec3::ZERO).as_uvec3();
        let hi = (center + Vec3::splat(8.))
            .min(Vec3::splat(n as f32))
            .max(Vec3::ZERO)
            .as_uvec3();
        let peak = power.sqrt() * 125.;
        for z in lo.z..hi.z {
            let dz = (z as f32 - center.z).powi(2);
            for y in lo.y..hi.y {
                let d2 = dz + (y as f32 - center.y).powi(2);
                if d2 >= 49. {
                    continue;
                }
                let row = (z as usize * n + y as usize) * n;
                for x in lo.x..hi.x {
                    let d = d2 + (x as f32 - center.x).powi(2);
                    if d < 49. {
                        let value = peak * (1. - d / 49.) / (1. + 0.155 * d);
                        let k = row + x as usize;
                        self.field[k] = self.field[k].max(value as u8);
                    }
                }
            }
        }
    }
}
struct Canvas {
    e: Electric,
    discharge: Discharge,
    n: usize,
    scale: f32,
    center: Vec2,
    right: Vec3,
    up: Vec3,
    front: Vec3,
}
fn polar(a: f32) -> Vec3 {
    Vec3::new(a.cos(), 0., a.sin())
}
impl Canvas {
    fn project(&self, v: Vec3) -> Vec2 {
        self.center + Vec2::new(self.right.dot(v), -self.up.dot(v)) * self.scale
    }
    // Integrate thin strands over a pixel. Max prevents bright beads at joints.
    fn stroke(&mut self, a: Vec3, b: Vec3, width: f32, energy: f32) {
        let origin = Vec3::from(crate::mesh::ORIGIN);
        let z = self.front.dot(a + origin);
        let dz = self.front.dot(b - a);
        if self.e.scatter > 0. {
            let samples = (b.distance(a) * 38.).ceil().clamp(1., 12.) as usize;
            for j in 0..samples {
                self.discharge.light(
                    origin + a.lerp(b, (j as f32 + 0.5) / samples as f32),
                    energy * width.min(3.),
                );
            }
        }
        let a = self.project(a);
        let b = self.project(b);
        let r = width.min(12.) * self.n as f32 / 1024.;
        let sigma = (r * r * 0.6 + 0.18).sqrt();
        let intensity = energy * (r / sigma).min(1.);
        let extent = Vec2::splat(2.55 * sigma);
        let lo = (a.min(b) - extent).floor().max(Vec2::ZERO);
        let hi = (a.max(b) + extent).ceil().min(Vec2::splat(self.n as f32));
        let d = b - a;
        let norm = d.length_squared().max(0.00001).recip();
        let falloff = 0.5 / (sigma * sigma);
        for y in lo.y as usize..hi.y as usize {
            for x in lo.x as usize..hi.x as usize {
                let v = Vec2::new(x as f32, y as f32) - a;
                let t = (v.dot(d) * norm).clamp(0., 1.);
                let f = (v - d * t).length_squared() * falloff;
                if f > 3.5 {
                    continue;
                }
                let i = y * self.n + x;
                self.discharge.insert(i, z + dz * t, intensity * (-f).exp());
            }
        }
    }
    fn bolt(
        &mut self,
        rng: &mut Random,
        path: impl Fn(f32) -> Vec3,
        amplitude: f32,
        gain: f32,
        weight: f32,
    ) {
        if gain < 0.003 || amplitude <= 0. {
            return;
        }
        let mut knots = [Vec3::ZERO; 33];
        let amp = amplitude * self.e.roughness.min(4.);
        let width = self.e.width * weight;
        let gain = gain * (0.73 + 0.54 * rng.unit());
        for step in [16, 8, 4, 2, 1] {
            for i in (step..32).step_by(step * 2) {
                knots[i] = (knots[i - step] + knots[i + step]) * 0.5
                    + rng.jitter() * amp * (step as f32 / 16.).powf(0.79);
            }
        }
        for (i, k) in knots.iter_mut().enumerate() {
            *k += path(i as f32 / 32.);
        }
        for pair in knots.windows(2) {
            self.stroke(pair[0], pair[1], width, gain);
        }
        let forks = (self.e.branches.min(4.) * 2.2 + rng.unit()) as usize;
        for _ in 0..forks {
            let j = 3 + (rng.unit() * 25.) as usize;
            let mut at = knots[j];
            let drift = (knots[j + 3] - knots[j]) * 0.45 + rng.jitter() * amplitude * 0.38;
            for k in 0..9 {
                let to = at + drift + rng.jitter() * amp * 0.35;
                let taper = 1. - k as f32 / 10.;
                self.stroke(at, to, width * (0.16 + 0.57 * taper), gain * 0.82 * taper);
                at = to;
            }
        }
    }
    fn group(&mut self, seed: u32, id: usize, n: usize, time: f32) {
        let e = self.e;
        let mut local = Random(seed.wrapping_mul(7919) ^ (id as u32).wrapping_mul(0x9e3779b9));
        let phase = time * (0.84 + 0.31 * local.unit()) + local.unit();
        let spacing = TAU / n as f32;
        let start = (id as f32 + 0.18 * local.unit()) * spacing;
        for next in 0..2 {
            let age = (phase.fract() - next as f32).abs();
            let pulse = (1. - age * age * (3. - 2. * age)).sqrt();
            if pulse < 0.02 {
                continue;
            }
            let mut rng = Random(local.0 ^ (phase as u32 + next).wrapping_mul(0xa511e9b3));
            // During a strike keep only the dominant radial path. A simultaneous
            // crossfade would print a second, parallel black stroke.
            let strike = e.white_flash.max(e.black_flash);
            let radial_weight = if next == (phase.fract() >= 0.5) as u32 {
                1.
            } else {
                1. - strike
            };
            let energy = pulse * e.power;
            let angle = start + spacing * (rng.unit() - 0.5) * 0.55;
            let arc = spacing * (0.76 + rng.unit() * 0.54);
            let radius = e.radius * (0.965 + 0.066 * rng.unit());
            let span = radius * arc.min(1.);
            // Keep the three random streams independent of layer toggles.
            // A short localized discharge, with a moving, intensely lit knot.
            if e.cloud > 0. && e.shell_radius > 0. {
                let mut storm = Random(rng.0 ^ 0x27b41e7d);
                let pulse = (1. - age).powi(3);
                let flash = e.power * e.cloud * pulse * (0.11 + storm.unit().powi(3) * 2.5);
                let r = e.shell_radius;
                let head = Vec3::Y * e.height
                    + polar(angle) * r * (0.26 + 0.63 * storm.unit())
                    + Vec3::Y * (storm.unit() - 0.5) * r * 0.87;
                let drift = storm.jitter() * r * 0.19;
                let at = head + drift * (phase.fract() - next as f32);
                let length = drift.length().max(0.02);
                self.bolt(
                    &mut storm,
                    |t| at + drift * (t - 0.42),
                    length * 0.16,
                    flash,
                    1.28,
                );
                self.stroke(at, at, e.width * 2.55, flash * 1.93);
            }
            let mut ground = Random(rng.0 ^ 0xc169436b);
            let mut contact = Random(rng.0 ^ 0x753a6c51);
            let knot = 0.09 + ground.unit().powi(2) * 1.82;
            self.bolt(
                &mut ground,
                |t| polar(angle + arc * t) * radius,
                span * 0.098,
                energy * e.ring * knot,
                1.,
            );
            let inner = radius * (0.84 + 0.14 * ground.unit());
            self.bolt(
                &mut ground,
                |t| polar(angle + arc * t * 0.89) * inner,
                span * 0.165,
                energy * e.ring * knot * 0.63,
                0.82,
            );
            // A shorter return stroke and a wider corona where the two meet.
            if knot > 0.55 && span > 0. && e.ring > 0. {
                let hot = angle + arc * 0.45;
                let spot = polar(hot) * radius;
                self.stroke(spot, spot, e.width * 2.9, energy * e.ring * knot * 0.86);
                self.bolt(
                    &mut ground,
                    |t| {
                        polar(hot + arc * t * 0.48) * (radius - span * 0.12 * t)
                            + Vec3::Y * span * 0.14 * (t * TAU * 0.5).sin()
                    },
                    span * 0.12,
                    energy * e.ring * knot,
                    1.38,
                );
            }
            let end = polar(angle) * radius;
            if id % 3 == 0 && e.radial > 0. && radial_weight > 0. {
                let root = Vec3::Y * e.height + polar(angle + 0.33) * e.shell_radius * 0.66;
                let span = root.distance(end);
                let lift = contact.unit() * 0.29;
                self.bolt(
                    &mut contact,
                    |t| root.lerp(end, t) + Vec3::Y * (TAU * 0.5 * t).sin() * span * lift,
                    span * 0.106,
                    energy * e.radial * radial_weight,
                    1.18,
                );
                self.stroke(
                    end,
                    end,
                    e.width * 3.6,
                    energy * e.radial * radial_weight * 1.6,
                );
            }
            let lat = (rng.unit() - 0.74) * 1.9;
            let turn = (rng.unit() - 0.5) * 2.6;
            let length = 0.45 + rng.unit() * 1.4;
            let r = e.shell_radius * (0.98 + 0.12 * rng.unit());
            self.bolt(
                &mut rng,
                |t| {
                    let h = lat + length * t;
                    Vec3::Y * (e.height + h.sin() * r) + polar(angle + turn * t) * (h.cos() * r)
                },
                r * 0.148,
                energy * e.shell,
                0.84,
            );
        }
    }
}
// Successive half-resolution box filters keep the cost independent of halo width.
struct Halo {
    n: usize,
    data: Vec<f32>,
}
impl Halo {
    fn down(n: usize, src: &[f32]) -> Self {
        let m = n.div_ceil(2);
        let mut data = vec![0.; m * m];
        for y in 0..m {
            for x in 0..m {
                let a = 2 * y * n;
                let b = (2 * y + 1).min(n - 1) * n;
                let u = x * 2;
                let v = (u + 1).min(n - 1);
                data[y * m + x] = (src[a + u] + src[a + v] + src[b + u] + src[b + v]) * 0.25;
            }
        }
        Self { n: m, data }
    }
    fn sample(&self, x: f32, y: f32) -> f32 {
        let pos = Vec2::new(x, y) * self.n as f32 - Vec2::splat(0.5);
        let uv = pos.max(Vec2::ZERO);
        let a = uv.x as usize;
        let b = uv.y as usize;
        let f = uv - uv.floor();
        let at = |row: usize| {
            let i = row * self.n;
            self.data[i + a] * (1. - f.x) + self.data[i + (a + 1).min(self.n - 1)] * f.x
        };
        at(b) * (1. - f.y) + at((b + 1).min(self.n - 1)) * f.y
    }
}
pub fn raster(p: &Project, source: &Project, frame: usize, w: u32) -> Discharge {
    let mut e = p.electric;
    let frame = source.flash_anchor(frame);
    let flash = e.white_flash.max(e.black_flash);
    e.width *= 1. + flash * 0.23;
    let n = w as usize;
    let (sa, ca) = p.yaw.to_radians().sin_cos();
    let (se, ce) = p.elevation.to_radians().sin_cos();
    let half = w as f32 * 0.5;
    let up = Vec3::new(-sa * se, ce, -ca * se);
    let right = Vec3::new(ca, 0., -sa);
    let mut ink = Canvas {
        e,
        n,
        discharge: Discharge::new(n),
        right,
        up,
        front: right.cross(up),
        scale: half * p.zoom,
        center: Vec2::new(1., 1. + p.offset - crate::mesh::ORIGIN[1] * ce * p.zoom) * half
            - Vec2::splat(0.5),
    };
    let count = e.count.round().clamp(1., 36.) as usize;
    // Integrating the rate keeps paused discharges at their current phase.
    let speed = &source.curves[53];
    let phase = if speed.frames().next().is_none() {
        frame as f32 * e.speed
    } else {
        (0..frame).map(|t| speed.sample(t as f32)).sum::<f32>() * 0.01 * source.electric.speed
    };
    for id in 0..count {
        ink.group(p.seed, id, count, phase * 0.245);
    }
    ink.discharge
}
// Bloom is built from the surviving strands only, after smoke extinction.
pub fn composite(e: Electric, w: u32, core: &[f32], pixels: &mut [u8]) {
    let n = w as usize;
    let mut mip = Halo::down(n, core);
    while mip.n > 128 {
        mip = Halo::down(mip.n, &mip.data);
    }
    let mid = Halo::down(mip.n, &mip.data);
    let wide = Halo::down(mid.n, &mid.data);
    let white = e.white_flash;
    let black = e.black_flash;
    let color =
        Vec3::from_array(e.color.map(|c| c as f32 / 255.)).lerp(Vec3::new(0.72, 0.89, 1.), white);
    for (i, pix) in pixels.chunks_exact_mut(4).enumerate() {
        let x = ((i % n) as f32 + 0.5) / w as f32;
        let y = ((i / n) as f32 + 0.5) / w as f32;
        let halo =
            e.glow * (mip.sample(x, y) * 1.4 + mid.sample(x, y) * 0.94 + wide.sample(x, y) * 0.78);
        let light =
            core[i] * (3.1 + white * 3.7 + black * 3.7) + halo * (1. + 0.4 * white) * (1. - black);
        if light < 0.002 {
            continue;
        }
        let alpha = 1. - (-light).exp();
        let hue = color.lerp(Vec3::ONE, 1. - (-core[i] * (2.25 + white * 7.)).exp());
        let old = pix[3] as f32 / 255.;
        let result = old + alpha * (1. - old);
        for k in 0..3 {
            let base = old * pix[k] as f32 / 255.;
            // A dark stroke needs source-over blending: additive black is invisible.
            let bright = base + (1. - base) * hue[k] * alpha;
            let ink = base * (1. - alpha) + alpha * [0.006, 0.009, 0.018][k];
            pix[k] = ((bright + (ink - bright) * black) * 255. / result).round() as u8;
        }
        pix[3] = (result * 255.).round() as u8;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn render(p: &Project, f: usize) -> Vec<u8> {
        let mut bytes = vec![0; 128 * 128 * 4];
        let sample = p.evaluated(f);
        if sample.electric.active() {
            let map = raster(&sample, p, f, 128);
            let core = map.strands.iter().map(|p| p[0]).collect::<Vec<_>>();
            composite(sample.electric, 128, &core, &mut bytes);
        }
        bytes
    }
    #[test]
    fn arcs_are_repeatable_and_rotatable() {
        let mut p = Project::preset(0);
        assert!(render(&p, 8).iter().all(|v| *v == 0));
        p.electric.enabled = true;
        let a = render(&p, 8);
        assert!(a.iter().any(|v| *v > 200));
        assert_eq!(a, render(&p, 8));
        assert_ne!(a, render(&p, 9));
        p.yaw += 45.;
        assert_ne!(a, render(&p, 8));
        p.curves[53] = crate::animation::Track::shape(&[(0, 100), (8, 0)]);
        assert_eq!(render(&p, 8), render(&p, 15));
        p.electric.speed = 0.;
        assert_eq!(render(&p, 8), render(&p, 9));
        p.curves[42].set(8, 0, crate::animation::Ease::Linear);
        assert!(render(&p, 8).iter().all(|v| *v == 0));
    }
    #[test]
    fn flash_pair_reuses_shape_and_restores_normal_arc() {
        let mut p = Project::preset(0);
        p.electric.enabled = true;
        p.curves[42] = crate::animation::Track::shape(&[(9, 100), (11, 0), (12, 100)]);
        let before = render(&p, 8);
        let after = render(&p, 12);
        p.electric.insert_flash(&mut p.curves, 9);
        assert_eq!(before, render(&p, 8));
        assert_eq!(after, render(&p, 12));
        let w = render(&p, 9);
        let b = render(&p, 11);
        assert_eq!(w, render(&p, 10));
        assert_eq!(w, render(&p, 9));
        let mut hits = 0;
        for (light, shadow) in w.chunks_exact(4).zip(b.chunks_exact(4)) {
            if shadow[3] > 200 {
                assert!(shadow[0] < 10 && light[0] > 210 && light[3] >= shadow[3]);
                hits += 1;
            }
        }
        assert!(hits > 50);
        let mut first = Project::preset(0);
        first.electric.insert_flash(&mut first.curves, 0);
        assert_eq!(first.evaluated(3).electric.white_flash, 0.);
        assert_eq!(first.evaluated(3).electric.black_flash, 0.);
    }
    #[test]
    fn independent_channels() {
        let mut p = Project::preset(0);
        p.electric.enabled = true;
        for i in 0..4 {
            let mut values = [0.; 4];
            values[i] = 1.;
            [
                p.electric.ring,
                p.electric.radial,
                p.electric.shell,
                p.electric.cloud,
            ] = values;
            assert!(render(&p, 6).iter().any(|v| *v > 140));
        }
        p.electric.count = 33.;
        assert!(!p.valid());
    }
}
