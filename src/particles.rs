// SPDX-License-Identifier: GPL-3.0-only

//! A replayable emitter. Particle identity is (layer seed, birth index).
//! Each draw integrates just the particles alive at the requested frame.
//! No seek, undo, preview resolution or export order changes their paths.

use serde::{Deserialize, Serialize};
use std::sync::Arc;

mod automation;
mod curves;
mod editor;
mod motion;
mod render;
pub use automation::Channel;
mod texture;
pub use editor::edit;
pub use render::draw;
pub use texture::{Texture, load_texture};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Shape {
    Point,
    Sphere,
    Hemisphere,
    Ring,
    Cone,
    Mesh,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Style {
    Sparks,
    Swirl,
    Smoke,
    Comet,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Playback {
    Life,
    Loop,
    Once,
}

/// Time is normalized over *one* particle's life, not the layer duration.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct LifeKey {
    pub t: f32,
    pub color: [u8; 3],
    pub size: f32,
    pub opacity: f32,
}

impl LifeKey {
    fn new(t: f32, color: [u8; 3], size: f32, opacity: f32) -> Self {
        Self {
            t,
            color,
            size,
            opacity,
        }
    }
    fn valid(&self) -> bool {
        (0.0..=1.).contains(&self.t)
            && (0.0..=5.).contains(&self.size)
            && (0.0..=1.).contains(&self.opacity)
    }
}

/// Source, dynamics, life ramps and optional local sprite. Spatial controls
/// use the emitter's local coordinate system, +Y up. The transform passed to
/// draw() places the entire system, forces included, into simulation space.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Emitter {
    /// The selected style is the baseline for the small reset buttons.
    pub style: Style,
    pub shape: Shape,
    pub count: u32,
    pub duration: u32,
    pub life: f32,
    pub life_spread: f32,
    pub fade: u32,
    pub periodic: bool,
    pub radius: f32,
    pub height: f32,
    pub thickness: f32,
    pub spread: f32,
    pub branches: u32,
    pub mesh: usize,
    pub speed: f32,
    pub speed_spread: f32,
    pub lift: f32,
    pub drag: f32,
    pub gravity: f32,
    pub bounce: f32,
    pub wind: [f32; 3],
    pub turbulence: f32,
    pub frequency: f32,
    pub flow: f32,
    pub occlusion: f32,
    pub center: [f32; 3],
    pub axis: [f32; 3],
    pub range: f32,
    pub vortex: f32,
    pub attraction: f32,
    pub size: f32,
    pub size_spread: f32,
    pub trail: f32,
    pub width: f32,
    pub glow: f32,
    pub softness: f32,
    pub keys: Vec<LifeKey>,
    pub opacity: f32,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub curves: std::collections::BTreeMap<Channel, crate::animation::Track>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub texture: Option<Arc<Texture>>,
    pub playback: Playback,
    pub rate: f32,
    pub tint: bool,
    pub rotation: f32,
    pub spin: f32,
    pub random_angle: bool,
}

impl Default for Emitter {
    fn default() -> Self {
        Self {
            style: Style::Sparks,
            shape: Shape::Hemisphere,
            count: 950,
            duration: 5,
            life: 30.,
            life_spread: 0.63,
            fade: 5,
            periodic: false,
            radius: 0.035,
            height: 0.18,
            thickness: 0.6,
            spread: 11.,
            branches: 22,
            mesh: 0,
            speed: 0.059,
            speed_spread: 0.76,
            lift: 0.008,
            drag: 0.071,
            gravity: 0.00195,
            bounce: 0.39,
            wind: [0.; 3],
            turbulence: 0.00052,
            frequency: 8.,
            flow: 0.,
            occlusion: 1.,
            center: [0.; 3],
            axis: [0., 1., 0.],
            range: 0.7,
            vortex: 0.005,
            attraction: 0.,
            size: 1.46,
            size_spread: 0.72,
            trail: 3.7,
            width: 0.67,
            glow: 0.83,
            softness: 0.,
            keys: vec![
                LifeKey::new(0., [255, 246, 197], 0.64, 0.05),
                LifeKey::new(0.07, [255, 246, 194], 1.2, 1.),
                LifeKey::new(0.32, [255, 169, 57], 0.92, 0.99),
                LifeKey::new(0.72, [252, 67, 10], 0.49, 0.83),
                LifeKey::new(1., [104, 21, 9], 0.24, 0.),
            ],
            opacity: 1.,
            curves: Default::default(),
            texture: None,
            playback: Playback::Life,
            rate: 1.,
            tint: false,
            rotation: 0.,
            spin: 0.,
            random_angle: false,
        }
    }
}

