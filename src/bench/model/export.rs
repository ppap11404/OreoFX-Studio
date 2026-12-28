// SPDX-License-Identifier: GPL-3.0-only
//! Write a new self-contained binary glTF, rebasing indices once, without
//! flattening meshes or turning the prop into a rendered plane. Stage units
//! are converted to the actor's original coordinates, never to screen space.
use super::*;
use crate::bench::motion::{
    MANNEQUIN,
    export::{append, bake, finish},
    io,
};

fn list_mut<'a>(v: &'a mut Value, k: &str) -> Res<&'a mut Vec<Value>> {
    if v[k].is_null() {
        v[k] = json!([])
    }
    v[k].as_array_mut()
        .ok_or_else(|| format!("GLB {k} is not an array"))
}
fn count(v: &Value, k: &str) -> usize {
    v[k].as_array().map_or(0, Vec::len)
}
fn shift(v: &mut Value, n: usize) -> Res<()> {
    if v.is_null() {
        return Ok(());
    }
    let old = v
        .as_u64()
        .filter(|&i| i <= 100_000_000)
        .ok_or("Invalid glTF index")?;
    *v = json!(old + n as u64);
    Ok(())
}
fn plus(v: &mut Value, k: &str, n: usize) -> Res<()> {
    if let Some(i) = v.get_mut(k) {
        shift(i, n)?
    }
    Ok(())
}
fn indices(v: &mut Value, k: &str, n: usize) -> Res<()> {
    if let Some(a) = v.get_mut(k).and_then(Value::as_array_mut) {
        for i in a {
            shift(i, n)?
        }
    }
    Ok(())
}
fn rebase(actor: &Value, prop: &mut Value, offset: usize) -> Res<()> {
    let n = |name| count(actor, name);
    let array = |v: &mut Value, name: &str| -> Res<()> {
        if !v[name].is_null() && !v[name].is_array() {
            return Err(format!("Bad GLB {name}"));
        }
        Ok(())
    };
    for key in [
        "bufferViews",
        "accessors",
        "images",
        "textures",
        "meshes",
        "nodes",
        "skins",
        "materials",
    ] {
        array(prop, key)?
    }
    if let Some(list) = prop["bufferViews"].as_array_mut() {
        for v in list {
            if v["extensions"]["EXT_meshopt_compression"].is_object() {
                return Err("请先解压 meshopt 网格".into());
            }
            v["byteOffset"] =
                json!(offset as u64 + v["byteOffset"].as_u64().unwrap_or(0).min(100_000_000));
            v["buffer"] = json!(0)
        }
    }
    if let Some(list) = prop["accessors"].as_array_mut() {
        for a in list {
            plus(a, "bufferView", n("bufferViews"))?;
            if let Some(s) = a.get_mut("sparse") {
                for k in ["indices", "values"] {
                    plus(&mut s[k], "bufferView", n("bufferViews"))?
                }
            }
        }
    }
    if let Some(list) = prop["images"].as_array_mut() {
        for a in list {
            plus(a, "bufferView", n("bufferViews"))?
        }
    }
    if let Some(list) = prop["textures"].as_array_mut() {
        for a in list {
            plus(a, "source", n("images"))?;
            plus(a, "sampler", n("samplers"))?;
            if let Some(extensions) = a.get_mut("extensions").and_then(Value::as_object_mut) {
                for item in extensions.values_mut() {
                    plus(item, "source", n("images"))?
                }
            }
        }
    }
    fn textures(v: &mut Value, n: usize) -> Res<()> {
        if let Some(fields) = v.as_object_mut() {
            for (k, child) in fields {
                if k.ends_with("Texture") {
                    plus(child, "index", n)?
                } else if k != "extras" {
                    textures(child, n)?
                }
            }
        }
        Ok(())
    }
    if let Some(list) = prop["materials"].as_array_mut() {
        for a in list {
            textures(a, n("textures"))?
        }
    }
    if let Some(list) = prop["meshes"].as_array_mut() {
        for m in list {
            for p in list_mut(m, "primitives")? {
                plus(p, "material", n("materials"))?;
                plus(p, "indices", n("accessors"))?;
                if let Some(obj) = p.get_mut("attributes").and_then(Value::as_object_mut) {
                    for k in obj.values_mut() {
                        shift(k, n("accessors"))?
                    }
                }
                if let Some(list) = p.get_mut("targets").and_then(Value::as_array_mut) {
                    for target in list {
                        if let Some(obj) = target.as_object_mut() {
                            for k in obj.values_mut() {
                                shift(k, n("accessors"))?
                            }
                        }
                    }
                }
            }
        }
    }
    for a in list_mut(prop, "nodes")? {
        plus(a, "mesh", n("meshes"))?;
        plus(a, "camera", n("cameras"))?;
        plus(a, "skin", n("skins"))?;
        indices(a, "children", n("nodes"))?;
    }
    if let Some(list) = prop["skins"].as_array_mut() {
        for a in list {
            plus(a, "inverseBindMatrices", n("accessors"))?;
            plus(a, "skeleton", n("nodes"))?;
            indices(a, "joints", n("nodes"))?
        }
    }
    if let Some(motion) = prop.get_mut("animations").and_then(|x| x.get_mut(0)) {
        for s in list_mut(motion, "samplers")? {
            plus(s, "input", n("accessors"))?;
            plus(s, "output", n("accessors"))?
        }
        for ch in list_mut(motion, "channels")? {
            plus(&mut ch["target"], "node", n("nodes"))?
        }
    }
    Ok(())
}
fn merge(
    actor: &[u8],
    model: &[u8],
    joint: Option<usize>,
    local: &[Pose],
    fps: u16,
) -> Res<Vec<u8>> {
    let (mut doc, bin) = io::split(actor)?;
    let (mut part, extra) = io::split(model)?;
    for ext in part["extensionsUsed"].as_array().into_iter().flatten() {
        if !matches!(
            ext.as_str(),
            Some(
                "KHR_materials_unlit"
                    | "KHR_materials_emissive_strength"
                    | "KHR_texture_transform"
                    | "KHR_mesh_quantization"
                    | "EXT_texture_webp"
            )
        ) {
            return Err(format!("合并前请展开 GLB 扩展 {ext}，仍可单独导出模型"));
        }
    }
    let mut data = bin.to_vec();
    while data.len() % 4 != 0 {
        data.push(0)
    }
    rebase(&doc, &mut part, data.len())?;
    data.extend(extra);
    let offset = count(&doc, "nodes");
    let scene = part["scene"].as_u64().unwrap_or(0) as usize;
    let children = if let Some(nodes) = part["scenes"][scene]["nodes"].as_array() {
        nodes
            .iter()
            .map(|q| {
                q.as_u64()
                    .filter(|k| *k < count(&part, "nodes") as u64)
                    .map(|k| k as usize + offset)
                    .ok_or("无效根节点")
            })
            .collect::<Result<Vec<_>, _>>()?
    } else {
        let mut roots = (offset..offset + count(&part, "nodes")).collect::<BTreeSet<_>>();
        for node in part["nodes"].as_array().unwrap() {
            for c in node["children"].as_array().into_iter().flatten() {
                roots.remove(&(c.as_u64().ok_or("无效节点")? as usize));
            }
        }
        roots.into_iter().collect::<Vec<_>>()
    };
    for k in [
        "bufferViews",
        "accessors",
        "images",
        "samplers",
        "textures",
        "materials",
        "meshes",
        "skins",
        "nodes",
        "cameras",
    ] {
        if let Some(items) = part[k].as_array_mut()
            && !items.is_empty()
        {
            list_mut(&mut doc, k)?.append(items)
        }
    }
    for k in ["extensionsUsed", "extensionsRequired"] {
        for ext in part[k].as_array().into_iter().flatten() {
            let dest = list_mut(&mut doc, k)?;
            if !dest.contains(ext) {
                dest.push(ext.clone())
            }
        }
    }
    let holder = count(&doc, "nodes");
    let first = local[0];
    list_mut(&mut doc,"nodes")?.push(json!({"name":"Oreo_Mount","children":children,"translation":first.p.to_array(),"rotation":first.q.to_array(),"scale":first.s.to_array()}));
    if let Some(bone) = joint {
        list_mut(&mut doc["nodes"][bone], "children")?.push(json!(holder))
    } else {
        let sel = doc["scene"].as_u64().unwrap_or(0) as usize;
        let root = doc
            .get_mut("scenes")
            .and_then(|v| v.get_mut(sel))
            .ok_or("角色缺少默认场景")?;
        list_mut(root, "nodes")?.push(json!(holder))
    }
    if doc["animations"].is_null() {
        doc["animations"] = json!([{"name":"Stage","channels":[],"samplers":[]}])
    }
    if let Some(a) = part.get_mut("animations").and_then(|x| x.get_mut(0)) {
        let anim = &mut doc["animations"][0];
        let prior = count(anim, "samplers");
        for item in list_mut(a, "channels")? {
            plus(item, "sampler", prior)?
        }
        for k in ["samplers", "channels"] {
            list_mut(anim, k)?.append(list_mut(a, k)?)
        }
    }
    // A parent with animated scale needs a compensating transform to keep
    // the held object's stage dimensions independent of the skeleton units.
    if local.iter().any(|p| {
        p.p.distance(first.p) > 1e-5
            || p.s.distance(first.s) > 1e-5
            || p.q.dot(first.q).abs() < 0.999999
    }) {
        let input = append(
            &mut doc,
            &mut data,
            1,
            (0..local.len()).map(|i| i as f32 / fps as f32),
        )?;
        doc["accessors"][input]["min"] = json!([0.0]);
        doc["accessors"][input]["max"] = json!([(local.len() - 1) as f32 / fps as f32]);
        for path in ["translation", "rotation", "scale"] {
            let output = match path {
                "translation" => append(
                    &mut doc,
                    &mut data,
                    3,
                    local.iter().flat_map(|v| v.p.to_array()),
                )?,
                "scale" => append(
                    &mut doc,
                    &mut data,
                    3,
                    local.iter().flat_map(|v| v.s.to_array()),
                )?,
                _ => {
                    let mut old = first.q;
                    append(
                        &mut doc,
                        &mut data,
                        4,
                        local.iter().flat_map(|v| {
                            old = if v.q.dot(old) < 0. { -v.q } else { v.q };
                            old.to_array()
                        }),
                    )?
                }
            };
            let anim = &mut doc["animations"][0];
            let sampler = count(anim, "samplers");
            list_mut(anim, "samplers")?
                .push(json!({"input":input,"output":output,"interpolation":"LINEAR"}));
            list_mut(anim, "channels")?
                .push(json!({"sampler":sampler,"target":{"node":holder,"path":path}}));
        }
    }
    finish(doc, data)
}

