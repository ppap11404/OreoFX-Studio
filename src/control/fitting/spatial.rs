// SPDX-License-Identifier: GPL-3.0-only
//! Bounded extra measurements taken while the reference decoder has the frame.
//! These are visual cues, never a reconstruction of hidden geometry or lighting.
use super::source::{Features, Source};
use crate::reference::Stats;
use image::RgbaImage;
use std::f32::consts::TAU;

#[derive(Default, Clone, Copy)]
pub(super) struct Color {
    weight: f32,
    sum: [f32; 3],
}
impl Color {
    pub fn add(&mut self, rgb: [u8; 3], w: f32) {
        self.weight += w;
        for (value, c) in self.sum.iter_mut().zip(rgb) {
            *value += c as f32 * w;
        }
    }
    pub fn rgb(&self) -> Option<[u8; 3]> {
        (self.weight > 0.001).then(|| self.sum.map(|v| (v / self.weight).round() as u8))
    }
}

#[derive(Default)]
pub(super) struct Spatial {
    pub fire: Color,
    pub smoke: Color,
    // Unit direction towards the lighter part of a neutral volume, Y up.
    direction: [f32; 2],
    evidence: f32,
    pub ring: f32,
    pub thickness: f32,
    pub outer_ring: f32,
    pub fragments: usize,
}

#[derive(Default)]
struct Plane {
    mass: f64,
    x: f64,
    y: f64,
    l: f64,
    xx: f64,
    xy: f64,
    yy: f64,
    xl: f64,
    yl: f64,
    ll: f64,
}
impl Plane {
    fn push(&mut self, dx: f32, dy: f32, lum: f32, weight: f32) {
        let (x, y, l, w) = (dx as f64, dy as f64, lum as f64, weight as f64);
        self.mass += w;
        self.x += w * x;
        self.y += w * y;
        self.l += w * l;
        self.xx += w * x * x;
        self.yy += w * y * y;
        self.xy += w * x * y;
        self.xl += w * x * l;
        self.yl += w * y * l;
        self.ll += w * l * l;
    }
    // Fit an intercept and two brightness slopes to neutral, non-emissive
    // pixels. A one-pixel streak or a flat silhouette gives no direction.
    fn finish(self, result: &mut Spatial) {
        let n = self.mass;
        if n < 30. {
            return;
        }
        let xx = self.xx - self.x * self.x / n;
        let yy = self.yy - self.y * self.y / n;
        let xy = self.xy - self.x * self.y / n;
        let xl = self.xl - self.x * self.l / n;
        let yl = self.yl - self.y * self.l / n;
        let ll = self.ll - self.l * self.l / n;
        let det = xx * yy - xy * xy;
        if det < n * n * 0.00005 || ll < n * 0.00018 {
            return;
        }
        let bx = (xl * yy - yl * xy) / det;
        let by = (yl * xx - xl * xy) / det;
        let len = bx.hypot(by);
        if len < 0.01 {
            return;
        }
        let explained = ((xl * bx + yl * by) / ll).clamp(0., 1.);
        result.direction = [(bx / len) as f32, (by / len) as f32];
        result.evidence =
            (explained.sqrt() * (len / 0.12).min(1.) * (n / 300.).min(1.).sqrt()) as f32;
    }
}

const BINS: usize = 36;
const SPOKES: usize = 24;
struct Annulus {
    sum: [f32; BINS],
    pixels: [u32; BINS],
    sectors: [u32; BINS],
}
impl Annulus {
    fn new() -> Self {
        Self {
            sum: [0.; BINS],
            pixels: [0; BINS],
            sectors: [0; BINS],
        }
    }
    fn push(&mut self, x: f32, y: f32, a: f32) {
        let i = (x.hypot(y) * 30.) as usize;
        if i >= BINS {
            return;
        }
        self.sum[i] += a;
        self.pixels[i] += 1;
        if a > 0.035 {
            let k = (x.atan2(y).rem_euclid(TAU) / TAU * SPOKES as f32) as usize % SPOKES;
            self.sectors[i] |= 1 << k;
        }
    }
    fn finish(self, out: &mut Spatial) {
        let mean = |i: usize| self.sum[i] / self.pixels[i].max(1) as f32;
        let v: [f32; BINS] = std::array::from_fn(|i| {
            (mean(i.saturating_sub(1)) + 2. * mean(i) + mean((i + 1).min(BINS - 1))) * 0.25
        });
        let i = (14..33).max_by(|&i, &j| v[i].total_cmp(&v[j])).unwrap();
        let peak = v[i];
        if peak < 0.04 {
            return;
        }
        let inner = self.sum[..i / 2].iter().sum::<f32>()
            / self.pixels[..i / 2].iter().sum::<u32>().max(1) as f32;
        let coverage = (self.sectors[i - 1] | self.sectors[i] | self.sectors[i + 1]).count_ones()
            as f32
            / SPOKES as f32;
        let lo = (0..i)
            .rev()
            .find(|&k| v[k] < peak * 0.5)
            .map_or(0, |k| k + 1);
        let hi = (i + 1..BINS).find(|&k| v[k] < peak * 0.5).unwrap_or(BINS);
        out.thickness = (hi - lo) as f32 / i as f32;
        out.ring = (1. - inner / peak).clamp(0., 1.)
            * coverage.powi(2)
            * (1.15 - out.thickness * 0.7).clamp(0., 1.);
    }
}

