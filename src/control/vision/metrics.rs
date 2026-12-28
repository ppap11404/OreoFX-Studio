// SPDX-License-Identifier: GPL-3.0-only
//! Appearance proxies, not estimates of three-dimensional fluid state. Raw
//! alpha, color and clipping use the original canvas. Shape and optical flow
//! operate on a bounded, premultiplied area pyramid to limit dither noise.

use super::*;
use std::f32::consts::{PI, TAU};

#[derive(Serialize, Default)]
pub(super) struct Measurement {
    pub frame: usize,
    #[serde(flatten)]
    pub stats: Stats,
    pub overexposed: f32,
    pub visible_pixels: u32,
    pub mean_alpha: f32,
    pub opaque_fraction: f32,
    pub contrast: f32,
    pub local_contrast: f32,
    pub highlight_rgb: [u8; 3],
    pub shadow_rgb: [u8; 3],
    pub fire: f32,
    pub smoke: f32,
    pub complexity: f32,
    pub branches: usize,
    pub tips: Vec<Tip>,
    pub specks: usize,
    pub ring: f32,
    pub motion: f32,
    pub flow_px: [f32; 2],
    pub tracked: usize,
    pub drift: f32,
    pub change: f32,
    pub flicker: f32,
}

#[derive(Serialize)]
pub(super) struct Tip {
    angle_deg: f32,
    radius_px: f32,
    prominence_px: f32,
}

#[derive(Clone)]
pub(super) struct Grid {
    w: usize,
    h: usize,
    // Premultiplied luminance and alpha in the displayed color space.
    cells: Vec<[f32; 2]>,
}

const SIDE: usize = 112;
const SECTORS: usize = 72;
const DISTANCES: usize = 160;

pub(super) fn measure(
    i: usize,
    img: &RgbaImage,
    threshold: u8,
    stats: Stats,
) -> (Measurement, Grid) {
    let mut m = Measurement {
        frame: i,
        stats,
        ..Default::default()
    };
    let (w, h) = (img.width() as usize, img.height() as usize);
    let side = w.max(h);
    let dim = |n: usize| {
        if side <= SIDE {
            n
        } else {
            ((n * SIDE + side / 2) / side).max(1)
        }
    };
    let (gw, gh) = (dim(w), dim(h));
    let mut grid = Grid {
        w: gw,
        h: gh,
        cells: vec![[0.; 2]; gw * gh],
    };
    let Some([cx, cy]) = stats.center else {
        return (m, grid);
    };

    let mut total = 0.;
    let mut y_sum = 0.;
    let mut y_squared = 0.;
    let mut fire = 0.;
    let mut smoke = 0.;
    let mut near_white = 0.;
    let mut opaque = 0u32;
    let mut histogram = [[0u64; 4]; 64];
    let x_index = (0..w).map(|x| x * gw / w).collect::<Vec<_>>();
    let mut counts = vec![0u32; gw * gh];
    for (y, row) in img.rows().enumerate() {
        let line = y * gh / h * gw;
        for (x, px) in row.enumerate() {
            let k = line + x_index[x];
            counts[k] += 1;
            let [r, g, b, a] = px.0;
            if a < threshold {
                continue;
            }
            m.visible_pixels += 1;
            opaque += u32::from(a == 255);
            let intensity = (54 * r as u32 + 183 * g as u32 + 19 * b as u32 + 128) / 256;
            let weight = u64::from(a);
            let hist = &mut histogram[(intensity / 4) as usize];
            hist[3] += weight;
            for c in 0..3 {
                hist[c] += weight * u64::from(px[c]);
            }
            let lum = intensity as f32 / 255.;
            let alpha = a as f32 / 255.;
            grid.cells[k][0] += lum * alpha;
            grid.cells[k][1] += alpha;
            let w = f64::from(alpha);
            total += w;
            if a >= 64 && r.min(g).min(b) >= 245 {
                near_white += w;
            }
            y_sum += f64::from(lum) * w;
            y_squared += f64::from(lum * lum) * w;
            // A warm, luminous pixel can contribute to the fire estimate.
            // Uncolored light (electric flashes) intentionally stays unclassified.
            let red_bias = ((r as f32 - b as f32) / 96.).clamp(0., 1.);
            let energy = ((lum - 0.16) / 0.38).clamp(0., 1.);
            let hot = red_bias * energy * ((r as f32 - g as f32 + 45.) / 45.).clamp(0., 1.);
            fire += f64::from(hot) * w;
            let chroma = (r.max(g).max(b) - r.min(g).min(b)) as f32;
            let neutral = (1.12 - chroma / 125.).clamp(0., 1.);
            smoke += f64::from((1. - hot) * neutral * ((0.98 - lum) / 0.25).clamp(0., 1.)) * w;
        }
    }
    for (cell, n) in grid.cells.iter_mut().zip(counts) {
        let scale = 1. / n.max(1) as f32;
        cell[0] *= scale;
        cell[1] *= scale;
    }
    let mass = histogram.iter().map(|v| v[3]).sum::<u64>();
    let quantile = |reverse: bool| -> [u8; 3] {
        let mut sum = [0f64; 3];
        let target = mass.div_ceil(8).max(1);
        let mut kept = 0;
        for k in 0..64 {
            let cell = histogram[if reverse { 63 - k } else { k }];
            if cell[3] == 0 {
                continue;
            }
            let take = cell[3].min(target - kept);
            for c in 0..3 {
                sum[c] += cell[c] as f64 * take as f64 / cell[3] as f64;
            }
            kept += take;
            if kept == target {
                break;
            }
        }
        sum.map(|v| (v / kept.max(1) as f64).round() as u8)
    };
    m.shadow_rgb = quantile(false);
    m.highlight_rgb = quantile(true);
    m.mean_alpha = (total / f64::from(m.visible_pixels)) as f32;
    m.opaque_fraction = opaque as f32 / m.visible_pixels as f32;
    m.overexposed = (near_white / total) as f32;
    m.fire = (fire / total) as f32;
    m.smoke = (smoke / total) as f32;
    m.contrast = (y_squared / total - (y_sum / total).powi(2)).max(0.).sqrt() as f32;
    let x = cx * gw as f32 / w as f32;
    let y = cy * gh as f32 / h as f32;
    grid.shape([x, y], side as f32 / gw.max(gh) as f32, &mut m);
    (m, grid)
}

