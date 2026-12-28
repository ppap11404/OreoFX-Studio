// SPDX-License-Identifier: GPL-3.0-only
//! Motion Desk integration. GLB and MotionDesk/1 share one sampled pose.
//! Only the legacy JSON boundary uses one-based keys.
use super::raster::Vertex;
use super::*;
use io::{File, Pose, Rig};
use std::collections::BTreeMap;
mod catalog;
pub(super) mod export;
pub(super) mod io;
mod rig;
pub use catalog::LIB;
pub const MANNEQUIN: &[u8] = include_bytes!("../../assets/motion/model.glb");
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Source {
    pub name: String,
    pub data: Blob,
    #[serde(skip)]
    cache: Parsed<File>,
}
impl Source {
    pub fn embedded(name: String, data: Vec<u8>) -> Self {
        Self {
            name,
            data: Blob(data.into()),
            cache: Default::default(),
        }
    }
    pub(super) fn get(&self, skin: bool) -> Res<&File> {
        self.cache.get(|| io::load(&self.data.0, skin))
    }
}
fn base() -> Res<&'static File> {
    static BASE: OnceLock<Res<File>> = OnceLock::new();
    BASE.get_or_init(|| io::load(MANNEQUIN, true))
        .as_ref()
        .map_err(Clone::clone)
}
fn library(name: &str) -> Res<&'static File> {
    static CACHE: OnceLock<Vec<Parsed<File>>> = OnceLock::new();
    let i = LIB
        .iter()
        .position(|a| a.0.eq_ignore_ascii_case(name))
        .ok_or("动作库中没有该动作")?;
    CACHE.get_or_init(|| (0..LIB.len()).map(|_| Parsed::default()).collect())[i]
        .get(|| io::load(LIB[i].1, false))
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Lock {
    pub side: String,
    pub from: usize,
    pub to: usize,
    pub anchor: Option<[f32; 7]>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Desk {
    pub format: String,
    pub name: String,
    pub length: usize,
    pub fps: u16,
    pub interp: String,
    pub tracks: BTreeMap<String, Vec<(usize, [f32; 7])>>,
    #[serde(default)]
    pub locks: Vec<Lock>,
    pub character: Option<Arc<Source>>,
}
impl Desk {
    fn valid(&self) -> bool {
        self.format == "MotionDesk/1"
            && (2..=1200).contains(&self.length)
            && (1..=120).contains(&self.fps)
            && self.tracks.len() <= 1024
            && matches!(&self.interp[..], "smooth" | "linear" | "hold")
            && self.tracks.values().all(|list| {
                list.len() <= self.length
                    && list.windows(2).all(|a| a[0].0 < a[1].0)
                    && list.iter().all(|(f, v)| {
                        *f > 0
                            && *f <= self.length
                            && v.iter().all(|x| x.abs() <= 1e4)
                            && v[..4].iter().map(|x| x * x).sum::<f32>() > 1e-8
                    })
            })
    }
    fn frame(&self, rig: &Rig, f: f32) -> Vec<Pose> {
        let mut p = rig.rest.clone();
        for (k, t) in &self.tracks {
            let Some(j) = rig.find(k) else { continue };
            if t.is_empty() {
                continue;
            }
            let at = t.partition_point(|a| a.0 as f32 <= f + 1.);
            let (a, start) = t[at.saturating_sub(1)];
            let (b, end) = t[at.min(t.len() - 1)];
            let mut w = if b == a || self.interp == "hold" {
                0.
            } else {
                ((f + 1. - a as f32) / (b - a) as f32).clamp(0., 1.)
            };
            if self.interp == "smooth" {
                w = w * w * (3. - 2. * w)
            }
            p[j] = Pose::from(start).mix(Pose::from(end), w);
        }
        p
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Clip {
    Library(String),
    Embedded(usize),
    External(Arc<Source>, usize),
    Desk(Arc<Desk>),
    Rest,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Edit {
    pub bone: String,
    pub frame: usize,
    pub end: Option<usize>,
    pub degrees: [f32; 3],
    pub movement: [f32; 3],
    pub wave: bool,
    pub cycles: Option<f32>,
    pub ik: Option<[f32; 3]>,
    pub pole: Option<[f32; 3]>,
    pub smooth: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub transform: Transform,
    pub in_place: bool,
    pub skeleton: bool,
    pub freeze: bool,
    pub edits: Vec<Edit>,
    pub locks: Vec<Lock>,
    pub keyframes: BTreeMap<String, BTreeMap<usize, [f32; 3]>>,
    pub blend_frames: usize,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            transform: Transform {
                size: 0.73,
                ..Default::default()
            },
            in_place: true,
            skeleton: false,
            freeze: false,
            edits: vec![],
            locks: vec![],
            keyframes: Default::default(),
            blend_frames: 0,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Actor {
    pub model: Option<Arc<Source>>,
    pub clip: Clip,
    pub settings: Settings,
}
impl Default for Actor {
    fn default() -> Self {
        Self {
            model: None,
            clip: Clip::Library("Walk_forwards".into()),
            settings: Default::default(),
        }
    }
}
fn euler(v: [f32; 3]) -> Quat {
    let [x, y, z] = v.map(f32::to_radians);
    Quat::from_euler(glam::EulerRot::XYZ, x, y, z)
}
impl Actor {
    pub fn from_desk(b: &[u8]) -> Res<Self> {
        let mut desk: Desk = serde_json::from_slice(b).map_err(|e| e.to_string())?;
        if !desk.valid() {
            return Err("Motion Desk 轨道无效".into());
        }
        let mut locks = std::mem::take(&mut desk.locks);
        for lock in &mut locks {
            lock.from = lock.from.checked_sub(1).ok_or("锁脚首帧从 1 开始")?;
            lock.to = lock.to.checked_sub(1).ok_or("锁脚末帧从 1 开始")?;
        }
        let actor = Self {
            model: desk.character.take(),
            clip: Clip::Desk(Arc::new(desk)),
            settings: Settings {
                in_place: false,
                locks,
                ..Default::default()
            },
        };
        if !actor.valid() {
            return Err("Motion Desk 工程无法重定向".into());
        }
        Ok(actor)
    }
    pub fn apply_commands(&mut self, a: &Value) -> Res<()> {
        if a["format"] != "MotionDesk/commands1" {
            return Err("请选择 MotionDesk/commands1 指令".into());
        }
        for s in a["steps"].as_array().ok_or("缺少 steps")? {
            let mut v = s.clone();
            for k in ["frame", "end"] {
                if !v[k].is_null() {
                    v[k] = json!(
                        v[k].as_u64()
                            .and_then(|x| x.checked_sub(1))
                            .ok_or("Motion Desk 帧号从 1 开始")?
                    )
                }
            }
            if let Some(x) = v.as_object_mut().and_then(|o| o.remove("move")) {
                v["movement"] = x
            }
            self.settings
                .edits
                .push(serde_json::from_value(v).map_err(|e| e.to_string())?)
        }
        if !self.valid() {
            return Err("动作指令参数或骨骼无效".into());
        }
        Ok(())
    }
    pub fn set_model(&mut self, source: Source) -> Res<()> {
        let model = source.get(true)?;
        if !model.rig.skinned || model.rig.geometry.is_empty() {
            return Err("需要带蒙皮的 GLB".into());
        }
        self.model = Some(Arc::new(source));
        Ok(())
    }
    pub fn play(&mut self, c: Clip) -> Res<()> {
        if self.model.is_some() && !matches!(c, Clip::Embedded(_) | Clip::Rest) {
            let missing = ["pelvis", "Head", "hand_l", "hand_r", "foot_l", "foot_r"]
                .into_iter()
                .filter(|k| !self.has(k))
                .collect::<Vec<_>>();
            if !missing.is_empty() {
                return Err(format!(
                    "人形重定向缺少骨骼 {}，可以使用该模型自带的动画",
                    missing.join(", ")
                ));
            }
        }
        self.clip = c;
        self.duration()?;
        self.settings.edits.clear();
        self.settings.keyframes.clear();
        self.settings.locks.clear();
        self.settings.blend_frames = 0;
        Ok(())
    }
    pub(super) fn model(&self) -> Res<&File> {
        match &self.model {
            None => base(),
            Some(v) => v.get(true),
        }
    }
    fn clip(&self) -> Res<(&File, usize)> {
        match &self.clip {
            Clip::External(v, i) => Ok((v.get(false)?, *i)),
            Clip::Library(n) => Ok((library(n)?, 0)),
            Clip::Embedded(i) => Ok((self.model()?, *i)),
            _ => Err("需要动作源".into()),
        }
    }
    pub fn duration(&self) -> Res<(usize, u16)> {
        match &self.clip {
            Clip::Desk(d) => Ok((d.length, d.fps)),
            Clip::Rest => Ok((60, 30)),
            _ => {
                let (s, i) = self.clip()?;
                let a = s.clips.get(i).ok_or("不存在的动作序号")?;
                let len = (a.duration * 30.).round() as usize + 1;
                if len > 20480 {
                    return Err("动作超过 20480 帧".into());
                }
                Ok((len.max(2), 30))
            }
        }
    }
    pub fn has(&self, bone: &str) -> bool {
        self.model()
            .ok()
            .is_some_and(|f| f.rig.find(bone).is_some())
    }
    pub fn valid(&self) -> bool {
        let Ok(d) = self.model() else { return false };
        let Ok((n, _)) = self.duration() else {
            return false;
        };
        if !d.rig.skinned || matches!(&self.clip,Clip::Desk(v) if !v.valid()) {
            return false;
        }
        let s = &self.settings;
        if self.model.is_some()
            && !matches!(self.clip, Clip::Embedded(_) | Clip::Rest)
            && ["pelvis", "Head", "hand_l", "hand_r", "foot_l", "foot_r"]
                .iter()
                .any(|name| d.rig.find(name).is_none())
        {
            return false;
        }
        s.transform.valid()
            && s.blend_frames <= n / 2
            && s.edits.len() <= 1000
            && s.locks.len() <= 2400
            && s.edits.iter().all(|e| {
                self.has(&e.bone)
                    && e.frame < n
                    && e.end.is_none_or(|k| k >= e.frame && k < n)
                    && e.degrees.iter().all(|f| f.abs() <= 3600.)
                    && e.cycles.is_none_or(|f| f.abs() <= 100.)
                    && e.movement
                        .iter()
                        .chain(e.ik.iter().flatten())
                        .chain(e.pole.iter().flatten())
                        .all(|v| v.abs() <= 1000.)
            })
            && s.keyframes.len() <= 1024
            && s.keyframes.iter().all(|(k, v)| {
                self.has(k)
                    && v.iter()
                        .all(|(i, a)| *i < n && a.iter().all(|f| f.abs() <= 3600.))
            })
            && s.locks.iter().all(|l| {
                matches!(l.side.as_str(), "l" | "r")
                    && l.from <= l.to
                    && l.to < n
                    && l.anchor.is_none_or(|v| {
                        v.iter().all(|x| x.abs() < 1e5)
                            && v[3..].iter().map(|x| x * x).sum::<f32>() > 1e-8
                    })
            })
    }
    pub fn info(&self) -> Value {
        let Ok(d) = self.model() else {
            return Value::Null;
        };
        let (len, fps) = self.duration().unwrap_or_default();
        let name = match &self.clip {
            Clip::Desk(d) => d.name.as_str(),
            Clip::Rest => "Rest",
            Clip::Library(n) => n.as_str(),
            _ => self
                .clip()
                .ok()
                .and_then(|(d, i)| d.clips.get(i))
                .map_or("", |x| x.name.as_str()),
        };
        json!({"name":self.model.as_ref().map_or("KinemIQ Mannequin",|v|v.name.as_str()),"clip":name,"frames":len,"fps":fps,"bones":d.rig.bones.len(),"sockets":d.rig.map.keys().collect::<Vec<_>>(),"embedded":d.clips.iter().map(|c|c.name.clone()).collect::<Vec<_>>(),"settings":self.settings})
    }
    fn raw(&self, f: f32) -> Res<Vec<Pose>> {
        let rig = &self.model()?.rig;
        match &self.clip {
            Clip::Rest => Ok(rig.rest.clone()),
            Clip::Desk(d) => {
                let r = &base()?.rig;
                let p = d.frame(r, f);
                Ok(rig.retarget(r, &p))
            }
            _ => {
                let (src, i) = self.clip()?;
                let clip = src.clips.get(i).ok_or("动作不存在")?;
                let t = f / (self.duration()?.0 - 1) as f32 * clip.duration;
                let p = clip.sample(&src.rig, t);
                Ok(rig.retarget(&src.rig, &p))
            }
        }
    }
    fn edited(&self, f: f32) -> Res<Vec<Pose>> {
        let s = &self.settings;
        let r = &self.model()?.rig;
        let last = (self.duration()?.0 - 1) as f32;
        let mut p = self.raw(f)?;
        if s.in_place
            && let Some(root) = r.find("pelvis")
        {
            let start = r.matrices(&self.raw(0.)?)[root].w_axis.truncate();
            let end = r.matrices(&self.raw(last)?)[root].w_axis.truncate();
            r.shift_root(&mut p, (start - end) * Vec3::new(1., 0., 1.) * (f / last))
        }
        for (bone, t) in &s.keyframes {
            if t.is_empty() {
                continue;
            }
            let i = r.find(bone).ok_or("关键帧骨骼不存在")?;
            let (a, b) = (
                t.range(..=f.floor() as usize)
                    .next_back()
                    .or_else(|| t.first_key_value())
                    .unwrap(),
                t.range(f.ceil() as usize..)
                    .next()
                    .or_else(|| t.last_key_value())
                    .unwrap(),
            );
            let q = if a.0 == b.0 {
                euler(*a.1)
            } else {
                euler(*a.1).slerp(euler(*b.1), (f - *a.0 as f32) / (*b.0 as f32 - *a.0 as f32))
            };
            p[i].q = (p[i].q * q).normalize()
        }
        for e in &s.edits {
            let end = e.end.unwrap_or(e.frame);
            if f.round() < (e.frame as f32) || f.round() > end as f32 {
                continue;
            }
            let id = r.find(&e.bone).ok_or("骨骼不存在")?;
            let a = ((f - e.frame as f32) / (end - e.frame).max(1) as f32).clamp(0., 1.);
            let k = if e.wave {
                (a * std::f32::consts::TAU * e.cycles.unwrap_or(1.)).sin()
            } else if e.smooth {
                (a * std::f32::consts::PI).sin()
            } else {
                1.
            };
            p[id].q = (p[id].q * euler(e.degrees.map(|v| v * k))).normalize();
            p[id].p += Vec3::from(e.movement) * k;
            if let Some(goal) = e.ik {
                r.pin(&mut p, id, Vec3::from(goal), e.pole.map(Vec3::from), None)?;
            }
        }
        Ok(p)
    }
    fn poses(&self, f: f32) -> Res<Vec<Pose>> {
        let s = &self.settings;
        let mut p = self.edited(f)?;
        let r = &self.model()?.rig;
        if s.blend_frames > 0 {
            let t = 1. - ((self.duration()?.0 - 1) as f32 - f) / s.blend_frames as f32;
            if t > 0. {
                for (a, b) in p.iter_mut().zip(self.edited(0.)?) {
                    *a = a.mix(b, t * t * (3. - 2. * t))
                }
            }
        }
        let mut targets = vec![];
        for l in &s.locks {
            if f < l.from as f32 || f > l.to as f32 {
                continue;
            }
            let id = r
                .find(&format!("foot_{}", l.side))
                .ok_or("需要可识别的足部骨骼")?;
            let (goal, q) = if let Some(a) = l.anchor {
                (
                    Vec3::new(a[0], a[1], a[2]),
                    Quat::from_xyzw(a[3], a[4], a[5], a[6]).normalize(),
                )
            } else {
                let m = r.matrices(&self.edited(l.from as f32)?)[id];
                let mut v = m.w_axis.truncate();
                v.y = r.bind[id].w_axis.y;
                (v, m.to_scale_rotation_translation().1.normalize())
            };
            if targets.len() >= 2 {
                return Err("同一时间最多锁定两只脚".into());
            }
            targets.push((id, goal, q));
        }
        for _ in 0..4 {
            for &(foot, goal, _) in &targets {
                let Some(k) = r.parent[foot] else { continue };
                let Some(hip) = r.parent[k] else { continue };
                let w = r.matrices(&p);
                let a = w[hip].w_axis.truncate();
                let b = w[k].w_axis.truncate();
                let reach = a.distance(b) + b.distance(w[foot].w_axis.truncate()) - 0.0002;
                let delta = goal - a;
                if delta.length() > reach {
                    r.shift_root(&mut p, delta - delta.normalize_or_zero() * reach)
                }
            }
        }
        for (foot, goal, q) in targets {
            r.pin(&mut p, foot, goal, None, Some(q))?;
        }
        Ok(p)
    }
    pub(super) fn scene_poses(&self, i: usize, fps: u16) -> Res<Vec<Pose>> {
        let (n, rate) = self.duration()?;
        let t = self
            .settings
            .transform
            .time(i, n, rate as f32 / fps.max(1) as f32);
        let t = if self.settings.freeze {
            0.
        } else {
            t.min(n as f32 - 1.)
        };
        self.poses(t)
    }
    fn matrices(&self, i: usize, fps: u16) -> Res<Vec<Mat4>> {
        let w = self.model()?.rig.matrices(&self.scene_poses(i, fps)?);
        if w.iter().any(|x| !x.is_finite()) {
            return Err("骨骼姿态越界".into());
        }
        Ok(w)
    }
    pub(super) fn matrix(&self, c: &Camera, r: &Rig) -> Mat4 {
        self.settings.transform.matrix(c)
            * Mat4::from_scale(Vec3::splat(1. / r.size))
            * Mat4::from_translation(-r.center)
    }
    pub fn markers(
        &self,
        i: usize,
        fps: u16,
        c: &Camera,
        out: &mut BTreeMap<String, Mat4>,
    ) -> Res<()> {
        let r = &self.model()?.rig;
        let w = self.matrices(i, fps)?;
        let m = self.matrix(c, r);
        for (k, &i) in &r.map {
            out.insert(format!("bone:{k}"), m * w[i]);
        }
        for &i in &r.bones {
            out.insert(format!("bone:{}", r.names[i]), m * w[i]);
        }
        Ok(())
    }
    pub fn draw(&self, i: usize, fps: u16, dst: &mut raster::Surface, shadow: bool) -> Res<()> {
        let c = dst.cam;
        let r = &self.model()?.rig;
        let world = self.matrices(i, fps)?;
        let m = self.matrix(&c, r);
        let floor = self.settings.transform.offset[1] - self.settings.transform.size * 0.5;
        for shape in &r.geometry {
            let palette: Vec<_> = shape
                .joints
                .iter()
                .map(|(i, inv)| m * world[*i] * *inv)
                .collect();
            let mut v = Vec::with_capacity(shape.vertices.len());
            for a in &shape.vertices {
                let mut pt = Vec3::ZERO;
                let mut norm = Vec3::ZERO;
                for k in 0..4 {
                    let weight = a.weights[k];
                    if weight <= 0. {
                        continue;
                    }
                    let b = palette[a.indices[k]];
                    pt += b.transform_point3(a.point) * weight;
                    norm += b.transform_vector3(a.normal) * weight
                }
                if shadow {
                    dst.shadow(pt, floor, 0.005 * c.width as f32)
                }
                v.push(Vertex {
                    p: c.project(pt),
                    color: a.color * dst.light.shade(norm.normalize_or_zero()),
                    uv: a.uv,
                })
            }
            for f in shape.indices.chunks_exact(3) {
                dst.triangle([v[f[0]], v[f[1]], v[f[2]]], shape.tex.as_deref());
            }
        }
        if self.settings.skeleton {
            for &b in &r.bones {
                if let Some(a) = r.parent[b]
                    && r.bones.contains(&a)
                {
                    let pt = |k: usize| c.project(m.transform_point3(world[k].w_axis.truncate()));
                    dst.bone(pt(a), pt(b), (c.width as f32 * 0.0025).max(1.2));
                }
            }
        }
        Ok(())
    }
}
