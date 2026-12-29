// SPDX-License-Identifier: GPL-3.0-only
//! Freeze solid occupancy at the water solver's native precision. The source
//! water grid may be as small as 4^3. Masking only those grid centres lets
//! trilinear reconstruction put moisture and velocity back inside an obstacle.
use super::*;
use crate::{liquid::OCCUPANCY_GRID, mesh::Mask};

const BYTES: usize = OCCUPANCY_GRID.pow(3).div_ceil(32) * 4;

fn encode(words: &[u32]) -> Result<Arc<str>, String> {
    let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
    let data: Vec<_> = words.iter().flat_map(|v| v.to_le_bytes()).collect();
    z.write_all(&data).map_err(|e| e.to_string())?;
    Ok(STANDARD
        .encode(z.finish().map_err(|e| e.to_string())?)
        .into())
}
fn decode(packed: &str) -> Result<Arc<[u32]>, String> {
    if packed.len() > BYTES * 2 {
        return Err("Invalid liquid occupancy size".into());
    }
    let bytes = STANDARD
        .decode(packed.as_bytes())
        .map_err(|e| e.to_string())?;
    let mut plain = vec![0; BYTES + 1];
    let mut decoder = Decompress::new(true);
    let status = decoder
        .decompress(&bytes, &mut plain, FlushDecompress::Finish)
        .map_err(|e| e.to_string())?;
    if status != Status::StreamEnd
        || decoder.total_out() != BYTES as u64
        || decoder.total_in() != bytes.len() as u64
    {
        return Err("Invalid liquid occupancy payload".into());
    }
    Ok(plain[..BYTES]
        .chunks_exact(4)
        .map(|q| u32::from_le_bytes(q.try_into().unwrap()))
        .collect())
}

impl GridChannel {
    // Called immediately after adding one water key to each requested channel.
    // All channels of the same frame share a single bitset and compressed string.
    pub(crate) fn attach_liquid_mask(
        map: &mut BTreeMap<String, Self>,
        mask: Option<&Mask>,
    ) -> Result<(), String> {
        let Some(mask) = mask else { return Ok(()) };
        if mask.grid() != OCCUPANCY_GRID {
            return Err("Unexpected water occupancy resolution".into());
        }
        let Some(bits) = mask
            .solid_words()
            .filter(|bits| bits.iter().any(|v| *v != 0))
        else {
            return Ok(());
        };
        let mut frame: Option<(Arc<str>, Arc<[u32]>)> = None;
        for (name, channel) in map {
            // This is a signed geometric distance to the displaced surface,
            // independent of material occupancy in the sampled cell.
            if name == "distance" {
                continue;
            }
            let (key, prior) = channel
                .keys
                .split_last_mut()
                .ok_or("Missing liquid frame")?;
            if frame.is_none() {
                frame = if let Some(last) = prior.last()
                    && let (Some(prev), Some(packed)) = (&last.solid, &last.occupancy)
                    && prev.as_ref() == bits
                {
                    Some((packed.clone(), prev.clone()))
                } else {
                    Some((encode(bits)?, Arc::from(bits)))
                };
            }
            if let Some((packed, words)) = &frame {
                key.occupancy = Some(packed.clone());
                key.solid = Some(words.clone());
            }
        }
        Ok(())
    }
    pub(crate) fn compact_liquid_mask(&mut self) {
        // After sorting the keys, emit only transitions. Null means unchanged
        // and an explicit empty string clears a previously active blocker.
        let mut last: Option<Arc<[u32]>> = None;
        for key in &mut self.keys {
            if key.solid == last {
                key.occupancy = None;
            } else if key.solid.is_none() {
                key.occupancy = Some(Arc::from(""));
            }
            last = key.solid.clone();
        }
    }
}
impl GridKey {
    #[inline]
    pub(super) fn covered(&self, p: Vec3) -> bool {
        self.solid
            .as_ref()
            .is_some_and(|words| Mask::occupied_bits(words, OCCUPANCY_GRID, p))
    }
}

