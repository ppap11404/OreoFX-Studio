// SPDX-License-Identifier: GPL-3.0-only

//! Sparse animation at emitter time, distinct from the normalized life ramp.

use super::Emitter;
use glam::Vec3;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    Count,
    Life,
    LifeSpread,
    Radius,
    Height,
    Thickness,
    Spread,
    Speed,
    SpeedSpread,
    Lift,
    Drag,
    Gravity,
    Bounce,
    Wind,
    Turbulence,
    Frequency,
    Flow,
    Occlusion,
    Range,
    Vortex,
    Attraction,
    Size,
    SizeSpread,
    Trail,
    Width,
    Glow,
    Softness,
    Opacity,
}

#[derive(Copy, Clone)]
pub(super) struct Settings {
    pub count: u32,
    pub life: f32,
    pub life_spread: f32,
    pub radius: f32,
    pub height: f32,
    pub thickness: f32,
    pub spread: f32,
    pub speed: f32,
    pub speed_spread: f32,
    pub lift: f32,
    pub drag: f32,
    pub bounce: f32,
    pub bias: Vec3,
    pub turbulence: f32,
    pub frequency: f32,
    pub flow: f32,
    pub occlusion: f32,
    pub range: f32,
    pub vortex: f32,
    pub attraction: f32,
    pub size: f32,
    pub size_spread: f32,
    pub trail: f32,
    pub width: f32,
    pub glow: f32,
    pub softness: f32,
    pub opacity: f32,
}
impl Settings {
    fn sample(e: &Emitter, frame: usize) -> Self {
        use Channel::*;
        let k = |channel: Channel| {
            e.curves
                .get(&channel)
                .map_or(1., |t| t.sample(frame as f32) * 0.01)
        };
        Self {
            count: ((e.count as f32 * k(Count)).round() as u32).min(60_000),
            life: (e.life * k(Life)).clamp(0., 240.),
            life_spread: (e.life_spread * k(LifeSpread)).min(1.),
            radius: (e.radius * k(Radius)).min(4.),
            height: (e.height * k(Height)).min(4.),
            thickness: (e.thickness * k(Thickness)).min(1.),
            spread: (e.spread * k(Spread)).min(180.),
            speed: (e.speed * k(Speed)).clamp(-0.5, 0.5),
            speed_spread: (e.speed_spread * k(SpeedSpread)).min(1.),
            lift: (e.lift * k(Lift)).clamp(-0.5, 0.5),
            drag: (e.drag * k(Drag)).min(1.),
            bounce: (e.bounce * k(Bounce)).min(1.),
            bias: Vec3::from(e.wind) * k(Wind) - Vec3::Y * e.gravity * k(Gravity),
            turbulence: (e.turbulence * k(Turbulence)).min(0.04),
            frequency: (e.frequency * k(Frequency)).min(48.),
            flow: (e.flow * k(Flow)).min(4.),
            occlusion: (e.occlusion * k(Occlusion)).min(4.),
            range: (e.range * k(Range)).clamp(0.0001, 8.),
            vortex: (e.vortex * k(Vortex)).clamp(-1., 1.),
            attraction: (e.attraction * k(Attraction)).clamp(-0.04, 0.04),
            size: (e.size * k(Size)).min(256.),
            size_spread: (e.size_spread * k(SizeSpread)).min(1.),
            trail: (e.trail * k(Trail)).min(32.),
            width: (e.width * k(Width)).min(4.),
            glow: (e.glow * k(Glow)).min(5.),
            softness: (e.softness * k(Softness)).min(1.),
            opacity: (e.opacity * k(Opacity)).min(1.),
        }
    }
}

/// Sample each local frame once, not once per particle. Only live history is
/// needed, including the end of the preceding cycle for a periodic layer.
pub(super) struct Timeline {
    states: Vec<Settings>,
    frame: usize,
    len: usize,
}
impl Timeline {
    pub fn new(e: &Emitter, frame: usize, len: usize) -> Self {
        let n = if e.curves.is_empty() {
            1
        } else if e.periodic {
            len.min(240)
        } else {
            (frame + 1).min(240)
        };
        let states = (0..n)
            .map(|age| Settings::sample(e, (frame + len - age) % len))
            .collect();
        Self { states, frame, len }
    }
    pub fn at(&self, local: usize) -> &Settings {
        if self.states.len() == 1 {
            &self.states[0]
        } else {
            &self.states[(self.frame + self.len - local) % self.len]
        }
    }
    pub fn births(&self) -> u32 {
        self.states.iter().map(|s| s.count).max().unwrap_or(0)
    }
}
