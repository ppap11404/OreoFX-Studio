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
    let mut data = bin.to_vec();
    insert_asset(
        &mut doc,
        &mut data,
        model,
        Binding {
            name: None,
            joint,
            frames: local,
            fps,
            local_matrix: None,
            ensure_clock: false,
        },
    )?;
    finish(doc, data)
}

struct Binding<'a> {
    name: Option<&'a str>,
    joint: Option<usize>,
    frames: &'a [Pose],
    fps: u16,
    local_matrix: Option<Mat4>,
    ensure_clock: bool,
}

/// Give equal rigs independent, addressable node names. Node numbers remain
/// deterministic fallbacks for duplicates and excessively long labels.
fn namespace(part: &mut Value, id: &str) -> Res<()> {
    let nodes = list_mut(part, "nodes")?;
    let mut seen = BTreeSet::new();
    for (i, node) in nodes.iter_mut().enumerate() {
        let original = node["name"].as_str().unwrap_or_default();
        let label = format!("{id}/{original}");
        let label = if !original.is_empty() && label.len() <= 120 && seen.insert(label.clone()) {
            label
        } else {
            let mut l = format!("{id}/#{i}");
            while !seen.insert(l.clone()) {
                l.push('_');
            }
            l
        };
        node["name"] = json!(label);
    }
    Ok(())
}

