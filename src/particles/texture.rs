// SPDX-License-Identifier: GPL-3.0-only

//! Sprite import keeps no file handles or source paths in the project.
//! All frames are decoded under a shared budget. If a sequence is too
//! large we halve every frame together in premultiplied linear light.

use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, Decompress, FlushDecompress, Status, write::ZlibEncoder};
use glam::Vec4;
use image::{
    AnimationDecoder, ImageDecoder, Limits,
    codecs::{gif::GifDecoder, png::PngDecoder},
};
use std::{
    fmt,
    fs::File,
    io::{BufReader, Write},
    path::{Path, PathBuf},
    sync::OnceLock,
};

const MAX_SIDE: u32 = 2048;
const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_FRAMES: usize = 512;
const MAX_PACKED: usize = 45 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(try_from = "Packed", deny_unknown_fields)]
pub struct Texture {
    pub name: String,
    pub width: u32,
    pub height: u32,
    #[serde(skip)]
    pixels: Vec<u8>,
    rgba_z: String,
    #[serde(skip)]
    levels: OnceLock<Vec<Vec<u8>>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Packed {
    name: String,
    width: u32,
    height: u32,
    rgba_z: String,
}

impl TryFrom<Packed> for Texture {
    type Error = String;
    fn try_from(src: Packed) -> Result<Self, String> {
        if !(1..=MAX_SIDE).contains(&src.width)
            || !(1..=MAX_SIDE).contains(&src.height)
            || src.rgba_z.len() > MAX_PACKED
        {
            return Err("工程中的粒子贴图尺寸或数据过大".into());
        }
        let encoded = STANDARD.decode(&src.rgba_z).map_err(err)?;
        let bound = (src.width as usize * src.height as usize * 4 * MAX_FRAMES).min(MAX_BYTES);
        let mut pixels = Vec::new();
        // Require the zlib trailer as well as complete frame lengths. A
        // truncated final checksum otherwise looks like a valid last frame.
        let mut stream = Decompress::new(true);
        let mut block = [0; 16384];
        loop {
            let before = stream.total_out() as usize;
            let bytes = &encoded[stream.total_in() as usize..];
            let state = stream
                .decompress(bytes, &mut block, FlushDecompress::None)
                .map_err(err)?;
            let n = stream.total_out() as usize - before;
            if before + n > bound {
                return Err("工程中的粒子贴图超过容量限制".into());
            }
            pixels.extend_from_slice(&block[..n]);
            if state == Status::StreamEnd {
                break;
            }
            if state == Status::BufError {
                return Err("工程中的粒子贴图数据不完整".into());
            }
        }
        let texture = Texture {
            name: src.name,
            width: src.width,
            height: src.height,
            pixels,
            rgba_z: src.rgba_z,
            levels: OnceLock::new(),
        };
        if !texture.valid() || stream.total_in() != encoded.len() as u64 {
            return Err("工程中的粒子贴图缺帧或无法解码".into());
        }
        Ok(texture)
    }
}

impl fmt::Debug for Texture {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Texture")
            .field("name", &self.name)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("frames", &self.len())
            .finish()
    }
}
impl PartialEq for Texture {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
            || (self.name == other.name
                && self.width == other.width
                && self.height == other.height
                && self.pixels == other.pixels)
    }
}

impl Texture {
    fn stride(&self) -> usize {
        self.width as usize * self.height as usize * 4
    }
    pub fn len(&self) -> usize {
        self.pixels.len() / self.stride().max(1)
    }
    pub(super) fn valid(&self) -> bool {
        self.name.len() <= 512
            && !self.name.contains(char::is_control)
            && (1..=MAX_SIDE).contains(&self.width)
            && (1..=MAX_SIDE).contains(&self.height)
            && self.rgba_z.len() <= MAX_PACKED
            && self.pixels.len() <= MAX_BYTES
            && (1..=MAX_FRAMES).contains(&self.len())
            && self.pixels.len() % self.stride() == 0
    }

    pub(super) fn frame(&self, n: usize) -> &[u8] {
        &self.pixels[n * self.stride()..(n + 1) * self.stride()]
    }

