// SPDX-License-Identifier: GPL-3.0-only
//! Immutable, versioned field exchange for gas, water and particle programs.
//! Channel grids use cell centres in the [-1,1]^3 world volume. The packed
//! representation is also used in memory, so save/reopen never changes a seek.
use crate::project::{MAX_FRAMES, Project};
mod liquid_mask;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use flate2::{Compression, Decompress, FlushDecompress, Status, write::ZlibEncoder};
use glam::{Vec3, Vec4};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write,
    sync::Arc,
};

pub(crate) const CHANNEL_BUDGET: usize = 64 * 1024 * 1024; // signed 16-bit values
const MAX_WIRE: usize = 104 * 1024 * 1024;
const MAX_CHANNELS: usize = 24;
pub(crate) const MAX_GRID: usize = 64;
// One binding per physical input. No simultaneous writers to the same target.
// Five targets (four scalar, one vector) and at most one water mask per
// target. Offsets 24..28 in the 32-float header are zero for unmasked inputs.
const MASK_FLOATS: usize = crate::liquid::OCCUPANCY_GRID.pow(3).div_ceil(32) * 2;
pub(crate) const INJECTION_BYTES: u64 = (4 * (32 + MAX_GRID.pow(3) * 7 + MASK_FLOATS * 5)) as u64;

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Injection {
    #[default]
    None,
    Density,
    Temperature,
    Fuel,
    Velocity,
    Oxygen,
}
impl Injection {
    pub(crate) fn components(self) -> usize {
        if matches!(self, Self::Velocity) { 3 } else { 1 }
    }
    fn code(self) -> f32 {
        match self {
            Self::None => 0.,
            Self::Density => 1.,
            Self::Temperature => 2.,
            Self::Fuel => 3.,
            Self::Velocity => 4.,
            Self::Oxygen => 5.,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GridKey {
    pub frame: usize,
    peak: f32,
    packed: Arc<str>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    occupancy: Option<Arc<str>>,
    #[serde(skip)]
    solid: Option<Arc<[u32]>>,
    #[serde(skip)]
    data: Arc<[i16]>,
}
impl GridKey {
    pub(crate) fn new(frame: usize, values: &[f32]) -> Result<Self, String> {
        Self::encode(frame, values, false)
    }
    pub(crate) fn categorical(frame: usize, values: &[f32]) -> Result<Self, String> {
        if values.iter().any(|v| v.abs() > 32767. || v.fract() != 0.) {
            return Err("Collider material IDs for a field bake must be in 0..32767. Use field_probe for full u32 IDs.".into());
        }
        Self::encode(frame, values, true)
    }
    fn encode(frame: usize, values: &[f32], categorical: bool) -> Result<Self, String> {
        if values.is_empty()
            || values.len() > MAX_GRID.pow(3) * 4
            || frame >= MAX_FRAMES
            || values.iter().any(|x| !x.is_finite() || x.abs() > 1e6)
        {
            return Err("Field sample outside finite ±1e6 range, frame or lattice budget".into());
        }
        let peak = values.iter().map(|x| x.abs()).fold(0., f32::max);
        let mut compressed = ZlibEncoder::new(Vec::new(), Compression::fast());
        let data: Vec<i16> = values
            .iter()
            .map(|x| {
                if categorical && peak > 0. {
                    // Preserve all integer IDs, even when the peak is 32766
                    // and a half-code would be ambiguous in f32.
                    (*x as f64 / peak as f64 * 32767.).round() as i16
                } else if peak > 0. {
                    (x / peak * 32767.).round() as i16
                } else {
                    0
                }
            })
            .collect();
        let bytes = data
            .iter()
            .flat_map(|x| x.to_le_bytes())
            .collect::<Vec<_>>();
        compressed.write_all(&bytes).map_err(|e| e.to_string())?;
        let packed = STANDARD.encode(compressed.finish().map_err(|e| e.to_string())?);
        Ok(Self {
            frame,
            peak,
            packed: packed.into(),
            occupancy: None,
            solid: None,
            data: data.into(),
        })
    }
    fn decode(&mut self, count: usize) -> Result<(), String> {
        if self.frame >= MAX_FRAMES
            || !(0.0..=1e6).contains(&self.peak)
            || self.packed.len() > 3 * count + 256
        {
            return Err("Invalid channel key".into());
        }
        let encoded = STANDARD
            .decode(self.packed.as_bytes())
            .map_err(|e| e.to_string())?;
        // Reserve a sentinel byte so even a complete final output block
        // leaves room for the stream-end and Adler-32 checks. A truncated
        // trailer must not be accepted as a successful short read.
        let mut plain = vec![0; 2 * count + 1];
        let mut decoder = Decompress::new(true);
        let status = decoder
            .decompress(&encoded, &mut plain, FlushDecompress::Finish)
            .map_err(|e| e.to_string())?;
        if status != Status::StreamEnd
            || decoder.total_out() != 2 * count as u64
            || decoder.total_in() != encoded.len() as u64
        {
            return Err("Channel payload length does not match grid".into());
        }
        plain.pop();
        self.data = plain
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]))
            .collect();
        if self
            .data
            .iter()
            .any(|&v| v == i16::MIN || (self.peak == 0. && v != 0))
        {
            return Err("Channel contains invalid signed normalized codes".into());
        }
        Ok(())
    }
    #[inline]
    fn value(&self, index: usize) -> f32 {
        self.data[index] as f32 * (self.peak / 32767.)
    }
}
// Collider IDs/flags are categorical. Never synthesize a third material
// between adjacent cells. Interpolated directions must remain unit vectors.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(super) enum Sampling {
    #[default]
    Linear,
    Nearest,
    UnitVector,
}
impl Sampling {
    fn linear(&self) -> bool {
        *self == Self::Linear
    }
}

