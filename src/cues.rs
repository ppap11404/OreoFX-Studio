// SPDX-License-Identifier: GPL-3.0-only
//! Dependency-driven events, compiled into ordinary editable layers. The
//! recipe and generation stamps are serialized, never the physics cache.
use crate::{
    control::storage::fingerprint,
    layers::{Blend, Content, Layer},
    project::{MAX_FRAMES, Project},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Trigger {
    #[default]
    Start,
    End,
    Breakout,
    Contact,
    Collision,
    Apex,
    Ground,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Cue {
    pub id: String,
    pub kind: String,
    pub after: Option<String>,
    pub layer: Option<u32>,
    pub trigger: Trigger,
    pub delay: i32,
    pub duration: usize,
    pub energy: f32,
    pub scale: f32,
    pub position: [f32; 3],
    pub rotation: [f32; 3],
    pub drift: [f32; 3],
    pub follow: bool,
    pub tint: [u8; 3],
    pub opacity: f32,
    pub liquid: Option<crate::liquid::Liquid>,
}
impl Default for Cue {
    fn default() -> Self {
        Self {
            id: String::new(),
            kind: "wave".into(),
            after: None,
            layer: None,
            trigger: Trigger::Start,
            delay: 0,
            duration: 24,
            energy: 1.,
            scale: 1.,
            position: [0.; 3],
            rotation: [0.; 3],
            drift: [0.; 3],
            follow: true,
            tint: [255; 3],
            opacity: 1.,
            liquid: None,
        }
    }
}
pub const KINDS: &[&str] = &[
    "burst",
    "flash",
    "smoke",
    "dust",
    "debris",
    "sparks",
    "arc",
    "wave",
    "vapor",
    "splash",
    "underwater",
    "stream",
    "swirl",
    "orb",
    "fire",
];
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Fired {
    pub id: String,
    pub layer: u32,
    pub source: Option<u32>,
    pub at: usize,
    pub end: usize,
    pub position: [f32; 3],
    pub hash: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recipe {
    pub events: Vec<Cue>,
    pub seed: u32,
    pub power: f32,
    pub generated: Vec<Fired>,
}
impl Recipe {
    pub fn new(seed: u32) -> Self {
        Self {
            events: vec![],
            seed,
            power: 1.,
            generated: vec![],
        }
    }
    pub fn template(name: &str, id: u32, seed: u32) -> Result<Self, String> {
        let mut s = Self::new(seed);
        let cue = |id: &str, kind: &str, duration: usize| Cue {
            id: id.into(),
            kind: kind.into(),
            duration,
            ..Default::default()
        };
        s.events = match name {
            "breach" => vec![
                Cue {
                    layer: Some(id),
                    trigger: Trigger::Breakout,
                    scale: 0.76,
                    opacity: 0.7,
                    ..cue("crest", "vapor", 11)
                },
                Cue {
                    after: Some("crest".into()),
                    delay: 1,
                    scale: 0.86,
                    opacity: 0.38,
                    tint: [132, 216, 255],
                    ..cue("wake", "wave", 27)
                },
            ],
            "impact" => vec![
                Cue {
                    layer: Some(id),
                    trigger: Trigger::Contact,
                    scale: 0.31,
                    opacity: 0.59,
                    ..cue("contact", "vapor", 9)
                },
                Cue {
                    after: Some("contact".into()),
                    scale: 0.38,
                    delay: 2,
                    opacity: 0.36,
                    tint: [159, 230, 255],
                    ..cue("ripple", "wave", 21)
                },
            ],
            "detonation" => vec![
                Cue {
                    opacity: 0.82,
                    ..cue("ignition", "flash", 4)
                },
                Cue {
                    after: Some("ignition".into()),
                    delay: 1,
                    opacity: 0.65,
                    ..cue("compression", "wave", 16)
                },
                Cue {
                    after: Some("ignition".into()),
                    delay: 2,
                    ..cue("fragments", "debris", 49)
                },
                Cue {
                    after: Some("fragments".into()),
                    trigger: Trigger::Ground,
                    opacity: 0.47,
                    scale: 0.6,
                    ..cue("impact_dust", "dust", 31)
                },
            ],
            _ => return Err("Unknown template. Use detonation, breach or impact.".into()),
        };
        Ok(s)
    }
    pub fn valid(&self) -> bool {
        let mut seen = BTreeSet::new();
        let mut fired = BTreeSet::new();
        self.seed < 1_000_000
            && (0.05..=4.).contains(&self.power)
            && (1..=24).contains(&self.events.len())
            && self.generated.len() <= 24
            && self.events.iter().all(|e| {
                !e.id.trim().is_empty()
                    && e.id.chars().count() <= 40
                    && seen.insert(&e.id)
                    && KINDS.contains(&e.kind.as_str())
                    && (1..=MAX_FRAMES).contains(&e.duration)
                    && e.delay.unsigned_abs() < MAX_FRAMES as u32
                    && !(e.after.is_some() && e.layer.is_some())
                    && e.after
                        .as_ref()
                        .is_none_or(|k| self.events.iter().any(|e| e.id == *k))
                    && (0.01..=6.).contains(&e.energy)
                    && (0.01..=16.).contains(&e.scale)
                    && (0.0..=1.).contains(&e.opacity)
                    && e.position
                        .iter()
                        .chain(e.drift.iter())
                        .all(|v| v.abs() <= 8.)
                    && e.rotation.iter().all(|v| v.abs() <= 3600.)
                    && e.liquid.as_ref().is_none_or(|l| {
                        l.valid() && Some(l.kind) == crate::liquid::Kind::parse(&e.kind)
                    })
            })
            && self.generated.iter().all(|f| {
                f.layer > 0
                    && fired.insert(f.layer)
                    && f.at <= f.end
                    && f.end < MAX_FRAMES
                    && f.hash.len() <= 128
            })
    }
    pub fn modified(&self, p: &Project) -> Vec<u32> {
        self.generated
            .iter()
            .filter(|g| {
                p.stack
                    .layer(g.layer)
                    .and_then(|l| fingerprint(l).ok())
                    .as_ref()
                    != Some(&g.hash)
            })
            .map(|f| f.layer)
            .collect()
    }
    // Global retiming is an editor operation, not a manual change to each
    // generated track. Refresh clean fingerprints but keep real edits dirty.
    pub fn retime(
        &mut self,
        before: &Project,
        after: &Project,
        frame: impl Fn(usize) -> usize,
    ) -> Result<(), String> {
        let changed = self.modified(before);
        for fired in &mut self.generated {
            let Some(layer) = after.stack.layer(fired.layer) else {
                continue;
            };
            if layer.strip.locked || changed.contains(&fired.layer) {
                continue;
            }
            fired.at = layer.strip.start;
            fired.end = layer.strip.last(after.frames).max(fired.at);
            fired.hash = fingerprint(layer)?;
            if let Some(cue) = self.events.iter_mut().find(|e| e.id == fired.id) {
                cue.delay = cue.delay.signum() * frame(cue.delay.unsigned_abs() as usize) as i32;
                cue.duration = fired.end - fired.at + 1;
            }
        }
        Ok(())
    }
    pub fn bake(
        &mut self,
        p: &mut Project,
        extend: bool,
        overwrite: bool,
        active: &mut dyn FnMut() -> bool,
    ) -> Result<(), String> {
        if !self.valid() {
            return Err("事件名称、强度、时长或依赖不合法".into());
        }
        let changed = self.modified(p);
        if !changed.is_empty() && !overwrite {
            return Err(format!(
                "手动修改过的事件图层 {changed:?}，请先解除联动或明确覆盖"
            ));
        }
        let mut keep = BTreeMap::new();
        for old in &self.generated {
            // A deleted track is a manual change. Only explicit overwrite
            // may regenerate it. next_id keeps its old ID reserved.
            if p.stack.layer(old.layer).is_none() && overwrite {
                continue;
            }
            p.stack.unlocked(old.layer)?;
            if self.events.iter().any(|e| e.id == old.id) {
                keep.insert(old.id.clone(), old.layer);
            } else {
                if p.stack.graph.enabled && !overwrite {
                    return Err("请先检查合成图中的待删除事件图层".into());
                }
                p.stack.remove(old.layer)?;
            }
        }
        let mut next = vec![];
        let mut done = BTreeMap::<String, u32>::new();
        let mut pending: Vec<_> = self.events.iter().collect();
        let mut cache = BTreeMap::new();
        while !pending.is_empty() {
            if !active() {
                return Err("Event analysis cancelled".into());
            }
            let i = pending
                .iter()
                .position(|e| e.after.as_ref().is_none_or(|k| done.contains_key(k)))
                .ok_or("事件依赖构成循环")?;
            let cue = pending.remove(i);
            let src = cue
                .layer
                .or_else(|| cue.after.as_ref().and_then(|k| done.get(k).copied()));
            if cue.layer.is_some_and(|id| keep.values().any(|k| *k == id)) {
                return Err("引用事件层时请使用 after 和事件名称".into());
            }
            let (t, parent) = if let Some(id) = src {
                let key = (id, cue.trigger as u8);
                if let Some(v) = cache.get(&key) {
                    *v
                } else {
                    let v = locate(p, id, cue.trigger, active)?;
                    cache.insert(key, v);
                    v
                }
            } else if cue.trigger == Trigger::Start {
                (0, [0.; 3])
            } else {
                return Err("触发条件需要来源图层或事件".into());
            };
            let at = usize::try_from(t as i64 + cue.delay as i64).map_err(|_| "事件早于第 0 帧")?;
            let end = at + cue.duration - 1;
            if end >= MAX_FRAMES {
                return Err("事件超过 20480 帧".into());
            }
            if end >= p.frames {
                if !extend {
                    return Err(format!(
                        "{} ends at frame {end}. Set extend=true to extend.",
                        cue.id
                    ));
                }
                p.resize(end + 1);
            }
            if extend {
                p.last = p.last.max(end);
            }
            let pos =
                std::array::from_fn(|k| cue.position[k] + if cue.follow { parent[k] } else { 0. });
            let mut layer = spawn(p, cue, self.power, self.seed, at, end, pos)?;
            let id = if let Some(&id) = keep.get(&cue.id) {
                layer.strip.id = id;
                *p.stack.layer_mut(id).ok_or("Missing event layer")? = layer;
                id
            } else {
                p.stack.insert(layer)?
            };
            done.insert(cue.id.clone(), id);
            let hash = fingerprint(p.stack.layer(id).unwrap())?;
            next.push(Fired {
                id: cue.id.clone(),
                layer: id,
                source: src,
                at,
                end,
                position: pos,
                hash,
            });
        }
        self.generated = next;
        p.stack.events = Some(Box::new(self.clone()));
        if !p.valid() {
            return Err("事件组合超出工程允许范围".into());
        }
        Ok(())
    }
}
fn locate(
    p: &Project,
    id: u32,
    trigger: Trigger,
    active: &mut dyn FnMut() -> bool,
) -> Result<(usize, [f32; 3]), String> {
    let s = p.stack.get(id).ok_or("找不到触发源图层")?;
    if !s.enabled || s.start >= p.frames {
        return Err("触发源已禁用或超出时间轴".into());
    }
    let relative =
        |(t, at): (usize, [f32; 3])| (t, std::array::from_fn(|k| at[k] - crate::mesh::ORIGIN[k]));
    match trigger {
        Trigger::Start | Trigger::End => {
            let t = if trigger == Trigger::Start {
                s.start
            } else {
                s.last(p.frames)
            };
            Ok((t, s.pose_at(s.local(t)).position))
        }
        Trigger::Ground => match &p.stack.layer(id).ok_or("请选择碎屑层")?.content {
            Content::Particles(e) => {
                crate::particles::ground_contact(e, p, s, active).map(relative)
            }
            _ => Err("落地事件需要选择粒子层".into()),
        },
        _ => {
            let name = match trigger {
                Trigger::Apex => "apex",
                Trigger::Contact => "contact",
                Trigger::Breakout => "breakout",
                _ => "collision",
            };
            match &p.stack.layer(id).ok_or("请选择液体层")?.content {
                Content::Liquid(e) => crate::liquid::event(e, p, s, name, active).map(relative),
                _ => Err("破面、撞击或最高点事件需要选择液体层".into()),
            }
        }
    }
}

fn spawn(
    p: &Project,
    c: &Cue,
    power: f32,
    seed: u32,
    at: usize,
    end: usize,
    pos: [f32; 3],
) -> Result<Layer, String> {
    let k = match c.kind.as_str() {
        "burst" => "volume",
        "flash" => "vapor",
        "dust" => "flow",
        "debris" | "sparks" => "particles",
        "arc" => "electric",
        "stream" => "water_jet",
        k => k,
    };
    let mut source = Project::preset(0);
    source.grid = p.grid;
    source.resize(p.frames);
    source.add_layer(k, 0)?;
    let mut l = source.stack.layers.pop().unwrap();
    let s = &mut l.strip;
    s.name = format!("◆ {}", c.id);
    s.seed =
        c.id.bytes()
            .fold(seed, |a, b| a.wrapping_mul(16777619) ^ b as u32)
            % 1_000_000;
    s.start = at;
    s.end = Some(end);
    let strength = (power * c.energy).clamp(0.01, 10.);
    s.pose.scale = c.scale;
    s.pose.tint = c.tint;
    s.pose.opacity = c.opacity;
    s.pose.gain = strength.sqrt();
    s.pose.position = pos;
    s.pose.rotation = c.rotation;
    s.fade_out = (c.duration / 4).min(18);
    if c.drift != [0.; 3] && end > at {
        s.keys.insert(0, s.pose);
        let mut final_pose = s.pose;
        for (x, d) in final_pose.position.iter_mut().zip(c.drift) {
            *x += d;
        }
        s.keys.insert(c.duration - 1, final_pose);
    }
    match &mut l.content {
        Content::Effect(q) => {
            q.seed = s.seed;
            q.fluid.advanced = matches!(c.kind.as_str(), "burst" | "fire" | "smoke");
            q.fx.duration = c.duration.min(180) as u16;
            q.fx.intensity = (strength.sqrt() * 1.15).clamp(0.1, 10.);
            q.fx.radius = (0.72 * strength.powf(0.22)).clamp(0.1, 3.);
            if c.kind == "flash" {
                q.fx.vapor_lift = 0.;
                q.fx.width = 3.6;
                q.fx.radius = 0.28;
                q.fx.intensity = (strength * 2.2).min(10.);
                s.blend = Blend::Add;
                s.fade_out = c.duration.saturating_sub(1);
            }
            if c.kind == "arc" {
                s.blend = Blend::Screen;
            }
            if q.solver() {
                q.emission = (q.emission * strength.sqrt()).clamp(0.05, 4.);
            }
        }
        Content::Particles(e) => {
            s.source_frames = Some(c.duration);
            e.duration = e.duration.min(c.duration as u32);
            e.life = e.life.min(c.duration.max(2) as f32);
            e.speed = (e.speed * strength.sqrt()).min(0.19);
            if c.kind == "dust" {
                e.flow = 0.;
                e.occlusion = 0.;
                e.lift = 0.004;
                e.wind = [0.0004, 0., 0.];
                e.speed = 0.017;
                e.life_spread = 0.42;
                e.radius = 0.11;
                if c.tint == [255; 3] {
                    s.pose.tint = [211, 190, 167]
                }
            } else if c.kind == "debris" {
                e.count = 146;
                e.bounce = 0.44;
                e.gravity = 0.0034;
                e.glow = 0.22;
                e.trail = 1.25;
            } else {
                s.blend = Blend::Add;
            }
        }
        Content::Liquid(e) => {
            if let Some(liquid) = &c.liquid {
                **e = liquid.clone();
            }
            s.source_frames = Some(c.duration);
            e.speed = (e.speed * strength.powf(0.32)).clamp(0.05, 3.);
        }
        _ => unreachable!(),
    }
    if !l.valid() {
        return Err(format!("请检查事件 {} 的数值与位置", c.id));
    }
    Ok(l)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn event_clocks_and_manual_edits() {
        for (kind, template) in [
            ("underwater", "breach"),
            ("stream", "impact"),
            ("splash", "detonation"),
        ] {
            let mut p = crate::liquid::project(kind, 42).unwrap();
            let mut recipe = Recipe::template(template, 1, 17).unwrap();
            recipe.bake(&mut p, true, false, &mut || true).unwrap();
            assert!(p.valid());
            assert!(recipe.modified(&p).is_empty());
            let first = recipe.generated[0].clone();
            if template != "detonation" {
                assert!(first.at > 0);
            }
            if template == "breach" {
                let Content::Liquid(l) = &mut p.stack.layer_mut(1).unwrap().content else {
                    panic!()
                };
                l.depth *= 0.69;
                recipe.bake(&mut p, true, false, &mut || true).unwrap();
                assert!(recipe.generated[0].at < first.at);
            }
            let count = p.stack.layers.len();
            recipe.power = 1.1;
            recipe.bake(&mut p, true, false, &mut || true).unwrap();
            assert_eq!(p.stack.layers.len(), count);
            assert_eq!(first.layer, recipe.generated[0].layer);
            p.stack.get_mut(first.layer).unwrap().pose.opacity = 0.11;
            assert!(recipe.bake(&mut p, true, false, &mut || true).is_err());
            recipe.bake(&mut p, true, true, &mut || true).unwrap();
            assert!(p.valid())
        }
    }
}
