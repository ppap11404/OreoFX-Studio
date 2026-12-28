// SPDX-License-Identifier: GPL-3.0-only
use super::{Clip, Profile, Res, Sample, Stats, err, metrics::Colors, resize};
use crate::project::MAX_FRAMES;
use image::{AnimationDecoder, ImageDecoder, Rgba, RgbaImage};
use std::{
    fs,
    io::BufReader,
    path::{Path, PathBuf},
};

const MAX_PIXELS: u64 = 16_777_216;
const MAX_TOTAL: u64 = 1_610_612_736;
const MAX_FILE: u64 = 256 << 20;
const MAX_CACHE: usize = 384 << 20;

fn is(path: &Path, ext: &str) -> bool {
    path.extension()
        .is_some_and(|x| x.eq_ignore_ascii_case(ext))
}

fn numbered(path: &Path) -> Option<(String, u32)> {
    let name = path.file_stem()?.to_str()?;
    let prefix = name.trim_end_matches(|c: char| c.is_ascii_digit());
    Some((prefix.into(), name[prefix.len()..].parse().ok()?))
}

/// The controller verifies workspace paths before and after expanding a folder.
/// The editor supplies paths exclusively through the user's picker and drops.
#[derive(Clone)]
pub struct Input {
    pub files: Vec<PathBuf>,
    pub palette: Option<PathBuf>,
    first: u32,
}

impl Input {
    pub fn select(
        mut files: Vec<PathBuf>,
        mut palette: Option<PathBuf>,
        siblings: bool,
    ) -> Res<Self> {
        if files.is_empty() {
            return Err("请选择一份参考素材".into());
        }
        if files.len() == 1 && (files[0].is_dir() || siblings) {
            let path = files.pop().unwrap();
            let (dir, prefix) = if path.is_dir() {
                (path, None)
            } else {
                if !is(&path, "png") {
                    return Err("按序列读取时请选择带数字帧号的 PNG".into());
                }
                let prefix = numbered(&path).ok_or("PNG 序列文件名应以帧号结尾")?.0;
                (
                    path.parent().ok_or("找不到序列所在的目录")?.to_owned(),
                    Some(prefix),
                )
            };
            for entry in fs::read_dir(dir).map_err(err)? {
                let entry = entry.map_err(err)?;
                let file = entry.path();
                if !entry.file_type().map_err(err)?.is_file() || !is(&file, "png") {
                    continue;
                }
                if let Some((name, _)) = numbered(&file)
                    && prefix.as_ref().is_none_or(|x| x == &name)
                {
                    files.push(file)
                }
                if files.len() > MAX_FRAMES {
                    return Err(format!("参考最多支持 {MAX_FRAMES} 帧"));
                }
            }
            if files.is_empty() {
                return Err("目录中没有文件名以帧号结尾的 PNG 序列".into());
            }
        }
        if files.len() == 2
            && files.iter().any(|f| is(f, "shp"))
            && let Some(i) = files.iter().position(|f| is(f, "pal"))
        {
            if palette.is_some() {
                return Err("请只选择一个色盘".into());
            }
            palette = Some(files.remove(i));
        }
        if files.len() > MAX_FRAMES {
            return Err(format!("参考最多支持 {MAX_FRAMES} 帧"));
        }
        if palette.is_some() && (files.len() != 1 || !is(&files[0], "shp")) {
            return Err("PAL 色盘只能与一份 SHP 配对".into());
        }
        let first = if files.len() > 1 {
            let mut list = Vec::with_capacity(files.len());
            for file in files {
                if !is(&file, "png") {
                    return Err("多选只支持一组编号 PNG，或 SHP 与 PAL 配对".into());
                }
                let (prefix, num) = numbered(&file).ok_or("PNG 序列文件名应以数字帧号结尾")?;
                list.push((num, prefix, file))
            }
            list.sort_unstable_by_key(|v| v.0);
            let start = list[0].0;
            for (i, (num, prefix, path)) in list.iter().enumerate() {
                if prefix != &list[0].1 || start.checked_add(i as u32) != Some(*num) {
                    return Err(format!(
                        "序列前缀不一致、帧号重复或缺帧，请单独选一组  {}",
                        path.file_name().unwrap_or_default().to_string_lossy()
                    ));
                }
            }
            files = list.into_iter().map(|(_, _, p)| p).collect();
            start
        } else {
            0
        };
        if is(&files[0], "shp") && palette.is_none() {
            palette = Some(files[0].with_extension("pal"))
        }
        Ok(Self {
            files,
            palette,
            first,
        })
    }
}

