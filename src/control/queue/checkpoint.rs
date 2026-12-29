// SPDX-License-Identifier: GPL-3.0-only
//! Restart-safe spool of straight RGBA. Keyed by renderer version, serialized
//! project and view. Output PNG/APNG is still written by the ordinary renderer.
use super::*;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};

const MAGIC: &[u8] = b"OreoFX/10 RGBA+audit\0";
pub(in crate::control) struct Cache {
    root: Option<PathBuf>,
    source: String,
    reused: usize,
    owned: Vec<PathBuf>,
}
impl Cache {
    pub(in crate::control) fn new(
        h: &Host,
        folder: &Path,
        index: usize,
        key: &str,
        enabled: bool,
    ) -> Res<Self> {
        let root = if enabled {
            let name = format!(
                "{}/.frames/{index:02}-{}",
                storage::relative(h, folder)?,
                &key[..32]
            );
            Some(storage::directory(h, &name, true)?)
        } else {
            None
        };
        Ok(Self {
            root,
            source: key.to_owned(),
            reused: 0,
            owned: vec![],
        })
    }
    pub(in crate::control) fn reused(&self) -> usize {
        self.reused
    }
    pub(in crate::control) fn clean(self) {
        // Only remove files that this run wrote or read and verified.
        for file in self.owned {
            let _ = fs::remove_file(file);
        }
        if let Some(root) = self.root {
            let _ = fs::remove_dir(root);
        }
    }
    pub(in crate::control) fn read(
        &mut self,
        gpu: &Gpu,
        p: &Project,
        i: usize,
        w: u32,
        active: &mut dyn FnMut() -> bool,
    ) -> Res<Vec<u8>> {
        let Some(root) = &self.root else {
            return gpu.frame_checked(p, i, w, active);
        };
        if w == 0 {
            return gpu.frame_checked(p, i, w, active);
        }
        let name = format!("f{i:05}-d{:02}-{w}.ofxc", p.scene.view);
        let file = root.join(&name);
        if let Ok((pixels, metrics)) = load(&file, w, &self.source) {
            // Advect the simulation without raymarching the already stored view.
            gpu.frame_checked(p, i, 0, active)?;
            metrics.replay();
            self.reused += 1;
            self.owned.push(file);
            return Ok(pixels);
        }
        let (pixels, metrics) = output::audit::checkpoint(|| gpu.frame_checked(p, i, w, active));
        let pixels = pixels?;
        // Never reuse a degraded sample after a restart. The next run may
        // have a different adapter or more memory available for refinement.
        if let Some(metrics) = metrics
            && file.symlink_metadata().is_err()
        {
            let data = encode(w, &pixels, &metrics)?;
            storage::write_file(&file, |f| {
                f.write_all(MAGIC).map_err(err)?;
                f.write_all(&identity(&file, &self.source, &data))
                    .map_err(err)?;
                f.write_all(&data).map_err(err)
            })
            .map_err(|e| format!("Could not checkpoint {name}: {e}"))?;
            self.owned.push(file);
        }
        // A corrupted checkpoint is ignored and never overwritten.
        Ok(pixels)
    }
}

fn encode(w: u32, pixels: &[u8], metrics: &output::audit::Metrics) -> Res<Vec<u8>> {
    use image::ImageEncoder;
    if pixels.len() != (w * w * 4) as usize {
        return Err("Invalid GPU output".into());
    }
    let mut data = serde_json::to_vec(metrics).map_err(err)?;
    data.push(b'\n');
    image::codecs::png::PngEncoder::new(&mut data)
        .write_image(pixels, w, w, image::ExtendedColorType::Rgba8)
        .map_err(err)?;
    Ok(data)
}

