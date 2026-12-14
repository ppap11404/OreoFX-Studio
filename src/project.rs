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
pub struct Shading {
    pub ember: [u8; 3],
    pub core: [u8; 3],
    pub warmth: f32,
    pub glow: f32,
    pub breakup: f32,
    pub billows: f32,
    pub shadow: f32,
    pub sun: f32,
    pub sparks: f32,
    pub show_fire: bool,
    pub show_smoke: bool,
    pub show_sparks: bool,
}
impl Default for Shading {
    fn default() -> Self {
        Self {
            ember: [199, 43, 9],
            core: [255, 244, 195],
            warmth: 1.,
            glow: 0.85,
            breakup: 1.,
            billows: 1.,
            shadow: 1.,
            sun: -52.,
            sparks: 0.45,
            show_fire: true,
            show_smoke: true,
            show_sparks: true,
        }
    }
}
impl Shading {
    pub fn for_color(rgb: [u8; 3]) -> Self {
        let mut style = Self::default();
        if rgb[2] > rgb[0] {
            style.ember = rgb.map(|v| (v as f32 * 0.62) as u8);
            style.core = rgb.map(|v| v.saturating_add(168));
        }
        style
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub version: u32,
    #[serde(default)]
    pub shading: Shading,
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
            version: 3,
            shading: Shading::default(),
            preset: n,
            seed: 297,
            spread: 1.,
            lift: 0.9,
            curl: 1.,
            spikes: 0.5,
            wind: 0.,
            fire: 1.15,
            smoke: 1.,
            decay: 1.,
            detail: 1.,
            flame: [255, 100, 16],
            ash: [78, 75, 74],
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
                p.spread = 0.94;
                p.zoom = 0.90;
                p.offset = -0.077;
                p.lift = 0.49;
                p.smoke = 0.58;
                p.fire = 1.33;
                p.curl = 0.75;
                p.flame = [255, 132, 48];
                p.ash = [83, 79, 77];
            }
            2 => {
                p.seed = 136;
                p.fire = 0.71;
                p.lift = 1.07;
                p.ash = [73, 70, 71];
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
        p.shading = Shading::for_color(p.flame);
        match n {
            1 => {
                p.shading.sparks = 1.52;
                p.shading.glow = 1.05;
                p.shading.warmth = 1.14;
            }
            2 => {
                p.shading.billows = 1.07;
                p.shading.sparks = 0.22;
            }
            3 => {
                p.shading.sparks = 0.;
                p.shading.shadow = 0.8;
            }
            4 | 5 => {
                p.shading.glow = 1.22;
            }
            _ => {}
        }
        p
    }
    pub fn visible(&self) -> bool {
        let s = &self.shading;
        (s.show_fire && self.fire > 0.)
            || (s.show_smoke && self.smoke > 0.)
            || (s.show_sparks && s.sparks > 0.)
    }
    pub fn upgrade(mut self) -> Self {
        if self.version == 2 {
            self.version = 3;
            self.shading = Shading::for_color(self.flame);
            self.shading.sparks = 0.;
        }
        self
    }
    pub fn same_simulation(&self, b: &Self) -> bool {
        self.seed == b.seed
            && self.preset == b.preset
            && self.spread == b.spread
            && self.lift == b.lift
            && self.curl == b.curl
            && self.spikes == b.spikes
            && self.wind == b.wind
            && self.decay == b.decay
    }
    pub fn valid(&self) -> bool {
        self.version == 3
            && self.preset < PRESETS.len()
            && self.seed <= 999999
            && self.first < self.last
            && self.last < FRAMES
            && SIZES.contains(&self.size)
            && (6..=60).contains(&self.fps)
            && [
                (self.shading.warmth, 0.5, 1.6),
                (self.shading.glow, 0., 2.),
                (self.shading.breakup, 0., 2.),
                (self.shading.billows, 0., 2.),
                (self.shading.shadow, 0., 2.),
                (self.shading.sun, -180., 180.),
                (self.shading.sparks, 0., 2.),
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
            rgb(
                self.flame,
                if self.shading.show_fire {
                    self.fire
                } else {
                    0.
                },
            ),
            rgb(
                self.ash,
                if self.shading.show_smoke {
                    self.smoke
                } else {
                    0.
                },
            ),
            [self.light, self.spikes, self.spread, self.preset as f32],
        ];
        let sh = self.shading;
        data.push(rgb(sh.ember, sh.warmth));
        data.push(rgb(sh.core, sh.glow));
        data.push([sh.breakup, sh.billows, sh.shadow, sh.sun.to_radians()]);
        data.push([sh.sparks, 0., 0., 0.]);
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
            let mut dir = [a.cos() * r, y, a.sin() * r];
            let rad = if branch {
                (0.046 + rand() * 0.051) * (1.12 - self.spikes * 0.44)
            } else {
                (0.11 + rand() * 0.092) * (1. - self.spikes * 0.48)
            };
            let (length, rad) = if self.preset == 1 {
                let k = j % 7;
                let lean = [-1.36f32, -0.78, -0.31, 0.29, 0.79, 1.19, 1.44][k]
                    + (rand() - 0.5) * if j < 7 { 0.19 } else { 0.54 };
                let z =
                    [0.19f32, -0.31, -0.01, -0.13, 0.09, -0.15, 0.48][k] + (rand() - 0.5) * 0.27;
                let xy = (1. - z * z).sqrt();
                dir = [lean.sin() * xy, lean.cos() * xy, z];
                let strength = [0.55f32, 0.95, 1.04, 1.01, 1.00, 0.68, 0.54][k];
                let scale = if j < 7 { 1. } else { 0.70 + rand() * 0.40 };
                (
                    strength * self.spread * scale * (0.6 + 0.4 * self.spikes),
                    if j < 7 {
                        0.072 + 0.018 * rand()
                    } else if j < 14 {
                        0.056
                    } else {
                        0.025 + rand() * 0.027
                    },
                )
            } else {
                (length, rad)
            };
            let d = (1. - (-0.137 * (t + 0.45)).exp()) * length;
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
            assert_eq!(p.uniforms(10, 512).len(), 66);
        }
    }
    #[test]
    fn shading_cache_key() {
        let a = Project::default();
        let mut b = a;
        b.flame = [128, 32, 18];
        b.shading.sun = 81.;
        b.yaw = -120.;
        b.smoke = 0.9;
        assert!(a.same_simulation(&b));
        b.curl = 0.7;
        assert!(!a.same_simulation(&b));
        b.shading.shadow = 3.0;
        assert!(!b.valid());
    }
    #[test]
    fn legacy() {
        let a = Project::preset(4);
        let mut raw = serde_json::to_value(a).unwrap();
        raw["version"] = 2.into();
        raw.as_object_mut().unwrap().remove("shading");
        let b = serde_json::from_value::<Project>(raw).unwrap().upgrade();
        assert_eq!(b.version, 3);
        assert!(b.valid());
        assert_eq!(a.flame, b.flame);
        assert_eq!(b.shading.sparks, 0.);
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
