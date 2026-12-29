// SPDX-License-Identifier: GPL-3.0-only
//! Portable stage shared by desktop, batch and MCP. Only source data is serialized.
//! A parsed document is immutable and shared by undo snapshots and worker clones.
mod assembly;
pub mod model;
pub mod motion;
mod phase;
pub mod raster;
mod scene;
use crate::project::Project;
pub use assembly::{ClipDepth, scene_depth, scene_pass, scene_receivers};
use base64::{Engine, engine::general_purpose::STANDARD};
use glam::{Mat4, Quat, Vec3};
pub use scene::{Object, ObjectSource, world_marker, world_markers};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    path::Path,
    sync::{Arc, OnceLock},
};
type Res<T> = Result<T, String>;
pub const MAX_FILE: u64 = 48 * 1024 * 1024;
pub fn bytes(p: &Path, limit: u64) -> Res<Vec<u8>> {
    use std::io::Read;
    let f = std::fs::File::open(p).map_err(|e| {
        format!(
            "{} · {e}",
            p.file_name().unwrap_or_default().to_string_lossy()
        )
    })?;
    if !f.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("需要普通素材文件".into());
    }
    let mut b = vec![];
    f.take(limit + 1)
        .read_to_end(&mut b)
        .map_err(|e| e.to_string())?;
    if b.is_empty() || b.len() as u64 > limit {
        return Err(format!("文件为空或超出 {} 字节", limit));
    }
    Ok(b)
}
pub fn file(p: &Path) -> String {
    p.file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}
