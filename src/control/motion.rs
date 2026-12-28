// SPDX-License-Identifier: GPL-3.0-only
//! Capped inline animations for MCP, CLI and review. Frame indices are always global.
use super::*;
use image::{
    RgbaImage,
    codecs::gif::{GifEncoder, Repeat},
};

pub(super) const TOOLS: &[(&str, bool, &str, &str)] = &[(
    "preview_animation",
    true,
    "Play any layer or the composition inline. GIF on graphite or background=[R,G,B], or APNG with original alpha. Default draft, 192px, 32 samples at project speed. Up to 128 samples and 8 megapixels total. first/last and step preserve the timeline. Use render_animation for full resolution.",
    "first:i last:i step:i count:i layer:i width:i draft:b format:s background:rgb fps:i repeat:b",
)];

pub(super) fn is_gif(data: &[u8]) -> bool {
    data.starts_with(b"GIF89a") || data.starts_with(b"GIF87a")
}

pub(super) type Samples = Vec<(usize, RgbaImage)>;
pub(super) fn frames(
    g: &Gpu,
    p: &Project,
    indices: &[usize],
    width: u32,
    mut tick: impl FnMut(usize, usize) -> bool,
) -> Res<Samples> {
    if indices.is_empty()
        || indices.windows(2).any(|w| w[0] >= w[1])
        || indices.last().unwrap() >= &p.frames
        || !(64..=1024).contains(&width)
        || width % 8 != 0
        || indices.len() as u64 * width as u64 * width as u64 > 32 * 1024 * 1024
    {
        return Err("Invalid sample range or over 32 megapixels".into());
    }
    let mut out = Vec::with_capacity(indices.len());
    g.prepare(p, indices[0]);
    let end = indices.last().unwrap() + 1;
    for i in 0..end {
        if !tick(i, end) {
            return Err("Cancelled".into());
        }
        let render = indices[out.len()] == i;
        let pixels = g.frame_checked(p, i, if render { width } else { 0 }, || tick(i, end))?;
        if render {
            out.push((
                i,
                RgbaImage::from_raw(width, width, pixels).ok_or("Invalid framebuffer")?,
            ));
        }
    }
    Ok(out)
}

pub(super) fn even(first: usize, last: usize, n: usize) -> Vec<usize> {
    if n < 2 || first >= last {
        return vec![first];
    }
    let k = (n - 1).min(last - first);
    (0..=k)
        .map(|j| first + ((last - first) * j + k / 2) / k)
        .collect()
}

pub(super) fn matte(image: &mut RgbaImage, background: [u8; 3]) {
    for p in image.pixels_mut() {
        let a = p[3] as u32;
        for i in 0..3 {
            p[i] = ((p[i] as u32 * a + background[i] as u32 * (255 - a) + 127) / 255) as u8;
        }
        p[3] = 255;
    }
}

