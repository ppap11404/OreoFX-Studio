// SPDX-License-Identifier: GPL-3.0-only
//! Bounded, in-memory binary glTF skin and animation import. Never follows external URIs.
use super::*;
use glam::{Vec2, Vec4};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub q: Quat,
    pub p: Vec3,
    pub s: Vec3,
}
impl Pose {
    pub fn local(self) -> Mat4 {
        Mat4::from_scale_rotation_translation(self.s, self.q, self.p)
    }
    pub fn mix(self, b: Self, t: f32) -> Self {
        Self {
            q: self.q.slerp(b.q, t).normalize(),
            p: self.p.lerp(b.p, t),
            s: self.s.lerp(b.s, t),
        }
    }
    pub fn from(a: [f32; 7]) -> Self {
        Self {
            q: Quat::from_xyzw(a[0], a[1], a[2], a[3]).normalize(),
            p: Vec3::new(a[4], a[5], a[6]),
            s: Vec3::ONE,
        }
    }
    pub fn desk(self) -> [f32; 7] {
        let q = self.q.to_array();
        [q[0], q[1], q[2], q[3], self.p.x, self.p.y, self.p.z]
    }
}
#[derive(Clone, Debug)]
pub struct SkinVertex {
    pub alpha: f32,
    pub point: Vec3,
    pub normal: Vec3,
    pub color: Vec3,
    pub indices: [usize; 4],
    pub weights: [f32; 4],
    pub uv: Vec2,
}
#[derive(Clone, Debug)]
pub struct SkinMesh {
    pub node: usize,
    pub material: Material,
    pub vertices: Vec<SkinVertex>,
    pub indices: Vec<usize>,
    pub joints: Vec<(usize, Mat4)>,
    pub tex: Option<Arc<image::RgbaImage>>,
}
#[derive(Clone, Debug)]
pub struct Rig {
    pub names: Vec<String>,
    pub order: Vec<usize>,
    pub parent: Vec<Option<usize>>,
    pub rest: Vec<Pose>,
    pub bind: Vec<Mat4>,
    pub skinned: bool,
    pub map: BTreeMap<String, usize>,
    pub geometry: Vec<SkinMesh>,
    pub size: f32,
    pub center: Vec3,
    pub bones: Vec<usize>,
}
#[derive(Clone, Debug)]
pub struct Channel {
    pub bone: usize,
    pub channel: u8,
    pub times: Vec<f32>,
    pub values: Vec<[f32; 4]>,
    pub hold: bool,
    pub cubic: bool,
}
#[derive(Clone, Debug)]
pub struct Animation {
    pub name: String,
    pub duration: f32,
    /// Native frame interval for a uniformly baked clip, otherwise sample seconds.
    pub sample_rate: Option<u16>,
    pub channels: Vec<Channel>,
}
#[derive(Clone, Debug)]
pub struct File {
    pub rig: Rig,
    pub clips: Vec<Animation>,
    /// Scene exports are already in normalized stage units.
    pub stage_units: bool,
}
pub fn split(data: &[u8]) -> Res<(Value, &[u8])> {
    let u = |i: usize| -> Res<usize> {
        Ok(u32::from_le_bytes(
            data.get(i..i + 4)
                .ok_or("GLB 文件不完整")?
                .try_into()
                .unwrap(),
        ) as usize)
    };
    if data.get(..4) != Some(b"glTF")
        || u(4)? != 2
        || u(8)? != data.len()
        || data.get(16..20) != Some(b"JSON")
    {
        return Err("需要 GLB 2.0 二进制文件".into());
    }
    let j = 20 + u(12)?;
    if j > 16 << 20 || data.get(j + 4..j + 8) != Some(b"BIN\0") {
        return Err("GLB 需要内嵌二进制数据".into());
    }
    let doc: Value = serde_json::from_slice(&data[20..j]).map_err(|e| e.to_string())?;
    let bin = data.get(j + 8..j + 8 + u(j)?).ok_or("截断的 GLB 数据")?;
    if doc["buffers"].as_array().is_none_or(|a| a.len() != 1)
        || doc["buffers"][0].get("uri").is_some()
    {
        return Err("仅支持内嵌单缓冲的 GLB".into());
    }
    Ok((doc, bin))
}
fn idx(v: &Value) -> Res<usize> {
    v.as_u64()
        .filter(|i| *i <= 100_000_000)
        .map(|i| i as usize)
        .ok_or_else(|| "无效 GLB 索引".into())
}
fn off(v: &Value) -> Res<usize> {
    if v.is_null() { Ok(0) } else { idx(v) }
}
fn vec<const N: usize>(v: &Value, default: [f32; N]) -> Res<[f32; N]> {
    if v.is_null() {
        return Ok(default);
    }
    let mut a = default;
    if v.as_array().is_none_or(|l| l.len() != N) {
        return Err("无效 GLB 向量".into());
    }
    for (i, k) in a.iter_mut().enumerate() {
        *k = v[i]
            .as_f64()
            .filter(|v| v.abs() < 1e6)
            .ok_or("GLB 非数值")? as f32
    }
    Ok(a)
}
fn check<T>(v: &Value, items: &[T]) -> Res<usize> {
    let i = idx(v)?;
    if i >= items.len() {
        Err("GLB 引用越界".into())
    } else {
        Ok(i)
    }
}
struct Data<'a> {
    doc: &'a Value,
    buf: &'a [u8],
    limit: usize,
}
impl Data<'_> {
    fn view(&self, k: &Value) -> Res<(&[u8], usize)> {
        let v = &self.doc["bufferViews"][idx(k)?];
        if off(&v["buffer"])? != 0 {
            return Err("不支持外部 GLB 缓冲".into());
        }
        let a = off(&v["byteOffset"])?;
        let n = idx(&v["byteLength"])?;
        Ok((
            self.buf.get(a..a + n).ok_or("GLB 数据越界")?,
            off(&v["byteStride"])?,
        ))
    }
    fn array<const N: usize>(&mut self, k: &Value) -> Res<Vec<[f32; N]>> {
        let a = &self.doc["accessors"][idx(k)?];
        if !a["sparse"].is_null() {
            return Err("请先展开稀疏 GLB 属性".into());
        }
        let dims = match a["type"].as_str() {
            Some("SCALAR") => 1,
            Some("VEC2") => 2,
            Some("VEC3") => 3,
            Some("VEC4") => 4,
            Some("MAT4") => 16,
            _ => 0,
        };
        if dims != N && !(N == 4 && dims == 3) {
            return Err("GLB 属性维数不匹配".into());
        }
        let kind = idx(&a["componentType"])?;
        let sz = match kind {
            5120 | 5121 => 1,
            5122 | 5123 => 2,
            5125 | 5126 => 4,
            _ => return Err("不支持这种 GLB 分量".into()),
        };
        let n = idx(&a["count"])?;
        if n == 0 || n > 3_000_000 || n * N > self.limit {
            return Err("GLB 顶点或轨道超过预算".into());
        }
        self.limit -= n * N;
        let (buf, stride) = self.view(&a["bufferView"])?;
        let stride = if stride == 0 { dims * sz } else { stride };
        let start = off(&a["byteOffset"])?;
        if stride < dims * sz || start + (n - 1) * stride + dims * sz > buf.len() {
            return Err("GLB 属性不完整".into());
        }
        let norm = a["normalized"] == true;
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let mut v = [0.; N];
            if N == 4 && dims == 3 {
                v[3] = 1.
            }
            for (j, x) in v.iter_mut().take(dims).enumerate() {
                let d = &buf[start + stride * i + sz * j..];
                *x = match kind {
                    5120 => d[0] as i8 as f32 / if norm { 127. } else { 1. },
                    5121 => d[0] as f32 / if norm { 255. } else { 1. },
                    5122 => {
                        i16::from_le_bytes(d[..2].try_into().unwrap()) as f32
                            / if norm { 32767. } else { 1. }
                    }
                    5123 => {
                        u16::from_le_bytes(d[..2].try_into().unwrap()) as f32
                            / if norm { 65535. } else { 1. }
                    }
                    5125 => u32::from_le_bytes(d[..4].try_into().unwrap()) as f32,
                    _ => f32::from_le_bytes(d[..4].try_into().unwrap()),
                };
                if !x.is_finite() || x.abs() > 1e7 {
                    return Err("GLB 包含无效数值".into());
                }
            }
            out.push(v)
        }
        Ok(out)
    }
    fn attr<const N: usize>(&mut self, k: &Value, n: usize, d: [f32; N]) -> Res<Vec<[f32; N]>> {
        if k.is_null() {
            return Ok(vec![d; n]);
        }
        let a = self.array(k)?;
        if a.len() != n {
            return Err("GLB 属性数量不一致".into());
        }
        Ok(a)
    }
}
fn transform(node: &Value) -> Res<Pose> {
    let pose = if node["matrix"].is_array() {
        let m = Mat4::from_cols_array(&vec(&node["matrix"], [0.; 16])?);
        if m.determinant().abs() < 1e-18 {
            return Err("GLB 变换不可逆".into());
        }
        let (s, q, p) = m.to_scale_rotation_translation();
        Pose {
            s,
            p,
            q: q.normalize(),
        }
    } else {
        Pose {
            p: vec(&node["translation"], [0.; 3])?.into(),
            s: vec(&node["scale"], [1.; 3])?.into(),
            q: Quat::from_array(vec(&node["rotation"], [0., 0., 0., 1.])?).normalize(),
        }
    };
    if !pose.q.is_finite() {
        return Err("GLB 变换无效".into());
    }
    Ok(pose)
}
pub fn load(raw: &[u8], geometry: bool) -> Res<File> {
    let (doc, buf) = split(raw)?;
    let nodes = doc["nodes"].as_array().ok_or("GLB 缺少节点")?;
    let n = nodes.len();
    if !(1..=4096).contains(&n) {
        return Err("模型节点应在 1 至 4096 个之间".into());
    }
    let mut d = Data {
        doc: &doc,
        buf,
        limit: 20_000_000,
    };
    let mut parent = vec![None; n];
    let mut names = vec![];
    let mut rest = vec![];
    for (i, node) in nodes.iter().enumerate() {
        names.push(
            node["name"]
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| format!("Joint_{i}")),
        );
        rest.push(transform(node)?);
        for c in node["children"].as_array().into_iter().flatten() {
            if parent[check(c, nodes)?].replace(i).is_some() {
                return Err("GLB 节点有多个父节点".into());
            }
        }
    }
    let mut order: Vec<_> = (0..n).filter(|i| parent[*i].is_none()).collect();
    let mut bind = vec![Mat4::IDENTITY; n];
    let mut k = 0;
    while k < order.len() {
        let i = order[k];
        let base = parent[i].map_or(Mat4::IDENTITY, |id| bind[id]);
        bind[i] = base * rest[i].local();
        if !bind[i].is_finite() {
            return Err("骨架变换越界".into());
        }
        for c in nodes[i]["children"].as_array().into_iter().flatten() {
            order.push(idx(c)?)
        }
        k += 1
    }
    if k != n {
        return Err("骨架不能循环引用".into());
    }
    let mut rig = Rig {
        skinned: false,
        names,
        order,
        parent,
        rest,
        bind,
        map: Default::default(),
        geometry: vec![],
        size: 1.,
        center: Vec3::ZERO,
        bones: vec![],
    };
    let mut clips = vec![];
    for (j, anim) in doc["animations"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        let mut clip = Animation {
            name: anim["name"]
                .as_str()
                .map(String::from)
                .unwrap_or_else(|| format!("Clip_{j}")),
            duration: 0.,
            sample_rate: None,
            channels: vec![],
        };
        for a in anim["channels"].as_array().into_iter().flatten() {
            let b = &anim["samplers"][idx(&a["sampler"])?];
            let bone = check(&a["target"]["node"], nodes)?;
            let channel = match a["target"]["path"].as_str() {
                Some("translation") => 0,
                Some("rotation") => 1,
                Some("scale") => 2,
                _ => continue,
            };
            let values = d.array::<4>(&b["output"])?;
            let times: Vec<_> = d
                .array::<1>(&b["input"])?
                .into_iter()
                .map(|v| v[0])
                .collect();
            let cubic = b["interpolation"] == "CUBICSPLINE";
            if times.len() * (if cubic { 3 } else { 1 }) != values.len()
                || times.windows(2).any(|v| v[0] >= v[1])
                || times[0] < 0.
                || *times.last().unwrap() > 3600.
            {
                return Err("动画采样时间无效".into());
            }
            if channel == 1
                && values
                    .iter()
                    .skip(usize::from(cubic))
                    .step_by(if cubic { 3 } else { 1 })
                    .any(|v| Quat::from_array(*v).length_squared() < 1e-9)
            {
                return Err("动画四元数无效".into());
            }
            clip.duration = clip.duration.max(*times.last().unwrap());
            clip.channels.push(Channel {
                bone,
                channel,
                times,
                values,
                cubic,
                hold: b["interpolation"] == "STEP",
            })
        }
        if !clip.channels.is_empty() {
            clip.sample_rate = clip.baked_rate(anim["extras"]["oreoFps"].as_u64());
            clips.push(clip)
        }
    }
    if geometry {
        let mut active = vec![true; nodes.len()];
        if let Some(scene) = doc["scenes"].as_array() {
            let root = scene
                .get(off(&doc["scene"])?)
                .and_then(|x| x["nodes"].as_array())
                .ok_or("缺少活动场景")?;
            active.fill(false);
            for k in root {
                active[check(k, nodes)?] = true
            }
            for &i in &rig.order {
                if let Some(p) = rig.parent[i] {
                    active[i] |= active[p]
                }
            }
        }
        rig.geometry = load_mesh(&mut d, nodes, &mut rig.bones, &active)?;
        rig.skinned = !rig.bones.is_empty();
    }
    if rig.bones.is_empty() {
        rig.bones = rig.order.clone()
    }
    rig.identify();
    Ok(File {
        rig,
        clips,
        stage_units: doc["asset"]["extras"]["oreoScene"] == 1,
    })
}
impl Animation {
    // glTF stores key times in seconds. A pair of keys or a sparse curve
    // cannot tell us the editor's frame rate. Require a complete uniform
    // sampler and verify every channel before adopting an inferred clock.
    fn baked_rate(&self, hint: Option<u64>) -> Option<u16> {
        let times = &self.channels.iter().max_by_key(|c| c.times.len())?.times;
        if times.len() < 2 || self.duration <= 0. {
            return None;
        }
        let rate = ((times.len() - 1) as f64 / self.duration as f64).round() as u64;
        if !(1..=300).contains(&rate) || (hint != Some(rate) && (times.len() < 4 || rate < 12)) {
            return None;
        }
        let on_grid = |time: f32, frame: f64| {
            (time as f64 * rate as f64 - frame).abs() <= (2e-4_f64).max(frame * f32::EPSILON as f64)
        };
        if !times.iter().enumerate().all(|(i, &t)| on_grid(t, i as f64))
            || !self.channels.iter().all(|c| {
                c.times
                    .iter()
                    .all(|&t| on_grid(t, (t as f64 * rate as f64).round()))
            })
        {
            return None;
        }
        Some(rate as u16)
    }
    pub fn fps(&self) -> u16 {
        self.sample_rate.unwrap_or(30)
    }
    pub fn frames(&self) -> usize {
        (self.duration * f32::from(self.fps())).round() as usize + 1
    }
    pub fn sample(&self, r: &Rig, time: f32) -> Vec<Pose> {
        let mut poses = r.rest.clone();
        for c in &self.channels {
            // A glTF STEP key at the nominal frame must not slip a frame
            // because division by fps rounded one ulp below the timestamp.
            let edge = if c.hold {
                time + 2. * f32::EPSILON * time
            } else {
                time
            };
            let b = c.times.partition_point(|t| *t <= edge);
            let a = b.saturating_sub(1);
            let b = b.min(c.times.len() - 1);
            let t = if a == b || c.hold {
                0.
            } else {
                ((time - c.times[a]) / (c.times[b] - c.times[a])).clamp(0., 1.)
            };
            let p = &mut poses[c.bone];
            if c.cubic {
                let span = c.times[b] - c.times[a];
                let get = |k| Vec4::from(c.values[k]);
                let val = get(a * 3 + 1) * ((2. * t - 3.) * t * t + 1.)
                    + get(a * 3 + 2) * (span * t * (t - 1.) * (t - 1.))
                    + get(b * 3 + 1) * ((3. - 2. * t) * t * t)
                    + get(b * 3) * (span * t * t * (t - 1.));
                match c.channel {
                    0 => p.p = val.truncate(),
                    1 => {
                        if val.length_squared() > 1e-10 {
                            p.q = Quat::from_array(val.normalize().to_array())
                        }
                    }
                    _ => p.s = val.truncate(),
                }
                continue;
            }
            let (v, w) = (Vec4::from(c.values[a]), Vec4::from(c.values[b]));
            match c.channel {
                0 => p.p = v.lerp(w, t).truncate(),
                1 => {
                    p.q = Quat::from_array(v.to_array())
                        .normalize()
                        .slerp(Quat::from_array(w.to_array()).normalize(), t)
                        .normalize()
                }
                _ => p.s = v.lerp(w, t).truncate(),
            }
        }
        poses
    }
}
fn load_mesh(
    d: &mut Data<'_>,
    nodes: &[Value],
    bones: &mut Vec<usize>,
    active: &[bool],
) -> Res<Vec<SkinMesh>> {
    let doc = d.doc;
    let mut shapes = vec![];
    let mut count = 0;
    let mut maps = Textures::default();
    for (i, n) in nodes.iter().enumerate() {
        if n["mesh"].is_null() || !active[i] {
            continue;
        }
        let mut joints = vec![];
        if n["skin"].is_number() {
            let skin = &doc["skins"][idx(&n["skin"])?];
            let js = skin["joints"].as_array().ok_or("缺少关节")?;
            if js.is_empty() || js.len() > 1024 {
                return Err("关节数量无效".into());
            }
            let matrices = d.attr::<16>(
                &skin["inverseBindMatrices"],
                js.len(),
                Mat4::IDENTITY.to_cols_array(),
            )?;
            for (j, m) in js.iter().zip(matrices) {
                let k = check(j, nodes)?;
                if !bones.contains(&k) {
                    bones.push(k)
                }
                joints.push((k, Mat4::from_cols_array(&m)))
            }
        } else {
            joints.push((i, Mat4::IDENTITY));
        }
        let obj = &doc["meshes"][idx(&n["mesh"])?];
        for p in obj["primitives"].as_array().into_iter().flatten() {
            if !p["mode"].is_null() && p["mode"] != 4 {
                continue;
            }
            let a = &p["attributes"];
            let pos = d.array::<3>(&a["POSITION"])?;
            let nv = pos.len();
            count += nv;
            if count > 700000 || shapes.len() >= 256 {
                return Err("角色模型超过 70 万个顶点或 256 个分组".into());
            }
            let norm = d.attr(&a["NORMAL"], nv, [0., 0., 0.])?;
            let uv = d.attr(&a["TEXCOORD_0"], nv, [0., 0.])?;
            let ids = d.attr(&a["JOINTS_0"], nv, [0.; 4])?;
            let weights = d.attr(&a["WEIGHTS_0"], nv, [1., 0., 0., 0.])?;
            let color = d.attr(&a["COLOR_0"], nv, [1.; 4])?;
            let slot = if p["material"].is_null() {
                None
            } else {
                Some(idx(&p["material"])?)
            };
            let m = if let Some(k) = slot {
                doc["materials"].get(k).ok_or("GLB 材质索引越界")?
            } else {
                &Value::Null
            };
            let mat = &m["pbrMetallicRoughness"];
            let factor = Vec4::from(vec(&mat["baseColorFactor"], [1.; 4])?);
            let base = factor.truncate().max(Vec3::ZERO);
            let texture = maps.load(d, &mat["baseColorTexture"])?;
            let material = Material {
                index: slot,
                name: m["name"].as_str().map(str::to_string).unwrap_or_else(|| {
                    slot.map(|v| format!("Material {v}"))
                        .unwrap_or("Default".into())
                }),
                emission: Vec3::from(vec(&m["emissiveFactor"], [0.; 3])?)
                    * m["extensions"]["KHR_materials_emissive_strength"]["emissiveStrength"]
                        .as_f64()
                        .unwrap_or(1.)
                        .clamp(0., 50.) as f32,
                unlit: m["extensions"].get("KHR_materials_unlit").is_some(),
                glow: maps.load(d, &m["emissiveTexture"])?,
                normal: maps.load(d, &m["normalTexture"])?,
                normal_gain: m["normalTexture"]["scale"]
                    .as_f64()
                    .unwrap_or(1.)
                    .clamp(-16., 16.) as f32,
                orm: maps.load(d, &mat["metallicRoughnessTexture"])?,
                ao: maps.load(d, &m["occlusionTexture"])?,
                metallic: mat["metallicFactor"].as_f64().unwrap_or(1.).clamp(0., 1.) as f32,
                roughness: mat["roughnessFactor"].as_f64().unwrap_or(1.).clamp(0., 1.) as f32,
                alpha: match m["alphaMode"].as_str() {
                    Some("MASK") => m["alphaCutoff"].as_f64().unwrap_or(0.5).clamp(0., 1.) as f32,
                    Some("BLEND") => -1.,
                    _ => -2.,
                },
            };
            let mut vertices = Vec::with_capacity(nv);
            for k in 0..nv {
                let indices = ids[k].map(|f| f as usize);
                if indices.iter().any(|id| *id >= joints.len()) {
                    return Err("关节索引越界".into());
                }
                let w = Vec4::from(weights[k]).max(Vec4::ZERO);
                let w = if w.element_sum() > 1e-6 {
                    w / w.element_sum()
                } else {
                    Vec4::X
                };
                let alpha = color[k][3] * factor.w;
                let color = base * Vec4::from(color[k]).truncate();
                let color = Vec3::new(color.x.sqrt(), color.y.sqrt(), color.z.sqrt());
                vertices.push(SkinVertex {
                    alpha,
                    point: pos[k].into(),
                    normal: norm[k].into(),
                    color,
                    indices,
                    weights: w.to_array(),
                    uv: uv[k].into(),
                });
            }
            let indices = if p["indices"].is_null() {
                (0..nv).collect::<Vec<_>>()
            } else {
                d.array::<1>(&p["indices"])?
                    .iter()
                    .map(|q| q[0] as usize)
                    .collect()
            };
            if indices.len() % 3 != 0 || indices.iter().any(|v| *v >= nv) {
                return Err("无效三角面索引".into());
            }
            if a["NORMAL"].is_null() {
                for face in indices.chunks_exact(3) {
                    let [a, b, c] = [face[0], face[1], face[2]];
                    let n = (vertices[b].point - vertices[a].point)
                        .cross(vertices[c].point - vertices[a].point);
                    for i in [a, b, c] {
                        vertices[i].normal += n
                    }
                }
            }
            shapes.push(SkinMesh {
                node: i,
                material,
                vertices,
                indices,
                joints: joints.clone(),
                tex: texture,
            })
        }
    }
    if shapes.is_empty() {
        return Err("当前 GLB 场景缺少可绘制的三角面".into());
    }
    Ok(shapes)
}

