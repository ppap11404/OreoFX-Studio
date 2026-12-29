// SPDX-License-Identifier: GPL-3.0-only
//! Multiple GLB assets share the same orthographic world. Object hierarchy
//! and mounts are evaluated from the timeline, never from the previous draw.
use super::*;
use glam::Mat3;
use std::collections::{BTreeMap, BTreeSet};

type Marks = BTreeMap<String, Mat4>;
pub(crate) const MAX_OBJECTS: usize = 64;
pub(crate) const MAX_MOUNTS: usize = 64;
const MAX_STAGE_BYTES: usize = 128 << 20;

pub(crate) fn valid_name(id: &str) -> bool {
    !id.trim().is_empty()
        && id.len() <= 80
        && id.chars().all(|v| v.is_alphanumeric() || "-_.".contains(v))
}
pub(crate) fn object_name(id: &str) -> bool {
    valid_name(id) && !matches!(id, "model" | "actor" | "center" | "root")
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum ObjectSource {
    Model(model::Model),
    Actor(motion::Actor),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Object {
    pub source: ObjectSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub keys: BTreeMap<usize, model::Key>,
    #[serde(default = "yes")]
    pub visible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<phase::Phase>,
}
fn yes() -> bool {
    true
}

fn actor_bytes(a: &motion::Actor) -> usize {
    let bytes = |s: &Arc<motion::Source>| s.data.0.len();
    a.model.as_ref().map_or(0, bytes)
        + match &a.clip {
            motion::Clip::External(file, _) => bytes(file),
            motion::Clip::Desk(d) => d.character.as_ref().map_or(0, bytes),
            _ => 0,
        }
}
fn model_bytes(v: &model::Model) -> usize {
    v.source.data.0.len() + v.mask.as_ref().map_or(0, |m| m.data.0.len())
}
impl ObjectSource {
    pub fn info(&self) -> Value {
        match self {
            Self::Model(v) => json!({"role":"model","asset":v.info()}),
            Self::Actor(a) => json!({"role":"actor","asset":a.info()}),
        }
    }
    fn bytes(&self) -> usize {
        match self {
            Self::Actor(a) => actor_bytes(a),
            Self::Model(v) => model_bytes(v),
        }
    }
    fn valid(&self) -> bool {
        match self {
            Self::Actor(a) => a.valid(),
            Self::Model(v) => v.settings.attach_bone.is_none() && v.valid(),
        }
    }
    fn has(&self, key: &str) -> bool {
        key == "root"
            || match self {
                Self::Actor(a) => key.strip_prefix("bone:").is_some_and(|k| a.has(k)),
                Self::Model(v) => v.has(key),
            }
    }
}

impl Object {
    pub fn new(source: ObjectSource) -> Self {
        Self {
            source,
            parent: None,
            keys: BTreeMap::new(),
            visible: true,
            phase: None,
        }
    }
    pub fn info(&self) -> Value {
        let mut data = self.source.info();
        data["parent"] = json!(self.parent);
        data["visible"] = json!(self.visible);
        data["keys"] = json!(self.keys);
        if let Some(phase) = &self.phase {
            data["phase"] = json!(phase);
        }
        data
    }
    fn valid(&self) -> bool {
        self.parent
            .as_ref()
            .is_none_or(|p| !p.is_empty() && p.len() <= 256)
            && self.keys.len() <= 4096
            && self.keys.iter().all(|(t, k)| {
                *t < 20480
                    && k.valid()
                    && k.translation.iter().all(|v| v.abs() <= 128.)
                    && k.scale.iter().all(|v| (0.0001..=16.).contains(v))
            })
            && self.phase.as_ref().is_none_or(phase::Phase::valid)
            && self.source.valid()
    }
    fn sample(&self, frame: usize) -> Mat4 {
        let (Some((&a, u)), Some((&b, v))) = (
            self.keys
                .range(..=frame)
                .next_back()
                .or_else(|| self.keys.first_key_value()),
            self.keys
                .range(frame..)
                .next()
                .or_else(|| self.keys.last_key_value()),
        ) else {
            return Mat4::IDENTITY;
        };
        let t = (frame.saturating_sub(a) as f32 / (b - a).max(1) as f32).min(1.);
        u.pose().mix(v.pose(), t).local()
    }
}

/// Extract a right-handed orientation even with nonuniformly scaled bones,
/// mirrored source geometry or a hidden node with a zero scale channel.
/// The local +Z direction sets the socket axis. Retain +Y where possible.
pub(super) fn rotation(m: Mat4) -> Quat {
    let z = m.z_axis.truncate().try_normalize().unwrap_or(Vec3::Z);
    let x = m
        .y_axis
        .truncate()
        .cross(z)
        .try_normalize()
        .unwrap_or_else(|| {
            let t = if z.y.abs() < 0.95 { Vec3::Y } else { Vec3::X };
            t.cross(z).normalize()
        });
    Quat::from_mat3(&Mat3::from_cols(x, z.cross(x), z)).normalize()
}
fn rigid(m: Mat4, unit: f32) -> Mat4 {
    Mat4::from_rotation_translation(rotation(m), m.w_axis.truncate() * unit)
}
fn primary_ref(k: &str) -> bool {
    k == "center"
        || k == "model"
        || k.starts_with("bone:")
        || k.starts_with("node:")
        || k.starts_with("socket:")
}

impl Stage {
    pub(crate) fn all_mounts(&self) -> impl Iterator<Item = &Mount> {
        self.mount.iter().chain(&self.mounts)
    }
    fn order(&self) -> Res<Vec<&str>> {
        if self.objects.len() > MAX_OBJECTS {
            return Err(format!("一个舞台最多容纳 {MAX_OBJECTS} 个附加对象"));
        }
        let mut order: Vec<&str> = vec![];
        let mut added = BTreeSet::new();
        while order.len() < self.objects.len() {
            let before = order.len();
            for (name, obj) in &self.objects {
                if added.contains(name.as_str()) {
                    continue;
                }
                if let Some(ref k) = obj.parent {
                    if !self.has_target(k) {
                        return Err(format!("对象 {name} 的父挂点 {k} 不存在"));
                    }
                    if !primary_ref(k)
                        && let Some((parent, _)) = k.split_once('/')
                        && !added.contains(parent)
                    {
                        continue;
                    }
                }
                order.push(name);
                added.insert(name.as_str());
            }
            if before == order.len() {
                return Err("场景对象不能循环挂接".into());
            }
        }
        Ok(order)
    }
    pub fn check_scene(&self) -> Res<()> {
        if self.objects.len() > MAX_OBJECTS || self.all_mounts().count() > MAX_MOUNTS {
            return Err("附加对象或挂点超过 64 个".into());
        }
        let bytes = self.actor.as_ref().map_or(0, actor_bytes)
            + self.model.as_ref().map_or(0, model_bytes)
            + self
                .objects
                .values()
                .map(|v| v.source.bytes())
                .sum::<usize>();
        if bytes > MAX_STAGE_BYTES {
            return Err("场景内嵌模型、动作与蒙版合计超过 128 MiB".into());
        }
        for (name, obj) in &self.objects {
            if !object_name(name) || !obj.valid() {
                return Err(format!("场景对象 {name} 的标识、模型、姿态或动作参数无效"));
            }
        }
        self.order()?;
        let mut names = BTreeSet::new();
        for m in self.all_mounts() {
            if !m.valid() {
                return Err(format!(
                    "特效挂点 {} 参数无效，检查帧区间、尺寸、旋转和图层",
                    m.target
                ));
            }
            if !self.has_target(&m.target) {
                return Err(format!("找不到特效挂点 {}", m.target));
            }
            if !m.name.is_empty() && !names.insert(&m.name) {
                return Err(format!("重复使用挂点名称 {}", m.name));
            }
        }
        Ok(())
    }
    pub fn valid_for(&self, p: &Project) -> bool {
        self.valid()
            && self.all_mounts().all(|m| {
                m.layers.iter().all(|&id| {
                    p.stack.get(id).is_some()
                        && p.stack
                            .layer(id)
                            .is_none_or(|l| !matches!(l.content, crate::layers::Content::Jet(_)))
                })
            })
    }
    pub(super) fn child_target(&self, name: &str) -> bool {
        !primary_ref(name)
            && name
                .split_once('/')
                .is_some_and(|(id, k)| self.objects.get(id).is_some_and(|o| o.source.has(k)))
    }
    fn placements(
        &self,
        frame: usize,
        fps: u16,
        cam: &Camera,
        marks: &mut Marks,
    ) -> Res<BTreeMap<String, Camera>> {
        let mut placed = BTreeMap::new();
        for name in self.order()? {
            let object = &self.objects[name];
            let base = if let Some(parent) = &object.parent {
                let m = *marks
                    .get(parent)
                    .ok_or_else(|| format!("没有可用的挂点 {parent}"))?;
                rigid(m, 1.)
            } else {
                Mat4::from_quat(cam.turn)
            };
            let placement = base * object.sample(frame);
            let c = Camera {
                turn: Quat::IDENTITY,
                placement,
                ..*cam
            };
            let mut local = BTreeMap::new();
            let root = match &object.source {
                ObjectSource::Actor(actor) => {
                    actor.markers(frame, fps, &c, &mut local)?;
                    actor.settings.transform.matrix(&c)
                }
                ObjectSource::Model(model) => {
                    model.markers(frame, fps, &c, None, &mut local)?;
                    local["model"]
                }
            };
            local.insert("root".into(), root);
            for (k, matrix) in local {
                if !matrix.is_finite() {
                    return Err(format!("对象 {name} 挂点 {k} 数值越界"));
                }
                marks.insert(format!("{name}/{k}"), matrix);
            }
            placed.insert(name.to_owned(), c);
        }
        Ok(placed)
    }
    pub(super) fn posed(
        &self,
        frame: usize,
        fps: u16,
        cam: &Camera,
    ) -> Res<(Marks, BTreeMap<String, Camera>)> {
        let mut marks = BTreeMap::from([("center".to_owned(), Mat4::from_quat(cam.turn))]);
        if let Some(a) = &self.actor {
            a.markers(frame, fps, cam, &mut marks)?;
        }
        if let Some(v) = &self.model {
            let parent = v
                .settings
                .attach_bone
                .as_ref()
                .map(|b| {
                    marks
                        .get(&format!("bone:{b}"))
                        .copied()
                        .ok_or("找不到角色挂点")
                })
                .transpose()?;
            v.markers(frame, fps, cam, parent, &mut marks)?;
        }
        let placements = self.placements(frame, fps, cam, &mut marks)?;
        if marks.values().any(|v| !v.is_finite()) {
            return Err("挂点数值越界".into());
        }
        Ok((marks, placements))
    }
    pub(super) fn object_info(&self) -> Value {
        Value::Object(
            self.objects
                .iter()
                .map(|(k, o)| (k.clone(), o.info()))
                .collect(),
        )
    }
    pub fn object_ids(&self) -> BTreeMap<String, u32> {
        let mut ids = BTreeMap::new();
        if self.actor.is_some() {
            ids.insert("actor".to_string(), 1);
        }
        if self.model.is_some() {
            ids.insert("model".to_string(), 2);
        }
        for (i, name) in self.objects.keys().enumerate() {
            ids.insert(name.clone(), i as u32 + 3);
        }
        ids
    }
}

impl Mount {
    pub(super) fn anchor_time(&self, i: usize) -> usize {
        if self.follow {
            i.min(self.release.unwrap_or(i))
        } else {
            self.start
        }
    }
    pub(super) fn pose(&self, cam: &Camera, m: Mat4) -> Mat4 {
        let socket = rotation(m);
        let offset = if self.local { socket } else { cam.turn };
        let pos = m.w_axis.truncate() + offset * Vec3::from(self.offset);
        // A named attachment used as a particle source inherits the complete
        // socket frame. Horizontal-only inheritance affects classic layers.
        Mat4::from_rotation_translation(
            socket * Quat::from_rotation_y(-self.heading.to_radians()),
            pos,
        )
    }
    pub(super) fn active_at(&self, frame: usize) -> bool {
        self.start <= frame && self.end.is_none_or(|e| frame <= e)
    }
}

fn mark_at<'a>(
    stage: &Stage,
    cam: &Camera,
    frame: usize,
    fps: u16,
    cache: &'a mut BTreeMap<usize, Marks>,
) -> Res<&'a Marks> {
    if let std::collections::btree_map::Entry::Vacant(slot) = cache.entry(frame) {
        slot.insert(stage.markers(frame, fps, cam)?);
    }
    Ok(&cache[&frame])
}
/// Stage coordinates share the same origin as FX but span half the extent.
/// Return rigid transforms in unrotated effect units to keep seeds, trajectories
/// and collision points identical across all facings and camera changes.
pub fn world_markers(p: &Project, frame: usize) -> Res<Marks> {
    let Some(stage) = &p.stage else {
        return Ok(BTreeMap::from([("center".into(), Mat4::IDENTITY)]));
    };
    let c = Camera::new(0., 0., 1);
    let mut cache = BTreeMap::new();
    let mut out = mark_at(stage, &c, frame, p.fps, &mut cache)?
        .iter()
        .map(|(k, &m)| (k.clone(), rigid(m, 2.)))
        .collect::<Marks>();
    for m in stage.all_mounts().filter(|m| !m.name.is_empty()) {
        let marks = mark_at(stage, &c, m.anchor_time(frame), p.fps, &mut cache)?;
        let target = if m.target.is_empty() {
            "center"
        } else {
            &m.target
        };
        let matrix = *marks
            .get(target)
            .ok_or_else(|| format!("找不到目标 {target}"))?;
        out.insert(format!("mount:{}", m.name), rigid(m.pose(&c, matrix), 2.));
    }
    Ok(out)
}
pub fn world_marker(p: &Project, target: &str, frame: usize) -> Res<Mat4> {
    let target = if target.is_empty() { "center" } else { target };
    world_markers(p, frame)?
        .get(target)
        .copied()
        .ok_or_else(|| format!("找不到场景目标 {target}"))
}