pub(super) fn measure(f: Features, threshold: u8, stats: Stats, img: &RgbaImage) -> Spatial {
    let mut out = Spatial::default();
    if !f.colors && !f.shape {
        return out;
    }
    let Some([left, top, w, h]) = stats.bounds else {
        return out;
    };
    let side = w.max(h);
    let step = side.div_ceil(192).max(1) as usize;
    let mut fit = Plane::default();
    let mut annulus = Annulus::new();
    let can_ring = f.shape && w.min(h) >= 14;
    for y in (top..top + h).step_by(step) {
        let dy = h as f32 - 1. - 2. * (y - top) as f32;
        for x in (left..left + w).step_by(step) {
            let [r, g, b, a] = img.get_pixel(x, y).0;
            let dx = 2. * (x - left) as f32 + 1. - w as f32;
            let alpha = if a < threshold { 0. } else { a as f32 / 255. };
            if can_ring {
                annulus.push(dx / w as f32, dy / h as f32, alpha);
            }
            if !f.colors || alpha < 0.02 {
                continue;
            }
            let rgb = [r, g, b];
            let lum = (r as f32 * 0.2126 + g as f32 * 0.7152 + b as f32 * 0.0722) / 255.;
            let neutral = (1. - (r.max(g).max(b) - r.min(g).min(b)) as f32 / 128.).clamp(0., 1.);
            let cold = neutral * ((0.97 - lum) * 5.).clamp(0., 1.) * alpha;
            if f.material {
                let hot = ((r as f32 - b as f32) / 105.).clamp(0., 1.)
                    * ((lum - 0.12) * 3.).clamp(0., 1.)
                    * ((r as f32 - g as f32 + 30.) / 30.).clamp(0., 1.);
                out.fire.add(rgb, alpha * hot);
                out.smoke.add(rgb, cold);
            }
            if cold > 0.025 {
                fit.push(dx / side as f32, dy / side as f32, lum, cold);
            }
        }
    }
    if can_ring {
        annulus.finish(&mut out);
        if w >= 40 && h >= 22 {
            out.outer_ring = outer_ring(img, [left, top, w, h], threshold);
        }
        if f.colors {
            out.fragments = fragments(img, [left, top, w, h], threshold);
        }
    }
    if f.colors {
        fit.finish(&mut out);
    }
    out
}

// A blast often fills the center of the ring. Test an ellipse projected
// through the ground plane, requiring a local maximum across many directions
// on both sides. A solid cloud or a single long ray is insufficient.
fn outer_ring(img: &RgbaImage, [x, y, w, h]: [u32; 4], threshold: u8) -> f32 {
    const N: usize = 40;
    let dirs: [(f32, f32); N] =
        std::array::from_fn(|i| ((i as f32 + 0.5) * TAU / N as f32).sin_cos());
    let cx = x as f32 + 0.5 * (w - 1) as f32;
    let mut best = 0f32;
    for center in [0.50, 0.56, 0.60, 0.64, 0.68] {
        let cy = y as f32 + center * h as f32;
        for ratio in [0.42, 0.50, 0.60, 0.72] {
            for j in 0..=10 {
                let radius = w as f32 * (0.31 + j as f32 * 0.018);
                let mut half = [0.; 2];
                for (i, (dx, dy)) in dirs.iter().enumerate() {
                    let sample = |d: f32| {
                        let x = (cx + dx * radius * d).round() as i32;
                        let y = (cy + dy * radius * ratio * d).round() as i32;
                        if x < 0 || y < 0 {
                            return 0.;
                        }
                        img.get_pixel_checked(x as u32, y as u32).map_or(0., |p| {
                            if p[3] < threshold {
                                0.
                            } else {
                                p[3] as f32 / 255.
                            }
                        })
                    };
                    let rim = (sample(0.96) + sample(1.) + sample(1.04)) / 3.;
                    if rim <= 0.025 {
                        continue;
                    }
                    let surround = sample(0.8).max(sample(1.19));
                    half[i / (N / 2)] +=
                        ((rim - surround) / (0.035 + rim)).max(0.) * (rim / 0.15).min(1.);
                }
                let support = (half[0] * half[1]).sqrt() * 2. / N as f32;
                best = best.max(support);
            }
        }
    }
    ((best - 0.13) / 0.24).clamp(0., 1.)
}