type Texture = Option<Arc<image::RgbaImage>>;
#[derive(Debug, Clone)]
pub struct Material {
    pub index: Option<usize>,
    pub name: String,
    pub emission: Vec3,
    pub unlit: bool,
    pub glow: Texture,
    pub normal: Texture,
    pub normal_gain: f32,
    pub orm: Texture,
    pub ao: Texture,
    pub metallic: f32,
    pub roughness: f32,
    pub alpha: f32,
}
#[derive(Default)]
struct Textures {
    by_id: BTreeMap<usize, Arc<image::RgbaImage>>,
    pixels: u64,
}
impl Textures {
    fn load(&mut self, d: &Data<'_>, input: &Value) -> Res<Texture> {
        let Some(id) = input.get("index") else {
            return Ok(None);
        };
        let tex = &d.doc["textures"][idx(id)?];
        let source = tex["extensions"]["EXT_texture_webp"]
            .get("source")
            .unwrap_or(&tex["source"]);
        let i = idx(source)?;
        if let std::collections::btree_map::Entry::Vacant(slot) = self.by_id.entry(i) {
            let img = &d.doc["images"][i];
            let (b, _) = d.view(&img["bufferView"])?;
            let reader = image::ImageReader::new(std::io::Cursor::new(b))
                .with_guessed_format()
                .map_err(|e| e.to_string())?;
            let (w, h) = reader.into_dimensions().map_err(|e| e.to_string())?;
            if w == 0 || h == 0 || w > 8192 || h > 8192 {
                return Err("贴图分辨率超限".into());
            }
            self.pixels += w as u64 * h as u64;
            if self.pixels > 48_000_000 {
                return Err("贴图总像素超过 4800 万".into());
            }
            slot.insert(Arc::new(
                image::load_from_memory(b)
                    .map_err(|e| e.to_string())?
                    .into_rgba8(),
            ));
        }
        Ok(self.by_id.get(&i).cloned())
    }
}