#[derive(Clone, Copy)]
pub struct LoadOptions {
    pub fps: u16,
    pub threshold: u8,
    pub matte: Option<[u8; 3]>,
    /// Maximum dimension cached per preview. Zero keeps only the report.
    pub preview: u32,
}
impl Default for LoadOptions {
    fn default() -> Self {
        Self {
            fps: 30,
            threshold: 4,
            matte: None,
            preview: 1024,
        }
    }
}

fn check_dimensions(w: u32, h: u32, n: usize) -> Res<()> {
    let pixels = u64::from(w) * u64::from(h);
    if w == 0 || h == 0 || w > 8192 || h > 8192 || pixels > MAX_PIXELS {
        return Err("参考画布单边上限 8192，单帧上限 16 兆像素".into());
    }
    if !(1..=MAX_FRAMES).contains(&n) || pixels * n as u64 > MAX_TOTAL {
        return Err(format!(
            "参考过长或总像素过多，请分段选择。单次上限为 {MAX_FRAMES} 帧和约 16 亿像素"
        ));
    }
    Ok(())
}
fn open(path: &Path) -> Res<fs::File> {
    let file = fs::File::open(path).map_err(err)?;
    let meta = file.metadata().map_err(err)?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return Err("单个参考文件上限 256 MiB".into());
    }
    Ok(file)
}