// Small, bright components disappear in the 112px silhouette pyramid.
// A separate max-luminance grid preserves compact sparks on a dark plume.
fn fragments(img: &RgbaImage, [x, y, w, h]: [u32; 4], threshold: u8) -> usize {
    let step = w.max(h).div_ceil(320);
    let (cols, rows) = (w.div_ceil(step) as usize, h.div_ceil(step) as usize);
    let mut strength = vec![0u8; cols * rows];
    let mut partial = false;
    let stride = (step / 2).max(1) as usize;
    for j in (0..h).step_by(stride) {
        for i in (0..w).step_by(stride) {
            let [r, g, b, a] = img.get_pixel(x + i, y + j).0;
            if a < threshold.max(60) {
                continue;
            }
            partial |= a < 255;
            let v = (77 * u32::from(r) + 148 * u32::from(g) + 31 * u32::from(b)) * u32::from(a)
                / (255 * 256);
            if v < 61 {
                continue;
            }
            let k = (j / step) as usize * cols + (i / step) as usize;
            strength[k] = strength[k].max(v as u8);
        }
    }
    if !partial {
        return 0;
    } // Avoid counting binary SHP transparency as sparks.
    let mut count = 0;
    let mut stack = vec![];
    for k in 0..strength.len() {
        if strength[k] == 0 {
            continue;
        }
        let mut peak = std::mem::take(&mut strength[k]);
        let mut n = 0;
        stack.push(k);
        while let Some(j) = stack.pop() {
            n += 1;
            let x = j % cols;
            let y = j / cols;
            for b in y.saturating_sub(1)..=(y + 1).min(rows - 1) {
                for a in x.saturating_sub(1)..=(x + 1).min(cols - 1) {
                    let at = b * cols + a;
                    let v = std::mem::take(&mut strength[at]);
                    if v > 0 {
                        peak = peak.max(v);
                        stack.push(at);
                    }
                }
            }
        }
        if n <= 24 && peak >= 97 {
            count += 1;
        }
    }
    count.min(1000)
}

pub(super) struct Light {
    pub angle: Option<f32>,
    pub confidence: f32,
    pub observations: usize,
}
impl Light {
    pub fn from(source: &Source) -> Self {
        let mut sum = [0.; 2];
        let mut weight = 0.;
        let mut observations = 0;
        let mut total = 0.;
        for row in &source.rows {
            let s = &row.spatial;
            if s.evidence <= 0. {
                continue;
            }
            let support = if source.has.timing || source.has.bounds {
                row.coverage.sqrt()
            } else {
                1.
            };
            let w = support * s.evidence;
            sum[0] += w * s.direction[0];
            sum[1] += w * s.direction[1];
            weight += w;
            total += support;
            observations += 1;
        }
        let resultant = f32::hypot(sum[0], sum[1]);
        let angle = (resultant > 0.001).then(|| sum[0].atan2(sum[1]).to_degrees());
        let mut confidence = if weight > 0. {
            (resultant / weight) * (weight / total).sqrt()
        } else {
            0.
        };
        // A low-facing gradient cannot be explained by the studio's raised sun.
        if sum[1] < 0. {
            confidence *= 0.25;
        }
        confidence *= 0.72 + 0.28 * (observations as f32 / 5.).min(1.);
        Self {
            angle,
            confidence: confidence.min(0.83),
            observations,
        }
    }
    pub fn sun(&self, elevation: f32) -> Option<f32> {
        let angle = self.angle?;
        if self.confidence < 0.24 || angle.abs() > 85. {
            return None;
        }
        // fluid::render_words rotates the sun with yaw. On screen, horizontal
        // projection is .72*sin(azimuth) and vertical projection depends on the
        // camera elevation. Prefer the front hemisphere when two angles fit.
        let (el, ce) = elevation.to_radians().sin_cos();
        let error = |a: i32| {
            let (s, c) = (a as f32).to_radians().sin_cos();
            let observed = (0.72 * s).atan2(0.694 * ce - 0.72 * el * c).to_degrees();
            (observed - angle).abs() + 0.002 * (a.abs() as f32)
        };
        (-90..=90)
            .min_by(|&a, &b| error(a).total_cmp(&error(b)))
            .map(|i| i as f32)
    }
}
