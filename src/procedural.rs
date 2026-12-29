// SPDX-License-Identifier: GPL-3.0-only
//! A small time-varying source lattice. Scripts compile away before simulation.
//! The solver only ever sees bounded floats and the existing animated jet pose.

use crate::{
    layers::Content,
    project::{MAX_FRAMES, Project},
};
use glam::Vec3;
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{Error, SeqAccess, Visitor},
};
use std::fmt;

pub const SIDE: usize = 7;
pub const MAX_SIDE: usize = 33;
pub const MAX_CELLS: usize = 524_288;
pub const MAX_KEYS: usize = 64;
pub const MAX_SOURCES: usize = 4;
const STRIDE: usize = 6;
pub(crate) const WORDS: usize = STRIDE * MAX_SOURCES;
pub(crate) const BUFFER_BYTES: u64 = (16 * MAX_SOURCES * MAX_SIDE.pow(3)) as u64;

// xyz = local acceleration per frame. w = scalar source mask.
// The axis visitor rejects long rows before accepting the next full plane.
type Cell = [f32; 4];
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(transparent)]
struct Axis<T>(Vec<T>);
impl<'de, T: Deserialize<'de>> Deserialize<'de> for Axis<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for V<T> {
            type Value = Axis<T>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("A field axis with 7..33 samples")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
                let mut a = Vec::new();
                while let Some(x) = seq.next_element()? {
                    if a.len() >= MAX_SIDE {
                        return Err(A::Error::custom("Field axis too long"));
                    }
                    a.push(x);
                }
                if a.len() < SIDE {
                    return Err(A::Error::custom("Field axis too short"));
                }
                Ok(Axis(a))
            }
        }
        d.deserialize_seq(V(std::marker::PhantomData))
    }
}
type Lattice = Axis<Axis<Axis<Cell>>>;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
struct Key {
    frame: usize,
    cells: Lattice,
}

impl Key {
    fn valid(&self) -> bool {
        let n = self.cells.0.len();
        self.frame < MAX_FRAMES
            && self.cells.0.iter().all(|z| {
                z.0.len() == n
                    && z.0
                        .iter()
                        .all(|y| y.0.len() == n && y.0.iter().all(valid_sample))
            })
    }
    fn data(&self) -> impl Iterator<Item = &Cell> {
        self.cells
            .0
            .iter()
            .flat_map(|z| z.0.iter().flat_map(|y| y.0.iter()))
    }
}

pub fn valid_sample(c: &Cell) -> bool {
    c[..3].iter().all(|v| v.abs() <= 0.25) && (0.0..=8.).contains(&c[3])
}