impl Emitter {
    pub fn swirl() -> Self {
        Self {
            style: Style::Swirl,
            shape: Shape::Ring,
            count: 2850,
            duration: 44,
            life: 48.,
            life_spread: 0.30,
            radius: 0.63,
            thickness: 0.12,
            spread: 7.,
            branches: 0,
            speed: -0.004,
            speed_spread: 0.3,
            lift: 0.015,
            drag: 0.014,
            gravity: -0.00011,
            bounce: 0.,
            turbulence: 0.00071,
            frequency: 7.,
            center: [0., 0.24, 0.],
            range: 0.82,
            vortex: 0.208,
            attraction: 0.00122,
            size: 1.58,
            size_spread: 0.69,
            trail: 5.4,
            width: 0.57,
            glow: 0.83,
            keys: vec![
                LifeKey::new(0., [62, 57, 252], 0.31, 0.),
                LifeKey::new(0.14, [45, 118, 255], 0.75, 0.54),
                LifeKey::new(0.56, [43, 221, 255], 0.79, 0.9),
                LifeKey::new(0.84, [211, 253, 255], 1.25, 1.),
                LifeKey::new(1., [116, 175, 255], 0.2, 0.),
            ],
            ..Self::default()
        }
    }

    pub fn smoke() -> Self {
        Self {
            style: Style::Smoke,
            shape: Shape::Sphere,
            count: 1950,
            duration: 52,
            life: 40.,
            life_spread: 0.56,
            radius: 0.16,
            thickness: 0.9,
            spread: 17.,
            branches: 0,
            speed: 0.009,
            speed_spread: 0.61,
            lift: 0.008,
            drag: 0.035,
            gravity: -0.00028,
            bounce: 0.,
            turbulence: 0.00078,
            frequency: 10.,
            range: 0.55,
            vortex: 0.033,
            flow: 0.86,
            occlusion: 0.77,
            size: 1.73,
            size_spread: 0.68,
            trail: 1.52,
            width: 0.76,
            glow: 0.64,
            keys: vec![
                LifeKey::new(0., [255, 239, 147], 0.25, 0.),
                LifeKey::new(0.13, [255, 216, 101], 0.78, 0.97),
                LifeKey::new(0.42, [252, 101, 32], 0.98, 0.84),
                LifeKey::new(0.76, [138, 71, 34], 0.68, 0.46),
                LifeKey::new(1., [88, 65, 63], 0.16, 0.),
            ],
            ..Self::default()
        }
    }

    pub fn trail() -> Self {
        Self {
            style: Style::Comet,
            shape: Shape::Cone,
            count: 410,
            duration: 26,
            life: 33.,
            life_spread: 0.27,
            radius: 0.048,
            height: 0.135,
            thickness: 0.87,
            spread: 3.8,
            branches: 7,
            speed: 0.04,
            speed_spread: 0.48,
            lift: 0.004,
            drag: 0.022,
            gravity: 0.00031,
            bounce: 0.,
            wind: [0.00082, 0., 0.],
            turbulence: 0.00077,
            frequency: 11.,
            center: [0., 0.2, 0.],
            range: 0.61,
            vortex: 0.078,
            attraction: 0.00028,
            size: 2.6,
            size_spread: 0.76,
            trail: 10.5,
            width: 0.6,
            glow: 1.19,
            keys: vec![
                LifeKey::new(0., [113, 61, 205], 0.15, 0.),
                LifeKey::new(0.16, [133, 127, 253], 0.86, 0.72),
                LifeKey::new(0.48, [194, 247, 255], 1.33, 1.),
                LifeKey::new(0.81, [58, 198, 246], 0.87, 0.88),
                LifeKey::new(1., [14, 91, 241], 0.12, 0.),
            ],
            ..Self::default()
        }
    }

