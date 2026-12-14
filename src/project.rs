use crate::animation::{Curves, Effects, SIM, Track};
use serde::{Deserialize, Serialize};

pub const GRIDS: [u32; 4] = [128, 192, 256, 320];
pub const DEFAULT_GRID: u32 = 256;
fn legacy_grid() -> u32 {
    192
}
pub const DEFAULT_FRAMES: usize = 96;
pub const MAX_FRAMES: usize = 4096;
fn legacy_frames() -> usize {
    60
}
fn one() -> f32 {
    1.
}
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
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub version: u32,
    #[serde(default = "legacy_grid")]
    pub grid: u32,
    #[serde(default = "legacy_frames")]
    pub frames: usize,
    #[serde(default = "one")]
    pub vortex: f32,
    #[serde(default = "one")]
    pub emission: f32,
    #[serde(default)]
    pub fx: Effects,
    #[serde(default)]
    pub curves: Curves,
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
            version: 6,
            grid: DEFAULT_GRID,
            frames: DEFAULT_FRAMES,
            vortex: 1.,
            emission: 1.,
            fx: Effects::default(),
            curves: crate::animation::tracks(),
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
            zoom: 1.06,
            offset: 0.,
            fps: 30,
            size: 512,
            first: 0,
            last: DEFAULT_FRAMES - 1,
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
                p.flame = [255, 111, 29];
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
                p.zoom = 1.03;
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
                p.zoom = 0.96;
                p.offset = 0.038;
                p.flame = [22, 158, 255];
                p.ash = [70, 96, 136];
                p.spikes = 0.75;
                p.smoke = 0.62;
                p.fire = 1.19;
                p.curl = 1.5;
            }
            5 => {
                p.seed = 416;
                p.zoom = 1.0;
                p.offset = 0.03;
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
                p.shading.sparks = 1.02;
                p.shading.glow = 0.90;
                p.shading.warmth = 1.11;
                p.shading.core = [255, 221, 144];
                p.shading.ember = [181, 37, 7];
            }
            2 => {
                p.shading.billows = 0.98;
                p.zoom = 0.91;
                p.offset = -0.085;
                p.shading.shadow = 0.84;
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
        p.fx.wave = matches!(n, 0 | 1 | 3 | 4 | 5);
        p.curves[0] = Track::shape(&[(0, 125), (5, 106), (12, 100), (22, 88), (36, 60)]);
        match n {
            0 => {
                p.fx.enabled[0] = true;
                p.fx.gain[0] = 0.87;
                p.fx.delay[0] = 10;
                p.curves[0] = Track::shape(&[(0, 130), (7, 89), (12, 118), (18, 98), (30, 70)]);
                p.curves[1] = Track::shape(&[(0, 63), (12, 88), (27, 113), (53, 100)]);
            }
            1 => {
                p.fx.fan = 0.87;
                p.fx.trail = 1.25;
                p.curves[1] = Track::shape(&[(0, 60), (10, 74), (19, 105), (32, 116)]);
                p.curves[4] = Track::shape(&[(0, 64), (5, 94), (10, 154), (17, 42), (28, 24)]);
                p.fx.radius = 0.97;
                p.fx.intensity = 0.39;
                p.fx.size = 0.94;
                p.curves[0] =
                    Track::shape(&[(0, 93), (5, 82), (11, 93), (16, 106), (22, 77), (28, 51)]);
            }
            2 => {
                p.curves[0] = Track::shape(&[(0, 118), (6, 168), (12, 144), (17, 108), (24, 56)]);
                p.curves[38] = Track::shape(&[(0, 62), (15, 126), (31, 102), (67, 48)]);
                p.curves[1] = Track::shape(&[(0, 96), (22, 90), (39, 64), (72, 38)]);
                p.curves[16] = Track::shape(&[(0, 111), (20, 108), (50, 68), (92, 41)]);
            }
            3 => {
                p.curves[0] = Track::default();
                p.fx.width = 1.9;
                p.fx.duration = 23;
            }
            4 => {
                p.fx.enabled = [true, true];
                p.fx.gain = [1., 0.88];
                p.fx.delay = [9, 18];
                p.fx.width = 0.58;
                p.fx.intensity = 1.3;
                p.curves[0] =
                    Track::shape(&[(0, 120), (8, 68), (11, 118), (17, 75), (21, 117), (32, 82)]);
            }
            5 => {
                p.fx.enabled[0] = true;
                p.fx.gain[0] = 0.91;
                p.fx.delay[0] = 14;
                p.fx.duration = 13;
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
            || (self.fx.wave && self.fx.intensity > 0. && self.fx.radius > 0.)
    }
    pub fn upgrade(mut self) -> Self {
        if self.version == 2 {
            self.version = 3;
            self.shading = Shading::for_color(self.flame);
            self.shading.sparks = 0.;
        }
        if self.version == 3 {
            self.fx = Effects::default();
            self.curves = crate::animation::tracks();
            self.version = 4;
        }
        if self.version == 4 && self.curves.len() == 20 {
            self.curves
                .resize_with(crate::animation::NAMES.len(), Track::default);
            self.frames = 60;
            self.version = 5;
        }
        if self.version == 4 && self.curves.len() == crate::animation::NAMES.len() {
            self.version = 5;
        }
        if self.version == 5 {
            self.grid = legacy_grid();
            self.version = 6;
        }
        self
    }
    pub fn resize(&mut self, n: usize) {
        let n = n.clamp(8, MAX_FRAMES);
        if self.last == self.frames - 1 || self.last >= n {
            self.last = n - 1;
        }
        self.first = self.first.min(self.last - 1);
        self.frames = n;
        self.fx.delay[1] = self.fx.delay[1].min(n - 2);
        self.fx.delay[0] = self.fx.delay[0].min(self.fx.delay[1] - 1);
    }
    pub fn preview_size(&self) -> u32 {
        match self.frames {
            0..=256 => 512,
            257..=1024 => 256,
            _ => 128,
        }
    }
    pub fn same_simulation(&self, b: &Self) -> bool {
        self.grid == b.grid
            && self.seed == b.seed
            && self.preset == b.preset
            && self.spread == b.spread
            && self.lift == b.lift
            && self.curl == b.curl
            && self.spikes == b.spikes
            && self.wind == b.wind
            && self.decay == b.decay
            && self.fx.enabled == b.fx.enabled
            && self.fx.fan == b.fx.fan
            && self.fx.delay == b.fx.delay
            && self.fx.gain == b.fx.gain
            && self.fx.scale == b.fx.scale
            && self.vortex == b.vortex
            && self.emission == b.emission
            && self
                .curves
                .iter()
                .zip(&b.curves)
                .enumerate()
                .all(|(i, (a, b))| !crate::animation::simulation(i) || a == b)
    }
    pub fn valid(&self) -> bool {
        self.version == 6
            && GRIDS.contains(&self.grid)
            && self.curves.len() == crate::animation::NAMES.len()
            && (8..=MAX_FRAMES).contains(&self.frames)
            && self.fx.delay[1] < self.frames - 1
            && (0.0..=2.).contains(&self.vortex)
            && (0.0..=2.).contains(&self.emission)
            && self.fx.valid()
            && self.preset < PRESETS.len()
            && self.seed <= 999999
            && self.first < self.last
            && self.last < self.frames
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
        self.last = self.frames - 1;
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
        data.push([
            self.emission * self.curves[SIM].sample(frame as f32) * 0.01,
            self.vortex,
            (self.frames - 1) as f32,
            0.,
        ]);
        data.push([
            if self.fx.wave { self.fx.intensity } else { 0. },
            self.fx.radius,
            self.fx.width,
            self.fx.duration as f32,
        ]);
        for n in 0..3 {
            let (start, gain, scale) = self.fx.stage(n);
            let t = frame as f32 - start as f32;
            data.push([t, gain, scale, 0.]);
            if gain == 0. || t < 0. || t > 32. {
                data.resize(data.len() + 56, [0.; 4]);
                continue;
            }
            self.sources(&mut data, t, scale, n);
        }
        data
    }
    fn sources(&self, data: &mut Vec<[f32; 4]>, t: f32, scale: f32, n: usize) {
        let mut seed = self.seed.wrapping_add(1 + 2179 * n as u32);
        let mut rand = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed >> 8) as f32 / 16777216.
        };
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
                        0.062 + 0.020 * rand()
                    } else if j < 14 {
                        0.051
                    } else {
                        0.025 + rand() * 0.027
                    },
                )
            } else {
                (length, rad)
            };
            let lean = dir[0].atan2(dir[1]) * self.fx.fan;
            let xy = (dir[0] * dir[0] + dir[1] * dir[1]).sqrt();
            dir[0] = xy * lean.sin();
            dir[1] = xy * lean.cos();
            let length = length * scale;
            let rad = rad * scale.sqrt();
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
            assert_eq!(p.uniforms(10, 512).len(), 182);
        }
    }
    #[test]
    fn shading_cache_key() {
        let a = Project::default();
        let mut b = a.clone();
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
        let mut raw = serde_json::to_value(&a).unwrap();
        raw["version"] = 2.into();
        raw.as_object_mut().unwrap().remove("shading");
        let b = serde_json::from_value::<Project>(raw).unwrap().upgrade();
        assert_eq!(b.version, 6);
        assert_eq!(b.grid, 192);
        assert!(b.valid());
        assert_eq!(a.flame, b.flame);
        assert_eq!(b.shading.sparks, 0.);
    }
    #[test]
    fn dynamic_length() {
        let mut p = Project::preset(4);
        p.resize(MAX_FRAMES);
        assert_eq!(p.last, 4095);
        p.fx.delay = [170, 4078];
        p.curves[25] = Track::shape(&[(1200, 65), (4095, 140)]);
        assert!(p.valid());
        let loaded: Project = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert_eq!(p, loaded);
        assert_eq!(loaded.evaluated(4095).fx.size, 1.4);
        p.resize(8);
        assert_eq!(p.fx.delay, [5, 6]);
        assert!(p.valid());
        p.resize(144);
        p.first = 12;
        p.last = 123;
        p.resize(200);
        assert_eq!((p.first, p.last), (12, 123));
        p.resize(MAX_FRAMES);
        assert_eq!(p.curves[25].percent(4095), 140);
        p.frames = 4097;
        assert!(!p.valid());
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