struct Loader<'a> {
    opts: LoadOptions,
    first: u32,
    clip: Clip,
    colors: Colors,
    progress: &'a mut dyn FnMut(usize, usize) -> bool,
    observe: &'a mut dyn FnMut(usize, f64, Stats, &RgbaImage) -> Res<()>,
    total: usize,
}
impl Loader<'_> {
    fn size(&mut self, w: u32, h: u32, count: usize) -> Res<()> {
        let total = self.total.max(count);
        check_dimensions(w, h, total)?;
        if self.clip.profile.size == [0; 2] {
            self.clip.profile.size = [w, h];
            // Prefer retaining the requested size. For long sequences, reserve
            // room for every preview while always measuring original pixels.
            let mut side = self.opts.preview.min(w.max(h));
            while side as usize * side as usize * total * 4 > MAX_CACHE {
                side /= 2;
            }
            self.opts.preview = side;
            self.total = total;
        } else if self.clip.profile.size != [w, h] {
            return Err(format!(
                "第 {} 帧与前面的画布尺寸不同",
                self.clip.samples.len() + self.first as usize
            ));
        }
        Ok(())
    }

    fn push(&mut self, mut img: RgbaImage, delay: f64) -> Res<()> {
        let count = self.clip.samples.len();
        let [w, h] = self.clip.profile.size;
        check_dimensions(w, h, count + 1)?;
        if (w, h) != img.dimensions() {
            return Err("动画子帧未正确合并".into());
        }
        if !(self.progress)(count, self.total) {
            return Err("已取消参考分析".into());
        }
        let p = &mut self.clip.profile;
        if count == 0 {
            let color = img.get_pixel(0, 0).0;
            if color[3] == 255
                && [(0, h - 1), (w - 1, 0), (w - 1, h - 1)]
                    .into_iter()
                    .all(|(x, y)| {
                        let corner = img.get_pixel(x, y).0;
                        corner[3] == 255 && (0..3).all(|k| corner[k].abs_diff(color[k]) <= 2)
                    })
            {
                p.corner_matte = Some([color[0], color[1], color[2]]);
            }
        }
        if let Some(matte) = self.opts.matte {
            remove_matte(&mut img, matte);
        }
        let stats = Stats::measure(&img, p.threshold, Some(&mut self.colors));
        if stats.bounds.is_some() {
            p.first_visible.get_or_insert(count);
            p.last_visible = Some(count);
            p.max_radius = p.max_radius.max(stats.radius);
            if p.peak_frame
                .is_none_or(|i| stats.coverage > self.clip.samples[i].stats.coverage)
            {
                p.peak_frame = Some(count)
            }
        }
        let duration_ms = if delay > 0. {
            delay
        } else {
            1000. / f64::from(self.opts.fps)
        };
        // The diagnostic pass runs on the fully composited source frame,
        // before the optional downsampling for the interactive preview.
        (self.observe)(count, duration_ms, stats, &img)?;
        p.duration_ms += duration_ms;
        p.frame_count = count + 1;
        self.clip.ends.push(p.duration_ms);
        self.clip.samples.push(Sample {
            index: count,
            source_number: self.first + count as u32,
            duration_ms,
            stats,
        });
        if self.opts.preview > 0 {
            let mut side = self.opts.preview;
            // GIF lacks an upfront frame count. Bound the cache as it grows.
            while side as usize * side as usize * (count + 1) * 4 > MAX_CACHE {
                side /= 2;
            }
            if side != self.opts.preview {
                for prior in &mut self.clip.pixels {
                    *prior = resize(std::mem::take(prior), side)
                }
                self.opts.preview = side;
            }
            self.clip.pixels.push(resize(img, side))
        }
        Ok(())
    }

    fn gif(&mut self, file: fs::File) -> Res<()> {
        let mut decoder = image::codecs::gif::GifDecoder::new(BufReader::new(file)).map_err(err)?;
        let (w, h) = decoder.dimensions();
        self.size(w, h, 1)?;
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(256 << 20);
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        decoder.set_limits(limits).map_err(err)?;
        self.clip.profile.format = "GIF";
        for frame in decoder.into_frames() {
            let frame = frame.map_err(err)?;
            let (num, den) = frame.delay().numer_denom_ms();
            self.push(frame.into_buffer(), f64::from(num) / f64::from(den.max(1)))?
        }
        Ok(())
    }

    fn png(&mut self, file: fs::File, series: bool) -> Res<()> {
        use png::{BlendOp, DisposeOp, Transformations};
        let mut dec =
            png::Decoder::new_with_limits(BufReader::new(file), png::Limits { bytes: 192 << 20 });
        dec.set_ignore_text_chunk(true);
        dec.set_ignore_iccp_chunk(true);
        dec.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);
        let mut reader = dec.read_info().map_err(err)?;
        let (w, h) = reader.info().size();
        let animation = reader.info().animation_control;
        let n = animation.map_or(1, |a| a.num_frames as usize);
        if animation.is_some() && series {
            return Err("一组编号 PNG 里不能混入 APNG 动画，请单独打开该文件".into());
        }
        self.size(w, h, n)?;
        self.clip.profile.format = if series {
            "PNG sequence"
        } else if animation.is_some() {
            "APNG"
        } else {
            "PNG"
        };
        let mut buffer = vec![0; reader.output_buffer_size().ok_or("PNG 图像太大")?];
        // Some APNGs embed an alternative cover image outside the animation.
        if animation.is_some() && reader.info().frame_control.is_none() {
            reader.next_frame(&mut buffer).map_err(err)?;
        }
        let mut canvas = None;
        for _ in 0..n {
            let info = reader.next_frame(&mut buffer).map_err(err)?;
            let size = info.buffer_size();
            if info.bit_depth != png::BitDepth::Eight || info.color_type == png::ColorType::Indexed
            {
                return Err("无法展开 PNG 颜色通道".into());
            }
            let fc = reader.info().frame_control;
            let (x, y) = fc.map_or((0, 0), |c| (c.x_offset, c.y_offset));
            if info.width > w || info.height > h || x > w - info.width || y > h - info.height {
                return Err("APNG 子帧超出画布".into());
            }
            if fc.is_none() && info.color_type == png::ColorType::Rgba {
                reader.finish().map_err(err)?;
                buffer.truncate(size);
                return self.push(
                    RgbaImage::from_raw(w, h, buffer).ok_or("PNG 图像不完整")?,
                    0.,
                );
            }
            let dest = canvas.get_or_insert_with(|| RgbaImage::new(w, h));
            let dispose = fc.map_or(DisposeOp::None, |c| c.dispose_op);
            let prev = (dispose == DisposeOp::Previous).then(|| dest.clone());
            let over = fc.is_some_and(|c| c.blend_op == BlendOp::Over);
            let channels = info.color_type.samples();
            for (i, source) in buffer[..size].chunks_exact(channels).enumerate() {
                let pixel = match source {
                    &[r, g, b, a] => [r, g, b, a],
                    &[r, g, b] => [r, g, b, 255],
                    &[v, a] => [v, v, v, a],
                    &[v] => [v, v, v, 255],
                    _ => return Err("PNG 通道数量无效".into()),
                };
                let old = dest.get_pixel_mut(x + i as u32 % info.width, y + i as u32 / info.width);
                old.0 = if over {
                    source_over(old.0, pixel)
                } else {
                    pixel
                };
            }
            let ms = fc.map_or(0., |c| {
                1000. * f64::from(c.delay_num)
                    / f64::from(if c.delay_den == 0 { 100 } else { c.delay_den })
            });
            self.push(dest.clone(), ms)?;
            if let Some(prev) = prev {
                *dest = prev
            } else if dispose == DisposeOp::Background {
                for yy in y..y + info.height {
                    for xx in x..x + info.width {
                        dest.put_pixel(xx, yy, Rgba([0; 4]))
                    }
                }
            }
        }
        reader.finish().map_err(err)
    }

    fn shp(&mut self, file: fs::File, palette: &Path) -> Res<()> {
        use std::io::Read;
        let mut pal = Vec::new();
        open(palette)
            .map_err(|_| "找不到色盘，请一起选择 SHP 和 768 字节 PAL")?
            .take(769)
            .read_to_end(&mut pal)
            .map_err(err)?;
        if pal.len() != 768 || pal.iter().any(|&x| x > 63) {
            return Err("请选择 768 字节、每通道 0 至 63 的 PAL".into());
        }
        let mut bytes = Vec::new();
        file.take(MAX_FILE + 1)
            .read_to_end(&mut bytes)
            .map_err(err)?;
        if bytes.len() as u64 > MAX_FILE || bytes.len() < 8 || word(&bytes, 0) != 0 {
            return Err("SHP(TS) 文件头无效".into());
        }
        let (w, h, n) = (word(&bytes, 2), word(&bytes, 4), word(&bytes, 6));
        self.size(w as u32, h as u32, n)?;
        self.clip.profile.format = "SHP";
        let table = 8 + 24 * n;
        if bytes.len() < table {
            return Err("SHP 帧头不完整".into());
        }
        let offsets = bytes[8..table]
            .chunks_exact(24)
            .map(|h| u32::from_le_bytes([h[20], h[21], h[22], h[23]]) as usize)
            .filter(|&o| o >= table)
            .chain([bytes.len()])
            .collect::<std::collections::BTreeSet<_>>();
        for (i, header) in bytes[8..table].chunks_exact(24).enumerate() {
            let [x, y, ww, hh] = [0, 2, 4, 6].map(|pos| word(header, pos));
            let start =
                u32::from_le_bytes([header[20], header[21], header[22], header[23]]) as usize;
            let mut img = RgbaImage::new(w as u32, h as u32);
            if ww != 0 && hh != 0 {
                if start < table || start >= bytes.len() || x + ww > w || y + hh > h {
                    return Err(format!("SHP 第 {i} 帧的裁剪区域或偏移无效"));
                }
                let end = offsets
                    .range(start + 1..)
                    .next()
                    .copied()
                    .ok_or("SHP 帧偏移无效")?;
                let mut src = &bytes[start..end];
                for row in y..y + hh {
                    let mut write = |col: usize, value: u8| {
                        if value != 0 {
                            let k = usize::from(value) * 3;
                            img.put_pixel(
                                (x + col) as u32,
                                row as u32,
                                Rgba([pal[k] * 4, pal[k + 1] * 4, pal[k + 2] * 4, 255]),
                            );
                        }
                    };
                    // In TS/YR bit 1 chooses row-framed zero-run compression.
                    if header[8] & 2 != 0 {
                        if src.len() < 2 {
                            return Err(format!("SHP 第 {i} 帧缺少行长度"));
                        }
                        let len = word(src, 0);
                        if len < 2 || len > src.len() {
                            return Err(format!("SHP 第 {i} 帧行长度错误"));
                        }
                        let mut line = src[2..len].iter().copied();
                        let mut col = 0;
                        while col < ww {
                            let value = line.next().ok_or("SHP 压缩行不完整")?;
                            if value == 0 {
                                let run = usize::from(line.next().ok_or("SHP 透明段不完整")?);
                                // A final transparent run can extend past the
                                // visible row. The next row starts at len.
                                col = (col + run).min(ww);
                            } else {
                                write(col, value);
                                col += 1;
                            }
                        }
                        src = &src[len..];
                    } else {
                        let line = src.get(..ww).ok_or("SHP 像素行不完整")?;
                        for (col, &value) in line.iter().enumerate() {
                            write(col, value)
                        }
                        src = &src[ww..];
                    }
                }
            }
            self.push(img, 0.)?;
        }
        Ok(())
    }
}

