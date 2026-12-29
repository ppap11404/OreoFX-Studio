// SPDX-License-Identifier: GPL-3.0-only
//! A project keeps the primary solver and camera at the root. Clips with
//! their own simulation own a flat snapshot of its settings, never a tree.
use crate::{
    animation::{Ease, Track},
    mesh::ORIGIN,
    particles::Emitter,
    project::{GRIDS, MAX_FRAMES, Project},
    vdb::Clip,
};
use glam::{EulerRot, Mat4, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_LAYERS: usize = 24;
pub const MAX_JETS: usize = 12;
pub const MAX_SOLVERS: usize = 3;
pub const MAX_FIELDS: usize = 4;

#[derive(Debug, Copy, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub enum Blend {
    #[default]
    Normal,
    Add,
    Screen,
    Multiply,
    Erase,
}
impl Blend {
    pub const ALL: [Self; 5] = [
        Self::Normal,
        Self::Add,
        Self::Screen,
        Self::Multiply,
        Self::Erase,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Normal => "正常",
            Self::Add => "相加",
            Self::Screen => "滤色",
            Self::Multiply => "正片叠底",
            Self::Erase => "擦除",
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Pose {
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: f32,
    pub opacity: f32,
    pub tint: [u8; 3],
    pub gain: f32,
    pub ease: Ease,
}
impl Default for Pose {
    fn default() -> Self {
        Self {
            position: [0.; 3],
            rotation: [0.; 3],
            scale: 1.,
            opacity: 1.,
            tint: [255; 3],
            gain: 1.,
            ease: Ease::Smooth,
        }
    }
}
impl Pose {
    pub fn valid(&self) -> bool {
        self.position.iter().all(|x| x.abs() <= 16.)
            && self.rotation.iter().all(|x| x.abs() <= 7200.)
            && (0.01..=16.).contains(&self.scale)
            && (0.0..=1.).contains(&self.opacity)
            && (0.0..=10.).contains(&self.gain)
    }
    pub fn model(self) -> Mat4 {
        let pivot = Vec3::from(ORIGIN);
        let [x, y, z] = self.rotation.map(f32::to_radians);
        let rotation = Quat::from_euler(EulerRot::YXZ, y, x, z);
        Mat4::from_scale_rotation_translation(
            Vec3::splat(self.scale),
            rotation,
            Vec3::from(self.position) + pivot - rotation * pivot * self.scale,
        )
    }
    pub fn particle_model(self) -> Mat4 {
        self.model() * Mat4::from_translation(ORIGIN.into())
    }
    pub fn lerp(self, b: Self, t: f32) -> Self {
        let f = match self.ease {
            Ease::Hold => 0.,
            Ease::Linear => t,
            _ => t * t * (3. - 2. * t),
        };
        let mix = |x: f32, y: f32| x + (y - x) * f;
        Self {
            position: std::array::from_fn(|i| mix(self.position[i], b.position[i])),
            rotation: std::array::from_fn(|i| mix(self.rotation[i], b.rotation[i])),
            scale: mix(self.scale, b.scale),
            opacity: mix(self.opacity, b.opacity),
            tint: std::array::from_fn(|i| mix(self.tint[i] as f32, b.tint[i] as f32).round() as u8),
            gain: mix(self.gain, b.gain),
            ease: self.ease,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Strip {
    pub id: u32,
    pub name: String,
    pub enabled: bool,
    pub solo: bool,
    pub locked: bool,
    pub start: usize,
    pub end: Option<usize>,
    pub trim: usize,
    pub source_frames: Option<usize>,
    pub speed: f32,
    pub rate: Track,
    pub reverse: bool,
    pub repeat: bool,
    pub fade_in: usize,
    pub fade_out: usize,
    pub blend: Blend,
    pub pose: Pose,
    // Transform keys and playback rate are local to the strip and move with it.
    pub keys: BTreeMap<usize, Pose>,
    pub seed: u32,
}
impl Default for Strip {
    fn default() -> Self {
        Self {
            id: 0,
            name: "主效果".into(),
            enabled: true,
            locked: false,
            solo: false,
            start: 0,
            end: None,
            trim: 0,
            source_frames: None,
            speed: 1.,
            rate: Track::default(),
            reverse: false,
            repeat: false,
            fade_in: 0,
            fade_out: 0,
            blend: Blend::Normal,
            pose: Pose::default(),
            keys: BTreeMap::new(),
            seed: 0,
        }
    }
}
impl Strip {
    pub fn valid(&self) -> bool {
        !self.name.trim().is_empty()
            && self.name.chars().count() <= 100
            && self.start < MAX_FRAMES
            && self.end.is_none_or(|k| k >= self.start && k < MAX_FRAMES)
            && self
                .source_frames
                .is_none_or(|n| (1..=MAX_FRAMES).contains(&n))
            && self.trim < MAX_FRAMES
            && self.fade_in < MAX_FRAMES
            && self.fade_out < MAX_FRAMES
            && (0.0..=10.).contains(&self.speed)
            && self.seed <= 999999
            && self.pose.valid()
            && self.keys.iter().all(|(i, p)| *i < MAX_FRAMES && p.valid())
    }
    pub fn last(&self, len: usize) -> usize {
        self.end.unwrap_or(len - 1).min(len - 1)
    }
    pub fn length(&self, len: usize) -> usize {
        (self.last(len) + 1).saturating_sub(self.start)
    }
    pub fn covers(&self, t: usize, len: usize) -> bool {
        t >= self.start && t <= self.last(len)
    }
    pub fn local(&self, t: usize) -> usize {
        t.saturating_sub(self.start)
    }
    pub fn pose_at(&self, local: usize) -> Pose {
        let before = self.keys.range(..=local).next_back();
        let after = self.keys.range(local..).next();
        match (before, after) {
            (Some((&i, &a)), Some((&j, &b))) if j != i => {
                a.lerp(b, (local - i) as f32 / (j - i) as f32)
            }
            (Some((_, &a)), _) => a,
            (_, Some((_, &b))) => b,
            _ => self.pose,
        }
    }
    pub fn sample(&self, t: usize, len: usize) -> Pose {
        let at = self.local(t);
        let mut p = self.pose_at(at);
        if self.fade_in > 0 {
            p.opacity *= (at as f32 / self.fade_in as f32).min(1.);
        }
        if self.fade_out > 0 {
            p.opacity *= (self.last(len).saturating_sub(t) as f32 / self.fade_out as f32).min(1.);
        }
        p
    }
    /// Integrated local speed before trimming, wrapping or reversal. Cache the
    /// prefix sums for random seeks and particle history on very long clips.
    pub(crate) fn elapsed(&self, t: usize) -> f32 {
        self.rate.integral(self.local(t)) * self.speed
    }
    pub(crate) fn sample_time(&self, elapsed: f32, source_len: usize) -> usize {
        let at = elapsed.round() as usize + self.trim;
        let i = if self.repeat {
            at % source_len
        } else {
            at.min(source_len - 1)
        };
        if self.reverse { source_len - 1 - i } else { i }
    }
    pub fn source_time(&self, t: usize, source_len: usize) -> usize {
        self.sample_time(self.elapsed(t), source_len)
    }
    pub fn source_times(&self, len: usize, source_len: usize) -> Vec<usize> {
        let mut clock = 0.0f32;
        (0..len)
            .map(|t| {
                let i = self.sample_time(clock * self.speed, source_len);
                if t >= self.start {
                    clock += self.rate.sample(self.local(t) as f32 + 0.5) * 0.01;
                }
                i
            })
            .collect()
    }
    pub fn move_to(&mut self, to: usize, len: usize) {
        let count = self.length(len).max(1);
        self.start = to.min(len.saturating_sub(count));
        self.end = Some((self.start + count - 1).min(len - 1));
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Jet {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<std::sync::Arc<crate::procedural::Field>>,
    pub radius: f32,
    pub density: f32,
    pub heat: f32,
    pub fuel: f32,
    pub velocity: [f32; 3],
    pub turbulence: f32,
    pub swirl: f32,
}
impl Default for Jet {
    fn default() -> Self {
        Self {
            field: None,
            radius: 0.105,
            density: 1.,
            heat: 1.05,
            fuel: 0.78,
            velocity: [0., 0.046, 0.],
            turbulence: 0.8,
            swirl: 0.2,
        }
    }
}
impl Jet {
    fn valid(&self) -> bool {
        (0.001..=2.).contains(&self.radius)
            && [self.density, self.heat, self.fuel, self.turbulence]
                .iter()
                .all(|x| (0.0..=10.).contains(x))
            && self.swirl.abs() <= 10.
            && self.velocity.iter().all(|x| x.abs() <= 1.)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub enum Content {
    Effect(Box<Project>),
    Particles(Box<Emitter>),
    Liquid(Box<crate::liquid::Liquid>),
    // Injectors contribute to the shared base solver, including its persistent velocity.
    Jet(Jet),
    Vdb(Clip),
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Layer {
    pub strip: Strip,
    pub content: Content,
}
impl Layer {
    pub fn kind(&self) -> &'static str {
        match &self.content {
            Content::Effect(p) if p.orb.enabled => "穹顶",
            Content::Effect(p) if p.electric.enabled => "电弧",
            Content::Effect(p) if p.shading.show_smoke || p.shading.show_fire => "体积",
            Content::Effect(p) if p.fx.wave => "波环",
            Content::Effect(_) => "火星",
            Content::Vdb(_) => "VDB",
            Content::Jet(j) if j.field.is_some() => "场",
            Content::Jet(_) => "发射",
            Content::Particles(_) => "粒子",
            Content::Liquid(e) => e.kind.label(),
        }
    }
    pub fn solver(&self) -> bool {
        matches!(&self.content,Content::Effect(p) if p.solver())
    }
    pub fn valid(&self) -> bool {
        self.strip.id != 0
            && self.strip.valid()
            && match &self.content {
                Content::Effect(p) => p.stack.independent_effect() && p.scene.empty() && p.valid(),
                Content::Particles(e) => e.valid(),
                Content::Liquid(e) => e.valid(),
                Content::Jet(j) => j.valid(),
                Content::Vdb(v) => v.valid(),
            }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Stack {
    pub base: Strip,
    pub layers: Vec<Layer>,
    pub draft: u32,
    pub loop_blend: usize,
    pub backwards: bool,
    pub apng_loop: bool,
    pub post: crate::post::Post,
    pub graph: crate::graph::Graph,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hold: Option<crate::preserve::Hold>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub events: Option<Box<crate::cues::Recipe>>,
}
impl Stack {
    // An independent solver can take its own animated injectors with it.
    // Keep the composition graph one level deep, even for imported projects.
    fn independent_effect(&self) -> bool {
        self.simple()
            || (!self.layers.is_empty()
                && self.layers.len() <= MAX_JETS
                && self
                    .layers
                    .iter()
                    .all(|l| matches!(l.content, Content::Jet(_)))
                && *self
                    == Self {
                        layers: self.layers.clone(),
                        apng_loop: self.apng_loop,
                        ..Self::default()
                    })
    }
    pub fn simple(&self) -> bool {
        self.layers.is_empty()
            && *self
                == Self {
                    apng_loop: self.apng_loop,
                    ..Self::default()
                }
    }
    pub fn valid(&self) -> bool {
        let mut ids = BTreeSet::new();
        self.layers.len() <= MAX_LAYERS
            && self.events.as_ref().is_none_or(|q| q.valid())
            && self.base.id == 0
            && self.base.valid()
            && (self.draft == 0 || GRIDS.contains(&self.draft))
            && self.loop_blend < MAX_FRAMES
            && self.layers.iter().filter(|l| l.solver()).count() <= MAX_SOLVERS
            && self
                .layers
                .iter()
                .filter(|l| matches!(l.content, Content::Jet(_)))
                .count()
                <= MAX_JETS
            && self
                .injectors()
                .filter(|l| matches!(&l.content, Content::Jet(j) if j.field.is_some()))
                .count()
                <= crate::procedural::MAX_SOURCES
            && self
                .layers
                .iter()
                .filter(|l| matches!(l.content, Content::Vdb(_)))
                .count()
                <= MAX_FIELDS
            && self
                .layers
                .iter()
                .all(|l| ids.insert(l.strip.id) && l.valid())
            && self.post.valid()
            && self.graph.valid()
            && self.graph.valid_layers(
                std::iter::once(0).chain(
                    self.layers
                        .iter()
                        .filter(|l| !matches!(l.content, Content::Jet(_)))
                        .map(|l| l.strip.id),
                ),
            )
    }
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Strip> {
        std::iter::once(&self.base).chain(self.layers.iter().map(|l| &l.strip))
    }
    pub fn get(&self, id: u32) -> Option<&Strip> {
        self.iter().find(|s| s.id == id)
    }
    pub fn get_mut(&mut self, id: u32) -> Option<&mut Strip> {
        if id == 0 {
            Some(&mut self.base)
        } else {
            self.layer_mut(id).map(|l| &mut l.strip)
        }
    }
    pub fn layer(&self, id: u32) -> Option<&Layer> {
        self.layers.iter().find(|l| l.strip.id == id)
    }
    pub fn layer_mut(&mut self, id: u32) -> Option<&mut Layer> {
        self.layers.iter_mut().find(|l| l.strip.id == id)
    }
    pub fn solo(&self) -> bool {
        self.iter().any(|s| s.solo && s.enabled)
    }
    pub fn active(&self, s: &Strip) -> bool {
        s.enabled && (!self.solo() || s.solo)
    }
    pub fn base_active(&self) -> bool {
        self.active(&self.base)
            || self
                .layers
                .iter()
                .any(|l| matches!(l.content, Content::Jet(_)) && l.strip.enabled && l.strip.solo)
    }
    pub fn injectors(&self) -> impl Iterator<Item = &Layer> {
        self.layers
            .iter()
            .filter(|l| matches!(l.content, Content::Jet(_)))
    }
    pub fn next_id(&self) -> u32 {
        // A removed source or generated track may still be referenced in
        // the recipe. Never silently follow a new track with a recycled ID.
        (1..=u32::MAX)
            .find(|id| {
                self.get(*id).is_none()
                    && self.events.as_ref().is_none_or(|p| {
                        !p.generated
                            .iter()
                            .any(|f| f.layer == *id || f.source == Some(*id))
                            && !p.events.iter().any(|e| e.layer == Some(*id))
                    })
            })
            .unwrap()
    }
    pub fn insert(&mut self, mut layer: Layer) -> Result<u32, String> {
        let id = self.next_id();
        layer.strip.id = id;
        if self.layers.len() >= MAX_LAYERS {
            return Err("最多可添加 24 条轨道".into());
        }
        if layer.solver() && self.layers.iter().filter(|l| l.solver()).count() >= MAX_SOLVERS {
            return Err("独立体积层已满，可用共享发射源添加火焰和烟雾".into());
        }
        self.layers.push(layer);
        if !self.valid() {
            self.layers.pop();
            return Err("图层参数或图层数量超出限制".into());
        }
        Ok(id)
    }
    pub fn unlocked(&self, id: u32) -> Result<(), String> {
        let strip = self.get(id).ok_or("找不到指定图层")?;
        if strip.locked {
            Err("请先解锁图层".into())
        } else {
            Ok(())
        }
    }
    pub fn move_layer(&mut self, id: u32, index: usize) -> Result<(), String> {
        self.unlocked(id)?;
        let from = self
            .layers
            .iter()
            .position(|l| l.strip.id == id)
            .ok_or("主效果始终位于底部")?;
        if index >= self.layers.len() {
            return Err("图层顺序超出范围".into());
        }
        let l = self.layers.remove(from);
        self.layers.insert(index, l);
        Ok(())
    }
    pub fn remove(&mut self, id: u32) -> Result<(), String> {
        self.unlocked(id)?;
        if id == 0 {
            return Err("主效果可隐藏，不能移除".into());
        }
        self.layers.retain(|l| l.strip.id != id);
        self.graph.remove_layer(id);
        Ok(())
    }
    pub fn isolated(&mut self, id: u32) -> Result<(), String> {
        if self.get(id).is_none() {
            return Err("图层不存在".into());
        }
        let fire = self
            .layer(id)
            .is_some_and(|l| matches!(l.content, Content::Jet(_)));
        // An isolated layer needs its own source alpha. In particular an
        // Erase mask would otherwise erase an already transparent backdrop.
        self.hold = None;
        self.events = None;
        self.get_mut(id).unwrap().blend = Blend::Normal;
        if fire {
            self.base.blend = Blend::Normal;
        }
        self.base.solo = id == 0;
        self.base.enabled = id == 0 || fire;
        for l in &mut self.layers {
            l.strip.solo = l.strip.id == id;
            l.strip.enabled = l.strip.solo
                || (id == 0 && matches!(l.content, Content::Jet(_)) && l.strip.enabled);
            if id == 0 && l.strip.enabled {
                l.strip.solo = true;
            }
        }
        self.graph = Default::default();
        Ok(())
    }
}
pub const KINDS: [(&str, &str); 15] = [
    ("volume", "独立烟火"),
    ("jet", "共享发射源"),
    ("smoke", "浓烟"),
    ("fire", "火焰"),
    ("particles", "飞散火星"),
    ("swirl", "能量旋涡"),
    ("flow", "随烟漂浮"),
    ("trail", "彗星拖尾"),
    ("wave", "冲击波"),
    ("vapor", "腾空白烟"),
    ("electric", "电流"),
    ("orb", "超时空球"),
    ("splash", "水面爆炸"),
    ("underwater", "水下爆炸"),
    ("water_jet", "液体喷射"),
];
impl Project {
    pub fn solver(&self) -> bool {
        (self.shading.show_fire || self.shading.show_smoke) && (!self.shading.mushroom || self.fluid.advanced)
    }
    pub fn preview_grid(&self) -> u32 {
        if self.stack.draft == 0 {
            self.grid
        } else {
            self.grid.min(self.stack.draft)
        }
    }
    pub fn flat(&self) -> Self {
        let mut p = self.clone();
        p.stack = Stack::default();
        p.exchange = None;
        p.stage = None;
        p.stage_clip = None;
        p.solver_obstacles=None;
        p.simulation = None;
        p.channels = None;
        p.brief.clear();
        p.finish = Default::default();
        p.scene = Default::default();
        p
    }
    pub fn copy_layer(&mut self, id: u32) -> Result<u32, String> {
        let mut layer = if id == 0 {
            Layer {
                strip: self.stack.base.clone(),
                content: Content::Effect(Box::new(self.flat())),
            }
        } else {
            self.stack.layer(id).ok_or("没有此图层")?.clone()
        };
        if id == 0 {
            layer.strip.seed = self.seed;
            if let Content::Effect(e) = &mut layer.content {
                e.fluid.jets_only = false;
            }
        }
        layer.strip.solo = false;
        layer.strip.locked = false;
        layer.strip.name = format!(
            "{} 副本",
            layer.strip.name.chars().take(90).collect::<String>()
        );
        self.stack.insert(layer)
    }
    pub fn add_layer(&mut self, kind: &str, preset: usize) -> Result<u32, String> {
        let name = KINDS
            .iter()
            .find(|(k, _)| *k == kind)
            .ok_or("未知的图层类型")?
            .1;
        if preset >= crate::project::PRESETS.len() {
            return Err("未知的效果预设".into());
        }
        let id = self.stack.next_id();
        let mut strip = Strip {
            name: format!("{name} {id}"),
            seed: self.seed.wrapping_add(7919u32.wrapping_mul(id)) % 1_000_000,
            ..Default::default()
        };
        let content = match kind {
            "jet" => Content::Jet(Jet::default()),
            "splash" | "underwater" | "water_jet" => Content::Liquid(Box::new(
                crate::liquid::Liquid::new(crate::liquid::Kind::parse(kind).unwrap()),
            )),
            "particles" | "flow" | "swirl" | "trail" => Content::Particles(Box::new(match kind {
                "flow" => Emitter::smoke(),
                "swirl" => Emitter::swirl(),
                "trail" => Emitter::trail(),
                _ => Emitter::default(),
            })),
            _ => {
                let mut p = Self::preset(if kind == "orb" {
                    6
                } else if kind == "smoke" {
                    2
                } else {
                    preset
                });
                p.grid = self.grid;
                if kind != "orb" {
                    p.resize(self.frames);
                }
                if kind != "volume" && kind != "orb" {
                    p.shading.show_fire = kind == "fire";
                    p.shading.show_smoke = kind == "smoke";
                    p.shading.show_sparks = false;
                    p.fx.wave = matches!(kind, "wave" | "vapor");
                    p.fx.vapor = kind == "vapor";
                    p.electric.enabled = kind == "electric";
                    p.orb.enabled = false;
                    if kind == "vapor" {
                        p.fx.duration = 28;
                        p.fx.width = 1.05;
                        p.fx.radius = 0.7;
                    }
                }
                if kind == "volume" {
                    strip.name = format!("{} {id}", crate::project::PRESETS[preset]);
                }
                p.seed = strip.seed;
                Content::Effect(Box::new(p))
            }
        };
        self.stack.insert(Layer { strip, content })
    }
    pub fn inject_words(&self, t: usize) -> Vec<[f32; 4]> {
        let mut words = Vec::with_capacity(MAX_JETS * 3);
        for l in self.stack.injectors() {
            if !self.stack.active(&l.strip) || !l.strip.covers(t, self.frames) {
                continue;
            }
            let Content::Jet(j) = &l.content else {
                continue;
            };
            if j.field.is_some() {
                continue;
            }
            let pose = l.strip.sample(t, self.frames);
            let model = pose.particle_model();
            let loc = model.transform_point3(Vec3::ZERO);
            let vel = model.transform_vector3(j.velocity.into()) / pose.scale;
            let power = pose.opacity * pose.gain;
            if power <= 0. {
                continue;
            }
            words.push([loc.x, loc.y, loc.z, j.radius * pose.scale]);
            words.push([vel.x, vel.y, vel.z, j.turbulence]);
            words.push([j.density * power, j.heat * power, j.fuel * power, j.swirl]);
        }
        words.resize(MAX_JETS * 3, [0.; 4]);
        words
    }
}

// Speed changes affect independent sources at their original frame rate.
// Stretching the primary timeline moves its parameter keys and stage triggers.
impl Project {
    pub fn stretch(&mut self, to: usize) -> Result<(), String> {
        if !(8..=MAX_FRAMES).contains(&to) {
            return Err("总帧数须在 8 到 20480 之间".into());
        }
        if self.frames == to {return Ok(())}
        // Behavior expressions can schedule events at arbitrary source ticks.
        // Moving only the editor keys would desync those events and contacts.
        if self.simulation.as_ref().is_some_and(|s|!s.emitters.is_empty()) {
            return Err("可编程系统使用逐帧事件。请用帧率调整整体速度，或关闭拉伸后裁剪、扩展帧数。".into());
        }
        let mut q = self.clone();
        let from = self.frames - 1;
        let end = to - 1;
        let frame = |x: usize| ((x * end + from / 2) / from).min(MAX_FRAMES - 1);
        let ratio = from as f32 / end as f32;
        q.resize(to);
        q.first = frame(self.first).min(end - 1);
        q.last = frame(self.last).clamp(q.first + 1, end);
        q.stack.loop_blend = frame(self.stack.loop_blend).min(to / 2);
        if !self.stack.base.locked {
            for t in &mut q.curves {
                *t = t.stretched(from, end);
            }
            q.fx.delay[0] = frame(self.fx.delay[0]).clamp(3, to - 3);
            q.fx.delay[1] = frame(self.fx.delay[1]).clamp(q.fx.delay[0] + 1, to - 2);
            q.fx.duration = frame(self.fx.duration as usize).clamp(1, 180) as u16;
            q.shading.mist_tail = frame(self.shading.mist_tail).min(to - 8);
            for m in q.scene.collider.iter_mut().chain(q.scene.others.iter_mut()) {
                m.start = frame(m.start);
                m.speed = (m.speed * ratio).min(8.);
                m.keys = std::mem::take(&mut m.keys)
                    .into_iter()
                    .map(|(t, pose)| (frame(t), pose))
                    .collect();
            }
        }
        let change = |s: &mut Strip| {
            s.start = frame(s.start);
            s.end = s.end.map(frame);
            s.fade_in = frame(s.fade_in);
            s.fade_out = frame(s.fade_out);
            s.rate = s.rate.stretched(from, end);
            s.keys = std::mem::take(&mut s.keys)
                .into_iter()
                .map(|(t, pose)| (frame(t), pose))
                .collect();
        };
        if !q.stack.base.locked {
            change(&mut q.stack.base);
            q.stack.base.trim = frame(self.stack.base.trim);
        }
        for layer in &mut q.stack.layers {
            let s = &mut layer.strip;
            if s.locked {
                continue;
            }
            if matches!(layer.content, Content::Particles(_) | Content::Liquid(_))
                && s.source_frames.is_none()
            {
                s.source_frames = Some(s.length(from + 1).max(1));
            }
            if !matches!(layer.content, Content::Jet(_)) {
                s.speed = (s.speed * ratio).min(10.);
            }
            change(s);
        }
        if let Some(mut recipe) = q.stack.events.take() {
            recipe.retime(self, &q, frame)?;
            q.stack.events = Some(recipe);
        }
        if !q.valid() {
            return Err("重排后的时间轴超出范围，请减小缩放比例".into());
        }
        *self = q;
        Ok(())
    }
    pub fn insert_vdb(&mut self, v: Clip, at: usize) -> Result<u32, String> {
        let start = at.min(MAX_FRAMES - v.len());
        let last = start + v.len() - 1;
        let strip = Strip {
            start,
            end: if v.len() > 1 { Some(last) } else { None },
            seed: self.seed,
            name: v.name.chars().take(90).collect::<String>(),
            ..Default::default()
        };
        let id = self.stack.insert(Layer {
            strip,
            content: Content::Vdb(v),
        })?;
        if last >= self.frames {
            self.resize(last + 1);
        }
        Ok(id)
    }
    pub fn layer_source_length(&self, id: u32) -> usize {
        self.stack
            .layer(id)
            .map_or(self.frames, |l| match &l.content {
                Content::Effect(q) => q.frames,
                Content::Vdb(v) => v.len(),
                _ => l
                    .strip
                    .source_frames
                    .unwrap_or_else(|| l.strip.length(self.frames).max(1)),
            })
    }
    pub fn solo_export(&self, id: u32) -> Result<Self, String> {
        let mut p = self.clone();
        p.stack.isolated(id)?;
        // Shared channel bakes stay alive, but global renderers belong to their own pass.
        p.retain_obstacles();
        p.simulation = None;
        if p.stack
            .layer(id)
            .is_some_and(|l| matches!(l.content, Content::Jet(_)))
        {
            p.fluid.jets_only = true;
        }
        // Isolated particle exports still need the same force field. Keep its
        // dependencies alive with zero optical density, without copying smoke
        // or its shadows into the isolated pass.
        if self.stack.base_active()
            && self.solver()
            && self
                .stack
                .layer(id)
                .is_some_and(|l| matches!(&l.content,Content::Particles(e) if e.flow>0.))
        {
            p.stack.base.enabled = true;
            p.stack.base.solo = true;
            p.stack.base.pose.opacity = 0.;
            for k in p.stack.base.keys.values_mut() {
                k.opacity = 0.;
            }
            for jet in self
                .stack
                .injectors()
                .filter(|l| self.stack.active(&l.strip))
            {
                let strip = p.stack.get_mut(jet.strip.id).unwrap();
                strip.enabled = true;
                strip.solo = true;
            }
        }
        Ok(p)
    }
}
