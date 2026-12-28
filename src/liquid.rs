// SPDX-License-Identifier: GPL-3.0-only
//! Free liquid in layer coordinates (+Y up). An emitter and the receiving
//! free surface share one clock; a rewind replays the same contact events.
use crate::{
    animation::Track,
    field::Field,
    layers::{Content, Pose, Strip},
    project::{MAX_FRAMES, Project},
};
use glam::{Mat4, Vec2, Vec3, Vec3Swizzles};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};

mod binding;
pub use binding::Source;
mod inspector;
mod shade;
mod solver;
#[cfg(test)]
mod tests;
pub(crate) use inspector::edit;
use solver::{Scratch, World};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Splash,
    Underwater,
    Stream,
}
impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Splash => "水面爆炸",
            Self::Underwater => "水下爆炸",
            Self::Stream => "液体喷射",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "splash" | "water" | "surface" => Some(Self::Splash),
            "underwater" => Some(Self::Underwater),
            "stream" | "water_jet" | "jet" => Some(Self::Stream),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Pulse {
    pub frame: usize,
    pub position: [f32; 2],
    pub radius: f32,
    pub energy: f32,
    pub froth: f32,
    pub splash: f32,
}
impl Default for Pulse {
    fn default() -> Self {
        Self {
            frame: 0,
            position: [0.; 2],
            radius: 0.073,
            energy: 1.,
            froth: 1.,
            splash: 0.,
        }
    }
}
impl Pulse {
    fn valid(&self) -> bool {
        self.frame < MAX_FRAMES
            && self.position.iter().all(|x| x.abs() <= 2.)
            && (0.006..=0.85).contains(&self.radius)
            && self.energy.abs() <= 6.
            && (0.0..=5.).contains(&self.froth)
            && (0.0..=3.).contains(&self.splash)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Liquid {
    pub kind: Kind,
    pub count: u32,
    pub cells: u32,
    pub substeps: u32,
    pub duration: u32,
    pub radius: f32,
    pub speed: f32,
    pub spread: f32,
    pub heading: f32,
    pub pitch: f32,
    pub depth: f32,
    pub nozzle: [f32; 3],
    pub wind: [f32; 3],
    pub gravity: f32,
    pub drag: f32,
    pub turbulence: f32,
    pub viscosity: f32,
    pub tension: f32,
    pub pressure: f32,
    pub buoyancy: f32,
    pub waves: f32,
    pub damping: f32,
    pub foam: f32,
    pub secondary: f32,
    pub spray: f32,
    pub mist: f32,
    pub bubbles: f32,
    pub flash: f32,
    pub glint: f32,
    pub clarity: f32,
    pub thickness: f32,
    pub opacity: f32,
    pub color: [u8; 3],
    pub crest: [u8; 3],
    pub show_surface: bool,
    pub collision: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub pulses: Vec<Pulse>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub curves: BTreeMap<String, Track>,
}
impl Default for Liquid {
    fn default() -> Self {
        Self {
            kind: Kind::Splash,
            count: 11400,
            cells: 192,
            substeps: 2,
            duration: 7,
            radius: 0.133,
            speed: 1.,
            spread: 1.,
            heading: 0.,
            pitch: 34.,
            depth: 0.49,
            nozzle: [-0.562, 0.125, 0.],
            wind: [0.; 3],
            gravity: 1.,
            drag: 1.,
            turbulence: 1.,
            viscosity: 0.26,
            tension: 0.54,
            pressure: 0.75,
            buoyancy: 1.,
            waves: 1.,
            damping: 1.,
            foam: 0.84,
            secondary: 1.,
            spray: 1.,
            mist: 1.54,
            bubbles: 1.,
            flash: 0.2,
            glint: 0.87,
            clarity: 0.76,
            thickness: 1.,
            opacity: 1.,
            color: [39, 132, 162],
            crest: [231, 250, 253],
            show_surface: true,
            collision: true,
            source: None,
            pulses: Vec::new(),
            curves: BTreeMap::new(),
        }
    }
}
macro_rules! channels {
    ($(($key:ident,$title:literal,$min:expr,$max:expr,$sim:literal)),* $(,)?) => {
        pub const CONTROLS:&[(&str,&str,f32,f32,bool)]=&[$((stringify!($key),$title,$min,$max,$sim),)*];
        impl Liquid {
            pub fn channel(&mut self,name:&str)->Option<&mut f32>{
                match name {$(stringify!($key)=>Some(&mut self.$key),)* _=>None}
            }
            fn allowed(&self)->bool{true $(&& ($min..=$max).contains(&self.$key))*}
            fn clear_color_controls(&mut self) {
                $(if !$sim { self.$key=0.;self.curves.remove(stringify!($key)); })*
            }
        }
    }
}
channels! {
    (speed,"喷出速度",0.,3.,true),
    (radius,"源半径",0.006,0.55,true),
    (spread,"扩散",0.,3.,true),
    (heading,"水平角", -360.,360.,true),
    (pitch,"仰角",-80.,90.,true),
    (depth,"起爆深度",0.04,1.6,true),
    (gravity,"重力",0.01,4.,true),
    (drag,"介质阻力",0.,6.,true),
    (turbulence,"湍流",0.,4.,true),
    (viscosity,"黏度",0.,3.,true),
    (tension,"表面张力",0.,3.,true),
    (pressure,"液体压力",0.,3.,true),
    (buoyancy,"气泡浮力",0.,4.,true),
    (waves,"涟漪强度",0.,4.,true),
    (damping,"水波衰减",0.05,6.,true),
    (secondary,"回落飞溅",0.,3.,true),
    (spray,"碎水滴",0.,3.,true),
    (mist,"水雾",0.,3.,false),
    (foam,"白沫",0.,4.,false),
    (bubbles,"气泡亮度",0.,4.,false),
    (flash,"水下闪光",0.,4.,false),
    (glint,"反光",0.,5.,false),
    (clarity,"通透度",0.,1.,false),
    (thickness,"水体厚度",0.08,4.,false),
    (opacity,"不透明度",0.,1.,false),
}
impl Liquid {
    pub fn new(kind: Kind) -> Self {
        match kind {
            Kind::Splash => Self::default(),
            Kind::Underwater => Self {
                kind,
                count: 7400,
                duration: 11,
                depth: 0.462,
                buoyancy: 1.28,
                gravity: 1.,
                drag: 1.1,
                flash: 1.25,
                color: [12, 96, 131],
                crest: [196, 248, 255],
                glint: 1.08,
                mist: 1.45,
                ..Default::default()
            },
            Kind::Stream => Self {
                kind,
                count: 15400,
                duration: 49,
                radius: 0.029,
                speed: 1.0,
                spread: 0.74,
                viscosity: 0.71,
                pressure: 0.49,
                tension: 1.12,
                glint: 1.14,
                foam: 0.62,
                mist: 0.72,
                flash: 0.,
                ..Default::default()
            },
        }
    }
    pub fn valid(&self) -> bool {
        self.allowed()
            && (128..=48000).contains(&self.count)
            && (64..=384).contains(&self.cells)
            && (1..=5).contains(&self.substeps)
            && (1..=20480).contains(&self.duration)
            && self
                .source
                .as_ref()
                .is_none_or(|s| self.kind == Kind::Stream && s.valid())
            && self.nozzle.iter().all(|x| x.abs() <= 3.)
            && self.wind.iter().all(|x| x.abs() <= 4.)
            && self
                .curves
                .keys()
                .all(|k| CONTROLS.iter().any(|c| c.0 == k))
            && self.pulses.len() <= 32
            && self.pulses.iter().all(Pulse::valid)
    }
    pub fn at(&self, i: usize) -> Self {
        let mut e = self.clone();
        for (k, curve) in &self.curves {
            if let Some(c) = CONTROLS.iter().find(|c| c.0 == k) {
                let q = e.channel(k).unwrap();
                *q = (*q * curve.sample(i as f32) * 0.01).clamp(c.2, c.3);
            }
        }
        e
    }
    fn dynamics(&self) -> Self {
        let mut key = self.clone();
        key.clear_color_controls();
        key.color = [0; 3];
        key.crest = [0; 3];
        key.show_surface = false;
        key
    }
}
pub fn project(family: &str, seed: u32) -> Result<Project, String> {
    let kind = Kind::parse(family).ok_or("Liquid family must be splash, underwater or stream")?;
    let mut p = Project::preset(0);
    let (frames, zoom, offset, fade) = match kind {
        Kind::Splash => (74, 0.844, 0.056, 18),
        Kind::Underwater => (85, 0.838, -0.286, 21),
        Kind::Stream => (89, 0.899, -0.157, 17),
    };
    p.resize(frames);
    p.first = 0;
    p.last = frames - 1;
    p.size = 768;
    p.grid = 128;
    p.seed = seed % 1_000_000;
    p.fps = 30;
    p.pan = 0.;
    p.yaw = 0.;
    p.elevation = 30.;
    p.zoom = zoom;
    p.offset = offset;
    p.curves = crate::animation::tracks();
    p.shading.sun = -43.;
    p.shading.show_smoke = false;
    p.shading.show_fire = false;
    p.shading.show_sparks = false;
    p.fx.wave = false;
    p.electric.enabled = false;
    p.orb.enabled = false;
    p.stack.base.enabled = false;
    p.stack.base.name = "主烟火 · 停用".into();
    p.stack.apng_loop = false;
    let id = p.add_layer(
        match kind {
            Kind::Splash => "splash",
            Kind::Underwater => "underwater",
            Kind::Stream => "water_jet",
        },
        0,
    )?;
    let layer = p.stack.layer_mut(id).unwrap();
    layer.strip.name = kind.label().into();
    layer.strip.seed = p.seed;
    layer.strip.fade_out = fade;
    if let Content::Liquid(ref mut l) = layer.content {
        if kind == Kind::Stream {
            l.curves.insert(
                "speed".into(),
                Track::shape(&[
                    (0, 96),
                    (6, 99),
                    (16, 101),
                    (23, 94),
                    (33, 101),
                    (40, 97),
                    (46, 82),
                    (50, 42),
                ]),
            );
        }
    }
    if !p.valid() {
        return Err("Invalid liquid template".into());
    }
    Ok(p)
}

// Only physics inputs belong to a simulation key. Appearance, camera, direction
// and output resolution are intentionally free to change on a paused frame.
#[derive(PartialEq)]
struct Inputs {
    dynamics: Liquid,
    seed: u32,
    meshes: Vec<crate::mesh::Collider>,
    emitter: Option<crate::mesh::Collider>,
    placement: Option<(Pose, BTreeMap<usize, Pose>, usize, u16)>,
}
impl Inputs {
    fn new(e: &Liquid, s: &Strip, p: &Project) -> Self {
        let meshes = if e.collision {
            p.scene
                .enabled()
                .filter(|c| c.role != crate::mesh::Role::Emit)
                .cloned()
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let emitter = e.source.as_ref().and_then(|a| a.find(&p.scene)).cloned();
        let placement = (!meshes.is_empty() || emitter.is_some())
            .then(|| (s.pose, s.keys.clone(), s.start, p.fps));
        Self {
            dynamics: e.dynamics(),
            seed: s.seed,
            meshes,
            emitter,
            placement,
        }
    }
}
struct Entry {
    key: Inputs,
    world: World,
    history: VecDeque<World>,
}
#[derive(Default)]
pub struct Pool {
    entries: VecDeque<Entry>,
    scratch: Scratch,
    buffers: shade::Buffers,
}
impl Pool {
    const CAP: usize = 128 << 20;
    fn budget(&mut self) {
        // 4 resident solvers at most, checkpoints share a single byte cap.
        self.entries.truncate(4);
        let mut bytes = self
            .entries
            .iter()
            .map(|e| e.world.bytes() + e.history.iter().map(World::bytes).sum::<usize>())
            .sum::<usize>();
        while bytes > Self::CAP {
            if let Some(s) = self
                .entries
                .iter_mut()
                .rev()
                .find_map(|e| e.history.pop_front())
            {
                bytes = bytes.saturating_sub(s.bytes());
            } else if self.entries.len() > 1 {
                bytes = bytes.saturating_sub(self.entries.pop_back().unwrap().world.bytes());
            } else {
                break;
            }
        }
    }
    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        e: &Liquid,
        p: &Project,
        s: &Strip,
        t: usize,
        pose: Pose,
        width: u32,
        field: &Field,
        active: &mut dyn FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        let src = s.source_frames.unwrap_or_else(|| s.length(p.frames).max(1));
        let i = s.source_time(t, src);
        let key = Inputs::new(e, s, p);
        let index = self.entries.iter().position(|a| a.key == key);
        if let Some(j) = index {
            let entry = self.entries.remove(j).unwrap();
            self.entries.push_front(entry)
        } else {
            self.entries.push_front(Entry {
                key,
                world: World::new(e, s.seed),
                history: VecDeque::new(),
            });
            self.budget();
        }
        let Entry {
            world,
            history,
            key,
        } = self.entries.front_mut().unwrap();
        if world.next > i + 1 {
            *world = history
                .iter()
                .filter(|q| q.next <= i + 1)
                .max_by_key(|q| q.next)
                .cloned()
                .unwrap_or_else(|| World::new(e, s.seed));
        }
        if world.next <= i {
            let mut binding = binding::Binding::new(key);
            while world.next <= i {
                if !active() {
                    return Err("已取消液体计算".into());
                }
                binding.advance(world, &e.at(world.next), s, p.fps, &mut self.scratch);
                if world.next % 10 == 0 && !history.iter().any(|a| a.next == world.next) {
                    while history.len() >= 9
                        || (!history.is_empty()
                            && history.iter().map(World::bytes).sum::<usize>() + world.bytes()
                                > Self::CAP / 3)
                    {
                        history.pop_front();
                    }
                    history.push_back(world.clone());
                }
            }
        }
        let image = shade::draw(
            &e.at(i),
            world,
            p,
            pose.particle_model(),
            width,
            field,
            &mut self.buffers,
        );
        self.budget();
        Ok(image)
    }
}

pub(crate) fn diagnose(
    e: &Liquid,
    p: &Project,
    s: &Strip,
    frames: &[usize],
    mut active: impl FnMut() -> bool,
) -> Result<serde_json::Value, String> {
    use serde_json::json;
    let n = p.layer_source_length(s.id);
    let selected = frames
        .iter()
        .copied()
        .collect::<std::collections::BTreeSet<_>>();
    if frames.is_empty()
        || selected.len() != frames.len()
        || frames.len() > 256
        || selected.last().is_some_and(|k| *k >= n)
    {
        return Err("Choose 1..256 distinct liquid source frames inside the layer".into());
    }
    let input = Inputs::new(e, s, p);
    let mut world = World::new(e, s.seed);
    let mut scratch = Scratch::default();
    let mut binding = binding::Binding::new(&input);
    let mut out = Vec::new();
    for i in 0..=*selected.last().unwrap() {
        if !active() {
            return Err("Liquid analysis cancelled".into());
        }
        binding.advance(&mut world, &e.at(i), s, p.fps, &mut scratch);
        if selected.contains(&i) {
            let y = world.drops.iter().map(|d| d.p.y).fold(0.0f32, f32::max);
            let wave = world
                .surface
                .height
                .iter()
                .map(|h| h.abs())
                .fold(0.0f32, f32::max);
            let area = world
                .surface
                .height
                .iter()
                .filter(|v| v.abs() > 0.0005)
                .count();
            out.push(json!({"frame":i,"particles":world.drops.len(),"height":y,"water_contacts":world.contacts,"mesh_contacts":world.solid_hits,
              "impact_frame":world.first_hit.map(|v|v.0),"impact_position":world.first_hit.map(|v|v.1.to_array()),
              "collision_frame":world.first_solid.map(|v|v.0),"collision_position":world.first_solid.map(|v|v.1.to_array()),
              "secondary":world.secondary,"wave_peak":wave,"wave_area":area as f32/world.surface.scale().powi(2),
              "cavity_radius":if e.kind==Kind::Underwater{Some(world.cavity)}else{None},"breakout":world.breakout}));
        }
    }
    Ok(json!(out))
}

/// Physical trigger in the source clock. A cue follows the local surface or
/// collider, even when the water layer itself is offset or moving.
pub(crate) fn event(
    e: &Liquid,
    p: &Project,
    s: &Strip,
    what: &str,
    mut active: impl FnMut() -> bool,
) -> Result<(usize, [f32; 3]), String> {
    use glam::Vec3;
    let input = Inputs::new(e, s, p);
    let mut world = World::new(e, s.seed);
    let mut scratch = Scratch::default();
    let mut binding = binding::Binding::new(&input);
    let last = s.last(p.frames);
    let mut apex: Option<(usize, Vec3)> = None;
    let length = p.layer_source_length(s.id);
    let times = s.source_times(last + 1, length);
    let end = *times[s.start..]
        .iter()
        .max()
        .ok_or("Event outside active range")?;
    for i in 0..=end {
        if !active() {
            return Err("Event analysis cancelled".into());
        }
        binding.advance(&mut world, &e.at(i), s, p.fps, &mut scratch);
        let event = match what {
            "breakout" => world
                .breakout
                .map(|t| (t, Vec3::new(world.center.x, 0., world.center.z))),
            "contact" => world.first_hit,
            "collision" => world.first_solid,
            "apex" => {
                if let Some(top) = world
                    .drops
                    .iter()
                    .filter(|d| d.phase == solver::Phase::Water)
                    .max_by(|a, b| a.p.y.total_cmp(&b.p.y))
                {
                    if apex.is_none_or(|(_, h)| h.y < top.p.y) {
                        apex = Some((i, top.p))
                    }
                }
                if i == end { apex } else { None }
            }
            _ => return Err("Unknown physical trigger".into()),
        };
        if let Some((t, at)) = event {
            let crossed = |j: usize| {
                times[j] == t
                    || (j > s.start
                        && (times[j - 1] < t && times[j] > t || times[j - 1] > t && times[j] < t))
            };
            let j = (s.start..=last)
                .find(|j| crossed(*j))
                .ok_or("Physical trigger trimmed away")?;
            return Ok((
                j,
                s.pose_at(s.local(j))
                    .particle_model()
                    .transform_point3(at)
                    .to_array(),
            ));
        }
    }
    Err(format!("No {what} in active layer {}", s.id))
}
