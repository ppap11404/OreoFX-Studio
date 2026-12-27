// SPDX-License-Identifier: GPL-3.0-only
//! Self-contained baked volume clips and file exchange with OpenVDB.
//!
//! `packed` and `history` are exactly the two RGBA8 texture snapshots consumed
//! by the Studio renderer. The converter only runs during explicit import or
//! export. Scrubbing, changing display resolution, opening a project and
//! rendering an imported volume do not need Blender or the original file.

mod bridge;
mod setup;
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, Decompress, FlushDecompress, Status, write::ZlibEncoder};
use glam::Vec4;
use serde::{Deserialize, Serialize};
pub(crate) use setup::{blender, settings};
use std::{
    fmt,
    io::Write,
    path::{Path, PathBuf},
    sync::Arc,
};

type Result<T> = std::result::Result<T, String>;
const MAX_FRAMES: usize = 20_480;
const MAX_ENCODED: usize = 128 * 1024 * 1024;
const OVER_LIMIT: &str = "VDB 内嵌序列超过 128 MiB，请缩短帧段或选择较低精度后再导入";

fn bytes(grid: u32) -> Result<usize> {
    if !(1..=512).contains(&grid) {
        return Err("VDB 网格尺寸无效".into());
    }
    Ok(4 * (grid as usize).pow(3))
}

pub struct Frame {
    pub packed: Vec<u8>,
    pub history: Vec<u8>,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, try_from = "ClipFile")]
pub struct Clip {
    pub name: String,
    pub grid: u32,
    native: bool,
    frames: Arc<Vec<Snapshot>>,
}

impl fmt::Debug for Clip {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Clip")
            .field("name", &self.name)
            .field("grid", &self.grid)
            .field("native", &self.native)
            .field("frames", &self.frames.len())
            .finish()
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClipFile {
    name: String,
    grid: u32,
    #[serde(default)]
    native: bool,
    frames: Arc<Vec<Snapshot>>,
}

impl TryFrom<ClipFile> for Clip {
    type Error = String;
    fn try_from(value: ClipFile) -> Result<Self> {
        let clip = Self {
            name: value.name,
            grid: value.grid,
            native: value.native,
            frames: value.frames,
        };
        let size = bytes(clip.grid)?;
        if !clip.valid()
            || clip.frames.iter().any(|s| {
                !s.packed.valid(size) || s.history.as_ref().is_some_and(|h| !h.valid(size))
            })
        {
            return Err("无效的 VDB 剪辑".into());
        }
        Ok(clip)
    }
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    packed: Block,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    history: Option<Block>,
}

// Store the compressed bytes once. Adjacent frames share no dependency so
// a seek or reversed clip can inflate exactly one frame with bounded output.
#[derive(PartialEq, Eq)]
struct Block(Vec<u8>);

impl Serialize for Block {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(&self.0))
    }
}
impl<'de> Deserialize<'de> for Block {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        use serde::de::Error;
        let encoded = String::deserialize(d)?;
        if encoded.len() > MAX_ENCODED {
            return Err(D::Error::custom(OVER_LIMIT));
        }
        STANDARD.decode(encoded).map(Self).map_err(D::Error::custom)
    }
}
impl Block {
    fn compress(data: &[u8]) -> Result<Self> {
        let mut z = ZlibEncoder::new(Vec::new(), Compression::fast());
        z.write_all(data).map_err(|e| e.to_string())?;
        z.finish().map(Self).map_err(|e| e.to_string())
    }
    fn valid(&self, size: usize) -> bool {
        self.0.len() >= 8 && self.0.len() <= size + size / 8 + 128 && self.0[0] == 0x78
    }
    fn decompress(&self, size: usize) -> Result<Vec<u8>> {
        let mut out = vec![0u8; size + 1];
        let mut decoder = Decompress::new(true);
        let end = decoder
            .decompress(&self.0, &mut out, FlushDecompress::Finish)
            .map_err(|e| format!("VDB 剪辑数据损坏 {e}"))?;
        if end != Status::StreamEnd
            || decoder.total_out() != size as u64
            || decoder.total_in() != self.0.len() as u64
        {
            return Err("VDB 剪辑数据长度异常".into());
        }
        out.truncate(size);
        Ok(out)
    }
    fn encoded_size(&self) -> usize {
        self.0.len().div_ceil(3) * 4
    }
}
impl Snapshot {
    fn compress(frame: &Frame) -> Result<Self> {
        let packed = Block::compress(&frame.packed)?;
        let history = frame
            .history
            .chunks_exact(4)
            .any(|p| p != [128, 128, 128, 0])
            .then(|| Block::compress(&frame.history))
            .transpose()?;
        Ok(Self { packed, history })
    }
    fn encoded_size(&self) -> usize {
        self.packed.encoded_size() + self.history.as_ref().map_or(0, Block::encoded_size)
    }
}

