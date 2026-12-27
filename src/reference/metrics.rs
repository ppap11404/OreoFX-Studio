// SPDX-License-Identifier: GPL-3.0-only
use image::RgbaImage;
use serde::Serialize;

/// All measurements use the unscaled source. Coordinates are continuous in
/// canvas pixels, so a single pixel at (0,0) has centroid (0.5,0.5).
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Stats {
    pub bounds: Option<[u32; 4]>,
    pub center: Option<[f32; 2]>,
    pub radius: f32,
    pub coverage: f32,
    pub brightness: f32,
    pub mean_rgb: [u8; 3],
    pub peak_alpha: u8,
    pub clipped: bool,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Sample {
    pub index: usize,
    pub source_number: u32,
    pub duration_ms: f64,
    #[serde(flatten)]
    pub stats: Stats,
}

// Luma histogram with alpha-weighted RGB sums. Splitting bins at quantile
// boundaries keeps gradients meaningful for nearly flat colors and SHPs.
#[derive(Clone)]
pub(super) struct Colors([[u64; 4]; 256]);
impl Default for Colors {
    fn default() -> Self {
        Self([[0; 4]; 256])
    }
}
impl Colors {
    pub fn gradient(&self) -> [[u8; 3]; 5] {
        let total: u64 = self.0.iter().map(|v| v[3]).sum();
        // Measure each bin in hundredths of its weight so even an isolated
        // low-alpha pixel yields a valid dark and light swatch.
        let stops = [0, 8, 32, 68, 92, 100].map(|n| n * total);
        std::array::from_fn(|i| {
            let mut start = 0;
            let mut channels = [0f64; 3];
            let mut weight = 0;
            for cell in &self.0 {
                let next = start + cell[3] * 100;
                let take = next.min(stops[i + 1]).saturating_sub(start.max(stops[i]));
                if take > 0 {
                    for c in 0..3 {
                        channels[c] += cell[c] as f64 * take as f64 / cell[3] as f64;
                    }
                    weight += take;
                }
                start = next;
            }
            channels.map(|s| (s / weight.max(1) as f64).round() as u8)
        })
    }
}

fn luma(r: u64, g: u64, b: u64) -> u64 {
    // Rec. 709 coefficients applied to the displayed (sRGB) color.
    (54 * r + 183 * g + 19 * b + 128) / 256
}

impl Stats {
    pub(super) fn measure(img: &RgbaImage, threshold: u8, colors: Option<&mut Colors>) -> Self {
        Self::scan(
            img.width(),
            img.height(),
            img.pixels().map(|p| p.0),
            threshold,
            false,
            colors,
        )
    }
    pub fn rgba(img: &RgbaImage, threshold: u8) -> Self {
        Self::measure(img, threshold, None)
    }
    pub fn preview(img: &eframe::egui::ColorImage) -> Self {
        Self::scan(
            img.size[0] as u32,
            img.size[1] as u32,
            img.pixels.iter().map(|p| p.to_array()),
            4,
            true,
            None,
        )
    }
    fn scan(
        w: u32,
        h: u32,
        pixels: impl Iterator<Item = [u8; 4]>,
        threshold: u8,
        premultiplied: bool,
        mut colors: Option<&mut Colors>,
    ) -> Self {
        let mut min = [w, h];
        let mut max = [0; 2];
        let mut rgb = [0_u64; 3];
        let mut moment = [0_u64; 2];
        let mut weight = 0_u64;
        let mut peak = 0;
        for (i, p) in pixels.enumerate() {
            let alpha = p[3];
            peak = peak.max(alpha);
            if alpha < threshold.max(1) {
                continue;
            }
            let x = i as u32 % w;
            let y = i as u32 / w;
            min[0] = min[0].min(x);
            min[1] = min[1].min(y);
            max[0] = max[0].max(x + 1);
            max[1] = max[1].max(y + 1);
            let a = u64::from(alpha);
            weight += a;
            moment[0] += u64::from(x) * a;
            moment[1] += u64::from(y) * a;
            let [r, g, b, _] = p.map(u64::from);
            let k = if premultiplied { 255 } else { a };
            rgb[0] += r * k;
            rgb[1] += g * k;
            rgb[2] += b * k;
            if let Some(palette) = colors.as_deref_mut() {
                let bin = &mut palette.0[luma(r, g, b) as usize];
                bin[0] += r * a;
                bin[1] += g * a;
                bin[2] += b * a;
                bin[3] += a;
            }
        }
        if weight == 0 {
            return Self {
                peak_alpha: peak,
                ..Self::default()
            };
        }
        let width = max[0] - min[0];
        let height = max[1] - min[1];
        let normal = weight as f64 * 255.;
        Self {
            bounds: Some([min[0], min[1], width, height]),
            center: Some(moment.map(|m| (m as f64 / weight as f64 + 0.5) as f32)),
            radius: width.max(height) as f32 * 0.5,
            coverage: (weight as f64 / (f64::from(w) * f64::from(h) * 255.)) as f32,
            brightness: (luma(rgb[0], rgb[1], rgb[2]) as f64 / normal).min(1.) as f32,
            mean_rgb: rgb.map(|v| ((v + weight / 2) / weight).min(255) as u8),
            peak_alpha: peak,
            clipped: min[0] == 0 || min[1] == 0 || max[0] == w || max[1] == h,
        }
    }
    /// Preserve aspect ratio with padding around non-square reference clips.
    pub fn square(mut self, [w, h]: [u32; 2]) -> Self {
        let side = w.max(h).max(1) as f32;
        self.center = self.center.map(|[x, y]| {
            [
                (x - w as f32 * 0.5) / side + 0.5,
                (y - h as f32 * 0.5) / side + 0.5,
            ]
        });
        self.radius /= side;
        self.coverage *= w as f32 * h as f32 / (side * side);
        self
    }
}