impl Model {
    pub fn glb(&self, p: &Project, mode: &str) -> Res<Vec<u8>> {
        if mode == "source" {
            return Ok(self.source.data.0.to_vec());
        }
        let f = self.file()?;
        let length = p.last + 1 - p.first;
        let actor = match mode {
            "model" => None,
            "assembly" => Some(
                p.stage
                    .as_ref()
                    .and_then(|s| s.actor.as_ref())
                    .ok_or("组合导出需要角色和 GLB 模型")?,
            ),
            _ => return Err("mode=source/model/assembly".into()),
        };
        if length
            * (f.rig.names.len()
                + actor
                    .map(|a| a.model().map(|v| v.rig.names.len()))
                    .transpose()?
                    .unwrap_or(0))
            > 2_000_000
        {
            return Err("缩短导出区间，组合动作上限 200 万个节点帧".into());
        }
        let poses = (p.first..=p.last)
            .map(|k| self.pose(k, p.fps))
            .collect::<Res<Vec<_>>>()?;
        let name = self
            .settings
            .clip
            .and_then(|k| f.clips.get(k))
            .map_or("Stage", |a| a.name.as_str());
        let pack = bake(&self.source.data.0, &f.rig, &poses, p.fps, name, false)?;
        let (mut doc, bin) = io::split(&pack)?;
        for (i, on) in self.visible(&f.rig).iter().enumerate() {
            if !on && let Some(q) = doc["nodes"][i].as_object_mut() {
                q.remove("mesh");
                q.remove("skin");
                q.remove("weights");
            }
        }
        for (name, (id, xyz)) in &self.settings.sockets {
            let k = count(&doc, "nodes");
            list_mut(&mut doc["nodes"][*id], "children")?.push(json!(k));
            list_mut(&mut doc, "nodes")?
                .push(json!({"name":format!("Socket_{name}"),"translation":xyz}))
        }
        let model = finish(doc, bin.to_vec())?;
        let data = if let Some(a) = actor {
            let rig = &a.model()?.rig;
            let joint = self
                .settings
                .attach_bone
                .as_ref()
                .map(|b| rig.find(b).ok_or("角色挂点不存在"))
                .transpose()?;
            let motion = (p.first..=p.last)
                .map(|k| a.scene_poses(k, p.fps))
                .collect::<Res<Vec<_>>>()?;
            let avatar = bake(
                a.model.as_ref().map_or(MANNEQUIN, |f| f.data.0.as_ref()),
                rig,
                &motion,
                p.fps,
                "Assembly",
                true,
            )?;
            let cam = Camera::new(0., 0., 1);
            let matrix = a.matrix(&cam, rig);
            let mut local = Vec::with_capacity(length);
            for pose in &motion {
                let parent = joint.map(|id| matrix * rig.matrices(pose)[id]);
                let m = parent.unwrap_or(matrix).inverse() * self.matrix(&cam, parent)?;
                if !m.is_finite() || m.determinant().abs() < 1e-22 {
                    return Err("手持物变换不可逆".into());
                }
                let (s, q, t) = m.to_scale_rotation_translation();
                let v = Pose {
                    p: t,
                    q: q.normalize(),
                    s,
                };
                if !v.local().abs_diff_eq(m, 0.001 + m.x_axis.length() * 0.001) {
                    return Err("骨骼存在非均匀缩放导致的剪切，请先应用缩放".into());
                }
                local.push(v);
            }
            merge(&avatar, &model, joint, &local, p.fps)?
        } else {
            model
        };
        if data.len() as u64 > MAX_FILE {
            return Err("烘焙后超过 48 MiB，请缩短片段或减小贴图".into());
        }
        // A stage export must pass the same bounds checks as a subsequent import.
        io::load(&data, true)?;
        Ok(data)
    }
}
