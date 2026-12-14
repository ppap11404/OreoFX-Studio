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
    animation: Option<(usize, u16)>,
) -> Result<png::Writer<BufWriter<File>>, String> {
    let mut enc = png::Encoder::new(
        BufWriter::new(File::create(path).map_err(err)?),
        size,
        height,
    );
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    if let Some((len, fps)) = animation {
        enc.set_animated(len as u32, 1).map_err(err)?;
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
    mut progress: impl FnMut(usize, usize) -> bool,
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
            Some(writer(&tmp, p.size, p.size, Some((count, p.fps)))?)
        } else {
            None
        };
        gpu.prepare(p, first);
        for i in 0..=last {
            if !progress(i.saturating_sub(first), count) {
                return Err("已取消导出".into());
            }
            let bytes = gpu.frame(p, i, if i < first { 0 } else { p.size })?;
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