    pub fn valid(&self) -> bool {
        self.count <= 60000
            && self.duration as usize <= crate::project::MAX_FRAMES
            && self.fade <= 240
            && self.branches <= 256
            && self.mesh < 8
            && (2..=16).contains(&self.keys.len())
            && self.keys[0].t == 0.
            && self.keys.last().unwrap().t == 1.
            && self.keys.iter().all(LifeKey::valid)
            && self.keys.windows(2).all(|k| k[0].t < k[1].t)
            && self.texture.as_ref().is_none_or(|t| t.valid())
            && self.wind.iter().all(|v| v.abs() <= 0.04)
            && self.center.iter().all(|v| v.abs() <= 4.)
            && self.axis.iter().all(|v| v.abs() <= 1.)
            && [
                (self.life, 1., 240.),
                (self.life_spread, 0., 1.),
                (self.radius, 0., 4.),
                (self.height, 0., 4.),
                (self.thickness, 0., 1.),
                (self.spread, 0., 180.),
                (self.speed, -0.5, 0.5),
                (self.speed_spread, 0., 1.),
                (self.lift, -0.5, 0.5),
                (self.drag, 0., 1.),
                (self.gravity, -0.04, 0.04),
                (self.bounce, 0., 1.),
                (self.turbulence, 0., 0.04),
                (self.frequency, 0.2, 48.),
                (self.flow, 0., 4.),
                (self.occlusion, 0., 4.),
                (self.range, 0.01, 8.),
                (self.vortex, -1., 1.),
                (self.attraction, -0.04, 0.04),
                (self.size, 0.01, 256.),
                (self.size_spread, 0., 1.),
                (self.trail, 0., 32.),
                (self.width, 0., 4.),
                (self.glow, 0., 5.),
                (self.softness, 0., 1.),
                (self.opacity, 0., 1.),
                (self.rate, 0., 12.),
                (self.rotation, -1080., 1080.),
                (self.spin, -360., 360.),
            ]
            .iter()
            .all(|(v, a, b)| (*a..=*b).contains(v))
    }

    /// Preserve independent timing of color, radius and opacity with as many
    /// life stops as needed. Interpolate RGB in approximately linear light.
    fn sample(&self, t: f32) -> LifeKey {
        let i = self
            .keys
            .partition_point(|k| k.t < t)
            .clamp(1, self.keys.len() - 1);
        let a = self.keys[i - 1];
        let b = self.keys[i];
        let s = ((t - a.t) / (b.t - a.t)).clamp(0., 1.);
        let f = |x: f32, y: f32| x + (y - x) * s;
        let color = std::array::from_fn(|j| {
            f((a.color[j] as f32).powi(2), (b.color[j] as f32).powi(2))
                .sqrt()
                .round() as u8
        });
        LifeKey::new(t, color, f(a.size, b.size), f(a.opacity, b.opacity))
    }
}

impl Style {
    fn emitter(self) -> Emitter {
        match self {
            Self::Sparks => Emitter::default(),
            Self::Swirl => Emitter::swirl(),
            Self::Smoke => Emitter::smoke(),
            Self::Comet => Emitter::trail(),
        }
    }
}

#[cfg(test)]
mod tests;

/// First actual contact of an independently simulated debris emitter. Read
/// exactly the same world positions, velocities and bounce plane as draw().
pub(crate) fn ground_contact(
    e: &Emitter,
    p: &crate::project::Project,
    s: &crate::layers::Strip,
    active: &mut dyn FnMut() -> bool,
) -> Result<(usize, [f32; 3]), String> {
    if e.flow != 0. || e.bounce <= 0. {
        return Err(
            "Ground trigger needs a ballistic emitter with bounce and no gas advection".into(),
        );
    }
    let mut camera = p.clone();
    camera.seed = s.seed;
    camera.frames = p.layer_source_length(s.id);
    let field = crate::field::Field::default();
    let limit = s.last(p.frames);
    for at in s.start..=limit {
        if !active() {
            return Err("Cancelled".into());
        }
        let i = s.source_time(at, camera.frames);
        let timeline = automation::Timeline::new(e, i, camera.frames);
        let mut hit = None;
        motion::visit(
            e,
            &camera,
            i,
            s.start,
            s.pose_at(s.local(at)).particle_model(),
            &field,
            &timeline,
            timeline.births(),
            |d| {
                if let Some(point) = d.path.last().filter(|p| p.y <= -0.384999) {
                    hit.get_or_insert(point.to_array());
                }
            },
        );
        if let Some(pos) = hit {
            return Ok((at, pos));
        }
    }
    Err("No debris hit the ground inside the layer duration".into())
}
