// SPDX-License-Identifier: GPL-3.0-only
//! Westwood TS/RA2 sprite encoder. Index zero is always transparent.
use super::*;
use std::io::{BufWriter, Seek, SeekFrom, Write};
type Palette = [[u8; 3]; 256];
pub(super) fn palette(hist: &[u64]) -> Palette {
    // Weighted median cut in 6-bit PAL space. One palette for the whole clip.
    let colors: Vec<([u8; 3], u64)> = hist
        .iter()
        .enumerate()
        .filter(|(_, n)| **n > 0)
        .map(|(i, n)| ([(i >> 12) as u8, ((i >> 6) & 63) as u8, (i & 63) as u8], *n))
        .collect();
    let mut pal = [[0; 3]; 256];
    pal[0] = [0, 0, 63];
    if colors.is_empty() {
        return pal;
    }
    let mut boxes = vec![colors];
    while boxes.len() < 255 {
        let mut best = (0u64, 0, 0);
        for (i, b) in boxes.iter().enumerate().filter(|(_, v)| v.len() > 1) {
            let mut lo = [63; 3];
            let mut hi = [0; 3];
            let mut total = 0;
            for (c, n) in b {
                total += n;
                for j in 0..3 {
                    lo[j] = lo[j].min(c[j]);
                    hi[j] = hi[j].max(c[j]);
                }
            }
            for j in 0..3 {
                let score = total * u64::from(hi[j] - lo[j]).pow(2);
                if score > best.0 {
                    best = (score, i, j)
                }
            }
        }
        let (score, i, axis) = best;
        if score == 0 {
            break;
        }
        let b = &mut boxes[i];
        b.sort_by_key(|(c, _)| c[axis]);
        let half = b.iter().map(|v| v.1).sum::<u64>() / 2;
        let mut sum = 0;
        let mut split = 0;
        while split < b.len() - 1 && sum <= half {
            sum += b[split].1;
            split += 1
        }
        let rest = b.split_off(split);
        boxes.push(rest);
    }
    for (i, b) in boxes.iter().enumerate() {
        let total = b.iter().map(|v| v.1).sum::<u64>();
        pal[i + 1] = std::array::from_fn(|j| {
            ((b.iter().map(|(c, n)| c[j] as u64 * n).sum::<u64>() + total / 2) / total) as u8
        });
    }
    for i in boxes.len() + 1..256 {
        pal[i] = pal[1]
    }
    pal[1..].sort_by_key(|c| c[0] as u32 * 3 + c[1] as u32 * 6 + c[2] as u32);
    pal
}
fn coverage(a: u8, amount: f32) -> f32 {
    // Coverage ramp measured from the 30% transparency diffusion reference.
    const X: [u8; 17] = [
        0, 58, 68, 76, 85, 95, 105, 115, 125, 135, 145, 155, 165, 175, 185, 195, 255,
    ];
    const Y: [f32; 17] = [
        0., 0., 0.018, 0.053, 0.124, 0.214, 0.305, 0.389, 0.457, 0.56, 0.65, 0.72, 0.859, 0.925,
        0.969, 1., 1.,
    ];
    let j = X.partition_point(|&x| x < a).max(1);
    let ref30 = Y[j - 1] + (Y[j] - Y[j - 1]) * (a - X[j - 1]) as f32 / (X[j] - X[j - 1]) as f32;
    if amount < 30. {
        let hard = if a >= 128 { 1. } else { 0. };
        hard + (ref30 - hard) * amount / 30.
    } else {
        ref30 + (a as f32 / 255. - ref30) * (amount - 30.) / 70.
    }
}
// Apply the edge transfer function before the animated fade. Otherwise
// the 30% curve discards the entire cloud once its peak alpha falls below 58.
pub(super) fn mist_opacity(frames: usize, extra: usize, i: usize) -> f32 {
    if extra == 0 {
        return 1.;
    }
    let start = (frames - 1 - extra) as f32 * 0.6;
    let x = ((i as f32 - start) / ((frames - 1) as f32 - start)).clamp(0., 1.);
    1. - x * x * (3. - 2. * x)
}
fn mist_coverage(a: u8, amount: f32, keep: f32) -> f32 {
    if keep >= 1. || keep <= 0. || amount <= 0. || amount >= 100. {
        return coverage(a, amount);
    }
    let full = (a as f32 / keep).round();
    if full > 255. {
        // Brighter independent layers, e.g. a late spark.
        return a as f32 / 255.;
    }
    keep * coverage(full as u8, amount)
}
pub(super) fn index(pixels: &[[u8; 4]], w: usize, pal: &Palette, amount: f32, keep: f32) -> Vec<u8> {
    let mut out = vec![0; pixels.len()];
    let mut cur = vec![[0f32; 4]; w + 2];
    let mut next = cur.clone();
    for (y, row) in pixels.chunks_exact(w).enumerate() {
        let reverse = y % 2 == 1;
        for k in 0..w {
            let x = if reverse { w - 1 - k } else { k };
            let j = x + 1;
            let left = if reverse { j + 1 } else { j - 1 };
            let right = if reverse { j - 1 } else { j + 1 };
            let src = row[x];
            let c = mist_coverage(src[3], amount, keep);
            let alpha = if c > 0. && c < 1. { c + cur[j][3] } else { c };
            let mut error = [0.; 4];
            error[3] = alpha;
            if alpha >= 0.5 {
                error[3] -= 1.;
                let rgb: [f32; 3] = std::array::from_fn(|i| src[i] as f32 + cur[j][i]);
                let mut best = f32::MAX;
                for (i, color) in pal.iter().enumerate().skip(1) {
                    let d: [f32; 3] = std::array::from_fn(|t| rgb[t] - color[t] as f32 * 4.);
                    let score = 0.88 * d[0] * d[0] + d[1] * d[1] + 0.72 * d[2] * d[2];
                    if score < best {
                        best = score;
                        out[y * w + x] = i as u8;
                        error[..3].copy_from_slice(&d);
                    }
                }
            }
            for (i, d) in error.iter().enumerate() {
                let e = d / 16.;
                cur[right][i] += 7. * e;
                next[left][i] += 3. * e;
                next[j][i] += 5. * e;
                next[right][i] += e;
            }
        }
        std::mem::swap(&mut cur, &mut next);
        next.fill([0.; 4]);
    }
    out
}
fn encode(pix: &[u8], w: usize, pal: &Palette, offset: u32, headers: &mut Vec<u8>) -> Vec<u8> {
    let (mut x0, mut y0, mut x1, mut y1) = (w, w, 0, 0);
    let mut rgb = [0u32; 3];
    let mut count = 0;
    for (i, &p) in pix.iter().enumerate() {
        if p == 0 {
            continue;
        }
        let x = i % w;
        let y = i / w;
        x0 = x0.min(x);
        x1 = x1.max(x + 1);
        y0 = y0.min(y);
        y1 = y1.max(y + 1);
        count += 1;
        for j in 0..3 {
            rgb[j] += pal[p as usize][j] as u32 * 4;
        }
    }
    if count == 0 {
        x0 = w / 2;
        y0 = w / 2;
        x1 = x0 + 1;
        y1 = y0 + 1;
        count = 1
    }
    for v in [x0, y0, x1 - x0, y1 - y0] {
        headers.extend((v as u16).to_le_bytes())
    }
    let radar = (rgb[0] / count) | ((rgb[1] / count) << 8) | ((rgb[2] / count) << 16);
    for v in [3, radar, 0, offset] {
        headers.extend(v.to_le_bytes())
    }
    let mut bytes = vec![];
    for y in y0..y1 {
        let start = bytes.len();
        bytes.extend([0, 0]);
        let mut x = x0;
        while x < x1 {
            let v = pix[y * w + x];
            bytes.push(v);
            x += 1;
            if v == 0 {
                let mut n = 1;
                while n < 255 && x < x1 && pix[y * w + x] == 0 {
                    x += 1;
                    n += 1
                }
                bytes.push(n);
            }
        }
        let len = (bytes.len() - start) as u16;
        bytes[start..start + 2].copy_from_slice(&len.to_le_bytes());
    }
    bytes
}
pub(super) fn sample(raw: &[u8], w: usize, half: bool) -> Vec<[u8; 4]> {
    if !half {
        return bytemuck::cast_slice(raw).to_vec();
    }
    let mut result = Vec::with_capacity(w * w / 4);
    for y in (0..w).step_by(2) {
        for x in (0..w).step_by(2) {
            let mut rgba = [0u32; 4];
            for i in [0, 1, w, w + 1] {
                let px = &raw[(y * w + x + i) * 4..];
                let a = px[3] as u32;
                for j in 0..3 {
                    rgba[j] += px[j] as u32 * a
                }
                rgba[3] += a;
            }
            let a = rgba[3];
            result.push(std::array::from_fn(|j| {
                if j == 3 {
                    ((a + 2) / 4) as u8
                } else {
                    ((rgba[j] + a / 2) / a.max(1)) as u8
                }
            }));
        }
    }
    result
}
#[derive(Clone)]
pub(crate) struct Settings {
    pub half: bool,
    pub diffusion: u8,
    pub palette: Option<Vec<u8>>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            half: true,
            diffusion: 30,
            palette: None,
        }
    }
}