fn insert_asset(
    doc: &mut Value,
    data: &mut Vec<u8>,
    model: &[u8],
    binding: Binding<'_>,
) -> Res<()> {
    let Binding {
        joint,
        frames: local,
        fps,
        ..
    } = binding;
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
    while data.len() % 4 != 0 {
        data.push(0)
    }
    if let Some(name) = binding.name {
        namespace(&mut part, name)?;
    }
    rebase(doc, &mut part, data.len())?;
    data.extend(extra);
    let offset = count(doc, "nodes");
    let scene = part["scene"].as_u64().unwrap_or(0) as usize;
    let mut children = if let Some(nodes) = part["scenes"][scene]["nodes"].as_array() {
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
            list_mut(doc, k)?.append(items)
        }
    }
    for k in ["extensionsUsed", "extensionsRequired"] {
        for ext in part[k].as_array().into_iter().flatten() {
            let dest = list_mut(doc, k)?;
            if !dest.contains(ext) {
                dest.push(ext.clone())
            }
        }
    }
    // Keep the geometry's normalization separate from animated placement.
    // A nonuniform external scale followed by a local rotation is not a
    // single TRS. Nesting the two retains both without introducing shear.
    if let Some(matrix) = binding.local_matrix {
        let id = count(doc, "nodes");
        let child = json!({"name":format!("Geometry.{}",binding.name.unwrap_or("model")),
            "children":children,"matrix":matrix.to_cols_array()});
        list_mut(doc, "nodes")?.push(child);
        children = vec![id];
    }
    let holder = count(doc, "nodes");
    let first = *local.first().ok_or("不能导出空帧区间")?;
    let name = binding
        .name
        .map_or_else(|| "Oreo_Mount".into(), |id| format!("Scene.{id}"));
    list_mut(doc,"nodes")?.push(json!({"name":name,"children":children,"translation":first.p.to_array(),"rotation":first.q.to_array(),"scale":first.s.to_array()}));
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
        doc["animations"] =
            json!([{"name":"Stage","extras":{"oreoFps":fps},"channels":[],"samplers":[]}])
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
    if (binding.ensure_clock && local.len() > 1 && count(&doc["animations"][0], "channels") == 0)
        || local.iter().any(|p| {
            p.p.distance(first.p) > 1e-5
                || p.s.distance(first.s) > 1e-5
                || p.q.dot(first.q).abs() < 0.999999
        })
    {
        let input = append(
            doc,
            data,
            1,
            (0..local.len()).map(|i| i as f32 / fps as f32),
        )?;
        doc["accessors"][input]["min"] = json!([0.0]);
        doc["accessors"][input]["max"] = json!([(local.len() - 1) as f32 / fps as f32]);
        for path in ["translation", "rotation", "scale"] {
            let output = match path {
                "translation" => append(doc, data, 3, local.iter().flat_map(|v| v.p.to_array()))?,
                "scale" => append(doc, data, 3, local.iter().flat_map(|v| v.s.to_array()))?,
                _ => {
                    let mut old = first.q;
                    append(
                        doc,
                        data,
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
    Ok(())
}

impl Model {
    /// Keep each source's UV mask and palette on the matching geometry
    /// range. Ordinary glTF readers see the original standard materials.
    fn append_masks(
        &self,
        doc: &mut Value,
        bin: &mut Vec<u8>,
        first: usize,
        view_base: usize,
        shared: &mut BTreeMap<Arc<[u8]>, usize>,
    ) -> Res<()> {
        if let Some(mask) = &self.mask {
            let view = if let Some(&v) = shared.get(&mask.data.0) {
                v
            } else {
                while !bin.len().is_multiple_of(4) {
                    bin.push(0);
                }
                let views = list_mut(doc, "bufferViews")?;
                let id = views.len();
                views.push(
                    json!({"buffer":0,"byteOffset":bin.len(),"byteLength":mask.data.0.len()}),
                );
                bin.extend_from_slice(&mask.data.0);
                shared.insert(mask.data.0.clone(), id);
                id
            };
            let entry = MaskRange {
                first,
                count: self.file()?.rig.names.len(),
                view,
                team: self.settings.team,
                ramp: self.settings.ramp,
            };
            list_mut(&mut doc["asset"]["extras"], "oreoMasks")?.push(json!(entry));
        } else {
            for m in self.masks()? {
                let mut entry = m.entry.clone();
                entry.first += first;
                entry.view += view_base;
                if self.settings.ramp.is_some() || self.settings.team.is_some() {
                    entry.team = self.settings.team;
                    entry.ramp = self.settings.ramp;
                }
                list_mut(&mut doc["asset"]["extras"], "oreoMasks")?.push(json!(entry));
            }
        }
        Ok(())
    }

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

enum Instance<'a> {
    Actor(&'a motion::Actor),
    Model(&'a Model),
}

impl Instance<'_> {
    fn nodes(&self) -> Res<usize> {
        Ok(match self {
            Self::Actor(a) => a.model()?.rig.names.len(),
            Self::Model(m) => m.file()?.rig.names.len() + m.settings.sockets.len(),
        })
    }
    fn normalization(&self, cam: &Camera) -> Res<Mat4> {
        match self {
            Self::Actor(a) => Ok(a.matrix(cam, &a.model()?.rig)),
            Self::Model(m) => m.matrix(cam, None),
        }
    }
    fn baked(&self, p: &Project) -> Res<Vec<u8>> {
        match self {
            Self::Model(m) => m.glb(p, "model"),
            Self::Actor(a) => {
                let poses = (p.first..=p.last)
                    .map(|i| a.scene_poses(i, p.fps))
                    .collect::<Res<Vec<_>>>()?;
                bake(
                    a.model.as_ref().map_or(MANNEQUIN, |m| m.data.0.as_ref()),
                    &a.model()?.rig,
                    &poses,
                    p.fps,
                    "Scene",
                    true,
                )
            }
        }
    }
}

fn placement_pose(matrix: Mat4) -> Res<Pose> {
    if !matrix.is_finite() || matrix.determinant().abs() < 1e-22 {
        return Err("场景物体的定位变换不可逆".into());
    }
    let (s, q, p) = matrix.to_scale_rotation_translation();
    let pose = Pose {
        p,
        q: q.normalize(),
        s,
    };
    if !pose.local().abs_diff_eq(matrix, 1e-4) {
        return Err("场景物体存在剪切，请先应用缩放".into());
    }
    Ok(pose)
}

impl Stage {
    /// Export one native, skinned glTF per visible instance into a shared
    /// scene. The timeline is sampled without camera direction or framing.
    /// Attachments on hidden parents still animate their visible children.
    pub fn scene_glb(&self, p: &Project) -> Res<Vec<u8>> {
        self.check_scene()?;
        let len = p.last.checked_sub(p.first).ok_or("导出区间为空")? + 1;
        if p.fps == 0 || len - 1 > 3600 * p.fps as usize {
            return Err("GLB 动画时长不能超过一小时".into());
        }
        let mut parts = Vec::new();
        if let Some(a) = &self.actor {
            parts.push(("actor", Instance::Actor(a)));
        }
        if let Some(m) = &self.model {
            parts.push(("model", Instance::Model(m)));
        }
        let mut node_frames = 0;
        let mut node_count = 0;
        for (id, obj) in &self.objects {
            let item = match &obj.source {
                ObjectSource::Actor(a) => Instance::Actor(a),
                ObjectSource::Model(m) => Instance::Model(m),
            };
            if obj.visible {
                parts.push((id, item));
            } else {
                // Hidden parents are evaluated for their child sockets too.
                node_frames += item.nodes()? * len;
            }
        }
        if parts.is_empty() {
            return Err("场景中没有可见模型或角色".into());
        }
        for (_, item) in &parts {
            node_count += item.nodes()? + 2;
        }
        if node_count > 4096 || node_frames + node_count * len > 2_000_000 {
            return Err("超出 GLB 的 4096 个节点或 200 万个节点帧，请缩短区间或精简模型".into());
        }
        // Capture external motion once per frame. Baked model channels stay
        // in the original rig and mesh coordinate system, including skin IBMs.
        let camera = Camera::new(0., 0., 1);
        let mut frames = vec![Vec::with_capacity(len); parts.len()];
        for i in p.first..=p.last {
            let (marks, placements) = self.posed(i, p.fps, &camera)?;
            for ((id, _), track) in parts.iter().zip(&mut frames) {
                let place = match *id {
                    "actor" => Mat4::IDENTITY,
                    "model" => {
                        if let Some(bone) = self
                            .model
                            .as_ref()
                            .and_then(|m| m.settings.attach_bone.as_ref())
                        {
                            let m = marks.get(&format!("bone:{bone}")).ok_or("缺少角色挂点")?;
                            let (_, q, t) = m.to_scale_rotation_translation();
                            Mat4::from_rotation_translation(q.normalize(), t)
                        } else {
                            Mat4::IDENTITY
                        }
                    }
                    id => placements.get(id).ok_or("缺少场景物体")?.placement,
                };
                track.push(placement_pose(place)?);
            }
        }
        let mut doc = json!({
            "asset":{"version":"2.0","generator":"Oreo FX Studio",
                "extras":{"oreoScene":1,"oreoFps":p.fps,"first":p.first,"last":p.last}},
            "scene":0,"scenes":[{"name":"Stage","nodes":[]}],
            "nodes":[],"buffers":[{"byteLength":0}]});
        let mut bin = Vec::new();
        let mut shared = BTreeMap::new();
        for ((id, instance), motion) in parts.iter().zip(&frames) {
            let first = count(&doc, "nodes");
            let view_base = count(&doc, "bufferViews");
            let blob = instance.baked(p)?;
            insert_asset(
                &mut doc,
                &mut bin,
                &blob,
                Binding {
                    name: Some(id),
                    joint: None,
                    frames: motion,
                    fps: p.fps,
                    local_matrix: Some(instance.normalization(&camera)?),
                    ensure_clock: true,
                },
            )?;
            if let Instance::Model(m) = instance {
                m.append_masks(&mut doc, &mut bin, first, view_base, &mut shared)?;
            }
            if bin.len() as u64 > MAX_FILE {
                return Err("场景 GLB 超过 48 MiB，请精简贴图或缩短片段".into());
            }
        }
        if count(&doc["animations"][0], "channels") == 0 {
            doc.as_object_mut().unwrap().remove("animations");
        }
        let bytes = finish(doc, bin)?;
        if bytes.len() as u64 > MAX_FILE {
            return Err("场景 GLB 超过 48 MiB，请精简贴图或缩短片段".into());
        }
        // Validate the finished file with the same bounds checks, active
        // scene and skin loader used by asset_import before touching disk.
        Model::new(
            motion::Source::embedded("Scene.glb".into(), bytes.clone()),
            None,
        )?;
        Ok(bytes)
    }
}