// Immutable after validation. Project clones, edits and undo states share it.
#[derive(Clone, Debug, Serialize)]
#[serde(transparent)]
pub struct Field(Vec<Key>);
impl PartialEq for Field {
    fn eq(&self, b: &Self) -> bool {
        std::ptr::eq(self, b) || self.0 == b.0
    }
}
impl<'de> Deserialize<'de> for Field {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Field;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("1..64 strictly ordered, equally sized source lattices")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut a: A) -> Result<Field, A::Error> {
                let mut data = Vec::new();
                while let Some(k) = a.next_element::<Key>()? {
                    if data.len() >= MAX_KEYS
                        || !k.valid()
                        || (data.len() + 1) * k.cells.0.len().pow(3) > MAX_CELLS
                        || data.last().is_some_and(|v: &Key| {
                            v.frame >= k.frame || v.cells.0.len() != k.cells.0.len()
                        })
                    {
                        return Err(A::Error::custom("Invalid source field data or time order"));
                    }
                    data.push(k);
                }
                if data.is_empty() {
                    return Err(A::Error::custom("Expected a source key"));
                }
                Ok(Field(data))
            }
        }
        d.deserialize_seq(V)
    }
}
impl Field {
    pub fn bake(
        keys: &[usize],
        sample: impl FnMut(usize, [f64; 3]) -> Result<Cell, String>,
    ) -> Result<Self, String> {
        Self::bake_grid(keys, SIDE, sample)
    }
    pub fn bake_grid(
        keys: &[usize],
        n: usize,
        mut sample: impl FnMut(usize, [f64; 3]) -> Result<Cell, String>,
    ) -> Result<Self, String> {
        if !(SIDE..=MAX_SIDE).contains(&n) || keys.len().saturating_mul(n.pow(3)) > MAX_CELLS {
            return Err(
                "Use grid 7..33 and no more than 524288 total lattice cells per field".into(),
            );
        }
        if keys.is_empty()
            || keys.len() > MAX_KEYS
            || keys.windows(2).any(|w| w[0] >= w[1])
            || keys[keys.len() - 1] >= MAX_FRAMES
        {
            return Err("Expected 1..64 increasing field frames".into());
        }
        let mut data = Vec::with_capacity(keys.len());
        for &frame in keys {
            let mut cells = Axis(vec![Axis(vec![Axis(vec![[0.; 4]; n]); n]); n]);
            for (z, plane) in cells.0.iter_mut().enumerate() {
                for (y, row) in plane.0.iter_mut().enumerate() {
                    for (x, cell) in row.0.iter_mut().enumerate() {
                        let coord = [x, y, z].map(|i| 2. * i as f64 / (n - 1) as f64 - 1.);
                        *cell = sample(frame, coord)
                            .map_err(|e| format!("Field F{frame} at {coord:?}: {e}"))?;
                        if !valid_sample(cell) {
                            return Err(format!(
                                "Field F{frame} at {coord:?}: acceleration must be ±0.25 per axis and density 0..8"
                            ));
                        }
                    }
                }
            }
            data.push(Key { frame, cells });
        }
        Ok(Self(data))
    }
    pub fn summary(&self) -> serde_json::Value {
        let (mut density, mut speed) = (0.0f32, 0.0f32);
        for key in &self.0 {
            for cell in key.data() {
                density = density.max(cell[3]);
                speed = speed.max(Vec3::from_slice(cell).length());
            }
        }
        serde_json::json!({
            "size":self.0[0].cells.0.len(),
            "frames":self.0.iter().map(|k| k.frame).collect::<Vec<_>>(),
            "peak_density":density, "peak_acceleration":speed,
        })
    }
    fn fill(&self, frame: usize, cells: &mut [Cell]) {
        let i = self.0.partition_point(|k| k.frame <= frame);
        let a = &self.0[i.saturating_sub(1)];
        let b = &self.0[i.min(self.0.len() - 1)];
        let weight = if a.frame == b.frame {
            0.
        } else {
            (frame - a.frame) as f32 / (b.frame - a.frame) as f32
        };
        let ac = a.data();
        let bc = b.data();
        for ((out, l), r) in cells.iter_mut().zip(ac).zip(bc) {
            *out = std::array::from_fn(|j| l[j] + (r[j] - l[j]) * weight);
        }
    }
}

// Keep the full Settings uniform below the 16 KiB downlevel limit.
const _: () = assert!(crate::project::UNIFORM_WORDS * 16 <= 16 * 1024);
pub(crate) fn words(p: &Project, t: usize) -> Vec<Cell> {
    let mut words = vec![[0.; 4]; WORDS];
    let mut slots = words.chunks_exact_mut(STRIDE);
    let mut offset = 0;
    for l in p.stack.injectors() {
        let Content::Jet(jet) = &l.content else {
            continue;
        };
        let Some(field) = &jet.field else { continue };
        let s = &l.strip;
        if !p.stack.active(s) || !s.covers(t, p.frames) {
            continue;
        }
        let pose = s.sample(t, p.frames);
        let power = pose.gain * pose.opacity;
        if power <= 0. {
            continue;
        }
        let Some(slot) = slots.next() else { break };
        let transform = pose.particle_model();
        let center = transform.transform_point3(Vec3::ZERO);
        slot[0] = center.extend(pose.scale * jet.radius).to_array();
        for (i, axis) in [Vec3::X, Vec3::Y, Vec3::Z].into_iter().enumerate() {
            let dir = transform.transform_vector3(axis) / pose.scale;
            slot[i + 1] = dir.extend(jet.velocity[i]).to_array();
        }
        slot[4] = [jet.density, jet.heat, jet.fuel, power];
        let side = field.0[0].cells.0.len();
        slot[5] = [jet.swirl, jet.turbulence, side as f32, offset as f32];
        offset += side.pow(3);
    }
    words
}

