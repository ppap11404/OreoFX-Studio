// SPDX-License-Identifier: GPL-3.0-only

pub(crate) mod audit;
use crate::{gpu::Gpu, project::*};
use std::{
    fs::{self, File},
    io::BufWriter,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Format {
    Animation,
    Sequence,
    Still(usize),
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

pub(crate) fn writer(
    path: &Path,
    size: u32,
    height: u32,
    animation: Option<(usize, u16, bool)>,
) -> Result<png::Writer<BufWriter<File>>, String> {
    let mut enc = png::Encoder::new(
        BufWriter::new(File::create(path).map_err(err)?),
        size,
        height,
    );
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    if let Some((len, fps, repeat)) = animation {
        enc.set_animated(len as u32, if repeat { 0 } else { 1 })
            .map_err(err)?;
        enc.set_frame_delay(1, fps).map_err(err)?;
    }
    enc.write_header().map_err(err)
}
pub fn still(path: &Path, w: u32, h: u32, pixels: &[u8]) -> Result<(), String> {
    let mut out = writer(path, w, h, None)?;
    out.write_image_data(pixels).map_err(err)?;
    out.finish().map_err(err)
}
pub fn border(pixels: &[u8], w: u32) -> bool {
    let n = w as usize;
    (0..n).any(|i| {
        [i, i * n, i * n + n - 1, n * (n - 1) + i]
            .into_iter()
            .any(|k| pixels[k * 4 + 3] > 3)
    })
}
pub fn render(
    gpu: &Gpu,
    p: &Project,
    dest: &Path,
    fmt: Format,
    progress: impl FnMut(usize, usize) -> bool,
) -> Result<bool, String> {
    render_with(gpu, p, dest, fmt, progress, &mut |q, i, w, active| {
        gpu.frame_checked(q, i, w, active)
    })
}

pub(crate) type FrameReader<'a> =
    dyn FnMut(&Project, usize, u32, &mut dyn FnMut() -> bool) -> Result<Vec<u8>, String> + 'a;

pub(crate) fn render_with(
    gpu: &Gpu,
    p: &Project,
    dest: &Path,
    fmt: Format,
    mut progress: impl FnMut(usize, usize) -> bool,
    frame: &mut FrameReader<'_>,
) -> Result<bool, String> {
    if !p.valid() {
        return Err("工程参数无效".into());
    }
    let (first, last) = match fmt {
        Format::Still(i) if i < p.frames => (i, i),
        Format::Still(_) => return Err("帧号超出范围".into()),
        _ => (p.first, p.last),
    };
    let count = last - first + 1;
    if p.scene.faces > 1 {
        return batch(gpu, p, dest, fmt, first, last, &mut progress, frame);
    }
    let sequence = fmt == Format::Sequence;
    let tmp = if sequence {
        fs::create_dir(dest).map_err(err)?;
        dest.to_owned()
    } else {
        let mut path = dest.as_os_str().to_owned();
        path.push(format!(".{}.tmp", std::process::id()));
        PathBuf::from(path)
    };
    let mut created = Vec::new();
    let result = (|| {
        let mut clip = false;
        let mut anim = if fmt == Format::Animation {
            Some(writer(
                &tmp,
                p.size,
                p.size,
                Some((count, p.fps, p.stack.apng_loop)),
            )?)
        } else {
            None
        };
        gpu.prepare(p, first);
        for i in 0..=last {
            if !progress(i.saturating_sub(first), count) {
                return Err("已取消导出".into());
            }
            let bytes = frame(p, i, if i < first { 0 } else { p.size }, &mut || {
                progress(i.saturating_sub(first), count)
            })?;
            if i < first {
                continue;
            }
            clip |= border(&bytes, p.size);
            if let Some(w) = anim.as_mut() {
                w.write_image_data(&bytes).map_err(err)?;
            } else {
                let path = if sequence {
                    tmp.join(format!("FX_{:03}.png", i - first))
                } else {
                    tmp.clone()
                };
                created.push(path.clone());
                still(&path, p.size, p.size, &bytes)?;
            }
        }
        if let Some(w) = anim {
            w.finish().map_err(err)?;
        }
        if !sequence {
            fs::rename(&tmp, dest).map_err(err)?;
        }
        Ok(clip)
    })();
    if result.is_err() {
        if sequence {
            for f in created {
                let _ = fs::remove_file(f);
            }
            let _ = fs::remove_dir(&tmp);
        } else {
            let _ = fs::remove_file(&tmp);
        }
    }
    result
}
// Write every view of a frame while its simulation snapshot is still resident.
#[allow(clippy::too_many_arguments)]
fn batch(
    gpu: &Gpu,
    p: &Project,
    dest: &Path,
    fmt: Format,
    first: usize,
    last: usize,
    progress: &mut impl FnMut(usize, usize) -> bool,
    frame: &mut FrameReader<'_>,
) -> Result<bool, String> {
    let faces = p.scene.faces;
    let count = last - first + 1;
    let total = faces * count;
    fs::create_dir(dest).map_err(err)?;
    let mut created = Vec::new();
    let mut dirs = Vec::new();
    let result = (|| {
        let mut animations = vec![];
        let mut listing = vec![];
        let mut views = Vec::new();
        for d in 0..faces {
            let mut q = p.clone();
            q.scene.view = d;
            let name = if fmt == Format::Sequence {
                format!("D{d:02}")
            } else {
                format!("D{d:02}.png")
            };
            let path = dest.join(&name);
            if fmt == Format::Sequence {
                fs::create_dir(&path).map_err(err)?;
                dirs.push(path);
            } else if fmt == Format::Animation {
                created.push(path.clone());
                animations.push(writer(
                    &path,
                    p.size,
                    p.size,
                    Some((count, p.fps, p.stack.apng_loop)),
                )?);
            }
            listing.push(serde_json::json!({"file":name,"index":d,"angle":q.evaluated(q.source_head(first)).yaw.rem_euclid(360.),"offset":q.scene.angle()}));
            views.push(q);
        }
        gpu.prepare(p, first);
        let mut clipped = false;
        for i in 0..=last {
            if i < first {
                if !progress(0, total) {
                    return Err("已取消导出".into());
                }
                gpu.frame_checked(p, i, 0, || progress(0, total))?;
                continue;
            }
            for (d, q) in views.iter().enumerate() {
                if !progress((i - first) * faces + d, total) {
                    return Err("已取消导出".into());
                }
                let bytes = frame(q, i, p.size, &mut || {
                    progress((i - first) * faces + d, total)
                })?;
                clipped |= border(&bytes, p.size);
                if fmt == Format::Animation {
                    animations[d].write_image_data(&bytes).map_err(err)?;
                } else {
                    let file = if fmt == Format::Sequence {
                        dirs[d].join(format!("FX_{:03}.png", i - first))
                    } else {
                        dest.join(format!("D{d:02}.png"))
                    };
                    created.push(file.clone());
                    still(&file, p.size, p.size, &bytes)?;
                }
            }
        }
        for w in animations {
            w.finish().map_err(err)?
        }
        let manifest = dest.join("directions.json");
        created.push(manifest.clone());
        fs::write(manifest,serde_json::to_vec_pretty(&serde_json::json!({
 "directions":listing,"clockwise":!p.scene.reverse,"first":first,"last":last,"fps":p.fps,"size":p.size,
 "step":360.0 / faces as f32,"sun_degrees":p.evaluated(p.stack.base.source_time(p.source_head(first),p.frames)).shading.sun
 })).map_err(err)?).map_err(err)?;
        progress(total, total);
        Ok(clipped)
    })();
    if result.is_err() {
        for f in created {
            let _ = fs::remove_file(f);
        }
        for dir in dirs {
            let _ = fs::remove_dir(dir);
        }
        let _ = fs::remove_dir(dest);
    }
    result
}
pub fn config(path: &Path, size: u32) -> String {
    format!(
        "Picture={}\nPictureSize={},{}",
        path.file_name().unwrap_or_default().to_string_lossy(),
        crate::ground::game_side(size),
        crate::ground::game_side(size)
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detect_border() {
        let mut a = vec![0; 64];
        a[23] = 255;
        assert!(!border(&a, 4));
        a[19] = 4;
        assert!(border(&a, 4));
    }
}