pub(crate) fn read_palette(path: &Path) -> Res<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    fs::File::open(path)
        .map_err(err)?
        .take(769)
        .read_to_end(&mut bytes)
        .map_err(err)?;
    if bytes.len() != 768 || bytes.iter().any(|&x| x > 63) {
        return Err("Expected a 768-byte 6-bit PAL".into());
    }
    Ok(bytes)
}

pub(crate) fn render(
    g: &Gpu,
    p: &Project,
    dir: &Path,
    custom: Option<Vec<u8>>,
    half: bool,
    amount: f32,
    mut tick: impl FnMut(usize, usize) -> bool,
) -> Res<bool> {
    if custom
        .as_ref()
        .is_some_and(|data| data.len() != 768 || data.iter().any(|&v| v > 63))
    {
        return Err("Expected a 768-byte 6-bit PAL".into());
    }
    let count = p.last - p.first + 1;
    let w = p.size as usize / if half { 2 } else { 1 };
    let mut headers = vec![];
    for x in [0, w, w, count] {
        headers.extend((x as u16).to_le_bytes())
    }
    let mut offset = 8 + 24 * count;
    let mut clipped = false;
    let passes = if custom.is_some() { 1 } else { 2 };
    let mut hist = vec![0u64; 1 << 18];
    let mut pal = [[0; 3]; 256];
    if let Some(data) = custom {
        bytemuck::cast_slice_mut(&mut pal).copy_from_slice(&data)
    }
    fs::create_dir(dir).map_err(err)?;
    let file = dir.join("FX.shp");
    let colors = dir.join("FX.pal");
    let result = (|| {
        let mut output = BufWriter::new(fs::File::create_new(&file).map_err(err)?);
        output.seek(SeekFrom::Start(offset as u64)).map_err(err)?;
        for pass in 0..passes {
            g.prepare(p, p.first);
            for i in 0..=p.last {
                if !tick(pass * count + i.saturating_sub(p.first), passes * count) {
                    return Err("Cancelled".into());
                }
                let raw = g.frame_checked(p, i, if i < p.first { 0 } else { p.size }, || {
                    tick(pass * count + i.saturating_sub(p.first), passes * count)
                })?;
                if i < p.first {
                    continue;
                }
                clipped |= output::border(&raw, p.size);
                let pixels = sample(&raw, p.size as usize, half);
                if pass + 1 < passes {
                    for [r, g, b, a] in pixels {
                        if a != 0 {
                            hist[((r as usize >> 2) << 12)
                                | ((g as usize >> 2) << 6)
                                | (b as usize >> 2)] += a as u64;
                        }
                    }
                } else {
                    let bytes = encode(
                        &index(
                            &pixels,
                            w,
                            &pal,
                            amount,
                            mist_opacity(
                                p.frames,
                                if p.shading.mushroom && p.shading.show_smoke {
                                    p.shading.mist_tail
                                } else {
                                    0
                                },
                                i,
                            ),
                        ),
                        w,
                        &pal,
                        offset as u32,
                        &mut headers,
                    );
                    offset += bytes.len();
                    if offset > u32::MAX as usize {
                        return Err("SHP exceeds 4 GiB".into());
                    }
                    output.write_all(&bytes).map_err(err)?;
                }
            }
            if pass + 1 < passes {
                pal = palette(&hist)
            }
        }
        output.seek(SeekFrom::Start(0)).map_err(err)?;
        output
            .write_all(&headers)
            .and_then(|_| output.flush())
            .map_err(err)?;
        fs::File::create_new(&colors)
            .and_then(|mut f| f.write_all(bytemuck::cast_slice(&pal)))
            .map_err(err)?;
        Ok(clipped)
    })();
    if result.is_err() {
        let _ = fs::remove_file(file);
        let _ = fs::remove_file(colors);
        let _ = fs::remove_dir(dir);
    }
    result
}

#[test]
fn translucent_mist_survives_dither() {
    assert_eq!(mist_opacity(91, 30, 36), 1.);
    assert_eq!(mist_opacity(91, 30, 63), 0.5);
    assert_eq!(mist_opacity(91, 30, 90), 0.);
    assert_eq!(mist_coverage(45, 30., 1.), 0.);
    assert!(mist_coverage(45, 30., 0.2) > 0.19);
    assert_eq!(mist_coverage(0, 30., 0.), 0.);
    assert_eq!(mist_coverage(255, 30., 0.2), 1.);
}