    // Generate one shared mip chain on first use. Thin sprite details survive
    // game-scale previews, and undo snapshots keep sharing the same bytes.
    pub(crate) fn view(&self, n: usize, diameter: f32) -> View<'_> {
        let mut w = self.width;
        let mut h = self.height;
        let mut level = 0;
        while w.max(h) as f32 > diameter.max(1.) * 1.5 {
            w = w.div_ceil(2);
            h = h.div_ceil(2);
            level += 1;
        }
        let frame = if level == 0 {
            self.frame(n)
        } else {
            let levels = self.levels.get_or_init(|| {
                let mut w = self.width;
                let mut h = self.height;
                let mut levels: Vec<Vec<u8>> = Vec::new();
                while w > 1 || h > 1 {
                    let src = levels.last().unwrap_or(&self.pixels);
                    let mut dst = Vec::new();
                    for frame in src.chunks_exact((w * h * 4) as usize) {
                        shrink(frame, w, h, &mut dst);
                    }
                    levels.push(dst);
                    w = w.div_ceil(2);
                    h = h.div_ceil(2);
                }
                levels
            });
            let len = (w * h * 4) as usize;
            &levels[level - 1][n * len..(n + 1) * len]
        };
        View {
            width: w,
            height: h,
            frame,
        }
    }
}

pub(crate) struct View<'a> {
    width: u32,
    height: u32,
    frame: &'a [u8],
}
impl View<'_> {
    // Coordinates cover pixel centers at (n+0.5)/dimension. Never allow
    // hidden RGB from a transparent texel to bleed into visible neighbors.
    pub(crate) fn sample(&self, u: f32, v: f32) -> Vec4 {
        self.filtered(u, v, false)
    }

    /// Continuous material UVs wrap at tile edges. A neutral white mask
    /// must sample white at the seam even for a 1x1 mip level.
    pub(crate) fn tiled(&self, u: f32, v: f32) -> Vec4 {
        self.filtered(u, v, true)
    }
    fn filtered(&self, u: f32, v: f32, tile: bool) -> Vec4 {
        let frame = self.frame;
        let x = u * self.width as f32 - 0.5;
        let y = v * self.height as f32 - 0.5;
        let left = x.floor() as i32;
        let top = y.floor() as i32;
        let read = |i: i32, j: i32| {
            let (i, j) = if tile {
                (i.rem_euclid(self.width as i32), j.rem_euclid(self.height as i32))
            } else { (i, j) };
            if i < 0 || j < 0 || i >= self.width as i32 || j >= self.height as i32 {
                return Vec4::ZERO;
            }
            let offset = (i + j * self.width as i32) as usize * 4;
            let c = &frame[offset..offset + 4];
            let a = c[3] as f32 / 255.;
            let k = a / (255. * 255.);
            Vec4::new(
                (c[0] as f32).powi(2) * k,
                (c[1] as f32).powi(2) * k,
                (c[2] as f32).powi(2) * k,
                a,
            )
        };
        let row = |j| read(left, j).lerp(read(left + 1, j), x - left as f32);
        row(top).lerp(row(top + 1), y - top as f32)
    }
}

fn err(v: impl fmt::Display) -> String {
    v.to_string()
}

fn shrink(input: &[u8], w: u32, h: u32, out: &mut Vec<u8>) {
    for y in (0..h).step_by(2) {
        for x in (0..w).step_by(2) {
            let mut rgb = [0u32; 3];
            let mut a = 0;
            let mut count = 0;
            for j in y..(y + 2).min(h) {
                for i in x..(x + 2).min(w) {
                    let p = &input[((i + j * w) * 4) as usize..];
                    let alpha = u32::from(p[3]);
                    a += alpha;
                    count += 1;
                    for k in 0..3 {
                        rgb[k] += u32::from(p[k]).pow(2) * alpha;
                    }
                }
            }
            out.extend(rgb.map(|v| ((v as f32 / a.max(1) as f32).sqrt() + 0.5) as u8));
            out.push(((a + count / 2) / count) as u8);
        }
    }
}

#[derive(Default)]
struct Builder {
    source: (u32, u32),
    width: u32,
    height: u32,
    frames: usize,
    pixels: Vec<u8>,
}