pub fn patch<T: serde::de::DeserializeOwned + Serialize>(obj: &mut T, fields: &Value) -> Res<()> {
    let mut v = serde_json::to_value(&obj).map_err(|e| e.to_string())?;
    for (k, val) in fields.as_object().ok_or("参数必须为对象")? {
        v[k] = val.clone();
    }
    *obj = serde_json::from_value(v).map_err(|e| e.to_string())?;
    Ok(())
}
#[derive(Debug, Clone, Default)]
pub struct Blob(pub Arc<[u8]>);
impl PartialEq for Blob {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0 == other.0
    }
}
impl Serialize for Blob {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(&self.0))
    }
}
impl<'de> Deserialize<'de> for Blob {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        if s.len() as u64 > MAX_FILE * 4 / 3 + 8 {
            return Err(serde::de::Error::custom("单项素材过大"));
        }
        Ok(Self(
            STANDARD.decode(s).map_err(serde::de::Error::custom)?.into(),
        ))
    }
}
#[derive(Clone, Debug)]
struct Parsed<T>(Arc<OnceLock<Res<T>>>);
impl<T> Default for Parsed<T> {
    fn default() -> Self {
        Self(Arc::new(OnceLock::new()))
    }
}
impl<T> PartialEq for Parsed<T> {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}
impl<T> Parsed<T> {
    fn get(&self, f: impl FnOnce() -> Res<T>) -> Res<&T> {
        self.0.get_or_init(f).as_ref().map_err(Clone::clone)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Transform {
    pub offset: [f32; 3],
    pub yaw: f32,
    pub size: f32,
    pub speed: f32,
    pub first: usize,
    pub repeat: bool,
}
impl Default for Transform {
    fn default() -> Self {
        Self {
            offset: [0.; 3],
            yaw: 0.,
            size: 0.69,
            speed: 1.,
            first: 0,
            repeat: true,
        }
    }
}
impl Transform {
    fn valid(&self) -> bool {
        self.offset.iter().all(|x| x.abs() <= 4.)
            && self.yaw.abs() <= 3600.
            && (0.01..=3.).contains(&self.size)
            && (0.0..=12.).contains(&self.speed)
            && self.first < 20480
    }
    fn time(&self, f: usize, len: usize, rate: f32) -> f32 {
        let t = (f.saturating_sub(self.first) as f32) * self.speed * rate;
        if self.repeat {
            t % (len.max(1) as f32)
        } else {
            t.min((len.max(1) - 1) as f32)
        }
    }
    pub fn matrix(&self, c: &Camera) -> Mat4 {
        c.placement
            * Mat4::from_translation(c.turn * Vec3::from(self.offset))
            * Mat4::from_quat(c.turn * Quat::from_rotation_y(-self.yaw.to_radians()))
            * Mat4::from_scale(Vec3::splat(self.size))
    }
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Output {
    #[default]
    Composite,
    Effects,
    Models,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Mount {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub target: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub layers: Vec<u32>,
    pub release: Option<usize>,
    pub follow_rotation: bool,
    pub origin: Option<[f32; 3]>,
    pub depth_bias: f32,
    pub offset: [f32; 3],
    pub pivot: [f32; 2],
    pub size: f32,
    pub front: bool,
    pub start: usize,
    pub end: Option<usize>,
    pub follow: bool,
    pub local: bool,
    pub follow_yaw: bool,
    pub heading: f32,
    pub framing: Option<[f32; 3]>,
}
impl Default for Mount {
    fn default() -> Self {
        Self {
            name: String::new(),
            target: String::new(),
            layers: vec![],
            release: None,
            follow_rotation: false,
            origin: None,
            depth_bias: 0.,
            offset: [0.; 3],
            pivot: [0.5, 0.5],
            size: 0.35,
            front: false,
            start: 0,
            end: None,
            follow: true,
            local: false,
            follow_yaw: false,
            heading: 0.,
            framing: None,
        }
    }
}
impl Mount {
    pub fn valid(&self) -> bool {
        self.heading.abs() <= 3600.
            && self.framing.is_none_or(|[zoom, x, y]| {
                (0.1..=10.).contains(&zoom) && x.abs() <= 2.5 && y.abs() <= 2.5
            })
            && self.target.len() <= 256
            && (self.name.is_empty() || scene::valid_name(&self.name))
            && self.layers.len() <= crate::layers::MAX_LAYERS + 1
            && self
                .layers
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len()
                == self.layers.len()
            && self
                .release
                .is_none_or(|t| (self.start..=self.end.unwrap_or(20479)).contains(&t))
            && !(self.follow_yaw && self.follow_rotation)
            && self.origin.iter().flatten().all(|n| n.abs() <= 16.)
            && self.depth_bias.abs() <= 4.
            && self.offset.iter().all(|n| n.abs() <= 2.)
            && self.pivot.iter().all(|n| n.abs() <= 2.)
            && (0.01..=4.).contains(&self.size)
            && self.start < 20480
            && self.end.is_none_or(|n| n >= self.start && n < 20480)
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Stage {
    pub actor: Option<motion::Actor>,
    pub model: Option<model::Model>,
    pub mount: Option<Mount>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mounts: Vec<Mount>,
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub objects: std::collections::BTreeMap<String, Object>,
    pub holdout: bool,
    pub output: Output,
    pub shadow: bool,
    pub light: Light,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Light {
    pub azimuth: f32,
    pub elevation: f32,
    pub exposure: f32,
    pub ambient: f32,
    pub key: [f32; 3],
    pub sky: [f32; 3],
    pub bounce: [f32; 3],
    pub spill: f32,
    /// Contact occlusion in the stage raster, separate from texture AO.
    pub occlusion: f32,
}
impl Default for Light {
    fn default() -> Self {
        Self {
            azimuth: -46.,
            elevation: 54.,
            exposure: 1.,
            ambient: 0.47,
            key: [1., 0.97, 0.89],
            sky: [0.95, 0.99, 1.08],
            bounce: [0.76, 0.70, 0.65],
            spill: 0.68,
            occlusion: 0.58,
        }
    }
}
impl Light {
    pub fn valid(&self) -> bool {
        self.azimuth.abs() <= 360.
            && self.elevation.abs() <= 90.
            && (0.0..=5.).contains(&self.exposure)
            && (0.0..=3.).contains(&self.ambient)
            && (0.0..=4.).contains(&self.spill)
            && (0.0..=1.).contains(&self.occlusion)
            && self
                .key
                .iter()
                .chain(&self.sky)
                .chain(&self.bounce)
                .all(|x| (0.0..=6.).contains(x))
    }
    pub fn sun(&self) -> Vec3 {
        let (s, c) = self.azimuth.to_radians().sin_cos();
        let (h, r) = self.elevation.to_radians().sin_cos();
        Vec3::new(s * r, h, c * r)
    }
    pub fn shade(&self, n: Vec3) -> Vec3 {
        let sky = Vec3::from(self.bounce).lerp(self.sky.into(), n.y * 0.5 + 0.5) * self.ambient;
        (sky + Vec3::from(self.key) * n.dot(self.sun()).max(0.) * 0.79) * self.exposure
    }
}
#[derive(Clone, Copy)]
pub struct Camera {
    pub turn: Quat,
    placement: Mat4,
    pub screen: Quat,
    pub width: usize,
    pub zoom: f32,
    pub shift: [f32; 2],
}
impl Camera {
    pub fn new(yaw: f32, pitch: f32, width: usize) -> Self {
        Self {
            turn: Quat::from_rotation_y(-yaw.to_radians()),
            placement: Mat4::IDENTITY,
            screen: Quat::from_rotation_x(pitch.to_radians()),
            width,
            zoom: 1.,
            shift: [0.; 2],
        }
    }
    pub fn project(self, v: Vec3) -> Vec3 {
        let a = self.screen * v * self.zoom;
        Vec3::new(0.5 + a.x + self.shift[0], 0.5 - a.y + self.shift[1], a.z) * self.width as f32
    }
}
impl Stage {
    pub fn valid(&self) -> bool {
        self.light.valid()
            && self.actor.as_ref().is_none_or(|a| a.valid())
            && self.model.as_ref().is_none_or(|v| {
                v.valid()
                    && v.settings
                        .attach_bone
                        .as_ref()
                        .is_none_or(|b| self.actor.as_ref().is_some_and(|a| a.has(b)))
            })
            && self.check_scene().is_ok()
    }
    pub fn has_target(&self, name: &str) -> bool {
        if name.is_empty() || name == "center" {
            return true;
        }
        if let Some(k) = name.strip_prefix("bone:") {
            return self.actor.as_ref().is_some_and(|a| a.has(k));
        }
        self.model.as_ref().is_some_and(|v| v.has(name)) || self.child_target(name)
    }
    pub fn info(&self) -> Value {
        json!({"actor":self.actor.as_ref().map(|a|a.info()),"model":self.model.as_ref().map(|v|v.info()),
          "mount":self.mount,"mounts":self.mounts,"objects":self.object_info(),"object_ids":self.object_ids(),
          "output":self.output,"shadow":self.shadow,"holdout":self.holdout,"light":self.light})
    }
    pub fn markers(
        &self,
        frame: usize,
        fps: u16,
        cam: &Camera,
    ) -> Res<std::collections::BTreeMap<String, Mat4>> {
        Ok(self.posed(frame, fps, cam)?.0)
    }
    pub fn cam(p: &Project, i: usize, w: u32) -> Camera {
        let q = p.evaluated(i);
        // scene.pitch tilts the emitter, not the camera. Both models and
        // particles have to project with exactly the same elevation.
        let mut c = Camera::new(q.yaw, q.elevation, w as usize);
        c.zoom = q.zoom;
        c.shift = [q.pan * 0.5, q.offset * 0.5];
        c
    }
    pub fn marker_info(&self, p: &Project, i: usize) -> Res<Value> {
        let c = Self::cam(p, i, p.size);
        let m = world_markers(p, i)?;
        let j: serde_json::Map<String, Value> = m
            .into_iter()
            .map(|(name, a)| {
                let fx = a.w_axis.truncate();
                let pt = c.turn * fx * 0.5;
                let pix = c.project(pt);
                (
                    name,
                    json!({"world":pt.to_array(),"pixel":[pix.x,pix.y],"depth":pix.z,
                "fx":fx.to_array(),"world_matrix":a.to_cols_array(),
                "direction":a.z_axis.truncate().to_array()}),
                )
            })
            .collect();
        Ok(json!({"frame":i,"size":p.size,"markers":j,
            "attachment_activity":self.all_mounts().map(|m|json!({"name":m.name,"target":m.target,
                "start":m.start,"active":m.active_at(i),"anchor_frame":m.anchor_time(i),"layers":m.layers})).collect::<Vec<_>>()}))
    }
    pub fn visual(&self) -> bool {
        self.actor.is_some() || self.model.is_some() || self.objects.values().any(|o| o.visible)
    }
    fn anchor(&self, m: &Mount, frame: usize, fps: u16, cam: &Camera) -> Res<Mat4> {
        self.markers(m.anchor_time(frame), fps, cam)?
            .get(if m.target.is_empty() {
                "center"
            } else {
                &m.target
            })
            .copied()
            .ok_or_else(|| "找不到已绑定的挂点".into())
    }
    #[cfg(test)]
    fn local_effect(&self, p: &Project, i: usize, inner: &mut Project) -> Res<()> {
        if let Some(m) = &self.mount {
            let camera = Self::cam(p, i, 1);
            let matrix = self.anchor(m, i, p.fps, &camera)?;
            Self::mounted_lens(p, inner, m, i, matrix, &camera);
        }
        Ok(())
    }
    pub fn render(&self, p: &Project, i: usize, w: u32, fx: Vec<u8>) -> Res<Vec<u8>> {
        let cam = Self::cam(p, i, w);
        let mut adjusted = self.mount.clone();
        let mut anchor = None;
        if let Some(m) = &mut adjusted {
            let matrix = self.anchor(m, i, p.fps, &cam)?;
            let pos = cam.project(m.pose(&cam, matrix).w_axis.truncate());
            if let Some([base, _, _]) = m.framing {
                m.size *= cam.zoom / base;
            }
            anchor = Some((pos, &*m));
        }
        let surface = self.rasterize(
            p,
            i,
            w,
            self.output == Output::Effects,
            assembly::Pass::Color,
        )?;
        Ok(surface.finish(w as usize, fx, anchor, self.output))
    }
}
impl Project {
    pub fn stage_mut(&mut self) -> &mut Stage {
        Arc::make_mut(self.stage.get_or_insert_with(|| Arc::new(Stage::default())))
    }
    pub fn stage_only(&mut self) {
        self.stack.base.enabled = false;
        self.stack.base.solo = false;
        self.grid = 128;
        self.yaw = 0.;
        self.elevation = 24.;
        self.zoom = 1.;
        self.pan = 0.;
        self.offset = 0.;
        self.scene.pitch = 0.;
        self.size = 512;
        self.fps = 30;
    }
}
/// A GLB animation library often contains an armature and clips but no
/// drawable meshes. Test that case before classifying skinned characters.
pub(crate) fn glb_role(header: &Value) -> Option<&'static str> {
    let has = |name: &str| header[name].as_array().is_some_and(|rows| !rows.is_empty());
    if has("meshes") {
        Some(
            if has("skins") && header["asset"]["extras"]["oreoScene"] != 1 {
                "actor"
            } else {
                "model"
            },
        )
    } else {
        has("animations").then_some("motion")
    }
}

pub fn add_asset(
    p: &mut Project,
    path: &Path,
    role: &str,
    mask: Option<&Path>,
    allow: impl Fn(&Path) -> Res<()>,
) -> Res<()> {
    allow(path)?;
    let ext = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase();
    match ext.as_str() {
        "json" => {
            let b = bytes(path, 90 << 20)?;
            let info: Value = serde_json::from_slice(&b).map_err(|e| e.to_string())?;
            if info["format"] == "MotionDesk/commands1" {
                p.stage_mut()
                    .actor
                    .as_mut()
                    .ok_or("先选择一个动作")?
                    .apply_commands(&info)?;
            } else {
                p.stage_mut().actor = Some(motion::Actor::from_desk(&b)?)
            }
        }
        "glb" => {
            if !matches!(role, "auto" | "model" | "actor" | "motion" | "glb") {
                return Err("GLB role 必须是 auto / actor / model / motion".into());
            }
            let source = motion::Source::embedded(file(path), bytes(path, MAX_FILE)?);
            let role = if role == "auto" {
                let (header, _) = motion::io::split(&source.data.0)?;
                glb_role(&header).ok_or("GLB 中没有可用模型或动作")?
            } else {
                role
            };
            let actor = role == "actor";
            if !actor && role != "motion" {
                let sibling = path.with_extension("mask.png");
                let side = mask.or_else(|| sibling.is_file().then_some(sibling.as_path()));
                let mask = side
                    .map(|side| {
                        allow(side)?;
                        model::Mask::from_file(side)
                    })
                    .transpose()?;
                p.stage_mut().model = Some(model::Model::new(source, mask)?);
            } else {
                let mut actor = p.stage_mut().actor.clone().unwrap_or_default();
                if role == "motion" {
                    actor.play(motion::Clip::External(Arc::new(source), 0))?
                } else {
                    let moving = !source.get(true)?.clips.is_empty();
                    actor.set_model(source)?;
                    actor.play(if moving {
                        motion::Clip::Embedded(0)
                    } else {
                        motion::Clip::Rest
                    })?;
                }
                p.stage_mut().actor = Some(actor)
            }
        }
        _ => return Err("请选择 GLB 模型、动作或 Motion Desk 工程".into()),
    }
    Ok(())
}
pub fn match_length(p: &mut Project) -> Res<()> {
    let s = p.stage.as_ref().ok_or("缺少场景")?;
    if let Some(a) = &s.actor {
        let (n, fps) = a.duration()?;
        p.fps = fps;
        p.resize(n.max(8));
        p.first = 0;
        p.last = n - 1;
    } else if let Some(v) = &s.model {
        p.fps = v.fps();
        let n = v.len_at(p.fps).max(2);
        p.resize(n.max(8));
        p.first = 0;
        p.last = n - 1;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
