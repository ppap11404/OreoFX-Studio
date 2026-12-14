use serde::{Deserialize, Serialize};

pub const FRAMES: usize = 60;
pub const PRESETS: [&str; 6] = [
    "橙焰爆发",
    "放射烟火",
    "翻滚浓烟",
    "地表扬尘",
    "蓝焰星云",
    "紫色焰团",
];
pub const SIZES: [u32; 5] = [256, 384, 512, 768, 1024];

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub version: u32,
    pub preset: usize,
    pub seed: u32,
    pub spread: f32,
    pub lift: f32,
    pub curl: f32,
    pub spikes: f32,
    pub wind: f32,
    pub fire: f32,
    pub smoke: f32,
    pub decay: f32,
    pub detail: f32,
    pub flame: [u8; 3],
    pub ash: [u8; 3],
    pub light: f32,
    pub yaw: f32,
    pub elevation: f32,
    pub zoom: f32,
    pub offset: f32,
    pub fps: u16,
    pub size: u32,
    pub first: usize,
    pub last: usize,
}
impl Default for Project {
    fn default() -> Self {
        Self::preset(0)
    }
}
impl Project {
    pub fn preset(n: usize) -> Self {
        let mut p = Self {
            version: 2,
            preset: n,
            seed: 231,
            spread: 1.,
            lift: 0.9,
            curl: 1.,
            spikes: 0.3,
            wind: 0.,
            fire: 1.,
            smoke: 1.,
            decay: 1.,
            detail: 1.,
            flame: [255, 100, 16],
            ash: [89, 82, 81],
            light: 1.,
            yaw: 0.,
            elevation: 30.,
            zoom: 1.12,
            offset: 0.,
            fps: 30,
            size: 512,
            first: 0,
            last: 59,
        };
        match n {
            1 => {
                p.seed = 614;
                p.spikes = 1.;
                p.spread = 1.1;
                p.smoke = 0.74;
                p.fire = 1.09;
                p.curl = 0.75;
                p.flame = [255, 132, 48];
                p.ash = [99, 86, 77];
            }
            2 => {
                p.seed = 136;
                p.fire = 0.45;
                p.lift = 1.17;
                p.ash = [72, 69, 72];
                p.smoke = 1.35;
                p.decay = 0.75;
                p.curl = 1.25;
            }
            3 => {
                p.seed = 721;
                p.fire = 0.;
                p.lift = 0.34;
                p.ash = [183, 156, 126];
                p.smoke = 1.4;
                p.decay = 0.8;
                p.spikes = 0.;
                p.spread = 1.16;
            }
            4 => {
                p.seed = 997;
                p.flame = [22, 158, 255];
                p.ash = [70, 96, 136];
                p.spikes = 0.75;
                p.smoke = 0.62;
                p.fire = 1.19;
                p.curl = 1.5;
            }
            5 => {
                p.seed = 416;
                p.flame = [163, 48, 255];
                p.ash = [96, 66, 130];
                p.fire = 1.15;
                p.curl = 1.4;
                p.spread = 0.9;
                p.lift = 1.1;
            }
            _ => {}
        }
        p
    }
    pub fn valid(&self) -> bool {
        self.version == 2
            && self.preset < PRESETS.len()
            && self.seed <= 999999
            && self.first < self.last
            && self.last < FRAMES
            && SIZES.contains(&self.size)
            && (6..=60).contains(&self.fps)
            && [
                (self.spread, 0.5, 1.4),
                (self.lift, 0., 1.6),
                (self.curl, 0., 2.),
                (self.spikes, 0., 1.),
                (self.wind, -1., 1.),
                (self.fire, 0., 1.6),
                (self.smoke, 0., 2.),
                (self.decay, 0.5, 1.6),
                (self.detail, 0., 1.8),
                (self.light, 0.2, 2.),
                (self.yaw, -180., 180.),
                (self.elevation, 0., 90.),
                (self.zoom, 0.5, 2.0),
                (self.offset, -0.5, 0.5),
            ]
            .iter()
            .all(|(x, a, b)| (*a..=*b).contains(x))
    }
    pub fn visual(mut self) -> Self {
        self.first = 0;
        self.last = 59;
        self.size = 512;
        self.fps = 30;
        self
    }
    pub fn uniforms(&self, frame: usize, width: u32) -> Vec<[f32; 4]> {
        let rgb = |c: [u8; 3], v: f32| {
            [
                c[0] as f32 / 255.,
                c[1] as f32 / 255.,
                c[2] as f32 / 255.,
                v,
            ]
        };
        let mut data = vec![
            [frame as f32, width as f32, self.seed as f32, self.detail],
            [self.lift, self.curl, self.wind, self.decay],
            [
                self.yaw.to_radians(),
                self.elevation.to_radians(),
                self.zoom,
                self.offset,
            ],
            rgb(self.flame, self.fire),
            rgb(self.ash, self.smoke),
            [self.light, self.spikes, self.spread, self.preset as f32],
        ];
        let mut seed = self.seed.wrapping_add(1);
        let mut rand = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed >> 8) as f32 / 16777216.
        };
        let t = frame as f32;
        for j in 0..28 {
            let a = rand() * std::f32::consts::TAU + j as f32 * 2.4;
            let branch = j >= 13;
            let y = if self.preset == 3 {
                rand() * 0.29
            } else if j < 4 {
                0.55 + rand() * 0.44
            } else if self.preset == 1 {
                0.09 + rand() * 0.90
            } else {
                rand() * 1.01 - 0.09
            };
            let r = (1. - y * y).sqrt();
            let s = if branch {
                0.65 + 0.35 * rand()
            } else {
                0.24 + 0.5 * rand()
            };
            let length = self.spread
                * s
                * (if branch {
                    0.52 + 0.42 * self.spikes
                } else {
                    0.56
                });
            let d = (1. - (-0.14 * (t + 0.45)).exp()) * length;
            let dir = [a.cos() * r, y, a.sin() * r];
            let rad = if branch {
                (0.046 + rand() * 0.051) * (1.12 - self.spikes * 0.44)
            } else {
                (0.11 + rand() * 0.092) * (1. - self.spikes * 0.48)
            };
            let radius = (0.32 + 0.68 * (1. - (-0.38 * t).exp())) * rad * self.spread;
            data.push([dir[0] * d, -0.36 + dir[1] * d, dir[2] * d, radius]);
            let speed = length * 0.056 * (-0.14 * t).exp();
            let weight = if branch {
                (0.3 + self.spikes * 0.82) * (0.7 + rand() * 0.52)
            } else {
                0.86 + rand() * 0.44
            };
            data.push([dir[0] * speed, dir[1] * speed, dir[2] * speed, weight]);
        }
        data
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn valid_presets() {
        for i in 0..PRESETS.len() {
            let p = Project::preset(i);
            assert!(p.valid());
            assert_eq!(
                p,
                serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap()
            );
            assert_eq!(p.uniforms(10, 512).len(), 62);
        }
    }
    #[test]
    fn invalid_ranges() {
        let mut p = Project::default();
        p.first = p.last;
        assert!(!p.valid());
        p.first = 0;
        p.size = 64000;
        assert!(!p.valid());
    }
}