impl Builder {
    fn push(&mut self, data: image::RgbaImage) -> Result<(), String> {
        let (mut w, mut h) = data.dimensions();
        if w == 0 || h == 0 {
            return Err("粒子贴图为空".into());
        }
        if self.frames == 0 {
            self.source = (w, h);
            self.width = w;
            self.height = h;
        } else if self.source != (w, h) {
            return Err(format!("第 {} 帧的贴图尺寸与首帧不同", self.frames + 1));
        }
        if self.frames >= MAX_FRAMES || w as usize * h as usize * (self.frames + 1) > 268_435_456 {
            return Err("粒子序列最多 512 帧，展开后总量上限 1 GiB".into());
        }
        while self.width > MAX_SIDE
            || self.height > MAX_SIDE
            || self.width as usize * self.height as usize * 4 * (self.frames + 1) > MAX_BYTES
        {
            let mut dest = Vec::new();
            for frame in self
                .pixels
                .chunks_exact((self.width * self.height * 4) as usize)
            {
                shrink(frame, self.width, self.height, &mut dest);
            }
            self.pixels = dest;
            self.width = self.width.div_ceil(2);
            self.height = self.height.div_ceil(2);
        }
        let mut pixels = data.into_raw();
        while w > self.width || h > self.height {
            let mut dest = Vec::new();
            shrink(&pixels, w, h, &mut dest);
            pixels = dest;
            w = w.div_ceil(2);
            h = h.div_ceil(2);
        }
        self.pixels.extend_from_slice(&pixels);
        self.frames += 1;
        Ok(())
    }
    fn finish(self, name: String) -> Result<Arc<Texture>, String> {
        if self.frames == 0 {
            return Err("贴图不包含可用帧".into());
        }
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::fast());
        enc.write_all(&self.pixels).map_err(err)?;
        let packed = STANDARD.encode(enc.finish().map_err(err)?);
        let texture = Texture {
            name,
            width: self.width,
            height: self.height,
            pixels: self.pixels,
            rgba_z: packed,
            levels: OnceLock::new(),
        };
        if !texture.valid() {
            return Err("贴图数据超出工程上限".into());
        }
        Ok(Arc::new(texture))
    }
}
fn order(path: &Path) -> (String, u64) {
    let name = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
    (
        stem.to_string(),
        name[stem.len()..].parse::<u64>().unwrap_or(0),
    )
}

/// Only accesses the literal, caller-checked files. No implicit directory scan.
pub fn load_texture(files: &[PathBuf]) -> Result<Arc<Texture>, String> {
    load_with_cancel(files, || false)
}

pub(super) fn load_with_cancel(
    files: &[PathBuf],
    cancel: impl Fn() -> bool,
) -> Result<Arc<Texture>, String> {
    let check = || {
        if cancel() {
            Err("已取消导入")
        } else {
            Ok(())
        }
    };
    if files.is_empty() || files.len() > MAX_FRAMES {
        return Err("请选择 PNG、APNG、GIF 或不超过 512 帧的 PNG 序列".into());
    }
    let mut paths: Vec<_> = files.iter().collect();
    paths.sort_by_cached_key(|p| order(p));
    let mut build = Builder::default();
    let mut source_bytes = 0;
    for path in &paths {
        check()?;
        let file = File::open(path).map_err(err)?;
        let meta = file.metadata().map_err(err)?;
        if !meta.is_file() || meta.len() > 128 * 1024 * 1024 {
            return Err("单个贴图文件上限 128 MiB".into());
        }
        source_bytes += meta.len();
        if source_bytes > 512 * 1024 * 1024 {
            return Err("贴图源文件总量上限 512 MiB".into());
        }
        let mut limits = Limits::default();
        limits.max_image_width = Some(4096);
        limits.max_image_height = Some(4096);
        limits.max_alloc = Some(256 * 1024 * 1024);
        let ext = path.extension().unwrap_or_default().to_ascii_lowercase();
        if ext == "gif" && paths.len() == 1 {
            let mut decoder = GifDecoder::new(BufReader::new(file)).map_err(err)?;
            decoder.set_limits(limits).map_err(err)?;
            for frame in decoder.into_frames() {
                check()?;
                build.push(frame.map_err(err)?.into_buffer())?;
            }
        } else if ext == "png" || ext == "apng" {
            let decoder = PngDecoder::with_limits(BufReader::new(file), limits).map_err(err)?;
            if decoder.is_apng().map_err(err)? {
                if paths.len() != 1 {
                    return Err("多选序列时请只选静态 PNG，单个 APNG 可直接打开".into());
                }
                for frame in decoder.apng().map_err(err)?.into_frames() {
                    check()?;
                    build.push(frame.map_err(err)?.into_buffer())?;
                }
            } else {
                build.push(
                    image::DynamicImage::from_decoder(decoder)
                        .map_err(err)?
                        .into_rgba8(),
                )?;
            }
        } else {
            return Err("支持单张 PNG、APNG、GIF 和多张连续 PNG".into());
        }
    }
    let name = paths[0]
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    check()?;
    build.finish(name)
}
