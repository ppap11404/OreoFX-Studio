// SPDX-License-Identifier: GPL-3.0-only
//! Screen-independent reveal for a rigid or skinned scene instance. Classify
//! fragments in the bind pose; the camera, animation, object hierarchy and
//! projected shadow all use the same scalar field and the same cut.
use super::{motion::io::SkinMesh, *};
use glam::Vec3Swizzles;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Phase {
    keys: BTreeMap<usize, f32>,
    axis: [f32; 3],
    color: [u8; 3],
    noise: f32,
    frequency: f32,
    width: f32,
    emission: f32,
}
impl Default for Phase {
    fn default() -> Self {
        Self {
            keys: BTreeMap::new(),
            axis: [0., 1., 0.],
            color: [68, 236, 255],
            noise: 0.15,
            frequency: 9.,
            width: 0.045,
            emission: 2.,
        }
    }
}
impl Phase {
    pub(crate) fn valid(&self) -> bool {
        (1..=4096).contains(&self.keys.len())
            && self
                .keys
                .iter()
                .all(|(&i, t)| i < 20480 && (0.0..=1.).contains(t))
            && self.axis.iter().all(|c| c.abs() <= 10_000.)
            && Vec3::from(self.axis).length_squared() > 1e-12
            && (0.0..=1.).contains(&self.noise)
            && (0.01..=128.).contains(&self.frequency)
            && (0.0..=1.).contains(&self.width)
            && (0.0..=32.).contains(&self.emission)
    }
    pub(crate) fn progress(&self, frame: usize) -> f32 {
        let (Some((&i, &a)), Some((&j, &b))) = (
            self.keys
                .range(..=frame)
                .next_back()
                .or_else(|| self.keys.first_key_value()),
            self.keys
                .range(frame..)
                .next()
                .or_else(|| self.keys.last_key_value()),
        ) else {
            return 1.;
        };
        if i == j {
            return a;
        }
        // Integer weights make a reversed transition exactly retrace the
        // forward one. Rounding a-b before blending could flip an edge pixel.
        ((a as f64 * (j - frame) as f64 + b as f64 * (frame - i) as f64) / (j - i) as f64) as f32
    }
    pub(super) fn sample(&self, frame: usize) -> Sample {
        Sample {
            progress: self.progress(frame),
            axis: Vec3::from(self.axis).normalize_or_zero(),
            color: Vec3::from(self.color.map(|x| x as f32 / 255.)),
            noise: self.noise,
            frequency: self.frequency,
            width: self.width,
            emission: self.emission,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Sample {
    pub(super) progress: f32,
    axis: Vec3,
    color: Vec3,
    noise: f32,
    frequency: f32,
    width: f32,
    emission: f32,
}

pub(super) struct Gate {
    sample: Sample,
    center: Vec3,
    inverse: f32,
    sweep: Vec3,
    cutoff: f32,
}

fn bind_palette(mesh: &SkinMesh, bind: &[Mat4]) -> Vec<Mat4> {
    mesh.joints.iter().map(|(id, b)| bind[*id] * *b).collect()
}

impl Gate {
    pub(super) fn new(sample: Sample, geometry: &[&SkinMesh], bind: &[Mat4]) -> Res<Self> {
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        for &q in geometry {
            let palette = bind_palette(q, bind);
            for v in &q.vertices {
                let p = model::point(v, &palette);
                if !p.is_finite() {
                    return Err("溶解材质的绑定点无效".into());
                }
                lo = lo.min(p);
                hi = hi.max(p);
            }
        }
        let size = (hi - lo).max_element();
        if !(1e-8..=1e9).contains(&size) {
            return Err("溶解材质需要有效的模型范围".into());
        }
        // A single isotropic scale preserves noise aspect. Project the local
        // box separately, so a thin vehicle still takes the full key interval.
        let inverse = 1. / size;
        let span = sample.axis.abs().dot(hi - lo) * inverse;
        let sweep = sample.axis / span.max(1e-6);
        let cutoff = (sample.progress - 0.5) * (1. + sample.noise);
        Ok(Self {
            sample,
            center: (lo + hi) * 0.5,
            inverse,
            sweep,
            cutoff,
        })
    }

    pub(super) fn coordinates(&self, q: &SkinMesh, bind: &[Mat4]) -> Vec<Vec3> {
        let palette = bind_palette(q, bind);
        q.vertices
            .iter()
            .map(|v| (model::point(v, &palette) - self.center) * self.inverse)
            .collect()
    }

    pub(super) fn at(&self, p: Vec3) -> Option<f32> {
        let d = self.cutoff - self.sweep.dot(p);
        let band = self.sample.noise * 0.5;
        if d < -band {
            return None;
        }
        if d >= band + self.sample.width {
            return Some(0.);
        }
        // The interior is coherent across a triangle seam and the contour
        // moves monotonically. No per-frame or per-pixel random numbers.
        let q = p * self.sample.frequency + Vec3::new(2.72, -3.15, 6.53);
        let jitter = if band > 0. {
            0.66 * noise(q)
                + 0.24 * noise(q.zxy() * 2.17 + 11.8)
                + 0.10 * noise(q.yzx() * 4.63 - 7.4)
        } else {
            0.
        };
        let margin = d + band * jitter;
        if margin < 0. {
            return None;
        }
        if self.sample.width <= 0. || margin >= self.sample.width {
            return Some(0.);
        }
        let t = 1. - margin / self.sample.width;
        // A narrow hot filament rides a soft, colored fringe. Fade it
        // around both endpoints so no solid color appears on the last frame.
        let ends = (self.sample.progress.min(1. - self.sample.progress) * 16.).min(1.);
        Some(t * t * (0.61 + 0.39 * t.powi(6)) * self.sample.emission * ends)
    }
    pub(super) fn shade(&self, base: Vec3, edge: f32) -> Vec3 {
        let tint = self.sample.color;
        // Screen the diffuse surface towards the selected hue. Very bright
        // texels keep a little of their material value under the filament.
        let line = tint + (Vec3::ONE - tint) * (1. - (-edge * 0.43).exp());
        let strength = (1. - (-edge * 1.85).exp()).clamp(0., 1.);
        base.lerp(line, strength) + tint * (0.095 * edge.min(2.))
    }
}

fn noise(pos: Vec3) -> f32 {
    let lattice = pos.floor();
    let [i, j, k] = lattice.as_ivec3().to_array().map(|v| v as u32);
    let f = pos - lattice;
    let t = f * f * (Vec3::splat(3.) - 2. * f);
    let hash = |dx, dy, dz| {
        let mut h = i.wrapping_add(dx).wrapping_mul(0xb5297a4d)
            ^ j.wrapping_add(dy).wrapping_mul(0x68e31da4)
            ^ k.wrapping_add(dz).wrapping_mul(0x1b56c4e9);
        h = (h ^ (h >> 16)).wrapping_mul(0x7feb352d);
        h = (h ^ (h >> 15)).wrapping_mul(0x846ca68b);
        (h ^ (h >> 16)) as f32 * (2. / u32::MAX as f32) - 1.
    };
    let row = |y, z| hash(0, y, z) * (1. - t.x) + hash(1, y, z) * t.x;
    let slab = |z| row(0, z) * (1. - t.y) + row(1, z) * t.y;
    slab(0) * (1. - t.z) + slab(1) * t.z
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reversed_phase_keys_retrace_every_tick() {
        for (a, b) in [(0., 1.), (0.085, 0.735), (0.91, 0.27)] {
            let material = Phase {
                keys: BTreeMap::from([(2, a), (32, b), (41, b), (71, a)]),
                ..Default::default()
            };
            for i in 0..=30 {
                assert_eq!(
                    material.progress(i + 2).to_bits(),
                    material.progress(71 - i).to_bits()
                );
                assert_eq!(material.progress(0), a);
                assert_eq!(material.progress(34), b);
                assert_eq!(material.progress(72), a);
            }
        }
    }
}