/// Estimate the minimum foreground opacity that can reproduce this pixel
/// over a chosen solid background. With pure black it becomes max(R,G,B).
/// The source alpha is retained as a multiplier, even for a non-black matte.
fn remove_matte(img: &mut RgbaImage, matte: [u8; 3]) {
    // Indexed previews often alternate two palette colors one level apart.
    // Ignore that tiny dither when removing a colored plate, otherwise a
    // one-level darkening of a dark channel can produce a large false alpha.
    let dithered = matte != [0; 3];
    let table = matte.map(|bg| {
        std::array::from_fn::<_, 256, _>(|n| {
            let c = n as u8;
            let span = if c > bg { 255 - bg } else { bg };
            (i32::from(c.abs_diff(bg)) * 255 + i32::from(span.saturating_sub(1)))
                / i32::from(span.max(1))
        })
    });
    for pixel in img.pixels_mut() {
        let c = &mut pixel.0;
        if dithered && (0..3).all(|k| c[k].abs_diff(matte[k]) <= 2) {
            *c = [0; 4];
            continue;
        }
        let alpha = table[0][c[0] as usize]
            .max(table[1][c[1] as usize])
            .max(table[2][c[2] as usize]);
        if alpha == 0 || c[3] == 0 {
            *c = [0; 4];
            continue;
        }
        c[3] = ((i32::from(c[3]) * alpha + 127) / 255) as u8;
        for j in 0..3 {
            let bg = i32::from(matte[j]);
            let diff = (i32::from(c[j]) - bg) * 255;
            c[j] = (bg + (diff + diff.signum() * (alpha / 2)) / alpha).clamp(0, 255) as u8;
        }
    }
}