fn identity(path: &Path, key: &str, bytes: &[u8]) -> [u8; 32] {
    // The generated name carries frame, view and width. Bind it to the
    // entire source revision, the audit metrics and compressed RGBA payload.
    let mut hash = Sha256::new();
    hash.update(key.as_bytes());
    hash.update(
        path.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .as_bytes(),
    );
    hash.update(bytes);
    hash.finalize().into()
}
fn load(file: &Path, w: u32, key: &str) -> Res<(Vec<u8>, output::audit::Metrics)> {
    let meta = file.symlink_metadata().map_err(err)?;
    if !meta.is_file() || meta.len() > 8 * 1024 * 1024 {
        return Err("Unusable checkpoint".into());
    }
    let bytes = fs::read(file).map_err(err)?;
    decode(file, w, key, &bytes)
}
fn decode(file: &Path, w: u32, key: &str, bytes: &[u8]) -> Res<(Vec<u8>, output::audit::Metrics)> {
    let raw = bytes
        .strip_prefix(MAGIC)
        .ok_or("Not an Oreo FX checkpoint")?;
    if raw.len() < 32 || identity(file, key, &raw[32..])[..] != raw[..32] {
        return Err("Incomplete checkpoint".into());
    }
    let data = &raw[32..];
    let end = data
        .iter()
        .take(4096)
        .position(|&b| b == b'\n')
        .ok_or("Missing audit metrics")?;
    let metrics = serde_json::from_slice(&data[..end]).map_err(err)?;
    let decoder = png::Decoder::new(std::io::Cursor::new(&data[end + 1..]));
    let mut source = decoder.read_info().map_err(err)?;
    let info = source.info();
    if info.width != w
        || info.height != w
        || info.bit_depth != png::BitDepth::Eight
        || info.color_type != png::ColorType::Rgba
        || info.animation_control.is_some()
    {
        return Err("Wrong checkpoint size or format".into());
    }
    let mut pixels = vec![0; (w * w * 4) as usize];
    source.next_frame(&mut pixels).map_err(err)?;
    Ok((pixels, metrics))
}

#[test]
fn checkpoint_carries_verified_frame_statistics_and_rgba() -> Res<()> {
    use output::audit::{self, Observe};
    let original = Observe::begin();
    let ((), stats) = audit::checkpoint(|| {
        audit::refinement(4, 77, 77);
        audit::instances(192, 44, 7002, 8941);
    });
    let pixels = (0..=255).collect::<Vec<u8>>();
    let path = Path::new("f00004-d02-8.ofxc");
    let key = "project";
    let data = encode(8, &pixels, &stats.unwrap())?;
    let mut bytes = MAGIC.to_vec();
    bytes.extend_from_slice(&identity(path, key, &data));
    bytes.extend_from_slice(&data);
    let (rgba, loaded) = decode(path, 8, key, &bytes)?;
    assert_eq!(rgba, pixels);
    let expected = json!(original.report());
    let resumed = Observe::begin();
    loaded.replay();
    assert_eq!(json!(resumed.report()), expected);
    assert!(decode(path, 8, "other", &bytes).is_err());
    assert!(decode(path, 16, key, &bytes).is_err());
    assert!(decode(Path::new("f00005-d02-8.ofxc"), 8, key, &bytes).is_err());
    bytes[MAGIC.len() + 34] ^= 1;
    assert!(decode(path, 8, key, &bytes).is_err());
    let ((), degraded) = audit::checkpoint(|| audit::refinement(5, 401, 200));
    assert!(degraded.is_none() && resumed.report().degraded);
    Ok(())
}

// The receipt covers each file, its relative name and length, even for a
// multi-direction sequence. Never follow links when validating old output.
pub(in crate::control) fn digest(path: &Path, mut active: impl FnMut() -> bool) -> Res<String> {
    fn visit(
        path: &Path,
        root: &Path,
        h: &mut Sha256,
        depth: usize,
        active: &mut impl FnMut() -> bool,
    ) -> Res<()> {
        if !active() {
            return Err("Cancelled".into());
        }
        let meta = path.symlink_metadata().map_err(err)?;
        if depth > 4 || path.canonicalize().map_err(err)? != path {
            return Err("Expected ordinary queue output".into());
        }
        let rel = path.strip_prefix(root).map_err(err)?.to_string_lossy();
        h.update(rel.len().to_le_bytes());
        h.update(rel.as_bytes());
        if meta.is_dir() {
            h.update(b"D");
            let mut entries = fs::read_dir(path)
                .map_err(err)?
                .take(24577)
                .map(|x| x.map(|e| e.path()).map_err(err))
                .collect::<Res<Vec<_>>>()?;
            if entries.is_empty() || entries.len() > 24576 {
                return Err("Invalid output directory".into());
            }
            entries.sort_unstable();
            for e in entries {
                visit(&e, root, h, depth + 1, active)?
            }
        } else if meta.is_file() && meta.len() > 0 {
            h.update(b"F");
            h.update(meta.len().to_le_bytes());
            let mut f = fs::File::open(path).map_err(err)?;
            let mut buf = vec![0; 128 * 1024];
            loop {
                let n = f.read(&mut buf).map_err(err)?;
                if n == 0 {
                    break;
                }
                if !active() {
                    return Err("Cancelled".into());
                }
                h.update(&buf[..n]);
            }
        } else {
            return Err("Incomplete output".into());
        }
        Ok(())
    }
    let mut hash = Sha256::new();
    visit(path, path, &mut hash, 0, &mut active)?;
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}
