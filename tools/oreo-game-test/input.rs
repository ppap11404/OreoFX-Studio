// SPDX-License-Identifier: GPL-3.0-only
//! Keep the exact submitted APNG bytes. Only the art's game-pixel size
//! changes. The engine advances one picture per committed simulation tick.
use super::*;
use image::{AnimationDecoder, ImageDecoder};
use std::io::Cursor;

pub(super) struct Sample {
    pub(super) mask: Vec<u64>,
    pub(super) alpha: u64,
    pub(super) peak: u8,
    pub(super) bounds: Option<[u32; 4]>,
}
impl Sample {
    pub(super) fn measure(image: &image::RgbaImage) -> Self {
        let mut mask = vec![0u64; image.len().div_ceil(4 * 64)];
        let (mut x0, mut y0) = image.dimensions();
        let (mut x1, mut y1) = (0, 0);
        let mut alpha = 0u64;
        let mut peak = 0;
        for (x, y, rgba) in image.enumerate_pixels() {
            let a = rgba[3];
            if a == 0 {
                continue;
            }
            let k = (y * image.width() + x) as usize;
            mask[k / 64] |= 1u64 << (k % 64);
            alpha += u64::from(a);
            peak = peak.max(a);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
        let bounds = (alpha > 0).then(|| [x0, y0, x1 - x0, y1 - y0]);
        Self {
            alpha,
            peak,
            bounds,
            mask,
        }
    }
}

pub(super) struct Clip {
    pub(super) bytes: Vec<u8>,
    pub(super) size: [u32; 2],
    pub(super) picture: [u32; 2],
    pub(super) frames: Vec<Sample>,
    pub(super) peak: usize,
    pub(super) duration_ms: f64,
    pub(super) filename: String,
    pub(super) view: usize,
    pub(super) sha256: String,
}

impl Clip {
    pub(super) fn open(host: &Host, path: &Path, view: usize, opt: &Options) -> Res<Self> {
        let filename = storage::relative(host, path)?;
        let bytes = bounded(path, 128 << 20)?;
        let sha256 = digest(&bytes);
        let decoder = image::codecs::png::PngDecoder::new(Cursor::new(&bytes)).map_err(err)?;
        let (w, h) = decoder.dimensions();
        if w == 0
            || h == 0
            || w > 2048
            || h > 2048
            || decoder.color_type() != image::ColorType::Rgba8
            || !decoder.is_apng().map_err(err)?
        {
            return Err("Use an RGBA APNG, maximum 2048 per side".into());
        }
        let divisor = opt.divisor.unwrap_or_else(|| {
            if w.max(h) >= 1536 && w % 8 == 0 && h % 8 == 0 {
                8
            } else if w.max(h) >= 768 && w % 4 == 0 && h % 4 == 0 {
                4
            } else if w % 2 == 0 && h % 2 == 0 {
                2
            } else {
                1
            }
        });
        if !(1..=8).contains(&divisor) || w % divisor != 0 || h % divisor != 0 {
            return Err("divisor must divide both dimensions exactly and be 1..8".into());
        }
        let mut frames = Vec::new();
        let mut duration_ms = 0.;
        for result in decoder.apng().map_err(err)?.into_frames() {
            active(host)?;
            let frame = result.map_err(err)?;
            let n = frames.len() + 1;
            if n > 360 || n as u64 * w as u64 * h as u64 > 200_000_000 {
                return Err("Trial APNG exceeds 360 frames or 200 million decoded pixels".into());
            }
            let (num, den) = frame.delay().numer_denom_ms();
            duration_ms += num as f64 / den.max(1) as f64;
            if frame.buffer().dimensions() != (w, h) {
                return Err("Invalid APNG canvas".into());
            }
            frames.push(Sample::measure(frame.buffer()));
        }
        let peak = frames
            .iter()
            .enumerate()
            .max_by_key(|(_, s)| s.alpha)
            .map(|(i, _)| i)
            .ok_or("Missing APNG frames")?;
        if frames[peak].alpha == 0 {
            return Err("All source frames are transparent".into());
        }
        if opt.frames.iter().any(|&n| n >= frames.len()) {
            return Err(format!(
                "Source frame out of range ({} frames)",
                frames.len()
            ));
        }
        if opt.delay() >= frames.len() {
            return Err(
                "For overlap tests use (repeats - 1) * interval shorter than the clip".into(),
            );
        }
        Ok(Self {
            bytes,
            size: [w, h],
            picture: [w / divisor, h / divisor],
            frames,
            peak,
            duration_ms,
            filename,
            view,
            sha256,
        })
    }
}

#[derive(Debug, serde::Serialize)]
pub(super) struct Direction {
    pub(super) angle: f64,
    pub(super) offset: f64,
    pub(super) frames: usize,
    pub(super) size: u32,
    pub(super) first: usize,
    pub(super) fps: u32,
}
pub(super) struct Selection {
    pub(super) view: usize,
    pub(super) path: PathBuf,
    pub(super) direction: Option<Direction>,
}
// A manifest may select only the exact D00.png..D31.png naming convention.
// Never pass a manifest-provided filename to either the engine or the OS.
pub(super) fn inputs(h: &Host, name: &str, views: &[usize]) -> Res<Vec<Selection>> {
    let path = workspace_path(name)?;
    let dir = if name.to_ascii_lowercase().ends_with(".png")
        || name.to_ascii_lowercase().ends_with(".apng")
    {
        if views.iter().any(|&n| n != 0) {
            return Err("A single APNG has only view 0".into());
        }
        return Ok(vec![Selection {
            view: 0,
            path: h.path(&json!({"path":name}), false, &["png", "apng"])?,
            direction: None,
        }]);
    } else if path
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("directions.json"))
    {
        path.parent().ok_or("Missing directions folder")?
    } else {
        path
    };
    let directory = if dir.as_os_str().is_empty() {
        h.0.root.clone()
    } else {
        storage::directory(
            h,
            dir.to_str().ok_or("Invalid directions directory")?,
            false,
        )?
    };
    let manifest: Value =
        storage::load(&storage::child(&directory, "directions.json")?, 128 << 10)?;
    let rows = manifest["directions"]
        .as_array()
        .ok_or("Missing directions")?;
    if !matches!(rows.len(), 8 | 16 | 32)
        || rows
            .iter()
            .enumerate()
            .any(|(i, r)| r["index"] != i || r["file"] != format!("D{i:02}.png"))
    {
        return Err("Expected an Oreo FX APNG directions directory".into());
    }
    let first: usize = read(&manifest["first"])?;
    let last: usize = read(&manifest["last"])?;
    let size: u32 = read(&manifest["size"])?;
    let fps: u32 = read(&manifest["fps"])?;
    let clockwise: bool = read(&manifest["clockwise"])?;
    let step: f64 = read(&manifest["step"])?;
    let initial: f64 = read(&rows[0]["angle"])?;
    if !(1..=2048).contains(&size)
        || !(1..=300).contains(&fps)
        || first > last
        || last - first >= 360
        || (step - 360. / rows.len() as f64).abs() > 0.001
    {
        return Err("Invalid direction header or frame range".into());
    }
    for (i, row) in rows.iter().enumerate() {
        let angle: f64 = read(&row["angle"])?;
        let offset: f64 = read(&row["offset"])?;
        let expected = i as f64 * step * (if clockwise { 1. } else { -1. });
        let error = (angle - initial - expected + 180.).rem_euclid(360.) - 180.;
        if !(0.0..=360.).contains(&angle)
            || error.abs() > 0.001
            || (offset - expected).abs() > 0.001
        {
            return Err(format!("Incorrect direction angle at D{i:02}"));
        }
    }
    let views = if views.is_empty() {
        vec![0]
    } else {
        views.to_vec()
    };
    views
        .iter()
        .map(|&i| {
            if i >= rows.len() {
                return Err("View exceeds the directions manifest".into());
            }
            let member = storage::child(&directory, &format!("D{i:02}.png"))?;
            if member.parent() != Some(&directory)
                || member.file_name() != Some(std::ffi::OsStr::new(&format!("D{i:02}.png")))
            {
                return Err("Use plain APNG files in the directions directory".into());
            }
            let direction = Direction {
                angle: read(&rows[i]["angle"])?,
                offset: read(&rows[i]["offset"])?,
                frames: last - first + 1,
                size,
                first,
                fps,
            };
            Ok(Selection {
                view: i,
                path: member,
                direction: Some(direction),
            })
        })
        .collect()
}
