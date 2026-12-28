// SPDX-License-Identifier: GPL-3.0-only
//! Project source alpha support into the fixed camera. This is a geometry
//! comparison against the independent GPU owner mask, never a rendered frame.
//! Sampling, HD filtering and occlusion can change the exact outline.
use super::*;

pub(super) struct Footprint {
    width: usize,
    layers: Vec<u8>,
    pub(super) projected: usize,
    pub(super) overlap: usize,
    pub(super) matched: usize,
    pub(super) in_overlap: usize,
    pub(super) changed_in_overlap: usize,
    pub(super) overlap_delta: f64,
}
impl Footprint {
    pub(super) fn new(
        clip: &Clip,
        opt: &Options,
        frame: Option<usize>,
        anchor: [f64; 2],
        zoom: f64,
        size: [u32; 2],
    ) -> Self {
        let width = size[0] as usize;
        let mut layers = vec![0u8; width * size[1] as usize];
        let [sw, sh] = clip.size;
        let [w, h] = clip.picture.map(|p| p as f64 * zoom);
        let (sx, sy) = (w / sw as f64, h / sh as f64);
        if let Some(f) = frame {
            for (i, dx) in [0., 60., -60.].into_iter().take(opt.repeats).enumerate() {
                let Some(age) = f.checked_sub(i * opt.interval) else {
                    continue;
                };
                let left = anchor[0] + dx * zoom - w / 2.;
                let top = anchor[1] - h / 2.;
                for (block, &word) in clip.frames[age].mask.iter().enumerate() {
                    let mut remaining = word;
                    while remaining != 0 {
                        let index = (block * 64) as u32 + remaining.trailing_zeros();
                        remaining &= remaining - 1;
                        let x = left + f64::from(index % sw) * sx;
                        let y = top + f64::from(index / sw) * sy;
                        let x0 = (x.floor() as usize).min(width);
                        let x1 = ((x + sx).ceil() as usize).min(width);
                        let y1 = ((y + sy).ceil() as usize).min(size[1] as usize);
                        for row in y.floor() as usize..y1 {
                            for bits in &mut layers[row * width + x0..row * width + x1] {
                                *bits |= 1 << i;
                            }
                        }
                    }
                }
            }
        }
        let projected = layers.iter().filter(|&&p| p != 0).count();
        let overlap = layers.iter().filter(|&&p| p.count_ones() > 1).count();
        Self {
            width,
            layers,
            projected,
            overlap,
            matched: 0,
            in_overlap: 0,
            changed_in_overlap: 0,
            overlap_delta: 0.,
        }
    }
    pub(super) fn observe(&mut self, x: u32, y: u32, delta: f64, changed: bool) {
        let bits = self.layers[y as usize * self.width + x as usize];
        self.matched += usize::from(bits != 0);
        if bits.count_ones() > 1 {
            self.in_overlap += 1;
            self.changed_in_overlap += usize::from(changed);
            self.overlap_delta += delta;
        }
    }
    pub(super) fn iou(&self, count: usize) -> Option<f64> {
        let union = self.projected + count - self.matched;
        (union > 0).then(|| self.matched as f64 / union as f64)
    }
    pub(super) fn report(&self, count: usize) -> Value {
        json!({"predicted_pixels":self.projected,"intersection":self.matched,
            "iou":self.iou(count),"predicted_overlap":self.overlap,
            "owned_in_predicted_overlap":self.in_overlap,
            "changed_in_predicted_overlap":self.changed_in_overlap,
            "overlap_signed_delta":(self.in_overlap>0).then(||self.overlap_delta/self.in_overlap as f64)})
    }
}
