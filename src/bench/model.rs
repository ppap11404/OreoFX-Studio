// SPDX-License-Identifier: GPL-3.0-only
//! Standalone glTF scenes share Motion Desk's hierarchy, animation sampler and
//! skinning data. Only material and view choices live in the editable project.
use super::*;
use image::RgbaImage;
use motion::io::{File, Pose, Rig};
use std::collections::{BTreeMap, BTreeSet};
mod draw;
mod export;
pub(super) use draw::Geometry;

#[derive(Debug, Copy, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    #[default]
    Lit,
    Albedo,
    Normals,
    Wire,
    Mask,
    Emission,
    Material,
    Roughness,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Key {
    /// Local source units; angles are degrees about the node origin.
    pub translation: [f32; 3],
    pub rotation: [f32; 3],
    pub scale: [f32; 3],
}
impl Default for Key {
    fn default() -> Self {
        Self {
            translation: [0.; 3],
            rotation: [0.; 3],
            scale: [1.; 3],
        }
    }
}
impl Key {
    pub(super) fn valid(&self) -> bool {
        self.translation.iter().all(|n| n.abs() <= 1e5)
            && self.rotation.iter().all(|n| n.abs() <= 36000.)
            && self.scale.iter().all(|n| n.abs() <= 100.)
    }
    pub(super) fn pose(&self) -> Pose {
        let [x, y, z] = self.rotation.map(f32::to_radians);
        Pose {
            p: self.translation.into(),
            q: Quat::from_euler(glam::EulerRot::XYZ, x, y, z),
            s: self.scale.into(),
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub transform: Transform,
    pub mode: Mode,
    pub smooth: bool,
    pub clip: Option<usize>,
    pub team: Option<[u8; 3]>,
    pub ramp: Option<[[u8; 3]; 16]>,
    pub hidden: Vec<usize>,
    pub solo: Option<usize>,
    pub keys: BTreeMap<usize, BTreeMap<usize, Key>>,
    pub sockets: BTreeMap<String, (usize, [f32; 3])>,
    pub attach_bone: Option<String>,
    pub pivot: Option<[f32; 3]>,
    pub rotation: [f32; 3],
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            transform: Transform::default(),
            mode: Mode::Lit,
            smooth: true,
            clip: None,
            team: Some([217, 71, 47]),
            ramp: None,
            hidden: vec![],
            solo: None,
            keys: Default::default(),
            sockets: Default::default(),
            attach_bone: None,
            pivot: None,
            rotation: [0.; 3],
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Mask {
    pub name: String,
    pub data: Blob,
    #[serde(skip)]
    pub(super) image: Parsed<RgbaImage>,
}
impl Mask {
    pub fn from_file(p: &Path) -> Res<Self> {
        let raw = bytes(p, 16 << 20)?;
        let mask = Self {
            name: file(p),
            data: Blob(raw.into()),
            image: Default::default(),
        };
        mask.get()?;
        Ok(mask)
    }
    pub fn get(&self) -> Res<&RgbaImage> {
        self.image.get(|| {
            let reader = image::ImageReader::with_format(
                std::io::Cursor::new(&*self.data.0),
                image::ImageFormat::Png,
            );
            let (w, h) = reader.into_dimensions().map_err(|e| e.to_string())?;
            if w == 0 || h == 0 || w > 8192 || h > 8192 || w as u64 * h as u64 > 24_000_000 {
                return Err("蒙版像素超限".into());
            }
            Ok(
                image::load_from_memory_with_format(&self.data.0, image::ImageFormat::Png)
                    .map_err(|e| e.to_string())?
                    .into_rgba8(),
            )
        })
    }
}
#[derive(Debug, Clone)]
struct Bounds {
    lo: Vec3,
    hi: Vec3,
    size: f32,
    center: Vec3,
}
/// Workbench-specific metadata supplements the normal GLB materials.
/// Each range addresses source mesh nodes and one raw PNG buffer view.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct MaskRange {
    first: usize,
    count: usize,
    view: usize,
    team: Option<[u8; 3]>,
    ramp: Option<[[u8; 3]; 16]>,
}
#[derive(Clone, Debug)]
struct EmbeddedMask {
    entry: MaskRange,
    mask: Mask,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub source: Arc<motion::Source>,
    pub mask: Option<Arc<Mask>>,
    pub settings: Settings,
    #[serde(skip)]
    bounds: Parsed<Bounds>,
    #[serde(skip)]
    embedded: Parsed<Vec<EmbeddedMask>>,
}
pub(super) fn point(v: &motion::io::SkinVertex, palette: &[Mat4]) -> Vec3 {
    let mut x = Vec3::ZERO;
    for j in 0..4 {
        if v.weights[j] > 0. {
            x += palette[v.indices[j]].transform_point3(v.point) * v.weights[j]
        }
    }
    x
}
impl Model {
    pub fn new(source: motion::Source, mask: Option<Mask>) -> Res<Self> {
        let mut settings = Settings::default();
        let file = source.get(true)?;
        if file.stage_units {
            // Do not implicitly center or fit an exported multi-object
            // stage a second time on import. Preserve world-space sockets.
            settings.transform.size = 1.;
            settings.transform.repeat = false;
            settings.pivot = Some([0.; 3]);
            settings.team = None;
        }
        if !file.clips.is_empty() {
            settings.clip = Some(0)
        }
        let model = Self {
            source: Arc::new(source),
            mask: mask.map(Arc::new),
            settings,
            bounds: Default::default(),
            embedded: Default::default(),
        };
        model.bounds()?;
        model.masks()?;
        Ok(model)
    }
    fn file(&self) -> Res<&File> {
        self.source.get(true)
    }
    fn masks(&self) -> Res<&[EmbeddedMask]> {
        if !self.file()?.stage_units {
            return Ok(&[]);
        }
        let masks = self.embedded.get(|| {
            let (mut doc, bin) = motion::io::split(&self.source.data.0)?;
            let list = doc["asset"]["extras"]["oreoMasks"].take();
            if list.is_null() {
                return Ok(vec![]);
            }
            if list.as_array().is_none_or(|v| v.len() > 256) {
                return Err("场景内嵌蒙版范围过多或无效".into());
            }
            let mut loaded = Vec::new();
            let mut end = 0;
            let mut pixels = 0;
            let mut bytes = 0;
            let mut views = BTreeMap::<usize, Mask>::new();
            for entry in
                serde_json::from_value::<Vec<MaskRange>>(list).map_err(|e| e.to_string())?
            {
                let limit = entry
                    .first
                    .checked_add(entry.count)
                    .ok_or("场景蒙版节点区间越界")?;
                if entry.first < end || entry.count == 0 || limit > self.file()?.rig.names.len() {
                    return Err("场景蒙版节点区间重叠或越界".into());
                }
                end = limit;
                if let Some(mask) = views.get(&entry.view) {
                    loaded.push(EmbeddedMask {
                        entry,
                        mask: mask.clone(),
                    });
                    continue;
                }
                let v = &doc["bufferViews"][entry.view];
                if v["buffer"] != 0 {
                    return Err("场景蒙版必须使用内嵌缓冲".into());
                }
                let offset = v["byteOffset"].as_u64().unwrap_or(0) as usize;
                let len = v["byteLength"]
                    .as_u64()
                    .filter(|n| *n <= 16 << 20)
                    .ok_or("场景蒙版文件过大")? as usize;
                let raw = bin
                    .get(offset..offset.saturating_add(len))
                    .ok_or("场景蒙版数据越界")?;
                bytes += len;
                if bytes > MAX_FILE as usize {
                    return Err("场景内嵌蒙版合计超过 48 MiB".into());
                }
                let mask = Mask {
                    name: format!("scene_{}.mask.png", entry.first),
                    data: Blob(raw.into()),
                    image: Default::default(),
                };
                let img = mask.get()?;
                pixels += img.width() as u64 * img.height() as u64;
                if pixels > 48_000_000 {
                    return Err("场景内嵌蒙版总像素超过 4800 万".into());
                }
                views.insert(entry.view, mask.clone());
                loaded.push(EmbeddedMask { entry, mask });
            }
            Ok(loaded)
        })?;
        Ok(masks)
    }
    fn bounds(&self) -> Res<&Bounds> {
        self.bounds.get(|| {
            let r = &self.file()?.rig;
            let mut lo = Vec3::splat(f32::MAX);
            let mut hi = -lo;
            for s in &r.geometry {
                let palette = s
                    .joints
                    .iter()
                    .map(|(i, b)| r.bind[*i] * *b)
                    .collect::<Vec<_>>();
                for v in &s.vertices {
                    let p = point(v, &palette);
                    if !p.is_finite() {
                        return Err("模型顶点越界".into());
                    }
                    lo = lo.min(p);
                    hi = hi.max(p);
                }
            }
            let size = (hi - lo).max_element();
            if !(1e-8..=1e9).contains(&size) {
                return Err("模型边界为空或无效".into());
            }
            Ok(Bounds {
                lo,
                hi,
                size,
                center: (lo + hi) * 0.5,
            })
        })
    }
    pub fn valid(&self) -> bool {
        let s = &self.settings;
        let Ok(f) = self.file() else { return false };
        let n = f.rig.names.len();
        self.bounds().is_ok()
            && self.masks().is_ok()
            && self.mask.as_ref().is_none_or(|m| m.get().is_ok())
            && s.transform.valid()
            && s.clip.is_none_or(|k| k < f.clips.len())
            && s.rotation.iter().all(|v| v.abs() <= 3600.)
            && s.hidden.len() <= n
            && s.hidden.iter().all(|i| *i < n)
            && s.solo.is_none_or(|k| k < n)
            && s.pivot.iter().flatten().all(|v| v.abs() < 1e6)
            && s.keys.len() <= n
            && s.keys
                .iter()
                .all(|(i, keys)| *i < n && keys.iter().all(|(time, k)| *time < 20480 && k.valid()))
            && s.sockets.len() <= 256
            && s.sockets.iter().all(|(k, (i, pt))| {
                !k.is_empty() && k.len() <= 96 && *i < n && pt.iter().all(|v| v.abs() <= 1e6)
            })
    }
    pub fn fps(&self) -> u16 {
        self.file()
            .ok()
            .and_then(|f| f.clips.get(self.settings.clip?))
            .map_or(30, |c| c.fps())
    }
    pub fn len_at(&self, fps: u16) -> usize {
        let s = &self.settings;
        let n = self
            .file()
            .ok()
            .and_then(|f| f.clips.get(s.clip?))
            .map(|q| {
                if s.transform.speed > 0. {
                    ((q.duration * f32::from(fps) / s.transform.speed).round() as usize)
                        .saturating_add(1 + s.transform.first)
                } else {
                    1
                }
            })
            .unwrap_or(1);
        n.max(
            s.keys
                .values()
                .filter_map(|k| k.last_key_value().map(|(i, _)| i + 1))
                .max()
                .unwrap_or(1),
        )
        .clamp(1, 20480)
    }
    pub fn info(&self) -> Value {
        let (Ok(f), Ok(b)) = (self.file(), self.bounds()) else {
            return Value::Null;
        };
        let clips=f.clips.iter().enumerate().map(|(i,c)|json!({"index":i,"name":c.name,"seconds":c.duration,"frames":c.frames(),"fps":c.fps(),"sample_rate":c.sample_rate,"tracks":c.channels.len()})).collect::<Vec<_>>();
        let mut view = self.settings.clone();
        view.keys.clear();
        json!({"name":self.source.name,"stage_units":f.stage_units,"embedded_masks":self.masks().map_or(0,|v|v.len()),"nodes":f.rig.names.len(),"meshes":f.rig.geometry.len(),"skinned":f.rig.skinned,
       "triangles":f.rig.geometry.iter().map(|q|q.indices.len()/3).sum::<usize>(),
       "vertices":f.rig.geometry.iter().map(|q|q.vertices.len()).sum::<usize>(),
       "bounds":[b.lo.to_array(),b.hi.to_array()],"center":b.center.to_array(),"extent":b.size,
       "materials":f.rig.geometry.iter().map(|q|q.material.index).collect::<BTreeSet<_>>().len(),
       "mask":self.mask.as_ref().map(|q|&q.name),"settings":view,"key_count":self.settings.keys.values().map(BTreeMap::len).sum::<usize>(),
       "frames":self.len_at(self.fps()),"fps":self.fps(),"frames_at_30":self.len_at(30),"clips":clips})
    }
    fn resolve(&self, k: &str) -> Option<usize> {
        let f = self.file().ok()?;
        let names = &f.rig.names;
        if let Ok(id) = k.parse::<usize>() {
            return (id < names.len()).then_some(id);
        }
        let mut found = names.iter().enumerate().filter(|(_, v)| *v == k);
        let first = found.next()?.0;
        found.next().is_none().then_some(first)
    }
    pub fn has(&self, k: &str) -> bool {
        if let Some(id) = k.strip_prefix("node:") {
            return self.resolve(id).is_some();
        }
        if let Some(id) = k.strip_prefix("socket:") {
            return self.settings.sockets.contains_key(id);
        }
        k == "model"
    }
    fn visible(&self, r: &Rig) -> Vec<bool> {
        let mut on = vec![true; r.names.len()];
        let mut branch = vec![false; r.names.len()];
        let hidden = self
            .settings
            .hidden
            .iter()
            .copied()
            .collect::<BTreeSet<_>>();
        for &i in &r.order {
            branch[i] =
                self.settings.solo.is_none_or(|k| k == i) || r.parent[i].is_some_and(|a| branch[a]);
            on[i] = !hidden.contains(&i) && r.parent[i].is_none_or(|a| on[a]);
        }
        for (v, b) in on.iter_mut().zip(branch) {
            *v &= b
        }
        on
    }
    fn pose(&self, i: usize, fps: u16) -> Res<Vec<Pose>> {
        let f = self.file()?;
        let s = &self.settings;
        let mut pose = if let Some(k) = s.clip {
            let a = f.clips.get(k).ok_or("GLB 动画编号不存在")?;
            let time = if let Some(rate) = a.sample_rate {
                // Wrap in sample units so the last pose is held exactly once.
                let rate = f32::from(rate);
                s.transform
                    .time(i, a.frames(), rate / f32::from(fps.max(1)))
                    / rate
            } else {
                let t = i.saturating_sub(s.transform.first) as f32 * s.transform.speed
                    / f32::from(fps.max(1));
                if s.transform.repeat {
                    t % (a.duration + 1. / 30.)
                } else {
                    t
                }
            };
            a.sample(&f.rig, time.min(a.duration))
        } else {
            f.rig.rest.clone()
        };
        for (&id, keys) in &s.keys {
            let (Some((a, u)), Some((b, v))) = (
                keys.range(..=i)
                    .next_back()
                    .or_else(|| keys.first_key_value()),
                keys.range(i..).next().or_else(|| keys.last_key_value()),
            ) else {
                continue;
            };
            let k = u.pose().mix(
                v.pose(),
                (i.saturating_sub(*a) as f32 / (b - a).max(1) as f32).min(1.),
            );
            let p = pose.get_mut(id).ok_or("GLB 节点越界")?;
            p.p += k.p;
            p.q = (p.q * k.q).normalize();
            p.s *= k.s;
        }
        Ok(pose)
    }
    fn matrices(&self, i: usize, fps: u16) -> Res<Vec<Mat4>> {
        let w = self.file()?.rig.matrices(&self.pose(i, fps)?);
        if w.iter().any(|m| !m.is_finite()) {
            return Err("节点变换越界".into());
        }
        Ok(w)
    }
    fn matrix(&self, cam: &Camera, parent: Option<Mat4>) -> Res<Mat4> {
        let s = &self.settings;
        let pose = if let Some(anchor) = parent {
            let (_, q, t) = anchor.to_scale_rotation_translation();
            let mut c = *cam;
            c.turn = q.normalize();
            Mat4::from_translation(t) * s.transform.matrix(&c)
        } else {
            s.transform.matrix(cam)
        };
        let [x, y, z] = s.rotation.map(f32::to_radians);
        let b = self.bounds()?;
        let m = pose
            * Mat4::from_quat(Quat::from_euler(glam::EulerRot::XYZ, x, y, z))
            * Mat4::from_scale(Vec3::splat(if self.file()?.stage_units {
                1.
            } else {
                1. / b.size
            }))
            * Mat4::from_translation(-s.pivot.map(Vec3::from).unwrap_or(b.center));
        if !m.is_finite() {
            return Err("GLB 挂点变换无效".into());
        }
        Ok(m)
    }
    pub fn markers(
        &self,
        i: usize,
        fps: u16,
        c: &Camera,
        parent: Option<Mat4>,
        out: &mut BTreeMap<String, Mat4>,
    ) -> Res<()> {
        let w = self.matrices(i, fps)?;
        let m = self.matrix(c, parent)?;
        // "model" is the actual placement pivot, not the GLB file origin.
        let pivot = self
            .settings
            .pivot
            .map(Vec3::from)
            .unwrap_or(self.bounds()?.center);
        out.insert("model".into(), m * Mat4::from_translation(pivot));
        let names = &self.file()?.rig.names;
        let mut seen = BTreeMap::<&str, usize>::new();
        for n in names {
            *seen.entry(n).or_default() += 1
        }
        for (k, n) in names.iter().enumerate() {
            out.insert(format!("node:{k}"), m * w[k]);
            if n.len() <= 120 && n.parse::<usize>().is_err() && seen[n.as_str()] == 1 {
                out.insert(format!("node:{n}"), m * w[k]);
            }
        }
        for (n, (k, x)) in &self.settings.sockets {
            out.insert(
                format!("socket:{n}"),
                m * w.get(*k).ok_or("节点无效")?.to_owned()
                    * Mat4::from_translation(Vec3::from(*x)),
            );
        }
        Ok(())
    }

    pub fn inspect(&self, i: usize, fps: u16, start: usize, count: usize) -> Res<Value> {
        let f = self.file()?;
        let r = &f.rig;
        let w = self.matrices(i, fps)?;
        let on = self.visible(r);
        let mut nodes = vec![];
        for k in (start..r.names.len()).take(count) {
            let primitives = r
                .geometry
                .iter()
                .filter(|s| s.node == k)
                .collect::<Vec<_>>();
            let moving = self
                .settings
                .clip
                .and_then(|c| f.clips.get(c))
                .is_some_and(|clip| clip.channels.iter().any(|ch| ch.bone == k));
            nodes.push(json!({"index":k,"name":r.names[k],"target":format!("node:{k}"),"parent":r.parent[k],"animated":moving,"visible":on[k],
        "position":w[k].w_axis.truncate().to_array(),"matrix":w[k].to_cols_array(),"triangles":primitives.iter().map(|q|q.indices.len()/3).sum::<usize>(),
        "materials":primitives.iter().map(|q|q.material.index).collect::<Vec<_>>(),"keys":self.settings.keys.get(&k)}))
        }
        let mut seen = BTreeSet::new();
        let mut materials = vec![];
        for s in &r.geometry {
            let m = &s.material;
            if !seen.insert(m.index) {
                continue;
            }
            materials.push(json!({"id":m.index,"name":m.name,"metal":m.metallic,"roughness":m.roughness,"emission":m.emission.to_array(),
        "unlit":m.unlit,"alpha":if m.alpha== -2.{"opaque"}else if m.alpha<0.{"blend"}else{"mask"},
        "maps":{"base":s.tex.as_ref().map(|t|t.dimensions()),"normal":m.normal.is_some(),"occlusion":m.ao.is_some(),
        "emission":m.glow.is_some(),"metal_rough":m.orm.is_some()}}))
        }
        let mask = if let Some(m) = &self.mask {
            let map = m.get()?;
            let mut n = [0usize; 4];
            for c in map.pixels() {
                n[(c[0] >= 128) as usize + 2 * (c[1] >= 128) as usize] += 1
            }
            json!({"file":m.name,"dimensions":map.dimensions(),"base":n[0],"team":n[1],"fixed_lamp":n[2],"team_lamp":n[3]})
        } else {
            Value::Null
        };
        Ok(
            json!({"info":self.info(),"frame":i,"nodes":nodes,"start":start,"total":r.names.len(),"materials":materials,"mask":mask}),
        )
    }
}
