// SPDX-License-Identifier: GPL-3.0-only
//! Deterministic, programmable world-space particle systems. The serialized graph
//! contains only typed data and a bounded expression language. Particle/render
//! agreement is by stable ID, not by draw order or screen coverage.
use crate::{colliders::Collider, fx_render::Renderer, project::Project};
use glam::{Mat4, Vec3, Vec4};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::BTreeMap, sync::Arc};

mod api;
mod bindings;
mod compiler;
mod contacts;
mod dynamics;
mod expr;
mod kernel;
mod runtime;
#[cfg(test)]
mod tests;
mod vm;

pub use api::{query, vocabulary};
pub use compiler::compile;
#[allow(unused_imports)]
pub use runtime::{snapshot, snapshot_active};
type Res<T> = Result<T, String>;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Backend {
    #[default]
    Auto,
    Cpu,
    Gpu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Clock {
    Frame,
    Local,
    Age,
    Life,
}

/// Share the editor's exact Bezier interpolation. The compact array form
/// uses the project clock. Life maps the final key to the last live frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Curve {
    Timeline(crate::animation::Track),
    Driven {
        clock: Clock,
        keys: crate::animation::Track,
    },
}
impl Curve {
    fn source(&self) -> (Clock, &crate::animation::Track) {
        match self {
            Self::Timeline(keys) => (Clock::Frame, keys),
            Self::Driven { clock, keys } => (*clock, keys),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct System {
    /// If zero, use the project seed. Avoid camera- and pass-dependent streams.
    pub seed: u32,
    pub backend: Backend,
    pub max_particles: usize,
    pub max_events: usize,
    pub max_depth: u32,
    pub merge_distance: f32,
    pub parameters: BTreeMap<String, Value>,
    pub curves: BTreeMap<String, Curve>,
    pub attributes: BTreeMap<String, Value>,
    pub modules: BTreeMap<String, Vec<Op>>,
    pub system_spawn: Vec<Op>,
    pub system_update: Vec<Op>,
    pub emitters: Vec<Emitter>,
    pub colliders: Vec<Collider>,
    pub signals: Vec<Signal>,
}
impl Default for System {
    fn default() -> Self {
        Self {
            seed: 0,
            backend: Backend::Auto,
            max_particles: 65_536,
            max_events: 8192,
            max_depth: 4,
            merge_distance: 0.,
            parameters: BTreeMap::new(),
            curves: BTreeMap::new(),
            attributes: BTreeMap::new(),
            modules: BTreeMap::new(),
            system_spawn: vec![],
            system_update: vec![],
            emitters: vec![],
            colliders: vec![],
            signals: vec![],
        }
    }
}
impl System {
    pub fn valid(&self) -> bool {
        compiler::Program::new(self).is_ok()
    }
    /// Field and material bindings share the exact component counts used by
    /// Particle::value. Resolve once when opening a channel.
    pub(crate) fn particle_width(&self, key: &str) -> Option<usize> {
        if let Some(value) = self.attributes.get(key) {
            return compiler::Ty::decode(value)
                .ok()
                .map(|(kind, _)| kind.width() as usize);
        }
        match key {
            "position" | "pos" | "velocity" | "vel" | "angle" | "spin" | "normal"
            | "event_velocity" => Some(3),
            "color" => Some(4),
            "age" | "life" | "size" | "t" | "speed" | "distance" | "id" | "parent" | "index"
            | "energy" | "material" | "water" | "hits" | "depth" | "hit_speed" => Some(1),
            _ => None,
        }
    }
}

/// No raw GPU source, implicit file accesses, control-flow loops or dynamic
/// writes. The compiler resolves every name, branch and shape before playback.
#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Op {
    pub op: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub target: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub module: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub channel: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub event: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub when: Option<Value>,
}

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Signal {
    pub frame: usize,
    pub event: String,
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub normal: [f32; 3],
    pub energy: f32,
    pub material: u32,
    pub attributes: BTreeMap<String, Value>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    #[default]
    Point,
    Sphere,
    Surface,
    Hemisphere,
    Ring,
    Cone,
    Box,
    Mesh,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Emitter {
    pub name: String,
    pub enabled: bool,
    /// Independent of simulation. Event-only emitters may be invisible.
    #[serde(skip_serializing_if = "is_visible")]
    pub visible: bool,
    pub seed: u32,
    pub start: usize,
    pub end: Option<usize>,
    /// Total quota spread over duration frames, or per-event burst if on != "".
    pub count: u32,
    pub duration: usize,
    /// Zero for a single emission window, otherwise restart the window every period.
    pub period: usize,
    pub life: f32,
    pub life_spread: f32,
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub shape: Shape,
    pub mesh: usize,
    pub radius: f32,
    pub direction: [f32; 3],
    pub speed: f32,
    pub speed_spread: f32,
    pub spread: f32,
    pub jitter: f32,
    pub size: f32,
    pub size_spread: f32,
    pub color: [f32; 4],
    pub angle: [f32; 3],
    pub spin: [f32; 3],
    pub trail: usize,
    pub marker: String,
    pub follow: bool,
    pub inherit_marker: f32,
    pub gravity: [f32; 3],
    pub drag: f32,
    pub turbulence: f32,
    pub frequency: f32,
    pub collide: bool,
    pub collision_radius: f32,
    pub bounce: f32,
    pub friction: f32,
    pub stick: f32,
    /// Remaining velocity fraction when punching through a surface. Zero bounces.
    pub penetration: f32,
    pub peers: bool,
    pub on: String,
    pub source: String,
    pub delay: usize,
    pub inherit_velocity: f32,
    pub inherit_attributes: bool,
    pub align_normal: bool,
    pub points: Vec<[f32; 3]>,
    pub velocities: Vec<[f32; 3]>,
    pub sizes: Vec<f32>,
    pub variables: BTreeMap<String, Value>,
    pub emitter_spawn: Vec<Op>,
    pub emitter_update: Vec<Op>,
    pub spawn: Vec<Op>,
    pub update: Vec<Op>,
    pub event: Vec<Op>,
    pub collision: Vec<Op>,
    pub death: Vec<Op>,
    pub after: Vec<Op>,
    pub renderers: Vec<Renderer>,
}
fn is_visible(value: &bool) -> bool {
    *value
}
impl Default for Emitter {
    fn default() -> Self {
        Self {
            name: "main".into(),
            enabled: true,
            visible: true,
            seed: 0,
            start: 0,
            end: None,
            count: 1,
            duration: 1,
            period: 0,
            life: 32.,
            life_spread: 0.,
            position: [0.; 3],
            velocity: [0.; 3],
            shape: Shape::Point,
            mesh: 0,
            radius: 0.,
            direction: [0., 1., 0.],
            speed: 0.,
            speed_spread: 0.,
            spread: 180.,
            jitter: 0.,
            size: 0.01,
            size_spread: 0.,
            color: [1.; 4],
            angle: [0.; 3],
            spin: [0.; 3],
            trail: 0,
            marker: String::new(),
            follow: false,
            inherit_marker: 0.,
            gravity: [0.; 3],
            drag: 0.,
            turbulence: 0.,
            frequency: 6.,
            collide: false,
            collision_radius: 0.,
            bounce: 0.5,
            friction: 0.1,
            stick: 0.,
            penetration: 0.,
            peers: false,
            on: String::new(),
            source: String::new(),
            delay: 0,
            inherit_velocity: 0.,
            inherit_attributes: false,
            align_normal: false,
            points: vec![],
            velocities: vec![],
            sizes: vec![],
            variables: BTreeMap::new(),
            emitter_spawn: vec![],
            emitter_update: vec![],
            spawn: vec![],
            update: vec![],
            event: vec![],
            collision: vec![],
            death: vec![],
            after: vec![],
            renderers: vec![],
        }
    }
}

/// The renderer receives world coordinates and an oldest-to-newest world trail.
/// A particle's index is local to its emitter and is never reassigned after a death.
#[derive(Clone, Debug)]
pub struct Particle {
    pub id: u32,
    pub parent: u32,
    pub emitter: usize,
    pub index: usize,
    pub pos: Vec3,
    pub vel: Vec3,
    pub age: f32,
    pub life: f32,
    pub size: f32,
    pub color: Vec4,
    pub angle: Vec3,
    pub spin: Vec3,
    pub path: Vec<Vec3>,
    pub normal: Vec3,
    pub material: u32,
    pub hits: u32,
    pub energy: f32,
    pub distance: f32,
    pub water: bool,
    pub depth: u32,
    pub event_velocity: Vec3,
    pub hit_speed: f32,
    custom: Arc<compiler::Schema>,
    attrs: Vec<Vec4>,
    seed: u32,
    dead: bool,
    flags: u32,
    /// Previous point before this frame's marker movement and advection.
    prior: Vec3,
    contact: Option<usize>,
    /// Validation may inspect the straight path only if it wasn't reflected.
    world_hit: bool,
}
impl Particle {
    pub fn value(&self, key: &str) -> Vec4 {
        if let Some((i, _)) = self.custom.by_name.get(key) {
            return self.attrs[*i];
        }
        match key {
            "position" | "pos" => self.pos.extend(0.),
            "velocity" | "vel" => self.vel.extend(0.),
            "angle" => self.angle.extend(0.),
            "spin" => self.spin.extend(0.),
            "normal" => self.normal.extend(0.),
            "event_velocity" => self.event_velocity.extend(0.),
            "color" => self.color,
            _ => Vec4::new(
                match key {
                    "age" => self.age,
                    "life" => self.life,
                    "size" => self.size,
                    "t" => (self.age / (self.life - 1.).max(1.)).clamp(0., 1.),
                    "speed" => self.vel.length(),
                    "distance" => self.distance,
                    "id" => self.id as f32,
                    "parent" => self.parent as f32,
                    "index" => self.index as f32,
                    "energy" => self.energy,
                    "material" => self.material as f32,
                    "water" => self.water as u8 as f32,
                    "hits" => self.hits as f32,
                    "depth" => self.depth as f32,
                    "hit_speed" => self.hit_speed,
                    _ => 0.,
                },
                0.,
                0.,
                0.,
            ),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct Event {
    pub frame: usize,
    pub event: String,
    pub emitter: String,
    pub id: u32,
    pub parent: u32,
    pub depth: u32,
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub normal: [f32; 3],
    pub material: u32,
    pub energy: f32,
    pub water: bool,
    pub collider: Option<usize>,
    #[serde(rename = "attributes", serialize_with = "api::serialize_attrs")]
    attrs: Payload,
}
#[derive(Clone, Debug)]
struct Payload {
    schema: Arc<compiler::Schema>,
    data: Vec<Vec4>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Profile {
    pub backend: String,
    pub requested_backend: Backend,
    pub update_backend: &'static str,
    pub backend_reason: &'static str,
    pub device: String,
    pub fallback: Option<String>,
    pub advance_us: u64,
    pub host_phase_us: u64,
    pub gpu_us: u64,
    pub collision_us: u64,
    pub gpu_particles: usize,
    pub motion_dispatches: usize,
    pub motion_particles: usize,
    pub motion_emitters: usize,
    pub cpu_particles: usize,
    pub gpu_transfer_bytes: usize,
    pub gpu_buffer_bytes: usize,
    pub gpu_readback_bytes: usize,
    pub dispatches: usize,
    pub births: usize,
    pub deaths: usize,
    pub collisions: usize,
    pub world_sweeps: usize,
    pub contact_limit: usize,
    pub passive_energy_gains: usize,
    pub driven_energy_gains: usize,
    pub max_passive_energy_gain: f64,
    pub energy_gain_id: Option<u32>,
    pub peer_checks: usize,
    pub peer_hits: usize,
    pub peer_backend: &'static str,
    pub peer_live: usize,
    pub peer_hash_buckets: usize,
    pub peer_dispatches: usize,
    pub peer_readbacks: usize,
    pub peer_gpu_us: u64,
    pub peer_transfer_bytes: usize,
    pub peer_broad_us: u64,
    pub peer_max_neighbors: usize,
    pub dropped_events: usize,
    /// Subset of dropped_events affecting inspection only, with no active listeners.
    pub truncated_records: usize,
    pub merged_events: usize,
    pub dropped_particles: usize,
    pub depth_limited: usize,
    pub deferred: usize,
    pub live: usize,
    pub events: usize,
    pub checkpoint_bytes: usize,
    pub checkpoint_count: usize,
    pub restored: Option<usize>,
}

// The profile describes one step. A seek, reversed clip or time warp may
// never draw a step that dropped an event and changed all its descendants.
// Keep fixed-size inclusive counters on each checkpoint, independent of
// whether a preview, a diagnostic or the final export caused the advance.
pub(crate) const BUDGET_KINDS: usize = 5;
impl Profile {
    pub(crate) fn budget_issues(&self) -> [(&'static str, usize); BUDGET_KINDS] {
        [
            (
                "particle_backend_fallback",
                usize::from(self.fallback.is_some()),
            ),
            ("contact_limit", self.contact_limit),
            ("particle_limit", self.dropped_particles),
            (
                "event_limit",
                self.dropped_events.saturating_sub(self.truncated_records),
            ),
            ("event_depth", self.depth_limited),
        ]
    }
}
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct BudgetTotal {
    pub first: usize,
    pub last: usize,
    pub frames: usize,
    pub peak: usize,
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct BudgetHistory {
    pub run: u64,
    pub totals: [BudgetTotal; BUDGET_KINDS],
}
impl BudgetHistory {
    pub(crate) fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            run: NEXT.fetch_add(1, Ordering::Relaxed),
            totals: [BudgetTotal::default(); BUDGET_KINDS],
        }
    }
    pub(crate) fn advance(&mut self, frame: usize, profile: &Profile) {
        for (total, (_, amount)) in self.totals.iter_mut().zip(profile.budget_issues()) {
            if amount != 0 {
                if total.frames == 0 {
                    total.first = frame;
                }
                total.last = frame;
                total.frames += 1;
                total.peak = total.peak.max(amount);
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Snapshot {
    pub frame: usize,
    pub particles: Vec<Particle>,
    pub events: Vec<Event>,
    pub profile: Profile,
    pub(crate) budget: BudgetHistory,
    next_id: u32,
    ordinals: Vec<usize>,
    deferred: BTreeMap<usize, Vec<(usize, Arc<Event>)>>,
    contexts: Vec<Vec<Vec4>>,
    globals: Vec<Vec4>,
    carry: Vec<f32>,
    markers: Vec<Mat4>,
}
