// SPDX-License-Identifier: GPL-3.0-only
//! Separate loss of alpha coverage from quantization of the color actually
//! retained. Counting matching transparent pixels would mask large errors on
//! small sprites, so normalize on the union of visible source and export.
use super::*;

#[derive(Default)]
struct Delta {
    a: u64,
    b: u64,
    union: u64,
    joint: u64,
    alpha: u64,
    premult: u64,
    rgb: u64,
    block: u64,
    mismatched: u64,
    p95: Vec<u64>,
}

impl Delta {
    fn add(&mut self, source: &RgbaImage, actual: &RgbaImage) {
        let mut blocks = vec![0i32; (source.width() as usize).div_ceil(4)];
        if self.p95.is_empty() {
            self.p95.resize(256, 0);
        }
        for (y, (src, row)) in source.rows().zip(actual.rows()).enumerate() {
            for (x, (s, d)) in src.zip(row).enumerate() {
                let (a, b) = (u64::from(s[3]), u64::from(d[3]));
                if a == 0 && b == 0 {
                    continue;
                }
                let joint = a.min(b);
                self.a += a;
                self.b += b;
                self.union += a.max(b);
                self.joint += joint;
                self.alpha += a.abs_diff(b);
                blocks[x / 4] += a as i32 - b as i32;
                let mut err = 0;
                for c in 0..3 {
                    err += u64::from(s[c].abs_diff(d[c]));
                    self.premult += (a * u64::from(s[c])).abs_diff(b * u64::from(d[c]));
                }
                self.mismatched += u64::from(a != b || err != 0);
                self.rgb += joint * err;
                self.p95[((err + 1) / 3) as usize] += joint;
            }
            if y % 4 == 3 || y + 1 == source.height() as usize {
                self.block += blocks
                    .iter()
                    .map(|v| u64::from(v.unsigned_abs()))
                    .sum::<u64>();
                blocks.fill(0);
            }
        }
    }
    fn metrics(&self) -> Value {
        let mut total = 0;
        let p95 = self.p95.iter().position(|&w| {
            total += w;
            total * 20 >= self.joint * 19 && total > 0
        });
        let ratio = |a, b: u64| {
            if b > 0 {
                Some(a as f64 / b as f64)
            } else {
                None
            }
        };
        json!({
            "alpha_mae":self.alpha as f64/self.union.max(1) as f64,
            "block_coverage_mae":self.block as f64/self.union.max(1) as f64,
            "coverage_ratio":ratio(self.b,self.a),
            "premultiplied_rgb_mae":self.premult as f64/(3*255*self.union.max(1)) as f64,
            "palette_rgb_mae":ratio(self.rgb,3*255*self.joint),
            "palette_rgb_p95_8bit":p95,"changed_pixels":self.mismatched
        })
    }
}

#[derive(Default)]
pub(super) struct Comparison {
    total: Delta,
    pub rows: Vec<Value>,
    worst: usize,
    loss: f64,
    size: (u32, u32),
}

impl Comparison {
    /// Return the matched source for a poster if one is needed. Exact
    /// half-size resampling is the only implicit geometry conversion.
    pub fn push(&mut self, i: usize, src: RgbaImage, img: &RgbaImage) -> Res<RgbaImage> {
        self.size = src.dimensions();
        let (w, h) = img.dimensions();
        let src = if self.size == (w, h) {
            src
        } else if self.size == (2 * w, 2 * h) {
            resample(&src, w, h)
        } else {
            return Err(
                "Comparison requires equal canvases or a source twice the width and height".into(),
            );
        };
        let mut frame = Delta::default();
        frame.add(&src, img);
        let loss =
            (frame.premult as f64 / (255. * 3.) + frame.alpha as f64) / frame.union.max(1) as f64;
        if loss > self.loss {
            self.loss = loss;
            self.worst = i;
        }
        let total = &mut self.total;
        total.a += frame.a;
        total.b += frame.b;
        total.union += frame.union;
        total.joint += frame.joint;
        total.alpha += frame.alpha;
        total.premult += frame.premult;
        total.rgb += frame.rgb;
        total.block += frame.block;
        total.mismatched += frame.mismatched;
        total.p95.resize(256, 0);
        for (sum, n) in total.p95.iter_mut().zip(&frame.p95) {
            *sum += n;
        }
        self.rows.push(frame.metrics());
        Ok(src)
    }
    pub fn summary(&self) -> Value {
        let mut v = self.total.metrics();
        v["source_size"] = json!(self.size);
        v["worst_frame"] = json!(self.worst);
        v
    }
}

pub(super) fn poster(actual: &RgbaImage, src: Option<&RgbaImage>) -> RgbaImage {
    let ratio = (384.0 / actual.width().max(actual.height()) as f32).min(1.);
    let scale = |n: u32| ((n as f32 * ratio).round() as u32).max(1);
    let (w, h) = (scale(actual.width()), scale(actual.height()));
    let actual = resample(actual, w, h);
    let src = src.map(|v| resample(v, w, h));
    let checker = |x: u32, y: u32, p: [u8; 4]| {
        let gray = if (x / 10 + y / 10) % 2 == 0 { 42 } else { 61 };
        Rgba(crate::reference::source_over(
            [gray, gray, gray + 5, 255],
            p,
        ))
    };
    RgbaImage::from_fn(if src.is_some() { w * 3 + 4 } else { w }, h, |x, y| {
        let i = x / (w + 2);
        let u = x % (w + 2);
        if u >= w {
            return Rgba([12, 13, 16, 255]);
        }
        let d = actual.get_pixel(u, y).0;
        if let Some(src) = src.as_ref() {
            let s = src.get_pixel(u, y).0;
            if i == 0 {
                return checker(u, y, s);
            }
            if i == 2 {
                let color = (0..3).map(|k| s[k].abs_diff(d[k])).max().unwrap();
                return Rgba([
                    s[3].saturating_sub(d[3]),
                    color.saturating_mul(5).min(s[3]).min(d[3]),
                    d[3].saturating_sub(s[3]),
                    255,
                ]);
            }
        }
        checker(u, y, d)
    })
}