// One typed record per output, never an executable command or a list of
// peers. Grid, timeframe, source, layer, hold and injection are taken from
// its owning channel. A brush replacing a sibling thus cannot be replayed.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(crate) struct BakeRecipe {
    pub input: String,
    pub prefix: String,
    pub step: usize,
    pub gain: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emitter: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribute: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub average: Option<bool>,
}

impl BakeRecipe {
    pub(crate) fn matches(&self, output: &str, channel: &GridChannel) -> bool {
        if !valid_name(output)
            || !valid_name(&self.input)
            || output.strip_prefix(&self.prefix) != Some(self.input.as_str())
            || !(1..=MAX_FRAMES).contains(&self.step)
            || !(-1e6..=1e6).contains(&self.gain)
            || channel.gain != 1.
            || !matches!(
                channel.source.as_str(),
                "gas" | "liquid" | "colliders" | "particles"
            )
        {
            return false;
        }
        if channel.source == "particles" {
            if self.average.is_none()
                || self.emitter.as_deref().is_some_and(|e| {
                    e.is_empty() || e.len() > 96 || e.trim() != e || e.chars().any(char::is_control)
                })
                || self.attribute.as_deref().is_some_and(|a| {
                    a.is_empty()
                        || a.len() > 50
                        || !a
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.'))
                })
            {
                return false;
            }
        } else if self.average.is_some() || self.attribute.is_some() || self.emitter.is_some() {
            return false;
        }
        let Some(last) = channel.keys.last() else {
            return false;
        };
        channel
            .keys
            .windows(2)
            .all(|keys| keys[0].frame.saturating_add(self.step).min(last.frame) == keys[1].frame)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Stamp {
    pub driver: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layer: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reads: Vec<String>,
    #[serde(default, skip_serializing_if = "Sampling::linear")]
    pub(super) sampling: Sampling,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recipe: Option<BakeRecipe>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GridChannel {
    pub grid: usize,
    pub components: usize,
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stamp: Option<Stamp>,
    pub injection: Injection,
    pub gain: f32,
    pub hold: bool,
    pub keys: Vec<GridKey>,
}
impl GridChannel {
    pub(crate) fn surface_category(name: &str) -> bool {
        matches!(name, "material" | "collider" | "water" | "present")
    }
    pub(crate) fn set_surface_sampling(&mut self, name: &str) {
        if let Some(stamp) = &mut self.stamp {
            stamp.sampling = match name {
                k if Self::surface_category(k) => Sampling::Nearest,
                "normal" => Sampling::UnitVector,
                _ => Sampling::Linear,
            };
        }
    }
    fn sampling(&self) -> Sampling {
        self.stamp.as_ref().map_or(Sampling::Linear, |s| s.sampling)
    }
    // Exclude provenance and injection metadata. The particle VM reads only
    // the sample values, domain and clock, never the parent graph's hash.
    pub(crate) fn samples_digest(&self) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update([self.grid as u8, self.components as u8, self.hold as u8]);
        match self.sampling() {
            Sampling::Linear => {}
            Sampling::Nearest => hash.update(b"nearest"),
            Sampling::UnitVector => hash.update(b"unit_vector"),
        }
        for key in &self.keys {
            hash.update((key.frame as u32).to_le_bytes());
            hash.update(key.peak.to_le_bytes());
            hash.update((key.packed.len() as u32).to_le_bytes());
            hash.update(key.packed.as_bytes());
            if let Some(mask) = &key.occupancy {
                hash.update(b"water-occupancy-v1");
                hash.update((mask.len() as u32).to_le_bytes());
                hash.update(mask.as_bytes());
            }
        }
        hash.finalize().into()
    }
    fn bracketing(&self, t: usize) -> Option<(&GridKey, &GridKey, f32)> {
        let i = self.keys.partition_point(|key| key.frame <= t);
        let left = &self.keys[i.saturating_sub(1)];
        let right = &self.keys[i.min(self.keys.len() - 1)];
        if !self.hold && (t < left.frame || t > right.frame) {
            return None;
        }
        let alpha = if left.frame == right.frame {
            0.
        } else {
            (t - left.frame) as f32 / (right.frame - left.frame) as f32
        };
        Some((left, right, alpha))
    }
    pub(crate) fn at(&self, frame: usize, p: Vec3) -> Vec4 {
        if !p.is_finite() || p.abs().max_element() > 1. {
            return Vec4::ZERO;
        }
        let Some((left, right, k)) = self.bracketing(frame) else {
            return Vec4::ZERO;
        };
        let surface = if k < 0.5 { left } else { right };
        if surface.covered(p) {
            return Vec4::ZERO;
        }
        let n = self.grid;
        let q = ((p + 1.) * (n as f32 * 0.5) - 0.5).clamp(Vec3::ZERO, Vec3::splat(n as f32 - 1.));
        if self.sampling() == Sampling::Nearest {
            let [x, y, z] = q.round().as_uvec3().to_array().map(|v| v as usize);
            let index = x + n * (y + n * z);
            let key = if k < 0.5 { left } else { right };
            // Grid keys are signed normalized 16-bit. Restore the exact
            // categorical integer after decoding, including the -1 sentinel.
            let value = (key.data[index] as f64 * key.peak as f64 / 32767.).round() as f32;
            return Vec4::new(value, 0., 0., 0.);
        }
        let v = q.floor().as_uvec3();
        let w = q.fract();
        let mut result = Vec4::ZERO;
        for dz in 0..2 {
            for dy in 0..2 {
                for dx in 0..2 {
                    let x = (v.x as usize + dx).min(n - 1);
                    let y = (v.y as usize + dy).min(n - 1);
                    let z = (v.z as usize + dz).min(n - 1);
                    let weight = [1. - w.x, w.x][dx] * [1. - w.y, w.y][dy] * [1. - w.z, w.z][dz];
                    let cell = (x + n * (y + n * z)) * self.components;
                    for j in 0..self.components {
                        let a = left.value(cell + j);
                        let b = right.value(cell + j);
                        result[j] += (a + k * (b - a)) * weight;
                    }
                }
            }
        }
        if self.sampling() == Sampling::UnitVector {
            result.truncate().normalize_or_zero().extend(0.)
        } else {
            result
        }
    }
    pub(crate) fn info(&self) -> Value {
        json!({"source":self.source,"grid":self.grid,"components":self.components,"sampling":self.sampling(),
            "injection":self.injection,"gain":self.gain,"hold":self.hold,
            "first":self.keys[0].frame,"last":self.keys.last().unwrap().frame,"key_count":self.keys.len(),
            "peak":self.keys.iter().map(|k|k.peak).fold(0.,f32::max)})
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(transparent)]
pub(crate) struct Channels {
    map: BTreeMap<String, GridChannel>,
    #[serde(skip)]
    signature: [u8; 32],
    #[serde(skip)]
    sampling: [u8; 32],
    #[serde(skip)]
    gas: Option<[u8; 32]>,
    #[serde(skip)]
    mask_bytes: usize,
}
impl PartialEq for Channels {
    fn eq(&self, b: &Self) -> bool {
        self.signature == b.signature
    }
}
impl<'de> Deserialize<'de> for Channels {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let map = BTreeMap::<String, GridChannel>::deserialize(d)?;
        Self::new(map).map_err(serde::de::Error::custom)
    }
}
pub(crate) fn valid_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 48
        && n.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'.' || b == b'-')
}
impl Channels {
    pub(crate) fn new(mut map: BTreeMap<String, GridChannel>) -> Result<Self, String> {
        if map.is_empty() || map.len() > MAX_CHANNELS {
            return Err("A field bank holds 1..24 channels".into());
        }
        let mut count = 0;
        let mut wire = 0;
        let mut targets = BTreeSet::new();
        let mut masks = liquid_mask::Decoded::default();
        for (name, c) in &mut map {
            if !valid_name(name)
                || !valid_name(&c.source)
                || c.stamp.as_ref().is_some_and(|s| {
                    s.driver.len() != 64
                        || !s.driver.bytes().all(|b| b.is_ascii_hexdigit())
                        || s.reads.len() > 24
                        || s.reads.iter().any(|n| !valid_name(n))
                        || (c.source == "liquid") != s.layer.is_some()
                        || s.recipe.as_ref().is_some_and(|r| !r.matches(name, c))
                })
                || match c.sampling() {
                    Sampling::Linear => false,
                    mode => {
                        c.source != "colliders"
                            || c.injection != Injection::None
                            || c.components != if mode == Sampling::Nearest { 1 } else { 3 }
                    }
                }
                || !(4..=MAX_GRID).contains(&c.grid)
                || !(1..=4).contains(&c.components)
                || c.keys.is_empty()
                || c.keys.len() > 512
                || c.keys.windows(2).any(|p| p[1].frame <= p[0].frame)
                || !(-10.0..=10.).contains(&c.gain)
            {
                return Err(format!(
                    "Invalid field {name:.48}, check name, grid, keys and gain"
                ));
            }
            if c.injection != Injection::None
                && (c.components != c.injection.components() || !targets.insert(c.injection))
            {
                return Err(format!(
                    "Field {name} has incompatible components or duplicates an injection target"
                ));
            }
            let size = c.grid.pow(3) * c.components;
            count += size * c.keys.len();
            if count * 2 + masks.bytes > CHANNEL_BUDGET * 2 {
                return Err("Field bank exceeds 128 MiB of decoded samples".into());
            }
            let categorical = c.sampling() == Sampling::Nearest;
            let mut previous = None;
            for key in &mut c.keys {
                wire += key.packed.len() + key.occupancy.as_ref().map_or(0, |m| m.len());
                if wire > MAX_WIRE {
                    return Err("Field bank exceeds 104 MiB of encoded data".into());
                }
                masks.restore(key, &c.source, &mut previous, count)?;
                if categorical && key.peak > 32767. {
                    return Err("Categorical field values must be exact signed 16-bit IDs".into());
                }
                if key.data.is_empty() {
                    key.decode(size)?;
                }
                if key.data.len() != size || key.frame >= MAX_FRAMES {
                    return Err("Invalid field key data".into());
                }
            }
        }
        let samples = map
            .iter()
            .map(|(name, c)| (name, c.samples_digest()))
            .collect::<BTreeMap<_, _>>();
        let sampling = hash_value(&samples)?;
        let injected = map
            .iter()
            .filter(|(_, c)| c.injection != Injection::None)
            .map(|(name, c)| (name, (c.injection, c.gain, samples[name])))
            .collect::<BTreeMap<_, _>>();
        let gas = if injected.is_empty() {
            None
        } else {
            Some(hash_value(&injected)?)
        };
        let signature = hash_value(
            &map.iter()
                .map(|(k, c)| (k, (samples[k], &c.source, &c.stamp, c.injection, c.gain)))
                .collect::<BTreeMap<_, _>>(),
        )?;
        Ok(Self {
            map,
            signature,
            sampling,
            gas,
            mask_bytes: masks.bytes,
        })
    }
    // Both JSON and in-process construction go through new(). All data
    // members are immutable once a failed edit could outlive its request.
    pub(crate) fn valid(&self) -> bool {
        !self.map.is_empty() && self.map.len() <= MAX_CHANNELS
    }
    pub(crate) fn map(&self) -> &BTreeMap<String, GridChannel> {
        &self.map
    }
    pub(crate) fn info(&self) -> Value {
        let fields: BTreeMap<_, _> = self.map.iter().map(|(k, v)| (k, v.info())).collect();
        json!({"channels":fields, "count":fields.len(),
            "decoded_bytes":self.mask_bytes+self.map.values().map(|v|2*v.grid.pow(3)*v.components*v.keys.len()).sum::<usize>(),
            "encoded_bytes":self.map.values().flat_map(|v|v.keys.iter()).map(|k|k.packed.len()+k.occupancy.as_ref().map_or(0, |m|m.len())).sum::<usize>()})
    }
    // Header plus scalar arrays. Keeping per-channel grid sizes avoids an
    // extra CPU resampling stage when gas is driven by several simulations.
    pub(crate) fn upload(&self, t: usize) -> Vec<f32> {
        let mut buf = vec![0.; 32];
        let mut masks = Vec::<(&Arc<[u32]>, f32)>::new();
        let mut n = 0;
        for bank in self.map.values().filter(|c| c.injection != Injection::None) {
            let Some((a, b, k)) = bank.bracketing(t) else {
                continue;
            };
            if a.peak == 0. && b.peak == 0. {
                continue;
            }
            // Match GridChannel::at even when the receiving gas grid is
            // much finer than the baked velocity. Leave unmasked uploads
            // byte-for-byte unchanged, including the reserved header.
            let nearest = if k < 0.5 { a } else { b };
            if let Some(bits) = &nearest.solid {
                buf[1] = crate::liquid::OCCUPANCY_GRID as f32;
                buf[24 + n] = if let Some((_, offset)) =
                    masks.iter().find(|(other, _)| Arc::ptr_eq(other, bits))
                {
                    *offset
                } else {
                    let offset = buf.len() as f32;
                    masks.push((bits, offset));
                    // Store exact unsigned halves. Float bitcasts of a full
                    // solid word (0xffffffff) can be canonicalised as NaN.
                    buf.extend(
                        bits.iter()
                            .flat_map(|w| [(w & 65535) as f32, (w >> 16) as f32]),
                    );
                    offset
                };
            }
            let at = 4 * (1 + n);
            let offset = buf.len() as f32;
            buf[at..at + 4].copy_from_slice(&[
                bank.injection.code(),
                offset,
                bank.grid as f32,
                bank.gain,
            ]);
            n += 1;
            buf.extend((0..a.data.len()).map(|i| {
                let l = a.value(i);
                l + (b.value(i) - l) * k
            }));
        }
        buf[0] = n as f32;
        debug_assert!(buf.len() * 4 <= INJECTION_BYTES as usize);
        buf
    }
}
pub(crate) fn hash_value(v: &impl Serialize) -> Result<[u8; 32], String> {
    struct Hash(Sha256);
    impl Write for Hash {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.update(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut hash = Hash(Sha256::new());
    serde_json::to_writer(&mut hash, v).map_err(|e| e.to_string())?;
    Ok(hash.0.finalize().into())
}
pub(crate) fn signature(p: &Project) -> u64 {
    p.channels.as_ref().map_or(0, |b| {
        u64::from_le_bytes(b.sampling[..8].try_into().unwrap())
    })
}
pub(crate) fn gas_signature(p: &Project) -> Option<[u8; 32]> {
    p.channels.as_ref().and_then(|bank| bank.gas)
}
pub(crate) fn sample(p: &Project, frame: usize, channel: &str, pos: Vec3) -> Vec4 {
    p.channels
        .as_ref()
        .and_then(|b| b.map.get(channel))
        .map_or(Vec4::ZERO, |c| c.at(frame, pos))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn example() -> Channels {
        let mut keys = vec![];
        for frame in [1, 5] {
            let data = (0..8_usize.pow(3))
                .map(|i| (i % 8) as f32 + frame as f32)
                .collect::<Vec<_>>();
            keys.push(GridKey::new(frame, &data).unwrap());
        }
        Channels::new(BTreeMap::from([(
            "charge".into(),
            GridChannel {
                grid: 8,
                components: 1,
                source: "test".into(),
                stamp: None,
                injection: Injection::Temperature,
                gain: 1.,
                hold: false,
                keys,
            },
        )]))
        .unwrap()
    }
    #[test]
    fn fields_interpolate_roundtrip_and_reject_bad_keys() {
        let bank = example();
        let mut p = Project::default();
        p.channels = Some(Arc::new(bank.clone()));
        assert_ne!(signature(&p), 0);
        assert!((sample(&p, 3, "charge", Vec3::ZERO).x - 6.5).abs() < 0.001);
        assert_eq!(sample(&p, 0, "charge", Vec3::ZERO), Vec4::ZERO);
        assert_eq!(sample(&p, 10, "charge", Vec3::ZERO), Vec4::ZERO);
        assert_eq!(sample(&p, 4, "charge", Vec3::X * 1.01), Vec4::ZERO);
        let mut data = serde_json::to_value(&bank).unwrap();
        let q: Channels = serde_json::from_value(data.clone()).unwrap();
        assert_eq!(bank, q);
        assert_eq!(q.upload(3), bank.upload(3));
        assert_eq!(q.upload(3)[0], 1.);
        assert_eq!(q.upload(0)[0], 0.);
        let mut stamped = bank.map.clone();
        stamped.get_mut("charge").unwrap().stamp = Some(Stamp {
            driver: "f".repeat(64),
            layer: None,
            reads: vec![],
            sampling: Sampling::Linear,
            recipe: None,
        });
        let updated = Channels::new(stamped).unwrap();
        assert_ne!(bank, updated);
        assert_eq!(bank.sampling, updated.sampling);
        assert_eq!(bank.gas, updated.gas);
        let encoded = STANDARD
            .decode(data["charge"]["keys"][0]["packed"].as_str().unwrap())
            .unwrap();
        for bytes in [
            &encoded[..encoded.len() - 1],
            &[encoded.clone(), vec![0, 1]].concat(),
        ] {
            data["charge"]["keys"][0]["packed"] = json!(STANDARD.encode(bytes));
            assert!(serde_json::from_value::<Channels>(data.clone()).is_err());
        }
        data["charge"]["keys"][0]["packed"] = json!("xx");
        assert!(serde_json::from_value::<Channels>(data).is_err());
        let mut m = bank.map.clone();
        m.insert("extra".into(), m["charge"].clone());
        assert!(Channels::new(m).is_err());
    }
}