pub(super) fn animation(
    samples: &[(usize, RgbaImage)],
    end: usize,
    fps: u16,
    repeat: bool,
    bg: Option<[u8; 3]>,
) -> Res<Vec<u8>> {
    let (first, img) = samples.first().ok_or("No preview frames")?;
    let (w, h) = img.dimensions();
    if fps == 0
        || samples.last().unwrap().0 > end
        || samples.windows(2).any(|s| s[0].0 >= s[1].0)
        || samples.iter().any(|s| s.1.dimensions() != (w, h))
    {
        return Err("Bad preview timing or inconsistent frame dimensions".into());
    }
    let next = |i: usize| samples.get(i + 1).map_or(end + 1, |s| s.0);
    let mut data = vec![];
    if let Some(bg) = bg {
        let mut gif = GifEncoder::new_with_speed(&mut data, 12);
        if repeat {
            gif.set_repeat(Repeat::Infinite).map_err(err)?;
        }
        // GIF carries only 1/100s ticks. Round cumulative timestamps rather than each delay.
        let cs = |index: usize| (((index - first) * 100 + fps as usize / 2) / fps as usize) as u32;
        for (i, (f, im)) in samples.iter().enumerate() {
            let mut opaque = im.clone();
            matte(&mut opaque, bg);
            let delay = (cs(next(i)) - cs(*f)).clamp(1, 65535) * 10;
            gif.encode_frame(image::Frame::from_parts(
                opaque,
                0,
                0,
                image::Delay::from_numer_denom_ms(delay, 1),
            ))
            .map_err(err)?;
        }
    } else {
        let mut enc = png::Encoder::new(&mut data, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        enc.set_animated(samples.len() as u32, if repeat { 0 } else { 1 })
            .map_err(err)?;
        let mut writer = enc.write_header().map_err(err)?;
        for (i, (f, im)) in samples.iter().enumerate() {
            writer
                .set_frame_delay((next(i) - f).try_into().map_err(err)?, fps)
                .map_err(err)?;
            writer.write_image_data(im.as_raw()).map_err(err)?;
        }
        writer.finish().map_err(err)?;
    }
    Ok(data)
}

pub(super) fn options(a: &Value, p: &Project) -> Res<(u32, Vec<usize>, usize)> {
    let width = field(a, "width", 192_u32)?;
    let first = int(a, "first", p.first);
    let last = int(a, "last", p.last);
    let count = int(a, "count", 32);
    if first > last
        || last >= p.frames
        || !(1..=128).contains(&count)
        || !(64..=512).contains(&width)
        || width % 8 != 0
    {
        return Err(
            "Use first..last in the project, count 1..128, width 64..512 in multiples of 8".into(),
        );
    }
    let indices = if let Some(v) = a.get("step") {
        let step: usize = read(v)?;
        if step == 0 || a.get("count").is_some() {
            return Err("Use either a positive step or count".into());
        }
        (first..=last).step_by(step).take(129).collect()
    } else {
        even(first, last, count)
    };
    if indices.len() > 128 || indices.len() * width as usize * width as usize > 8_388_608 {
        return Err("Use fewer than 129 samples and at most 8 megapixels total".into());
    }
    Ok((width, indices, last))
}

pub(super) fn dispatch(h: &Host, _: &str, a: &Value, project: &Project) -> Res<Response> {
    let mut p = if let Some(id) = a.get("layer") {
        project.solo_export(read(id)?)?
    } else {
        project.clone()
    };
    if field(a, "draft", true)? {
        p.grid = 128
    }
    let fps = field(a, "fps", p.fps)?;
    if !(1..=120).contains(&fps) {
        return Err("fps must be 1..120".into());
    }
    let fmt = a["format"].as_str().unwrap_or("gif");
    let bg = match fmt {
        "gif" => Some(field(a, "background", [33, 39, 49])?),
        "apng" if a.get("background").is_none() => None,
        _ => return Err("Use gif with optional RGB background or apng with alpha".into()),
    };
    let (width, indices, last) = options(a, &p)?;
    let mut lock = h.preview_gpu()?;
    let g = graphics::gpu(&h.0.gpu, &mut lock, &p)?;
    let samples = frames(g, &p, &indices, width, |_, _| !h.0.closed.load(Relaxed))?;
    drop(lock);
    let bytes = animation(&samples, last, fps, field(a, "repeat", true)?, bg)?;
    if bytes.len() > 6 * 1024 * 1024 {
        return Err(
            "Inline animation exceeds 6 MiB. Lower width/count or use render_animation.".into(),
        );
    }
    Ok((
        json!({"format":fmt,"fps":fps,"grid":p.grid,"width":width,"frames":indices,"last":last,"duration_ms":(last+1-indices[0])*1000/fps as usize,"bytes":bytes.len(),"background":bg}),
        Some(bytes),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clock() {
        let im = RgbaImage::from_pixel(4, 4, image::Rgba([255, 170, 120, 127]));
        let samples = vec![(3, im.clone()), (5, im.clone()), (9, im)];
        for bg in [Some([0, 0, 0]), None] {
            let data = animation(&samples, 9, 25, true, bg).unwrap();
            assert_eq!(is_gif(&data), bg.is_some());
            use image::AnimationDecoder;
            let cursor = std::io::Cursor::new(&data);
            let seq = if bg.is_some() {
                image::codecs::gif::GifDecoder::new(cursor)
                    .unwrap()
                    .into_frames()
            } else {
                image::codecs::png::PngDecoder::new(cursor)
                    .unwrap()
                    .apng()
                    .unwrap()
                    .into_frames()
            };
            let frames = seq.collect_frames().unwrap();
            assert_eq!(frames.len(), 3);
            assert_eq!(
                frames
                    .iter()
                    .map(|f| {
                        let (n, d) = f.delay().numer_denom_ms();
                        n / d
                    })
                    .collect::<Vec<_>>(),
                vec![80, 160, 40]
            );
            assert_eq!(
                frames[1].buffer().get_pixel(1, 1)[3],
                if bg.is_some() { 255 } else { 127 }
            );
        }
        assert_eq!(even(1, 7, 32), (1..8).collect::<Vec<_>>());
    }
}
