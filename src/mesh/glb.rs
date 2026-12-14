// SPDX-License-Identifier: GPL-3.0-only

//! Read animated triangle primitives from the selected GLB scene, honoring node
//! hierarchy, interleaved buffer views and the accessor's own byte offset.
use super::{Clip, Geometry as Mesh};
use glam::{Mat4, Quat, Vec3};
use serde::Deserialize;
const BAD: &str = "GLB 数据不完整或索引越界";
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Doc {
    #[serde(default)]
    animations: Vec<Animation>,
    scene: Option<usize>,
    scenes: Vec<Scene>,
    nodes: Vec<Node>,
    meshes: Vec<Model>,
    accessors: Vec<Accessor>,
    buffer_views: Vec<View>,
}
#[derive(Deserialize)]
struct Scene {
    nodes: Vec<usize>,
}
#[derive(Deserialize)]
struct Node {
    skin: Option<usize>,
    mesh: Option<usize>,
    #[serde(default)]
    children: Vec<usize>,
    matrix: Option<[f32; 16]>,
    translation: Option<[f32; 3]>,
    rotation: Option<[f32; 4]>,
    scale: Option<[f32; 3]>,
}
#[derive(Deserialize)]
struct Model {
    primitives: Vec<Primitive>,
}
#[derive(Deserialize)]
struct Primitive {
    attributes: std::collections::HashMap<String, usize>,
    indices: Option<usize>,
    mode: Option<u32>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Accessor {
    buffer_view: Option<usize>,
    #[serde(default)]
    byte_offset: usize,
    component_type: u32,
    count: usize,
    #[serde(rename = "type")]
    kind: String,
    sparse: Option<serde_json::Value>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct View {
    buffer: usize,
    #[serde(default)]
    byte_offset: usize,
    byte_length: usize,
    byte_stride: Option<usize>,
}
fn word(b: &[u8]) -> u32 {
    u32::from_le_bytes(b[..4].try_into().unwrap())
}
fn chunk(b: &mut &[u8], tag: &[u8]) -> Result<Vec<u8>, String> {
    if b.len() < 8 || &b[4..8] != tag {
        return Err("需要自带二进制网格的 GLB 2.0".into());
    }
    let end = 8 + word(b) as usize;
    let bytes = b.get(8..end).ok_or(BAD)?.to_vec();
    *b = &b[end..];
    Ok(bytes)
}
impl Doc {
    fn rows<'a>(
        &self,
        bin: &'a [u8],
        index: usize,
        kind: &str,
    ) -> Result<(usize, impl Iterator<Item = &'a [u8]>), String> {
        let a = self.accessors.get(index).ok_or(BAD)?;
        let v = self
            .buffer_views
            .get(a.buffer_view.ok_or("请导出未压缩的 GLB")?)
            .ok_or(BAD)?;
        let width = match (kind, a.kind.as_str(), a.component_type) {
            ("VEC3", "VEC3", 5126) => 12,
            ("SCALAR", "SCALAR", 5126) => 4,
            ("VEC4", "VEC4", 5126) => 16,
            ("index", "SCALAR", 5121) => 1,
            ("index", "SCALAR", 5123) => 2,
            ("index", "SCALAR", 5125) => 4,
            _ => return Err("请使用浮点位置和三角面索引".into()),
        };
        let stride = v.byte_stride.unwrap_or(width);
        if a.sparse.is_some()
            || v.buffer != 0
            || stride < width
            || stride > 252
            || a.count == 0
            || a.count > super::LIMIT * 3
        {
            return Err("仅支持常规内嵌网格，每个模型至多 20 万三角面".into());
        }
        let data = bin
            .get(v.byte_offset..)
            .and_then(|d| d.get(..v.byte_length))
            .and_then(|d| d.get(a.byte_offset..))
            .ok_or(BAD)?;
        if data.len() < (a.count - 1) * stride + width {
            return Err(BAD.into());
        }
        Ok((
            a.count,
            data.chunks(stride).take(a.count).map(move |r| &r[..width]),
        ))
    }
    fn add(
        &self,
        m: &mut Mesh,
        bin: &[u8],
        idx: usize,
        parent: Mat4,
        seen: &mut [bool],
        depth: usize,
    ) -> Result<(), String> {
        if depth > 128 || *seen.get(idx).ok_or(BAD)? {
            return Err("GLB 节点循环或嵌套过深".into());
        }
        seen[idx] = true;
        let node = &self.nodes[idx];
        if node.skin.is_some() {
            return Err("蒙皮动画请先导出为 ABC".into());
        }
        let local = if let Some(mat) = node.matrix {
            Mat4::from_cols_array(&mat)
        } else {
            Mat4::from_scale_rotation_translation(
                node.scale.map(Vec3::from).unwrap_or(Vec3::ONE),
                node.rotation
                    .map(Quat::from_array)
                    .unwrap_or(Quat::IDENTITY),
                node.translation.map(Vec3::from).unwrap_or(Vec3::ZERO),
            )
        };
        let tr = parent * local;
        if let Some(id) = node.mesh {
            for prim in &self.meshes.get(id).ok_or(BAD)?.primitives {
                if prim.mode.unwrap_or(4) != 4 {
                    continue;
                }
                let offset = m.vertices.len() as u32;
                let (count, rows) =
                    self.rows(bin, *prim.attributes.get("POSITION").ok_or(BAD)?, "VEC3")?;
                m.vertices.extend(rows.map(|r| {
                    tr.transform_point3(Vec3::new(
                        f32::from_bits(word(r)),
                        f32::from_bits(word(&r[4..])),
                        f32::from_bits(word(&r[8..])),
                    ))
                    .to_array()
                }));
                m.limit()?;
                let ids: Vec<u32> = if let Some(i) = prim.indices {
                    self.rows(bin, i, "index")?
                        .1
                        .map(|r| match r.len() {
                            1 => r[0] as u32,
                            2 => u16::from_le_bytes([r[0], r[1]]) as u32,
                            _ => word(r),
                        })
                        .collect()
                } else {
                    (0..count as u32).collect()
                };
                if ids.len() % 3 != 0 || ids.iter().any(|&i| i as usize >= count) {
                    return Err(BAD.into());
                }
                m.faces.extend(
                    ids.chunks_exact(3)
                        .map(|f| [offset + f[0], offset + f[1], offset + f[2]]),
                );
                m.limit()?;
            }
        }
        for &c in &node.children {
            self.add(m, bin, c, tr, seen, depth + 1)?
        }
        Ok(())
    }
}
#[derive(Deserialize)]
struct Animation {
    name: Option<String>,
    samplers: Vec<Sampler>,
    channels: Vec<Channel>,
}
#[derive(Deserialize)]
struct Sampler {
    input: usize,
    output: usize,
    interpolation: Option<String>,
}
#[derive(Deserialize)]
struct Channel {
    sampler: usize,
    target: Target,
}
#[derive(Deserialize)]
struct Target {
    node: usize,
    path: String,
}
struct Track {
    node: usize,
    property: String,
    times: Vec<f32>,
    values: Vec<glam::Vec4>,
    interp: String,
}
impl Track {
    fn apply(&self, doc: &mut Doc, t: f32) -> Result<(), String> {
        let b = self
            .times
            .partition_point(|x| *x <= t)
            .min(self.times.len() - 1);
        let a = b.saturating_sub(1);
        let dt = self.times[b] - self.times[a];
        let u = if dt > 0. {
            ((t - self.times[a]) / dt).clamp(0., 1.)
        } else {
            0.
        };
        let v = &self.values;
        let rot = self.property == "rotation";
        let q = |p: glam::Vec4| Quat::from_array(p.to_array()).normalize();
        let p = match self.interp.as_str() {
            "STEP" => {
                if u == 1. {
                    v[b]
                } else {
                    v[a]
                }
            }
            "CUBICSPLINE" => {
                v[a * 3 + 1] * (1. + u * u * (2. * u - 3.))
                    + v[a * 3 + 2] * (dt * u * (u - 1.) * (u - 1.))
                    + v[b * 3 + 1] * (u * u * (3. - 2. * u))
                    + v[b * 3] * (dt * u * u * (u - 1.))
            }
            "LINEAR" if rot => glam::Vec4::from_array(q(v[a]).slerp(q(v[b]), u).to_array()),
            "LINEAR" => v[a].lerp(v[b], u),
            _ => return Err("未知 GLB 关键帧插值".into()),
        };
        let n = doc.nodes.get_mut(self.node).ok_or(BAD)?;
        match self.property.as_str() {
            "translation" => n.translation = Some(p.truncate().into()),
            "scale" => n.scale = Some(p.truncate().into()),
            "rotation" => n.rotation = Some(q(p).to_array()),
            _ => return Err("变形动画请烘焙为 ABC".into()),
        }
        Ok(())
    }
}
pub(super) fn decode(bytes: &[u8], fps: u16) -> Result<Vec<Clip>, String> {
    if bytes.len() < 12
        || &bytes[..4] != b"glTF"
        || word(&bytes[4..]) != 2
        || word(&bytes[8..]) as usize != bytes.len()
    {
        return Err(BAD.into());
    }
    let mut b = &bytes[12..];
    let json = chunk(&mut b, b"JSON")?;
    let bin = chunk(&mut b, b"BIN\0")?;
    let read = || serde_json::from_slice::<Doc>(&json).map_err(|e| format!("GLB 节点无效 {e}"));
    let mut doc = read()?;
    let mut clips = Vec::new();
    let mut total = 0;
    for k in 0..doc.animations.len().max(1) {
        if k != 0 {
            doc = read()?
        }
        let mut duration = 0.0f32;
        let mut tracks = Vec::new();
        let mut name = "静态".to_string();
        if let Some(anim) = doc.animations.get(k) {
            name = anim
                .name
                .clone()
                .unwrap_or_else(|| format!("动画 {}", k + 1));
            for c in &anim.channels {
                let channel = anim.samplers.get(c.sampler).ok_or(BAD)?;
                let times: Vec<_> = doc
                    .rows(&bin, channel.input, "SCALAR")?
                    .1
                    .map(|r| f32::from_bits(word(r)))
                    .collect();
                if times
                    .iter()
                    .any(|x| !x.is_finite() || *x < 0. || *x > 20480.)
                    || times.windows(2).any(|p| p[0] >= p[1])
                {
                    return Err(BAD.into());
                }
                duration = duration.max(*times.last().ok_or(BAD)?);
                let kind = match c.target.path.as_str() {
                    "translation" | "scale" => "VEC3",
                    "rotation" => "VEC4",
                    _ => return Err("变形动画请烘焙为 ABC".into()),
                };
                let values: Vec<_> = doc
                    .rows(&bin, channel.output, kind)?
                    .1
                    .map(|r| {
                        let mut v = glam::Vec4::ZERO;
                        for (i, w) in r.chunks_exact(4).enumerate() {
                            v[i] = f32::from_bits(word(w))
                        }
                        v
                    })
                    .collect();
                let interp = channel
                    .interpolation
                    .clone()
                    .unwrap_or_else(|| "LINEAR".into());
                if values.len() != times.len() * if interp == "CUBICSPLINE" { 3 } else { 1 } {
                    return Err(BAD.into());
                }
                tracks.push(Track {
                    node: c.target.node,
                    property: c.target.path.clone(),
                    times,
                    values,
                    interp,
                });
            }
        }
        let start = tracks.iter().map(|a| a.times[0]).fold(duration, f32::min);
        let count = ((duration - start) * fps as f32 - 0.0001).ceil() as usize + 1;
        if count > 20480 {
            return Err("GLB 片段超过 20480 帧".into());
        }
        let mut frames = vec![];
        for i in 0..count {
            for track in &tracks {
                track.apply(&mut doc, start + i as f32 / fps as f32)?
            }
            let mut m = Mesh::default();
            let mut seen = vec![false; doc.nodes.len()];
            for &idx in &doc.scenes.get(doc.scene.unwrap_or(0)).ok_or(BAD)?.nodes {
                doc.add(&mut m, &bin, idx, Mat4::IDENTITY, &mut seen, 0)?
            }
            total += (m.vertices.len() + m.faces.len()) * 12;
            if total > 192 * 1024 * 1024 {
                return Err("采样后网格超过 192 MiB，建议简化模型或降低帧率".into());
            }
            frames.push(m)
        }
        clips.push(Clip { name, frames })
    }
    Ok(clips)
}