impl Clip {
    /// Compare the immutable voxel payload without walking compressed frames.
    pub fn shares_data(&self, other: &Self) -> bool {
        self.grid == other.grid && Arc::ptr_eq(&self.frames, &other.frames)
    }
    /// All source frames had the complete Studio VDB field set and schema.
    pub fn native(&self) -> bool {
        self.native
    }
    pub fn valid(&self) -> bool {
        !self.name.is_empty()
            && self.name.len() <= 1024
            && bytes(self.grid).is_ok()
            && (1..=MAX_FRAMES).contains(&self.len())
            && self.encoded_size() <= MAX_ENCODED
    }
    pub fn len(&self) -> usize {
        self.frames.len()
    }
    pub fn encoded_size(&self) -> usize {
        self.frames.iter().map(Snapshot::encoded_size).sum()
    }
    pub fn frame(&self, index: usize, grid: u32) -> Result<Frame> {
        let size = bytes(self.grid)?;
        let target = bytes(grid)?;
        let src = self.frames.get(index).ok_or("VDB 帧号越界")?;
        let decode = |block: &Block| -> Result<Vec<u8>> {
            let raw = block.decompress(size)?;
            if grid == self.grid {
                Ok(raw)
            } else {
                Ok(resample(&raw, self.grid as usize, grid as usize))
            }
        };
        let packed = decode(&src.packed)?;
        let history = if let Some(h) = &src.history {
            decode(h)?
        } else {
            let mut values = vec![128; target];
            values[3..].iter_mut().step_by(4).for_each(|a| *a = 0);
            values
        };
        Ok(Frame { packed, history })
    }
}

// Match textureSampleLevel: interpolate the *packed* values at voxel
// centers and clamp the two end samples to the image rather than wrapping.
fn resample(raw: &[u8], src: usize, dst: usize) -> Vec<u8> {
    let voxels: &[[u8; 4]] = bytemuck::cast_slice(raw);
    let mut output = vec![0; 4 * dst.pow(3)];
    let mut target = output.chunks_exact_mut(4);
    let weights = (0..dst)
        .map(|i| {
            let at = ((i as f32 + 0.5) * src as f32 / dst as f32 - 0.5).max(0.);
            let lo = (at as usize).min(src - 1);
            (lo, (lo + 1).min(src - 1), at - lo as f32)
        })
        .collect::<Vec<_>>();
    let point = |i: usize| Vec4::from_array(voxels[i].map(f32::from));
    for &(z0, z1, tz) in &weights {
        for &(y0, y1, ty) in &weights {
            let row = |y, z| (z * src + y) * src;
            let (a, b, c, d) = (row(y0, z0), row(y1, z0), row(y0, z1), row(y1, z1));
            for &(x0, x1, tx) in &weights {
                let line = |i| point(i + x0).lerp(point(i + x1), tx);
                let v = line(a)
                    .lerp(line(b), ty)
                    .lerp(line(c).lerp(line(d), ty), tz);
                target
                    .next()
                    .unwrap()
                    .copy_from_slice(&v.round().to_array().map(|k| k as u8));
            }
        }
    }
    output
}

