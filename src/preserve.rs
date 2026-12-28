// SPDX-License-Identifier: GPL-3.0-only
//! A non-destructive hold stores one immutable, editable-resolution reference
//! scene. Rectangles use final image coordinates, after shutter and graph.
//! There are no external assets, nested snapshots or recursive masks.
use crate::project::Project;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    #[default]
    Pixels,
    Alpha,
    Color,
    Fire,
    Smoke,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Region {
    pub first: usize,
    pub last: usize,
    pub rect: [f32; 4],
    pub feather: f32,
    pub channel: Channel,
}
impl Default for Region {
    fn default() -> Self {
        Self {
            first: 0,
            last: 0,
            rect: [0., 0., 1., 1.],
            feather: 0.,
            channel: Channel::Pixels,
        }
    }
}
impl Region {
    pub fn valid(&self, len: usize) -> bool {
        let [x, y, w, h] = self.rect;
        self.first <= self.last
            && self.last < len
            && x >= 0.
            && y >= 0.
            && w > 0.
            && h > 0.
            && x + w <= 1.000001
            && y + h <= 1.000001
            && (0.0..=0.5).contains(&self.feather)
    }
    pub fn at(&self, t: usize) -> bool {
        (self.first..=self.last).contains(&t)
    }
    pub fn full(&self) -> bool {
        self.rect == [0., 0., 1., 1.] && self.feather == 0. && self.channel == Channel::Pixels
    }
    pub fn weight(&self, u: f32, v: f32) -> f32 {
        let [x, y, w, h] = self.rect;
        let d = (u - x).min(v - y).min(x + w - u).min(y + h - v);
        if d >= 0. {
            1.
        } else if self.feather > 0. {
            let a = (1. + d / self.feather).max(0.);
            a * a * (3. - 2. * a)
        } else {
            0.
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hold {
    pub baseline: Arc<Project>,
    pub regions: Vec<Region>,
}
impl Hold {
    pub fn valid(&self, len: usize) -> bool {
        self.baseline.stack.hold.is_none()
            && self.baseline.valid()
            && (1..=32).contains(&self.regions.len())
            && self
                .regions
                .iter()
                .all(|r| r.valid(len.min(self.baseline.frames)))
    }
    pub fn any(&self, t: usize) -> bool {
        self.regions.iter().any(|v| v.at(t))
    }
    pub fn full(&self, t: usize) -> bool {
        self.regions.iter().any(|v| v.at(t) && v.full())
    }
    pub fn combine(&self, t: usize, w: u32, old: &[u8], new: &mut [u8]) {
        let hot = |c: &[u8]| {
            let warm = c[0] as f32 - c[2] as f32;
            let white = c[0].min(c[1]).min(c[2]) as f32;
            ((warm - 12.) / 48.).max((white - 197.) / 50.).clamp(0., 1.)
                * (c[3] as f32 / 20.).min(1.)
        };
        let n = w as usize;
        for r in self.regions.iter().filter(|v| v.at(t)) {
            for (i, (a, b)) in old.chunks_exact(4).zip(new.chunks_exact_mut(4)).enumerate() {
                let mut k = r.weight(
                    ((i % n) as f32 + 0.5) / w as f32,
                    ((i / n) as f32 + 0.5) / w as f32,
                );
                if k <= 0. {
                    continue;
                }
                match r.channel {
                    Channel::Alpha => {
                        // Preserve the original colour only when a newly transparent
                        // texel would otherwise produce black fringes.
                        if b[3] == 0 {
                            b[..3].copy_from_slice(&a[..3]);
                        }
                        b[3] = (b[3] as f32 * (1. - k) + a[3] as f32 * k).round() as u8;
                        if b[3] == 0 {
                            b.fill(0);
                        }
                        continue;
                    }
                    Channel::Color => {
                        if b[3] > 0 && a[3] > 0 {
                            for j in 0..3 {
                                b[j] = (b[j] as f32 * (1. - k) + a[j] as f32 * k).round() as u8;
                            }
                        }
                        continue;
                    }
                    Channel::Fire => k *= hot(a).max(hot(b)),
                    Channel::Smoke => k *= 1. - hot(a).max(hot(b)),
                    Channel::Pixels => {}
                }
                if k >= 1. {
                    b.copy_from_slice(a);
                    continue;
                }
                if k <= 0. {
                    continue;
                }
                let wa = a[3] as f32 * k;
                let wb = b[3] as f32 * (1. - k);
                let alpha = wa + wb;
                if alpha < 0.5 {
                    b.fill(0);
                    continue;
                }
                for j in 0..3 {
                    b[j] = ((a[j] as f32 * wa + b[j] as f32 * wb) / alpha).round() as u8;
                }
                b[3] = alpha.round() as u8;
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn feather_and_half_frame() {
        let mut region = Region {
            first: 4,
            last: 5,
            rect: [0., 0., 0.5, 1.],
            ..Default::default()
        };
        let mut hold = Hold {
            regions: vec![region.clone()],
            baseline: Arc::new(Project::default()),
        };
        assert!(hold.valid(8));
        assert!(!hold.any(3));
        let mut pixels = vec![15u8; 16];
        hold.combine(4, 2, &[120; 16], &mut pixels);
        assert_eq!(&pixels[..8], &[120, 120, 120, 120, 15, 15, 15, 15]);
        region.feather = 0.2;
        assert!((region.weight(0.60, 0.30) - 0.50).abs() < 1e-5);
        hold.regions[0].rect[2] = 2.;
        assert!(!hold.valid(8));
    }
}