impl Grid {
    fn shape(&self, [cx, cy]: [f32; 2], scale: f32, m: &mut Measurement) {
        let (w, h) = (self.w, self.h);
        let mut smooth = vec![0f32; self.cells.len()];
        let (mut gradient, mut mass, mut peak) = (0., 0., 0f32);
        for y in 0..h {
            for x in 0..w {
                let j = y * w + x;
                let [lum, alpha] = self.cells[j];
                let mut sum = 0.;
                for yy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                    for xx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                        sum += self.cells[yy * w + xx][1]
                            * if xx == x { 2. } else { 1. }
                            * if yy == y { 2. } else { 1. };
                    }
                }
                smooth[j] = sum / 16.;
                peak = peak.max(smooth[j]);
                if alpha < 0.04 {
                    continue;
                }
                for k in [if x > 0 { j - 1 } else { j }, if y > 0 { j - w } else { j }] {
                    if k == j {
                        continue;
                    }
                    let [other, a] = self.cells[k];
                    if a >= 0.04 {
                        let weight = alpha.min(a);
                        gradient += weight * (lum / alpha - other / a).abs();
                        mass += weight;
                    }
                }
            }
        }
        if peak <= 0. {
            return;
        }
        m.local_contrast = gradient / mass.max(0.001);
        let cut = peak * 0.23;
        let mut area = 0;
        let mut signs = vec![0u8; w * h];
        let mut boundary = 0usize;
        let mut radial = vec![[0f32; DISTANCES]; SECTORS];
        let mut outer_mass = 0.;
        let mut inner_mass = 0.;
        let mut inner_cells = 0;
        let mut distance_sum = 0.;
        for y in 0..h {
            for x in 0..w {
                let j = y * w + x;
                if smooth[j] < cut {
                    continue;
                }
                signs[j] = 1;
                area += 1;
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                let distance = dx.hypot(dy);
                let angle = dx.atan2(-dy).rem_euclid(TAU);
                let sector = (angle * SECTORS as f32 / TAU) as usize % SECTORS;
                radial[sector][(distance as usize).min(DISTANCES - 1)] += smooth[j];
                outer_mass += smooth[j];
                distance_sum += distance * smooth[j];
            }
        }
        let mean_radius = distance_sum / outer_mass.max(1e-6);
        for y in 0..h {
            for x in 0..w {
                let j = y * w + x;
                let d = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy);
                if d <= mean_radius * 0.38 {
                    inner_mass += smooth[j];
                    inner_cells += 1;
                }
                if signs[j] == 0 {
                    continue;
                }
                boundary += usize::from(x == 0 || signs[j - 1] == 0)
                    + usize::from(y == 0 || signs[j - w] == 0)
                    + usize::from(x + 1 == w || signs[j + 1] == 0)
                    + usize::from(y + 1 == h || signs[j + w] == 0);
            }
        }
        // Correct the grid's average Manhattan perimeter for edge orientation.
        let perimeter = boundary as f32 * PI / 4.;
        m.complexity = (perimeter / (4. * PI * area.max(1) as f32).sqrt()).max(1.);
        let mut radii = [0f32; SECTORS];
        let mut occupied = 0;
        for (dir, hist) in radial.iter().enumerate() {
            let total = hist.iter().sum::<f32>();
            if total < peak * 0.25 {
                continue;
            }
            occupied += 1;
            let mut tail = total * 0.04;
            for (r, mass) in hist.iter().enumerate().rev() {
                tail -= mass;
                if tail <= 0. {
                    radii[dir] = r as f32 + 0.5;
                    break;
                }
            }
        }
        if inner_cells > 0 && mean_radius > 3. {
            let hole = (1. - inner_mass / (inner_cells as f32 * peak)).clamp(0., 1.);
            let mean = radii.iter().sum::<f32>() / SECTORS as f32;
            let spread = (radii.iter().map(|r| (r - mean).powi(2)).sum::<f32>() / SECTORS as f32)
                .sqrt()
                / mean.max(1.);
            m.ring = hole * occupied as f32 / SECTORS as f32 * (1. - spread).clamp(0., 1.);
        }
        // Count detached, small and bright components. An alpha threshold
        // proportional to each frame's peak keeps the signal useful on fades.
        let mut queue = Vec::new();
        for i in 0..signs.len() {
            if signs[i] == 0 {
                continue;
            }
            signs[i] = 0;
            let mut n = 0;
            let mut bright = 0f32;
            queue.push(i);
            while let Some(j) = queue.pop() {
                n += 1;
                bright = bright.max(self.cells[j][0]);
                let x = j % w;
                let y = j / w;
                for yy in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                    for xx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                        let k = yy * w + xx;
                        if signs[k] != 0 {
                            signs[k] = 0;
                            queue.push(k);
                        }
                    }
                }
            }
            if n <= (area / 60).clamp(3, 18) && bright > 0.28 * peak {
                m.specks += 1;
            }
        }
        if area < 32 || mean_radius < 3. {
            return;
        }
        let raw = radii;
        for (j, v) in radii.iter_mut().enumerate() {
            *v = (2. * raw[j] + raw[(j + 1) % SECTORS] + raw[(j + SECTORS - 1) % SECTORS]) * 0.25;
        }
        let mut peaks = Vec::new();
        for j in 0..SECTORS {
            let d = |k: usize| radii[k % SECTORS];
            let r = d(j);
            if r <= d(j + 1) || r < d(j + SECTORS - 1) {
                continue;
            }
            let left = (1..=5).map(|k| d(j + SECTORS - k)).fold(r, f32::min);
            let right = (1..=5).map(|k| d(j + k)).fold(r, f32::min);
            let prominence = r - left.max(right);
            if r >= mean_radius * 1.08 && prominence >= (mean_radius * 0.20).max(1.8) {
                peaks.push((j, r, prominence));
            }
        }
        peaks.sort_by(|a, b| b.2.total_cmp(&a.2));
        let mut picked = Vec::new();
        for (j, r, prominence) in peaks {
            if picked.iter().copied().any(|k: usize| {
                let gap = k.abs_diff(j);
                gap.min(SECTORS - gap) < 4
            }) {
                continue;
            }
            picked.push(j);
            m.tips.push(Tip {
                angle_deg: (j as f32 + 0.5) * 360. / SECTORS as f32,
                radius_px: r * scale,
                prominence_px: prominence * scale,
            });
        }
        m.branches = m.tips.len();
    }

    // Perceptual temporal change. Ignore hidden RGB; normalize by foreground
    // support rather than the empty border that usually dominates an FX frame.
    pub fn distance(&self, b: &Self) -> f32 {
        let (mut d, mut gain) = (0., 0.);
        for (x, y) in self.cells.iter().zip(&b.cells) {
            d += 0.65 * (x[0] - y[0]).abs() + 0.35 * (x[1] - y[1]).abs();
            gain += x[1].max(y[1]);
        }
        d / gain.max(1.)
    }

    pub fn track(&self, next: &Self, step: usize, m: &mut Measurement) {
        m.change = self.distance(next);
        if self.w < 9 || self.h < 9 {
            return;
        }
        let mut vectors = Vec::<(f32, f32)>::new();
        let stride = (self.w.max(self.h) / 13).clamp(3, 9);
        for y in (3..self.h - 3).step_by(stride) {
            for x in (3..self.w - 3).step_by(stride) {
                let mut dark = 2f32;
                let mut bright = 0f32;
                let mut alpha = 0f32;
                for j in y - 2..=y + 2 {
                    for i in x - 2..=x + 2 {
                        let [l, a] = self.cells[j * self.w + i];
                        dark = dark.min(l + a * 0.5);
                        bright = bright.max(l + a * 0.5);
                        alpha = alpha.max(a);
                    }
                }
                if bright - dark < 0.055 || alpha < 0.10 {
                    continue;
                }
                let (xx, yy, cost) = self.match_block(next, x, y);
                if cost > 0.18 {
                    continue;
                }
                let (bx, by, _) = next.match_block(self, xx, yy);
                if bx.abs_diff(x) + by.abs_diff(y) > 2 {
                    continue;
                }
                vectors.push((xx as f32 - x as f32, yy as f32 - y as f32));
            }
        }
        m.tracked = vectors.len();
        if vectors.is_empty() {
            return;
        }
        // Winsorize extreme vectors without suppressing divergent expansion.
        vectors.sort_by(|a, b| a.0.hypot(a.1).total_cmp(&b.0.hypot(b.1)));
        let lim = vectors[(vectors.len() - 1) * 9 / 10];
        let max = lim.0.hypot(lim.1);
        for (x, y) in &vectors {
            let weight = (max / x.hypot(*y).max(1.)).min(1.);
            m.motion += x.hypot(*y) * weight;
            m.flow_px[0] += x * weight;
            m.flow_px[1] += y * weight;
        }
        let divisor = vectors.len() as f32 * self.w.max(self.h) as f32 * step as f32;
        m.motion /= divisor;
        // Flow is returned in canvas fractions until converted by Scan.
        m.flow_px = m.flow_px.map(|v| v / divisor);
    }

    /// Robust sparse block flow with forward/backward consistency. The search
    /// has bounded cost even for full-resolution or ultrawide reference clips.
    fn match_block(&self, b: &Self, x: usize, y: usize) -> (usize, usize, f32) {
        let (w, h) = (self.w, self.h);
        let mut best = (x, y, f32::INFINITY);
        for v in y.saturating_sub(5).max(2)..=(y + 5).min(h - 3) {
            for u in x.saturating_sub(5).max(2)..=(x + 5).min(w - 3) {
                let mut cost = 0.0008 * (x.abs_diff(u) + y.abs_diff(v)) as f32;
                for k in 0..5 {
                    let a0 = (y + k - 2) * w + x - 2;
                    let b0 = (v + k - 2) * w + u - 2;
                    for j in 0..5 {
                        let a = self.cells[a0 + j];
                        let p = b.cells[b0 + j];
                        cost += (a[0] - p[0]).abs() + 0.45 * (a[1] - p[1]).abs();
                    }
                    if cost > best.2 {
                        break;
                    }
                }
                if cost < best.2 {
                    best = (u, v, cost);
                }
            }
        }
        best.2 /= 25.;
        best
    }
}