/// Packed in the same order as the small descriptors above. Neither large
/// uniforms nor fixed downsampling are needed when a single jet is complex.
pub(crate) fn lattice(p: &Project, t: usize) -> Vec<Cell> {
    let mut cells = Vec::new();
    for l in p.stack.injectors() {
        let Content::Jet(j) = &l.content else {
            continue;
        };
        let Some(field) = &j.field else { continue };
        let s = &l.strip;
        if !p.stack.active(s) || !s.covers(t, p.frames) {
            continue;
        }
        let pose = s.sample(t, p.frames);
        if pose.gain * pose.opacity <= 0. {
            continue;
        }
        let at = cells.len();
        cells.resize(at + field.0[0].cells.0.len().pow(3), [0.; 4]);
        let frame = s.source_time(t, p.layer_source_length(s.id));
        field.fill(frame, &mut cells[at..]);
    }
    cells
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn native_field_respects_pose_retime_and_visibility() {
        let data = Field::bake(&[0, 4], |t, [x, y, z]| {
            Ok([x as f32 * 0.05, y as f32 * 0.1, z as f32 * 0.2, t as f32])
        })
        .unwrap();
        let mut p = Project::preset(0);
        let id = p.add_layer("jet", 0).unwrap();
        let layer = p.stack.layer_mut(id).unwrap();
        let Content::Jet(j) = &mut layer.content else {
            unreachable!()
        };
        j.field = Some(Arc::new(data));
        j.radius = 0.5;
        layer.strip.pose.scale = 0.75;
        layer.strip.pose.position = [0.15, 0.36, 0.];
        layer.strip.start = 4;
        layer.strip.end = Some(6);
        layer.strip.speed = 2.;
        layer.strip.source_frames = Some(5);
        assert_eq!(words(&p, 3)[0][3], 0.);
        let w = words(&p, 5);
        assert_eq!(w.len(), WORDS);
        assert_eq!(w[0], [0.15, 0., 0., 0.375]);
        let cells = lattice(&p, 5);
        assert_eq!(cells[0], [-0.05, -0.1, -0.2, 2.]);
        assert_eq!(cells[SIDE.pow(3) - 1], [0.05, 0.1, 0.2, 2.]);
        assert_eq!(lattice(&p, 6)[0][3], 4.);
        assert_eq!(words(&p, 7)[0][3], 0.);
        assert!(p.inject_words(5).iter().all(|c| *c == [0.; 4]));
        let r: Project = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert_eq!(p, r);
        p.stack.get_mut(id).unwrap().enabled = false;
        assert_eq!(words(&p, 5)[0][3], 0.);
        assert!(!p.same_simulation(&r));
    }

    #[test]
    fn invalid_fields_never_reach_gpu() {
        assert!(Field::bake(&[5, 5], |_, _| Ok([0.; 4])).is_err());
        assert!(Field::bake(&[0], |_, _| Ok([0.251, 0., 0., 0.])).is_err());
        assert!(Field::bake(&[0], |_, _| Ok([0., 0., 0., -0.5])).is_err());
        let q = Field::bake(&[0], |_, _| Ok([0.; 4])).unwrap();
        let mut j = serde_json::to_value(q).unwrap();
        j[0]["cells"][1][1][1][2] = serde_json::json!(1.2);
        assert!(serde_json::from_value::<Field>(j).is_err());
        assert!(serde_json::from_str::<Field>("[]").is_err());
    }

    #[test]
    #[ignore = "GPU"]
    fn baked_field_injects_and_advects_ink() -> Result<(), String> {
        let gpu = crate::gpu::Gpu::new(128)?;
        let mut p = Project::preset(0);
        p.grid = 128;
        p.fluid.jets_only = true;
        p.fx.wave = false;
        p.shading.show_sparks = false;
        let id = p.add_layer("jet", 0)?;
        let make = |vx: f32| {
            Field::bake(&[0], |_, [x, y, z]| {
                let width = (x * x + y * y + z * z) as f32;
                Ok([vx, 0., 0., (1. - width * 2.).max(0.) * 2.])
            })
        };
        let set = |p: &mut Project, vx: f32| -> Result<(), String> {
            let l = p.stack.layer_mut(id).unwrap();
            let Content::Jet(j) = &mut l.content else {
                unreachable!()
            };
            j.field = Some(Arc::new(make(vx)?));
            j.radius = 0.3;
            j.velocity = [0.; 3];
            j.turbulence = 0.;
            j.swirl = 0.;
            l.strip.pose.position = [0., 0.38, 0.];
            Ok(())
        };
        set(&mut p, 0.)?;
        let ink = gpu.frame(&p, 6, 256)?;
        assert!(ink.chunks_exact(4).filter(|rgba| rgba[3] > 24).count() > 100);
        let mut q = p.clone();
        set(&mut q, 0.048)?;
        assert!(!p.same_simulation(&q));
        let wind = gpu.frame(&q, 6, 256)?;
        assert!(
            wind.iter()
                .zip(&ink)
                .filter(|(a, b)| a.abs_diff(**b) > 3)
                .count()
                > 300
        );
        let mut still = p.clone();
        still.stack.get_mut(id).unwrap().enabled = false;
        let blank = gpu.frame(&still, 6, 256)?;
        assert!(blank.chunks_exact(4).all(|rgba| rgba[3] == 0));
        Ok(())
    }
}