#[allow(dead_code)]
pub fn load_clip(files: &[PathBuf], grid: u32) -> Result<Clip> {
    load_clip_axis(files, grid, false)
}
pub fn load_clip_axis(files: &[PathBuf], grid: u32, y_up: bool) -> Result<Clip> {
    load_clip_with(files, grid, y_up, |_, _| true)
}
/// Use one world-space box for the entire sequence. Re-centering every
/// input independently would cause visibly incorrect movement and scale.
pub fn load_clip_with(
    files: &[PathBuf],
    grid: u32,
    y_up: bool,
    mut progress: impl FnMut(usize, usize) -> bool,
) -> Result<Clip> {
    bytes(grid)?;
    if !(1..=MAX_FRAMES).contains(&files.len()) {
        return Err("VDB 文件数量应为 1 到 20480".into());
    }
    let name = files[0]
        .file_name()
        .ok_or("VDB 文件名无效")?
        .to_string_lossy()
        .into_owned();
    let checkpoint = |ok| {
        if ok {
            Ok(())
        } else {
            Err("已取消 VDB 导入".to_string())
        }
    };
    let total = files.len() * 2;
    checkpoint(progress(0, total))?;
    let mut worker = bridge::Worker::new()?;
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    let mut native = true;
    for (i, path) in files.iter().enumerate() {
        let info = worker
            .inspect(path)
            .map_err(|e| format!("VDB 第 {} 帧  {e}", i + 1))?;
        native &= info.native;
        if let Some(bounds) = info.bounds {
            for j in 0..3 {
                low[j] = low[j].min(bounds[j]);
                high[j] = high[j].max(bounds[3 + j]);
            }
        }
        checkpoint(progress(i + 1, total))?;
    }
    let mut domain = [0.; 4];
    if native || !low[0].is_finite() {
        domain[3] = 2. / grid as f64;
        domain[..3].fill(-1. + 1. / grid as f64);
    } else {
        let side = (0..3).map(|j| high[j] - low[j]).fold(0., f64::max) / 0.88;
        if !side.is_finite() || side <= 0. {
            return Err("VDB 空间范围无效".into());
        }
        domain[3] = side / grid as f64;
        for j in 0..3 {
            domain[j] = (high[j] + low[j] - side + domain[3]) * 0.5;
        }
    }
    let mut size = 0;
    let mut frames = Vec::with_capacity(files.len());
    for (i, path) in files.iter().enumerate() {
        let frame = worker
            .read(path, grid, domain, y_up)
            .map_err(|e| format!("VDB 第 {} 帧  {e}", i + 1))?;
        let snap = Snapshot::compress(&frame)?;
        size += snap.encoded_size();
        if size > MAX_ENCODED {
            return Err(OVER_LIMIT.into());
        }
        frames.push(snap);
        checkpoint(progress(i + 1 + files.len(), total))?;
    }
    Ok(Clip {
        name,
        grid,
        native,
        frames: Arc::new(frames),
    })
}

#[allow(dead_code)]
pub fn import_full(path: &Path, grid: u32) -> Result<Frame> {
    load_clip(&[path.to_owned()], grid)?.frame(0, grid)
}
#[allow(dead_code)]
pub fn export_full(path: &Path, grid: u32, packed: &[u8], history: Option<&[u8]>) -> Result<()> {
    Writer::new(grid)?.write(path, packed, history)
}

/// Reuse one isolated OpenVDB interpreter across the export sequence.
pub struct Writer {
    grid: u32,
    worker: bridge::Worker,
}
impl Writer {
    pub fn new(grid: u32) -> Result<Self> {
        bytes(grid)?;
        Ok(Self {
            grid,
            worker: bridge::Worker::new()?,
        })
    }
    pub fn write(&mut self, path: &Path, packed: &[u8], history: Option<&[u8]>) -> Result<()> {
        let len = bytes(self.grid)?;
        if packed.len() != len || history.is_some_and(|h| h.len() != len) {
            return Err("VDB 输入体素数量与网格尺寸不匹配".into());
        }
        self.worker.write(path, self.grid, packed, history)
    }
}

#[cfg(test)]
mod tests;
