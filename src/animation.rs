//! A compact, copyable timeline for undo snapshots. JSON stores sparse keys.
use crate::project::{FRAMES, Project};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
pub enum Ease {
    #[default]
    Smooth,
    Linear,
    Hold,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Key {
    frame: usize,
    percent: u16,
    ease: Ease,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Vec<Key>", into = "Vec<Key>")]
pub struct Track([u16; FRAMES]);
impl Default for Track {
    fn default() -> Self {
        Self([0; FRAMES])
    }
}
impl TryFrom<Vec<Key>> for Track {
    type Error = String;
    fn try_from(keys: Vec<Key>) -> Result<Self, String> {
        let mut t = Self::default();
        for k in keys {
            if k.frame >= FRAMES || k.percent > 200 || t.has(k.frame) {
                return Err("关键帧越界或重复".into());
            }
            t.set(k.frame, k.percent, k.ease);
        }
        Ok(t)
    }
}
impl From<Track> for Vec<Key> {
    fn from(t: Track) -> Self {
        t.frames()
            .map(|frame| Key {
                frame,
                percent: t.percent(frame),
                ease: t.ease(frame),
            })
            .collect()
    }
}
impl Track {
    pub fn has(&self, f: usize) -> bool {
        self.0[f] != 0
    }
    pub fn frames(&self) -> impl DoubleEndedIterator<Item = usize> + '_ {
        (0..FRAMES).filter(|&f| self.has(f))
    }
    pub fn set(&mut self, f: usize, v: u16, e: Ease) {
        self.0[f] = 1 + v.min(200) + 256 * (e as u16);
    }
    pub fn remove(&mut self, f: usize) {
        self.0[f] = 0;
    }
    pub fn ease(&self, f: usize) -> Ease {
        match self.0[f] >> 8 {
            1 => Ease::Linear,
            2 => Ease::Hold,
            _ => Ease::Smooth,
        }
    }
    pub fn percent(&self, f: usize) -> u16 {
        (self.0[f] & 255).saturating_sub(1)
    }
    pub fn sample(&self, f: f32) -> f32 {
        let mut last = None;
        for k in self.frames() {
            if f <= k as f32 {
                let b = self.percent(k) as f32;
                let Some(i) = last else { return b };
                if f == k as f32 {
                    return b;
                }
                let a = self.percent(i) as f32;
                let u = (f - i as f32) / (k - i) as f32;
                return a
                    + (b - a)
                        * match self.ease(i) {
                            Ease::Linear => u,
                            Ease::Hold => 0.,
                            Ease::Smooth => u * u * (3. - 2. * u),
                        };
            }
            last = Some(k);
        }
        last.map_or(100., |k| self.percent(k) as f32)
    }
    pub fn shape(points: &[(usize, u16)]) -> Self {
        let mut t = Self::default();
        for &(i, v) in points {
            t.set(i, v, Ease::Smooth);
        }
        t
    }
}
pub const NAMES: [&str; 20] = [
    "火光",
    "烟量",
    "辉光",
    "火星数量",
    "拖尾长度",
    "波环亮度",
    "波环半径",
    "波环厚度",
    "火舌破碎",
    "烟团卷边",
    "细节强度",
    "烟雾受光",
    "镜头缩放",
    "水平角偏移",
    "喷发强度",
    "扩散",
    "升腾",
    "翻滚",
    "放射",
    "侧风偏移",
];
pub const SIM: usize = 14;
pub type Curves = [Track; NAMES.len()];

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Effects {
    pub wave: bool,
    pub intensity: f32,
    pub radius: f32,
    pub width: f32,
    pub duration: u8,
    pub fan: f32,
    pub size: f32,
    pub trail: f32,
    pub gravity: f32,
    pub enabled: [bool; 2],
    pub delay: [u8; 2],
    pub gain: [f32; 2],
    pub scale: [f32; 2],
}
impl Default for Effects {
    fn default() -> Self {
        Self {
            wave: false,
            intensity: 0.76,
            radius: 0.78,
            width: 1.,
            duration: 16,
            fan: 1.,
            size: 1.,
            trail: 1.,
            gravity: 1.,
            enabled: [false, false],
            delay: [12, 24],
            gain: [0.9, 0.8],
            scale: [0.77, 0.58],
        }
    }
}
impl Effects {
    pub fn valid(&self) -> bool {
        (5..=36).contains(&self.duration)
            && (3..=43).contains(&self.delay[0])
            && (self.delay[0] + 1..=44).contains(&self.delay[1])
            && self.gain.iter().all(|v| (0.01..=1.6).contains(v))
            && self.scale.iter().all(|v| (0.3..=1.2).contains(v))
            && [
                (self.intensity, 0., 2.),
                (self.radius, 0.2, 1.3),
                (self.width, 0.25, 3.),
                (self.fan, 0.25, 1.2),
                (self.size, 0.3, 3.),
                (self.trail, 0., 3.),
                (self.gravity, 0., 3.),
            ]
            .iter()
            .all(|&(v, a, b)| (a..=b).contains(&v))
    }
    pub fn stage(&self, n: usize) -> (usize, f32, f32) {
        if n == 0 {
            (0, 1., 1.)
        } else {
            (
                self.delay[n - 1] as usize,
                if self.enabled[n - 1] {
                    self.gain[n - 1]
                } else {
                    0.
                },
                self.scale[n - 1],
            )
        }
    }
}
impl Project {
    pub fn evaluated(&self, frame: usize) -> Self {
        let mut p = *self;
        let k = |i: usize| self.curves[i].sample(frame as f32) * 0.01;
        p.fire *= k(0);
        p.smoke *= k(1);
        p.shading.glow *= k(2);
        p.shading.sparks *= k(3);
        p.fx.trail *= k(4);
        p.fx.intensity *= k(5);
        p.fx.radius *= k(6);
        p.fx.width *= k(7);
        p.shading.breakup *= k(8);
        p.shading.billows *= k(9);
        p.detail *= k(10);
        p.light *= k(11);
        p.zoom = (p.zoom * k(12)).max(0.1);
        p.yaw += (k(13) - 1.) * 180.;
        p.spread = (p.spread * k(15)).clamp(0.1, 1.65);
        p.lift *= k(16);
        p.curl = (p.curl * k(17)).min(2.5);
        p.spikes = (p.spikes * k(18)).min(1.);
        p.wind = (p.wind + k(19) - 1.).clamp(-1., 1.);
        p
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interpolation_and_io() {
        let mut t = Track::default();
        assert_eq!(t.sample(8.), 100.);
        t.set(4, 0, Ease::Hold);
        t.set(12, 200, Ease::Linear);
        t.set(20, 0, Ease::Smooth);
        t.set(28, 128, Ease::Smooth);
        for (x, y) in [
            (0., 0.),
            (11.99, 0.),
            (12., 200.),
            (14., 150.),
            (22., 20.),
            (59., 128.),
        ] {
            assert_eq!(t.sample(x), y);
        }
        let raw = serde_json::to_string(&t).unwrap();
        assert_eq!(t, serde_json::from_str(&raw).unwrap());
        for bad in [
            raw.replace("28", "60"),
            raw.replace("28,", "20,"),
            raw.replace("200", "201"),
        ] {
            assert!(serde_json::from_str::<Track>(&bad).is_err());
        }
    }
    #[test]
    fn cache_and_stages() {
        let p = Project::default();
        for i in 0..NAMES.len() {
            let mut b = p;
            b.curves[i].set(33, 0, Ease::Linear);
            assert_eq!(p.same_simulation(&b), i < SIM);
        }
        let mut b = p;
        b.fx.delay = [20, 12];
        assert!(!b.valid());
        b.fx.delay = [12, 25];
        assert!(!p.same_simulation(&b));
    }
}