fn word(bytes: &[u8], at: usize) -> usize {
    usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
}

pub(crate) fn source_over(back: [u8; 4], front: [u8; 4]) -> [u8; 4] {
    let a = u32::from(front[3]);
    if a == 0 {
        return back;
    }
    if a == 255 || back[3] == 0 {
        return front;
    }
    let b = u32::from(back[3]) * (255 - a);
    let total = a * 255 + b;
    let mut out = [0; 4];
    for k in 0..3 {
        out[k] =
            ((u32::from(front[k]) * a * 255 + u32::from(back[k]) * b + total / 2) / total) as u8;
    }
    out[3] = ((total + 127) / 255) as u8;
    out
}

impl Clip {
    pub fn load(
        input: Input,
        opts: LoadOptions,
        progress: impl FnMut(usize, usize) -> bool,
    ) -> Res<Self> {
        Self::inspect(input, opts, progress, |_, _, _, _| Ok(()))
    }

    /// Stream original, matte-corrected frames. Set preview to zero to keep
    /// memory independent of the clip length, apart from lightweight metrics.
    pub(crate) fn inspect(
        input: Input,
        opts: LoadOptions,
        mut progress: impl FnMut(usize, usize) -> bool,
        mut observe: impl FnMut(usize, f64, Stats, &RgbaImage) -> Res<()>,
    ) -> Res<Self> {
        if input.files.is_empty() {
            return Err("缺少参考文件".into());
        }
        if !(1..=300).contains(&opts.fps) || opts.threshold == 0 || opts.preview > 1024 {
            return Err("参考帧率范围 1 至 300，Alpha 阈值 1 至 255，预览单边上限 1024".into());
        }
        let name = input.files[0]
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let mut loader = Loader {
            first: input.first,
            opts,
            total: input.files.len(),
            colors: Colors::default(),
            clip: Clip {
                profile: Profile {
                    name,
                    format: "",
                    size: [0, 0],
                    frame_count: 0,
                    duration_ms: 0.,
                    threshold: opts.threshold,
                    black_matte: opts.matte == Some([0; 3]),
                    matte: opts.matte,
                    corner_matte: None,
                    first_visible: None,
                    last_visible: None,
                    peak_frame: None,
                    max_radius: 0.,
                    gradient: [[0; 3]; 5],
                },
                samples: vec![],
                pixels: vec![],
                ends: vec![],
            },
            progress: &mut progress,
            observe: &mut observe,
        };
        for path in &input.files {
            if !(loader.progress)(loader.clip.samples.len(), loader.total) {
                return Err("已取消参考分析".into());
            }
            let file = open(path)?;
            if is(path, "gif") {
                loader.gif(file)?
            } else if is(path, "png") || is(path, "apng") {
                loader.png(file, input.files.len() > 1)?
            } else if is(path, "shp") {
                loader.shp(file, input.palette.as_deref().ok_or("缺少同名 PAL 文件")?)?
            } else {
                return Err("请选择 PNG、GIF、APNG、SHP 与 PAL 或一组编号 PNG".into());
            }
        }
        if loader.clip.samples.is_empty() {
            return Err("参考中没有可读取的帧".into());
        }
        if loader.clip.samples.len() == 1
            && is(&input.files[0], "png")
            && let Some((_, i)) = numbered(&input.files[0])
        {
            loader.clip.samples[0].source_number = i;
        }
        loader.clip.profile.gradient = loader.colors.gradient();
        Ok(loader.clip)
    }
}
