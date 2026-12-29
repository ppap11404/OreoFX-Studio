// SPDX-License-Identifier: GPL-3.0-only

use crate::animation::{Curves, Effects, SIM, Track};
use serde::{Deserialize, Serialize};

pub const BRANCHES: usize = 28;
pub const STAGE_WORDS: usize = 1 + 3 * BRANCHES;
pub const UNIFORM_WORDS: usize = 15
    + 3 * STAGE_WORDS
    + 9
    + 3 * crate::layers::MAX_JETS
    + crate::procedural::WORDS
    + crate::fluid::SOLVER_WORDS;
pub const GRIDS: [u32; 6] = [128, 192, 256, 320, 384, 512];
pub const DEFAULT_GRID: u32 = 256;
fn legacy_grid() -> u32 {
    192
}
pub const MAX_FRAMES: usize = 20480;
fn legacy_frames() -> usize {
    60
}
fn one() -> f32 {
    1.
}
pub const PRESETS: [&str; 7] = [
    "橙焰爆发",
    "放射烟火",
    "翻滚浓烟",
    "地表扬尘",
    "蓝焰星云",
    "紫色焰团",
    "超时空球",
];
pub const SIZES: [u32; 6] = [256, 384, 512, 768, 1000, 1024];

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
    #[serde(default)]
    pub mushroom: bool,
    #[serde(default)]
    pub mist_tail: usize,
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
            mushroom: false,
            mist_tail: 0,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub simulation: Option<std::sync::Arc<crate::simulation::System>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<std::sync::Arc<crate::field::Channels>>,
    #[serde(skip)]
    pub(crate) stage_clip: Option<std::sync::Arc<crate::bench::ClipDepth>>,
    /// Keep world solids when a render pass hides the stage or program.
    #[serde(skip)]
    pub(crate) solver_obstacles:Option<std::sync::Arc<crate::colliders::ObstaclePair>>,
    /// A partial export changes the writer's interval, never the fade clock.
    #[serde(skip)]
    pub(crate) finish_span: Option<(usize,usize)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<std::sync::Arc<crate::bench::Stage>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exchange: Option<std::sync::Arc<crate::liquid::coupling::Link>>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub brief: String,
    #[serde(default, skip_serializing_if = "crate::finish::Finish::simple")]
    pub finish: crate::finish::Finish,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub environment: Option<std::sync::Arc<crate::environment::Environment>>,
    #[serde(default, skip_serializing_if = "crate::layers::Stack::simple")]
    pub stack: crate::layers::Stack,
    #[serde(default)]
    pub fluid: crate::fluid::Fluid,
    #[serde(default)]
    pub pan: f32,
    #[serde(skip)]
    pub view: crate::fluid::View,
    #[serde(default, skip_serializing_if = "crate::mesh::Scene::empty")]
    pub scene: crate::mesh::Scene,
    #[serde(default = "legacy_grid")]
    pub grid: u32,
    #[serde(default = "legacy_frames")]
    pub frames: usize,
    #[serde(default = "one")]
    pub vortex: f32,
    #[serde(default = "one")]
    pub emission: f32,
    #[serde(default = "one")]
    pub variation: f32,
    #[serde(default = "one")]
    pub scatter: f32,
    #[serde(default = "one")]
    pub depth: f32,
    #[serde(default)]
    pub fx: Effects,
    #[serde(default)]
    pub electric: crate::electric::Electric,
    #[serde(default)]
    pub orb: crate::orb::Orb,
    #[serde(default, deserialize_with = "crate::animation::read_tracks")]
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
        // Embed the art preset so portable builds use identical parameters offline.
        static BASE: std::sync::OnceLock<Project> = std::sync::OnceLock::new();
        let mut p = BASE
            .get_or_init(|| {
                serde_json::from_str(include_str!("orange.json")).expect("invalid orange preset")
            })
            .clone();
        p.preset = n;
        if n == 6 {
            p.resize(85);
            p.size = 1000;
            p.grid = 128;
            p.seed = 49271;
            p.offset = -0.365;
            p.curves = crate::animation::tracks();
            p.shading.show_fire = false;
            p.shading.show_smoke = false;
            p.shading.show_sparks = false;
            p.fx.wave = false;
            p.orb.enabled = true;
            return p;
        }
        if n == 0 {
            return p;
        }
        match n {
            1 => {
                p.seed = 614;
                p.spikes = 1.;
                p.spread = 0.94;
                p.zoom = 0.90;
                p.offset = -0.17;
                p.lift = 0.49;
                p.smoke = 0.82;
                p.fire = 1.33;
                p.curl = 1.14;
                p.vortex = 1.16;
                p.detail = 1.10;
                p.flame = [255, 111, 29];
                p.ash = [83, 79, 77];
            }
            2 => {
                p.seed = 136;
                p.fire = 0.94;
                p.lift = 1.84;
                p.ash = [73, 70, 71];
                p.smoke = 1.35;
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
        if p.flame[2] > p.flame[0] {
            let colors = Shading::for_color(p.flame);
            p.shading.ember = colors.ember;
            p.shading.core = colors.core;
        }
        match n {
            1 => {
                p.shading.sparks = 0.73;
                p.shading.breakup = 1.14;
                p.shading.warmth = 1.16;
                p.shading.core = [255, 209, 131];
                p.shading.ember = [181, 37, 7];
            }
            2 => {
                p.shading.billows = 1.17;
                p.depth = 1.18;
                p.fx.wave = false;
                p.fx.delay[0] = 7;
                p.fx.gain[0] = 0.57;
                p.detail = 1.04;
                p.spikes = 0.32;
                p.shading.breakup = 1.19;
                p.zoom = 0.74;
                p.offset = -0.27;
                p.shading.sparks = 0.22;
            }
            3 => {
                p.shading.sparks = 0.;
            }
            _ => {}
        }
        match n {
            1 => {
                p.variation = 1.28;
                p.fx.gain[0] = 0.40;
                p.fx.scale[0] = 0.55;
                p.fx.fan = 0.87;
                p.curves[1] =
                    Track::shape(&[(0, 62), (10, 87), (19, 116), (26, 73), (34, 28), (53, 0)]);
                p.curves[4] = Track::shape(&[(0, 64), (5, 94), (10, 154), (17, 42), (28, 24)]);
                p.fx.intensity = 0.23;
                p.curves[0] =
                    Track::shape(&[(0, 99), (5, 91), (11, 74), (16, 93), (22, 80), (28, 42)]);
            }
            2 => {
                p.curves[0] =
                    Track::shape(&[(0, 135), (6, 200), (10, 198), (14, 152), (17, 91), (22, 45)]);
                p.curves[38] = Track::shape(&[(0, 62), (15, 126), (31, 102), (67, 48)]);
                p.curves[1] = Track::shape(&[
                    (0, 41),
                    (10, 42),
                    (17, 90),
                    (22, 83),
                    (34, 38),
                    (48, 9),
                    (53, 0),
                ]);
                p.curves[16] = Track::shape(&[(0, 111), (20, 108), (50, 68), (92, 41)]);
            }
            3 => {
                p.curves[0] = Track::default();
                p.fx.enabled = [false, false];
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
    pub(crate) fn select_output_range(&mut self, first:usize, last:usize){
        if (first,last)!=(self.first,self.last){
            self.finish_span.get_or_insert((self.first,self.last));
            (self.first,self.last)=(first,last);
        }
    }
    pub fn visible(&self) -> bool {
        self.stage
            .as_ref()
            .is_some_and(|s| s.visual() && s.output != crate::bench::Output::Effects)
            || self.simulation.as_ref().is_some_and(|s| s.emitters.iter().any(|e| e.enabled && e.visible && (e.renderers.is_empty() || e.renderers.iter().any(|r|r.enabled))))
            || self.stack.graph.has_generator()
            || (self.stack.base_active() && self.base_visible())
            || self.stack.layers.iter().any(|l| {
                self.stack.active(&l.strip) && !matches!(l.content, crate::layers::Content::Jet(_))
            })
    }
    fn base_visible(&self) -> bool {
        let s = &self.shading;
        (s.show_fire && self.fire > 0.)
            || (s.show_smoke && self.smoke > 0.)
            || (s.show_sparks && s.sparks > 0.)
            || self.electric.active()
            || self.orb.visible()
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
        if self.version == 4
            && (self.curves.len() == crate::animation::NAMES.len() || self.curves.len() == 39)
        {
            self.version = 5;
        }
        if self.version == 5 {
            self.grid = legacy_grid();
            self.version = 6;
        }
        if self.version == 6 {
            self.version = 7;
        }
        if self.version == 7 {
            if self.curves.len() == 39 {
                self.curves
                    .resize_with(crate::animation::NAMES.len(), Track::default);
            }
            self.version = 8;
        }
        if self.version == 8 && matches!(self.curves.len(), 42 | 56 | 59 | 61 | 62 | 73) {
            self.curves
                .resize_with(crate::animation::NAMES.len(), Track::default);
        }
        self
    }
    // The extra frames are part of the timeline, but do not retime the flash.
    pub fn set_mist_tail(&mut self, extra: usize) {
        let base = self.frames - self.shading.mist_tail;
        let extra = extra.min(MAX_FRAMES - base);
        self.resize(base + extra);
        self.shading.mist_tail = extra;
    }
    pub fn resize(&mut self, n: usize) {
        let n = n.clamp(8, MAX_FRAMES);
        if let Some(hold) = &mut self.stack.hold {
            hold.regions.retain(|r| r.first < n);
            for r in &mut hold.regions {
                r.last = r.last.min(n - 1);
            }
            if hold.regions.is_empty() {
                self.stack.hold = None;
            }
        }
        if self.last == self.frames - 1 || self.last >= n {
            self.last = n - 1;
        }
        self.first = self.first.min(self.last - 1);
        self.frames = n;
        self.stack.loop_blend = self.stack.loop_blend.min(n / 2);
        self.shading.mist_tail = self.shading.mist_tail.min(n - 8);
        self.fx.delay[1] = self.fx.delay[1].min(n - 2);
        self.fx.delay[0] = self.fx.delay[0].min(self.fx.delay[1] - 1);
    }
    pub fn preview_size(&self) -> u32 {
        match self.frames {
            0..=256 => 512,
            257..=1024 => 256,
            1025..=4096 => 128,
            _ => 64,
        }
    }
    /// Only an actively driven cap depends on the camera-independent phase clock.
    pub(crate) fn crown_source(&self) -> Option<(usize,usize)> {
        (self.shading.mushroom && self.fluid.advanced && !self.fluid.jets_only)
            .then_some((self.frames,self.shading.mist_tail as usize))
    }
    pub fn same_simulation(&self, b: &Self) -> bool {
        self.grid == b.grid
            && match (&self.exchange, &b.exchange) {
                (None, None) => true,
                (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b) || a == b,
                _ => false,
            }
            && crate::field::gas_signature(self) == crate::field::gas_signature(b)
            && crate::colliders::Obstacles::gas(self)==crate::colliders::Obstacles::gas(b)
            && self.fluid.simulation() == b.fluid.simulation()
            && self.crown_source()==b.crown_source()
            && self.stack.injectors().eq(b.stack.injectors())
            && (self.stack.injectors().next().is_none()
                || (self.frames == b.frames && self.stack.solo() == b.stack.solo()))
            && self.scene.focus == b.scene.focus
            && self.scene.pitch == b.scene.pitch
            && self.scene.enabled().eq(b.scene.enabled())
            && (self.scene.enabled().next().is_none() || self.fps == b.fps)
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
            && self.variation == b.variation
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
        self.version == 8
            && self.brief.chars().count() <= 2048
            && self.finish.valid()
            && self.simulation.as_ref().is_none_or(|s| s.valid())
            && self.channels.as_ref().is_none_or(|s| s.valid())
            && self.environment.as_ref().is_none_or(|env| env.valid())
            && self.stage.as_ref().is_none_or(|stage| stage.valid_for(self))
            && self.exchange.as_ref().is_none_or(|q| q.valid())
            && self.stack.valid()
            && self
                .stack
                .hold
                .as_ref()
                .is_none_or(|h| h.valid(self.frames))
            && self.stack.loop_blend <= self.frames / 2
            && self.fluid.valid()
            && self.pan.abs() <= 2.5
            && self.scene.valid()
            && GRIDS.contains(&self.grid)
            && self.curves.len() == crate::animation::NAMES.len()
            && (8..=MAX_FRAMES).contains(&self.frames)
            && self.shading.mist_tail <= self.frames - 8
            && self.fx.delay[1] < self.frames - 1
            && (0.0..=10.).contains(&self.vortex)
            && (0.0..=10.).contains(&self.emission)
            && self.fx.valid()
            && self.electric.valid()
            && self.orb.valid()
            && self.preset < PRESETS.len()
            && self.seed <= 999999
            && self.first < self.last
            && self.last < self.frames
            && SIZES.contains(&self.size)
            && (1..=300).contains(&self.fps)
            && [
                (self.variation, 0., 5.),
                (self.scatter, 0., 5.),
                (self.depth, 0., 5.),
                (self.shading.warmth, 0.1, 8.),
                (self.shading.glow, 0., 10.),
                (self.shading.breakup, 0., 10.),
                (self.shading.billows, 0., 10.),
                (self.shading.shadow, 0., 10.),
                (self.shading.sun, -900., 900.),
                (self.shading.sparks, 0., 10.),
                (self.spread, 0.1, 7.),
                (self.lift, 0., 8.),
                (self.curl, 0., 10.),
                (self.spikes, 0., 5.),
                (self.wind, -5., 5.),
                (self.fire, 0., 8.),
                (self.smoke, 0., 10.),
                (self.decay, 0.1, 8.),
                (self.detail, 0., 9.),
                (self.light, 0.04, 10.),
                (self.yaw, -900., 900.),
                (self.elevation, 0., 450.),
                (self.zoom, 0.1, 10.),
                (self.offset, -2.5, 2.5),
            ]
            .iter()
            .all(|(x, a, b)| (*a..=*b).contains(x))
    }
    pub fn visual(mut self) -> Self {
        self.brief.clear();
        self.stack.graph.visual();
        self.stack.base.locked = false;
        self.stack.base.name = "主效果".into();
        for layer in &mut self.stack.layers {
            layer.strip.locked = false;
            layer.strip.name.clear();
        }
        self.first = 0;
        self.last = self.frames - 1;
        self.size = 512;
        if self.scene.enabled().next().is_none() && self.stage.is_none() && self.simulation.is_none() {
            self.fps = 30;
        }
        self.yaw += self.scene.angle();
        self.scene.faces = 1;
        self.scene.view = 0;
        self.scene.reverse = false;
        self.scene.wire = false;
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
        let mut emitters = self
            .scene
            .enabled()
            .filter(|m| m.role != crate::mesh::Role::Solid);
        data.push(rgb(sh.ember, sh.warmth));
        data.push(rgb(sh.core, sh.glow));
        data.push([
            sh.breakup,
            sh.billows,
            sh.shadow,
            (sh.sun + self.yaw).to_radians(),
        ]);
        data.push([
            self.emission * self.curves[SIM].sample(frame as f32) * 0.01,
            self.vortex,
            (self.frames - 1) as f32,
            if self.scene.enabled().count() > 1 {
                1.
            } else {
                emitters.next().map_or(0., |m| m.pose(frame).power)
            },
        ]);
        data.push([
            if self.fx.wave { self.fx.intensity } else { 0. },
            self.fx.radius,
            self.fx.width,
            self.fx.duration as f32,
        ]);
        for n in 0..3 {
            let (start, mut gain, scale) = self.fx.stage(n);
            if self.fluid.jets_only
                || self
                    .scene
                    .enabled()
                    .any(|m| m.role != crate::mesh::Role::Solid && m.replace)
            {
                gain = 0.;
            }
            let t = frame as f32 - start as f32;
            data.push([t, gain, scale, self.scene.pitch.to_radians()]);
            if gain == 0. || t < 0. || t > 32. {
                data.resize(data.len() + STAGE_WORDS - 1, [0.; 4]);
                continue;
            }
            self.sources(&mut data, t, scale, n);
        }
        data.push([self.variation, self.scatter, self.depth, self.scene.focus]);
        let e = self.electric;
        data.push(rgb(e.color, e.scatter * (1. - e.black_flash)));
        data.push([
            if e.active() { 1. } else { 0. },
            e.occlusion,
            if !sh.mushroom { 0. } else if self.fluid.advanced && !self.fluid.jets_only { 2. } else { 1. },
            sh.mist_tail as f32,
        ]);
        // Wave stages stay independent of the mesh emitter replacement flag.
        data.push([
            if self.fx.vapor { 1. } else { 0. },
            self.fx.vapor_lift,
            self.fx.stage(1).1,
            self.fx.stage(2).1,
        ]);
        self.render_words(&mut data, frame);
        data
    }
    // Each source occupies three vec4s: tip/radius, velocity/strength, root/heat.
    // All random choices depend on the stage and seed, never on evaluation order or time.
    fn sources(&self, data: &mut Vec<[f32; 4]>, t: f32, scale: f32, n: usize) {
        let mut seed = (self.seed + 1 + 2179 * n as u32).wrapping_mul(0x9e3779b9);
        let mut rand = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed >> 8) as f32 / 16777216.
        };
        let excess = (self.spikes - 1.).max(0.);
        let taper = self.spikes.min(1.) + excess / (1. + excess * 1.5);
        let variance = self.variation * 1.6 / (0.6 + self.variation);
        let spray = self.preset == 1;
        let dust = self.preset == 3;
        let count = if spray {
            5 + (rand() * 4.) as usize
        } else {
            13
        };
        let tilt = (rand() - 0.5) * 0.35 * variance;
        let mut roots = [[0f32; 5]; 13];
        let origin = [0., -0.36, 0.];
        for j in 0..BRANCHES {
            let child = j >= count;
            let fork = child && (spray || (!dust && j % 3 != 0));
            let parent = if child {
                (rand() * count as f32) as usize
            } else {
                j
            };
            // Mix short rising tongues into the crown as well as side branches.
            let crown = fork && !spray && j % 3 == 1;
            let [px, py, pz, angle, z0] = roots[if crown { parent % 4 } else { parent }];
            let mut start = origin;
            let (mut lean, z, mut length, rad) = if spray {
                // Stratify only the parent directions. Children split from random
                // points along a moving stem, with their own direction and lifetime.
                let a = if fork {
                    angle + (rand() - 0.5) * (0.24 + 0.99 * variance)
                } else {
                    let unit = (j as f32 + 0.5 + (rand() - 0.5) * 0.87 * variance) / count as f32;
                    (unit - 0.5) * 3.12 + tilt
                };
                let depth = if fork {
                    z0 + (rand() - 0.5) * 0.71 * variance
                } else {
                    (rand() - 0.5) * 0.9 * variance
                };
                let l = if fork {
                    0.22 + rand() * 0.50
                } else {
                    (0.59 + 0.45 * a.cos()) * (1. + (rand() - 0.5) * 0.42 * variance)
                };
                (
                    a,
                    depth.clamp(-0.78, 0.78),
                    l * (0.6 + 0.4 * taper),
                    if child {
                        0.027 + rand() * 0.035
                    } else {
                        0.055 + rand() * 0.029
                    },
                )
            } else {
                let a = rand() * std::f32::consts::TAU + j as f32 * 2.4;
                let y = if dust {
                    rand() * 0.29
                } else if j < 4 {
                    0.68 + rand() * 0.31
                } else {
                    rand() * 1.01 - 0.09
                };
                let r = (1. - y * y).sqrt();
                let mut angle0 = (a.cos() * r).atan2(y);
                let mut depth = a.sin() * r;
                if fork {
                    angle0 = angle
                        + (rand() - 0.5) * (0.56 + 1.19 * variance) * if crown { 0.72 } else { 1. };
                    depth = (z0 + (rand() - 0.5) * 0.93 * variance).clamp(-0.94, 0.94);
                }
                let l = if child {
                    (0.65 + rand() * 0.44) * (0.54 + 0.47 * taper) * if fork { 0.93 } else { 1. }
                } else {
                    (0.24 + rand() * 0.51) * if j < 4 && !dust { 0.74 } else { 0.56 }
                };
                let width = if child {
                    (0.05 + rand() * 0.052) * (1.12 - 0.44 * taper) * if crown { 0.72 } else { 1. }
                } else {
                    (0.11 + rand() * 0.092) * (1. - 0.48 * taper)
                };
                (angle0, depth, l, width)
            };
            if fork {
                let split = 0.26 + 0.48 * rand();
                start = [px * split, origin[1] + py * split, pz * split];
            }
            let delay = if child {
                rand() * 3.3 * variance
            } else if j >= 3 {
                rand() * 1.25 * variance
            } else {
                0.
            };
            let age = (t - delay).max(0.);
            let rate = 0.137 * (1. + (rand() - 0.5) * 0.48 * variance);
            let bend = (rand() - 0.5) * 0.39 * variance;
            let rest = lean;
            lean = lean * self.fx.fan + bend * (1. - (-age * 0.19).exp());
            let xy = (1. - z * z).max(0.).sqrt();
            let mut dir = [lean.sin() * xy, lean.cos() * xy, z];
            if self.scene.focus > 0. {
                let f = self.scene.focus;
                let (s, c) = self.scene.pitch.to_radians().sin_cos();
                dir = [
                    dir[0] * (1. - 0.88 * f),
                    dir[1] * (1. - 0.88 * f) + s * f,
                    dir[2] * (1. - f) - c * f,
                ];
            }
            length *= self.spread * scale;
            let d = (1. - (-rate * (age + 0.45)).exp()) * length;
            let tip: [f32; 3] = std::array::from_fn(|i| start[i] + dir[i] * d);
            if !child {
                roots[j] = [tip[0], tip[1] - origin[1], tip[2], rest, z];
            }
            let speed = length * rate * 0.426 * (-rate * age).exp();
            let pulse = 1. + 0.21 * variance * (age * 0.73 + rand() * std::f32::consts::TAU).sin();
            let width = (0.32 + 0.68 * (1. - (-0.38 * age).exp()))
                * rad
                * self.spread
                * scale.sqrt()
                * pulse;
            let power = if crown {
                0.55 + taper * 0.78
            } else if child && !spray {
                0.3 + taper * 0.82
            } else {
                1.04
            };
            let start_fade = if delay > 0. { age.min(1.) } else { 1. };
            let end_fade = 1. - ((age - 4. - rand() * 6.) * 0.26).clamp(0., 1.) * 0.75;
            let weight = power * start_fade * end_fade * (1. + (rand() - 0.5) * 0.58 * variance);
            let heat = 1. + (rand() - 0.5) * 0.76 * variance;
            data.push([tip[0], tip[1], tip[2], width]);
            data.push([dir[0] * speed, dir[1] * speed, dir[2] * speed, weight]);
            data.push([start[0], start[1], start[2], heat]);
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
            assert_eq!(p.uniforms(10, 512).len(), UNIFORM_WORDS);
        }
    }
    #[test]
    fn branches_are_seeded_and_fork_from_moving_stems() {
        let mut p = Project::preset(1);
        let mut counts = std::collections::BTreeSet::new();
        for seed in 0..32 {
            p.seed = seed;
            let at = |frame| p.uniforms(frame, 512)[12..11 + STAGE_WORDS].to_vec();
            let first = at(5);
            let later = at(9);
            assert_eq!(at(5), first);
            let mut parents = 0;
            for (a, b) in first.chunks_exact(3).zip(later.chunks_exact(3)) {
                assert_eq!(a[2][3], b[2][3], "heat identity must persist");
                if a[2][..3] == [0., -0.36, 0.] {
                    parents += 1;
                } else {
                    assert_ne!(a[2][..3], b[2][..3]);
                }
            }
            assert!((5..=8).contains(&parents));
            counts.insert(parents);
        }
        assert_eq!(counts.len(), 4);
    }
    #[test]
    fn base_art_direction() {
        let saved: Project = serde_json::from_str(include_str!("orange.json")).unwrap();
        assert_eq!(Project::default(), saved);
        assert_eq!(saved.seed, 558397);
        assert_eq!(saved.curves[1].percent(53), 0);
        assert_eq!(saved.curves[38].percent(25), 33);
        assert_eq!(saved.fx.enabled, [false, false]);
        assert_eq!(saved.fx.stage(1), (10, 0., 0.77));
        assert_eq!(saved.curves[0].percent(12), 118);
        for n in 1..6 {
            // The original six combustion presets share the orange base.
            let p = Project::preset(n);
            assert_eq!(
                (
                    p.fx.size,
                    p.fx.trail,
                    p.shading.shadow,
                    p.shading.glow,
                    p.shading.sun,
                    p.scatter
                ),
                (
                    saved.fx.size,
                    saved.fx.trail,
                    saved.shading.shadow,
                    saved.shading.glow,
                    saved.shading.sun,
                    saved.scatter
                )
            );
            assert_eq!(
                (p.grid, p.size, p.frames, p.fps, p.elevation, p.yaw),
                (
                    saved.grid,
                    saved.size,
                    saved.frames,
                    saved.fps,
                    saved.elevation,
                    saved.yaw
                )
            );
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
        b.shading.shadow = 10.01;
        assert!(!b.valid());
    }
    #[test]
    fn expanded_parameters() {
        let mut p = Project::preset(0);
        p.fire = 8.;
        p.smoke = 10.;
        p.vortex = 10.;
        p.detail = 9.;
        p.spikes = 5.;
        p.curl = 10.;
        p.wind = -5.;
        p.zoom = 10.;
        p.offset = -2.5;
        p.elevation = 450.;
        p.yaw = 900.;
        p.shading.warmth = 8.;
        p.shading.breakup = 10.;
        p.shading.billows = 10.;

        p.fx.size = 15.;
        p.fx.duration = 180;
        p.fx.gain = [8., 8.];
        p.fx.scale = [6., 6.];
        p.fps = 300;
        for track in &mut p.curves {
            *track = Track::shape(&[(0, 100), (12, 1000)]);
        }
        assert!(p.valid());
        let loaded: Project = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert_eq!(loaded, p);
        let q = loaded.evaluated(12);
        assert_eq!(q.fire, 80.);
        assert_eq!(q.fx.duration, 1800);
        let data = q.uniforms(12, 512);
        assert!(data.iter().flatten().all(|v| v.is_finite()));
        assert!((12..12 + BRANCHES * 3).step_by(3).all(|i| data[i][3] > 0.));
        p.fire = 8.01;
        assert!(!p.valid());
    }
    #[test]
    fn dynamic_length() {
        let mut p = Project::preset(4);
        p.resize(MAX_FRAMES);
        assert_eq!(p.last, MAX_FRAMES - 1);
        p.fx.delay = [170, 4078];
        p.curves[25] = Track::shape(&[(1200, 65), (MAX_FRAMES - 1, 140)]);
        assert!(p.valid());
        let loaded: Project = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert_eq!(p, loaded);
        assert_eq!(loaded.evaluated(MAX_FRAMES - 1).fx.size, 2.8);
        p.resize(8);
        assert_eq!(p.fx.delay, [5, 6]);
        assert!(p.valid());
        p.resize(144);
        p.first = 12;
        p.last = 123;
        p.resize(200);
        assert_eq!((p.first, p.last), (12, 123));
        p.resize(MAX_FRAMES);
        assert_eq!(p.curves[25].percent(MAX_FRAMES - 1), 140);
        p.frames = MAX_FRAMES + 1;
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