#[derive(Default)]
pub(super) struct Decoded {
    masks: BTreeMap<Arc<str>, Arc<[u32]>>,
    pub(super) bytes: usize,
}
impl Decoded {
    pub(super) fn restore(
        &mut self,
        key: &mut GridKey,
        source: &str,
        prev: &mut Option<Arc<[u32]>>,
        samples: usize,
    ) -> Result<(), String> {
        if let Some(ref text) = key.occupancy {
            if source != "liquid" {
                return Err("Only liquid keys support an occupancy mask".into());
            }
            if text.is_empty() {
                *prev = None;
            } else if let Some(words) = self.masks.get(text) {
                *prev = Some(words.clone());
            } else {
                if samples * 2 + self.bytes + BYTES > CHANNEL_BUDGET * 2 {
                    return Err("Water masks and field samples exceed 128 MiB".into());
                }
                let bits = match key.solid.as_ref() {
                    Some(words) if words.len() * 4 == BYTES => words.clone(),
                    _ => decode(text)?,
                };
                self.masks.insert(text.clone(), bits.clone());
                self.bytes += BYTES;
                *prev = Some(bits);
            }
        }
        key.solid = prev.clone();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn samples(frame: usize) -> GridKey {
        GridKey::new(frame, &[1.; 64]).unwrap()
    }
    #[test]
    #[ignore = "GPU"]
    fn injected_water_respects_subcell_obstacles_at_gas_resolution() -> Result<(), String> {
        let gpu = crate::gpu::Gpu::new(128)?;
        let mut project = Project::preset(0);
        project.fluid.jets_only = true;
        project.grid = 128;
        let mut mask = Mask::bake(None, OCCUPANCY_GRID, 0, 30);
        for y in 36..60 {
            for z in 40..56 {
                mask.solid_run(y, z, 40, 57);
            }
        }
        // A synthetic constant quantity isolates the transfer, with no
        // fluid advection from earlier frames. The 4^3 grid has no centre
        // inside this obstacle, and x=0 straddles both halves of a word.
        let mut fields = BTreeMap::from([(
            "quantity".into(),
            GridChannel {
                source: "liquid".into(),
                grid: 4,
                components: 1,
                stamp: None,
                injection: Injection::Density,
                gain: 1.,
                hold: false,
                keys: vec![samples(0)],
            },
        )]);
        let points = [Vec3::ZERO, Vec3::X * 0.55, Vec3::Z * 0.45];
        let measure = |p: &Project| gpu.sample_gas(p, 0, &points, &mut || true);
        project.channels = Some(Arc::new(Channels::new(fields.clone())?));
        let free = measure(&project)?;
        assert!(free.iter().all(|sample| sample[4] > 0.5));
        GridChannel::attach_liquid_mask(&mut fields, Some(&mask))?;
        project.channels = Some(Arc::new(Channels::new(fields)?));
        let clipped = measure(&project)?;
        assert_eq!(clipped[0][4], 0.);
        assert_eq!(free[1][4], clipped[1][4]);
        assert_eq!(free[2][4], clipped[2][4]);
        Ok(())
    }
    #[test]
    fn sparse_water_masks_roundtrip_without_leaking_through_trilinear_sampling() {
        let mut mask = Mask::bake(None, OCCUPANCY_GRID, 0, 30);
        let mid = OCCUPANCY_GRID / 2;
        mask.solid_run(mid, mid, mid, mid);
        let mut fields = BTreeMap::new();
        for name in ["wetness", "distance", "foam"] {
            fields.insert(
                name.into(),
                GridChannel {
                    source: "liquid".into(),
                    grid: 4,
                    components: 1,
                    stamp: None,
                    injection: Injection::None,
                    gain: 1.,
                    hold: false,
                    keys: vec![],
                },
            );
        }
        // Deliberately add frames in reverse order as a reversed strip would.
        for i in [12, 8, 4, 0] {
            for channel in fields.values_mut() {
                channel.keys.push(samples(i));
            }
            GridChannel::attach_liquid_mask(&mut fields, (i != 8).then_some(&mask)).unwrap();
        }
        for channel in fields.values_mut() {
            channel.keys.sort_by_key(|k| k.frame);
            channel.compact_liquid_mask();
        }
        let bank = Channels::new(fields).unwrap();
        let encoded = serde_json::to_value(&bank).unwrap();
        assert!(encoded["wetness"]["keys"][0]["occupancy"].is_string());
        assert!(encoded["wetness"]["keys"][1].get("occupancy").is_none());
        assert_eq!(encoded["wetness"]["keys"][2]["occupancy"], "");
        assert!(encoded["distance"]["keys"][0].get("occupancy").is_none());
        let restored: Channels = serde_json::from_value(encoded.clone()).unwrap();
        assert_eq!(restored, bank);
        let mut injected = restored.map().clone();
        injected.get_mut("wetness").unwrap().injection = Injection::Density;
        injected.get_mut("foam").unwrap().injection = Injection::Temperature;
        let injected = Channels::new(injected).unwrap();
        let blocked = injected.upload(5);
        assert_eq!(blocked.len(), 32 + MASK_FLOATS + 128);
        assert_eq!(blocked[24], blocked[25]);
        let m = blocked[24] as usize;
        assert_eq!(m, 32);
        let index = mid * (1 + OCCUPANCY_GRID + OCCUPANCY_GRID.pow(2));
        assert_eq!(blocked[m + index / 16] as u32, 1 << (index % 16));
        assert_eq!(blocked[5] as usize, 32 + MASK_FLOATS);
        assert_eq!(blocked[9] as usize, 32 + MASK_FLOATS + 64);
        let clear = injected.upload(6);
        assert_eq!(clear.len(), 32 + 128);
        assert_eq!(clear[1], 0.);
        assert!(clear[24..32].iter().all(|x| *x == 0.));
        assert_eq!(restored.info()["decoded_bytes"], BYTES + 3 * 4 * 64 * 2);
        let point = Vec3::splat(0.01);
        for name in ["wetness", "foam"] {
            let q = &restored.map()[name];
            assert_eq!(q.at(0, point), Vec4::ZERO);
            assert_eq!(q.at(5, point), Vec4::ZERO);
            assert!((q.at(6, point).x - 1.).abs() < 1e-5);
            assert!((q.at(9, point).x - 1.).abs() < 1e-5);
            assert_eq!(q.at(10, point), Vec4::ZERO);
            assert!(q.at(4, point + Vec3::X * 0.04).x > 0.99);
        }
        assert!(restored.map()["distance"].at(0, point).x > 0.99);
        for value in ["AAAA", "bad payload", "eJwDAAAAAAE="] {
            let mut broken = encoded.clone();
            broken["wetness"]["keys"][0]["occupancy"] = value.into();
            assert!(serde_json::from_value::<Channels>(broken).is_err());
        }
        let mut broken = encoded.clone();
        broken["wetness"]["source"] = "gas".into();
        assert!(serde_json::from_value::<Channels>(broken).is_err());
        let mut decoder = Decoded::default();
        let mut key = restored.map()["wetness"].keys[0].clone();
        assert!(
            decoder
                .restore(
                    &mut key,
                    "liquid",
                    &mut None,
                    CHANNEL_BUDGET - BYTES / 2 + 1
                )
                .is_err()
        );
    }
}
