// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use crate::bench::{
    self, Stage,
    motion::{self, Actor, Clip, Source},
};
use std::{io::Write, path::Path};

pub(super) const TOOLS: &[(&str, bool, &str, &str)] = &[
    (
        "fluid_bake",
        false,
        "Bake two-way gas-liquid exchange for a forward liquid layer (including time ramps) and a 1x base solver (up to 512 frames). start_fire enables the primary explosion. options accepts steam/quench/impulse/wind/evaporation 0..5, grid 16..40, passes 1..3, auto=true for automatic refresh after simulation edits. Re-bake or clear explicitly to change options.",
        "layer:i options:obj start_fire:b clear:b dry_run:b",
    ),
    (
        "fluid_info",
        true,
        "Check whether the gas and water exchange bake is stale, actual heated cells, pressure, speed, evaporated volume and bake settings.",
        "",
    ),
    (
        "liquid_engine",
        false,
        "Update a liquid solver, without touching other layers. detail=true enables GPU projection, film, refraction, bubble merging & breakup. material=water/foam/oil/acid/lava/gel. values adjusts engine=sph/flip/apic, grid 24..128, iterations even 2..48, flip_ratio, affine, projection, separation, sheet, breakup, ior, refraction, bubble_merge. Explicit values take precedence.",
        "layer:i detail:b material:s values:obj dry_run:b",
    ),
    (
        "liquid_surface",
        false,
        "Reconstruct a camera-independent 3D liquid mesh at timeline frame. Export a new GLB/OBJ in layer-local coordinates. Set bubbles=true for submerged gas. Resolution 40..192.",
        "path:s! layer:i frame:i resolution:i bubbles:b",
    ),
    (
        "stage_info",
        true,
        "Inspect a multi-object scene. Markers include pixel/depth, camera-rotated stage world, fx position and a column-major, orientation-only frame world_matrix in unrotated simulation units. Targets include bone:hand_r, node:ID, socket:name, objectID/socket:name, objectID/root and mount:name. Optionally request one target.",
        "frame:i markers:b target:s",
    ),
    (
        "asset_import",
        false,
        "Import GLB 2.0 or MotionDesk JSON. Auto-detect animated rigs, meshes and animation-only clips. role=model opens any GLB in the viewer with its animation clips and companion .mask.png, actor selects a skinned rig, motion retargets, auto chooses. Optional mask path. Set new_scene to clear the stage and match length. Otherwise keep FX.",
        "path:s! role:s mask:s new_scene:b match_length:b dry_run:b",
    ),
    (
        "stage_update",
        false,
        "Set one mount or replace all mounts (up to 64). Each binds target, optional name, layers (IDs, 0 primary, omit for whole FX), start/end, release frame, origin (actual 3D source) or pivot (normalized UV), offset (local=true uses socket axes), size, front, depth_bias, follow. Choose follow_yaw or follow_rotation, optional heading in degrees. Sockets can share a layer. Unbound layers play once in world. detach clears bindings. Output composite/models/effects, holdout=true clips transparent FX to the model. Light includes azimuth, elevation, exposure, key, bounce, sky, ambient, spill, occlusion (0..1).",
        "mount:obj mounts:objects detach:b output:s remove:s shadow:b light:obj holdout:b brief:s clear_brief:b dry_run:b",
    ),
    (
        "scene_object",
        false,
        "Create/edit a named GLB, actor or animated instance. Supply id with path (role auto/model/actor, optional mask), mannequin=true, or copy='model'/'actor'/other id. Patch values as glb_set or motion_edit, clip for an actor, visible, parent (e.g. bone:hand_r, otherID/socket:tip), detach, keys {frame:{translation,rotation,scale}} in stage units. Optional phase {keys:{frame:0..1},axis:[0,1,0],color:[68,236,255],noise:0.15,frequency:9,width:0.045,emission:2} dissolves an instance in bind coordinates. Phase 0 hides surfaces but keeps sockets, 1 reveals all. phase={} removes the effect. Use replace=true to replace source or remove=true to remove. Use stage_info to inspect targets.",
        "id:s! path:s role:s mask:s mannequin:b copy:s replace:b values:obj clip:s visible:b parent:s detach:b keys:obj phase:obj remove:b new_scene:b dry_run:b",
    ),
    (
        "scene_pass",
        true,
        "Preview a single scene pass at a chosen frame. pass=depth/normals/id/mask/models/albedo/emission/roughness/team/ao. Depth in unrotated FX units projected onto eye axis, grayscale [-2,2], larger nearer, background transparent. ID uses little-endian RGB. Returns PNG and object IDs. Optional probes are [{x,y}] in output pixels.",
        "pass:s! frame:i width:i probes:objects",
    ),
    (
        "motion_library",
        true,
        "List all built-in Motion Desk clips or inspect one by clip name. All are baked from the local CC0 library.",
        "clip:s",
    ),
    (
        "motion_apply",
        false,
        "Retarget a built-in clip, embedded skin animation index or external GLB path. Optional new_scene, mannequin, match_length (defaults true), in_place, loop blend. Source keys reset on clip change. Clips share the model and stage.",
        "clip:s path:s index:i new_scene:b mannequin:b match_length:b in_place:b blend_frames:i dry_run:b",
    ),
    (
        "motion_edit",
        false,
        "Edit current motion. values accepts transform, skeleton, in_place, blend_frames, locks (side l/r, from/to), keyframes {bone:{frame:[degrees xyz]}}. Append edits {bone,frame,end,degrees,movement,ik,pole,wave,cycles,smooth}. Zero-based frames. IK goals are model-space XYZ. MotionDesk/commands1 uses one-based frames.",
        "values:obj edits:objects commands:obj clear:b dry_run:b",
    ),
    (
        "motion_export",
        false,
        "Bake all source motion frames to a new GLB, BVH or MotionDesk JSON file. Set format=biped with a NEW folder path for Motion.bvh + Convert.ms (requires 3ds Max to convert to BIP). No external commands are executed.",
        "path:s! format:s",
    ),
    (
        "glb_export",
        false,
        "Write a new GLB. mode=scene bakes every visible model and actor in stage units over first..last including parent motion. Reimport with role=auto, address node:objectId/Name. model bakes active GLB animation, keys, visibility and sockets in model space. assembly joins the primary actor and prop. source preserves original model bytes. mask=true copies a sidecar for model/source only. FX and animated phase materials remain image layers. Scene export reports phase objects whose appearance is omitted.",
        "path:s! mode:s mask:b",
    ),
    (
        "glb_inspect",
        true,
        "GLB scene report with node hierarchy, material slots, map types, animated transforms, original bounds, mask coverage, frame and node pagination. Use node:<index> for duplicate names. Units are GLB local, world transform is before camera or attachments.",
        "frame:i start:i count:i object:s",
    ),
    (
        "glb_set",
        false,
        "Configure GLB model. values supports mode lit/albedo/material/roughness/normals/wire/mask/emission, clip index or null, smooth, team RGB, ramp (16 RGB), hidden node IDs, solo ID or null, transform, pivot, rotation XYZ, attach_bone (hand_r), keys {node:{frame:{translation,rotation,scale}}}, sockets {name:[node,[x,y,z]]}. Node edits are relative in source units/degrees. mask is a workspace PNG.",
        "values:obj mask:s clear_mask:b match_length:b dry_run:b",
    ),
    (
        "glb_compare",
        true,
        "Render two to four comparison panels from a GLB at an identical frame and lighting. modes default albedo/lit. Optional teams overrides with an array of RGB arrays (2..4) for evaluating the house mask.",
        "width:i frame:i modes:strings teams:teams",
    ),
];
fn info(p: &Project) -> Value {
    p.stage
        .as_ref()
        .map_or_else(|| json!({"empty":true}), |s| s.info())
}
fn start(v: &mut View) {
    v.p = Project::preset(0);
    v.p.stage_only();
    v.frame = 0
}
fn file(h: &Host, a: &Value, ext: &[&str]) -> Res<Source> {
    let p = h.path(a, false, ext)?;
    Ok(Source::embedded(
        bench::file(&p),
        bench::bytes(&p, bench::MAX_FILE)?,
    ))
}
fn asset(h: &Host, p: &mut Project, a: &Value) -> Res<()> {
    let path = h.path(a, false, &["glb", "json"])?;
    let mask = if a["mask"].is_string() {
        Some(h.path(&json!({"path":a["mask"]}), false, &["png"])?)
    } else {
        None
    };
    bench::add_asset(
        p,
        &path,
        a["role"].as_str().unwrap_or("auto"),
        mask.as_deref(),
        |q: &Path| {
            if q.canonicalize().map_err(err)?.starts_with(&h.0.root) && q.is_file() {
                Ok(())
            } else {
                Err("Linked assets must be workspace files".into())
            }
        },
    )
}
fn scene_object(h: &Host, p: &mut Project, a: &Value) -> Res<()> {
    use bench::{Object, ObjectSource};
    let id = a["id"].as_str().ok_or("scene_object needs id")?;
    let s = p.stage_mut();
    if a["remove"] == true {
        if a.as_object().is_none_or(|o| {
            o.keys()
                .any(|k| !matches!(k.as_str(), "id" | "remove" | "dry_run" | "if_revision"))
        }) {
            return Err("删除对象时只能指定 id 和 remove".into());
        }
        s.objects.remove(id).ok_or("找不到场景对象")?;
        return s.check_scene();
    }
    let new_sources = (a["path"].is_string() as usize)
        + (a["mannequin"] == true) as usize
        + (a["copy"].is_string() as usize);
    if new_sources > 1 {
        return Err("path、copy、mannequin 只能选择一种来源".into());
    }
    if a["replace"] == true && new_sources == 0 {
        return Err("replace 必须同时指定新来源".into());
    }
    if new_sources > 0 && s.objects.contains_key(id) && a["replace"] != true {
        return Err("对象已存在。仅更改参数时省略来源，替换时用 replace=true".into());
    }
    if a["role"].is_string() && !a["path"].is_string() {
        return Err("role 只适用于导入路径".into());
    }
    if a["detach"] == true && a["parent"].is_string() {
        return Err("parent 与 detach 不能同时设置".into());
    }
    let mut object = if let Some(from) = a["copy"].as_str() {
        match from {
            "model" => {
                let mut v = s.model.clone().ok_or("舞台没有主模型")?;
                let parent = v.settings.attach_bone.take().map(|k| format!("bone:{k}"));
                Object {
                    parent,
                    ..Object::new(ObjectSource::Model(v))
                }
            }
            "actor" => Object::new(ObjectSource::Actor(
                s.actor.clone().ok_or("舞台没有主角色")?,
            )),
            source => s
                .objects
                .get(source)
                .cloned()
                .ok_or("找不到要复制的场景对象")?,
        }
    } else if a["path"].is_string() {
        if matches!(a["role"].as_str(), Some("motion")) {
            return Err("scene_object 需要可显示的 GLB 模型或角色".into());
        }
        let mut temp = Project::default();
        asset(h, &mut temp, a)?;
        let source = temp.stage_mut();
        if let Some(m) = source.model.take() {
            Object::new(ObjectSource::Model(m))
        } else {
            let actor = source.actor.take().ok_or("导入的场景没有可渲染对象")?;
            if matches!(actor.clip, Clip::External(..)) {
                return Err("纯动作 GLB 不能作为可显示对象".into());
            }
            Object::new(ObjectSource::Actor(actor))
        }
    } else if a["mannequin"] == true {
        Object::new(ObjectSource::Actor(Actor::default()))
    } else {
        s.objects
            .get(id)
            .cloned()
            .ok_or("创建对象需要 path、copy 或 mannequin")?
    };
    if a["detach"] == true {
        object.parent = None
    }
    if let Some(parent) = a["parent"].as_str() {
        object.parent = Some(parent.to_string());
    }
    if let Some(keys) = a.get("keys") {
        object.keys = read(keys)?;
    }
    if let Some(settings) = a.get("phase") {
        let patch = settings.as_object().ok_or("phase 需要对象")?;
        if patch.is_empty() {
            object.phase = None;
        } else {
            let mut phase = object.phase.take().unwrap_or_default();
            bench::patch(&mut phase, settings)?;
            if !phase.valid() {
                return Err("phase 需要 1~4096 个 keys，帧 0~20479，显现进度 0~1。axis 须非零，noise 和 width 为 0~1，frequency 为 0.01~128，emission 为 0~32。".into());
            }
            object.phase = Some(phase);
        }
    }
    object.visible = field(a, "visible", object.visible)?;
    let mut values = a.get("values").cloned().unwrap_or_else(|| json!({}));
    let transform = values.as_object_mut().and_then(|v| v.remove("transform"));
    match &mut object.source {
        ObjectSource::Actor(actor) => {
            if a["mask"].is_string() {
                return Err("角色对象不使用固定模型蒙版".into());
            }
            if let Some(name) = a["clip"].as_str() {
                actor.play(if name == "rest" {
                    Clip::Rest
                } else if let Some(i) = name.strip_prefix("embedded:") {
                    Clip::Embedded(i.parse().map_err(|_| "embedded:动作序号")?)
                } else {
                    Clip::Library(name.into())
                })?;
            }
            if let Some(t) = transform {
                bench::patch(&mut actor.settings.transform, &t)?
            }
            bench::patch(&mut actor.settings, &values)?;
        }
        ObjectSource::Model(v) => {
            if a["clip"].is_string() {
                return Err("GLB 模型请使用 values.clip 指定动画序号".into());
            }
            if !a["path"].is_string() && a["mask"].is_string() {
                let mask = h.path(&json!({"path":a["mask"]}), false, &["png"])?;
                v.mask = Some(Arc::new(bench::model::Mask::from_file(&mask)?));
            }
            if let Some(t) = transform {
                bench::patch(&mut v.settings.transform, &t)?
            }
            bench::patch(&mut v.settings, &values)?;
            if v.settings.attach_bone.is_some() {
                return Err("附加对象使用 parent: bone:骨骼名".into());
            }
        }
    }
    s.objects.insert(id.to_owned(), object);
    s.check_scene()
}
fn scene_pass(p: &Project, i: usize, a: &Value) -> Res<Response> {
    let w = field(a, "width", p.size)?;
    if !(64..=1024).contains(&w) || w % 8 != 0 {
        return Err("width 64..1024 divisible by 8".into());
    }
    let pass = a["pass"].as_str().ok_or("pass")?;
    let rgba = bench::scene_pass(p, i, w, pass)?;
    let img = image::RgbaImage::from_raw(w, w, rgba).ok_or("舞台渲染尺寸异常")?;
    let mut samples = vec![];
    if let Some(probes) = a["probes"].as_array() {
        let mut q = p.clone();
        q.stage_mut().output = bench::Output::Composite;
        let depths = bench::scene_depth(&q, i, w)?;
        for point in probes {
            let x = int(point, "x", usize::MAX);
            let y = int(point, "y", usize::MAX);
            if x >= w as usize || y >= w as usize {
                return Err("采样位置不在图像内".into());
            }
            let depth = depths
                .as_ref()
                .map(|d| d[y * w as usize + x])
                .filter(|&z| z > -f32::MAX);
            let color = img.get_pixel(x as u32, y as u32);
            samples.push(json!({"x":x,"y":y,"rgba":color.0,"depth":depth}));
        }
    }
    let ids = p.stage.as_ref().map(|s| s.object_ids());
    Ok((
        json!({"pass":pass,"frame":i,"width":w,"object_ids":ids,
          "depth_units":"dot(world_fx,eye), nearer = larger","depth_display_range":[-2.,2.],"probes":samples}),
        graphics::png(img)?,
    ))
}
fn export(h: &Host, p: &Project, a: &Value) -> Res<Response> {
    let actor = p
        .stage
        .as_ref()
        .and_then(|s| s.actor.as_ref())
        .ok_or("请选择角色")?;
    let kind = a["format"].as_str().unwrap_or("");
    let name = a["path"].as_str().ok_or("path")?;
    if kind == "biped" {
        let body = actor.bvh()?;
        let script = actor.max_script()?;
        let dir = h.path(a, true, &[])?;
        fs::create_dir(&dir).map_err(err)?;
        storage::write_file(&dir.join("Motion.bvh"), |b| {
            b.write_all(body.as_bytes()).map_err(err)
        })?;
        storage::write_file(&dir.join("Convert.ms"), |b| {
            b.write_all(script.as_bytes()).map_err(err)
        })?;
        return reply(
            json!({"folder":name,"files":["Motion.bvh","Convert.ms"],"requires":"3ds Max","converted":false}),
        );
    }
    let path = h.path(a, true, &["glb", "bvh", "json"])?;
    let e = path
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_lowercase();
    if !kind.is_empty() && kind != e {
        return Err("文件名和格式不匹配".into());
    }
    let data = match e.as_str() {
        "glb" => actor.glb()?,
        "bvh" => actor.bvh()?.into_bytes(),
        _ => actor.desk()?,
    };
    let size = storage::write_file(&path, |w| w.write_all(&data).map_err(err))?;
    let (n, fps) = actor.duration()?;
    reply(json!({"path":name,"format":e,"frames":n,"fps":fps,"bytes":size}))
}
pub(super) fn dispatch(h: &Host, n: &str, a: &Value, v: &mut View) -> Res<Response> {
    if a["new_scene"] == true {
        start(v)
    }
    let p = &mut v.p;
    let frame = int(a, "frame", v.frame);
    if frame >= p.frames {
        return Err("Frame outside timeline".into());
    }
    let mut changed_length = false;
    match n {
        "scene_object" => scene_object(h, p, a)?,
        "scene_pass" => return scene_pass(p, frame, a),
        "fluid_info" => {
            return reply(
                p.exchange
                    .as_ref()
                    .map_or(json!({"baked":false}), |x| x.info(p)),
            );
        }
        "fluid_bake" => {
            if a["clear"] == true {
                p.exchange = None;
                return reply(json!({"baked":false}));
            }
            if a["start_fire"] == true {
                p.stack.base.enabled = true;
                p.stack.base.name = "主烟火".into();
                p.shading.show_smoke = true;
                p.shading.show_fire = true;
                p.shading.mushroom = false;
                p.fluid.advanced = true;
            }
            let mut opt = crate::liquid::coupling::Exchange::default();
            if let Some(q) = a.get("options") {
                bench::patch(&mut opt, q)?
            }
            opt.layer = field(a, "layer", direction::liquid_layer(p).unwrap_or(0))?;
            let mut lock = h.preview_gpu()?;
            let gpu = graphics::gpu(&h.0.gpu, &mut lock, p)?;
            let mut result = gpu.exchange(p, opt, &mut || !h.0.closed.load(Relaxed))?;
            result["dry_run"] = json!(a["dry_run"] == true);
            return reply(result);
        }
        "liquid_engine" => {
            let id = field(a, "layer", direction::liquid_layer(p).unwrap_or(0))?;
            let l = p.stack.layer_mut(id).ok_or("请选择液体图层")?;
            let crate::layers::Content::Liquid(e) = &mut l.content else {
                return Err("所选图层没有液体".into());
            };
            if let Some(x) = a["detail"].as_bool() {
                e.detail(x)
            }
            if let Some(material) = a["material"].as_str() {
                e.material(material)?
            }
            if let Some(values) = a.get("values") {
                bench::patch(&mut e.hydro, values)?
            }
            if !e.valid() {
                return Err("无效流体参数，请核对网格精度及偶数迭代次数".into());
            }
            return reply(json!({"layer":id,"dry_run":a["dry_run"]==true,"liquid":e}));
        }
        "liquid_surface" => {
            let id = field(a, "layer", direction::liquid_layer(p).unwrap_or(0))?;
            let path = h.path(a, true, &["glb", "obj"])?;
            let e = path
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase();
            let (skin, liquid) = crate::liquid::extract(
                p,
                id,
                frame,
                int(a, "resolution", 112),
                a["bubbles"] == true,
            )?;
            let data = skin.bytes(&e, &liquid)?;
            let size = storage::write_file(&path, |w| w.write_all(&data).map_err(err))?;
            return reply(
                json!({"layer":id,"frame":frame,"path":a["path"],"format":e,"bytes":size,"vertices":skin.pos.len(),"triangles":skin.faces.len(),"spacing":skin.dx}),
            );
        }
        "stage_info" => {
            let mut res = info(p);
            res["brief"] = json!(p.brief);
            if let Some(s) = &p.stage {
                for (id, obj) in &s.objects {
                    if let Some(phase) = &obj.phase {
                        res["objects"][id]["phase_progress"] = json!(phase.progress(frame));
                    }
                }
            }
            if let Some(target) = a["target"].as_str() {
                let s = p.stage.as_ref().ok_or("尚未载入场景")?;
                let pose = s.marker_info(p, frame)?;
                let data = pose["markers"].get(target).ok_or("找不到指定挂点")?;
                return reply(json!({"frame":frame,"target":target,"pose":data}));
            }
            if a["markers"] != false
                && let Some(s) = &p.stage
            {
                res["pose"] = s.marker_info(p, frame)?
            }
            return reply(res);
        }
        "motion_library" => {
            if let Some(k) = a["clip"].as_str() {
                let mut actor = Actor::default();
                actor.play(Clip::Library(k.to_string()))?;
                return reply(actor.info());
            }
            return reply(
                json!({"library":"KinemIQ / Quaternius","clips":motion::LIB.iter().map(|(n,_)|n).collect::<Vec<_>>(),"count":motion::LIB.len(),"origin":0}),
            );
        }
        "motion_export" => return export(h, p, a),
        "asset_import" => {
            asset(h, p, a)?;
            changed_length = field(a, "match_length", a["new_scene"] == true)?;
        }
        "stage_update" => {
            if a["clear_brief"] == true {
                p.brief.clear()
            } else if a["brief"].is_string() {
                p.brief = read(&a["brief"])?
            }
            if [
                "remove", "detach", "mount", "mounts", "light", "shadow", "output", "holdout",
            ]
            .iter()
            .any(|&k| a.get(k).is_some())
            {
                let framing = [p.zoom, p.pan, p.offset];
                let s = Arc::make_mut(p.stage.get_or_insert_with(|| Arc::new(Stage::default())));
                if let Some(x) = a["remove"].as_str() {
                    match x {
                        "actor" => s.actor = None,
                        "model" => s.model = None,
                        "all" => *s = Stage::default(),
                        _ => return Err("remove actor, model or all".into()),
                    }
                }
                if a["detach"] == true {
                    s.mount = None;
                    s.mounts.clear();
                }
                if a.get("mount").is_some() && a.get("mounts").is_some() {
                    return Err("mount 或 mounts 只选择一项".into());
                }
                if let Some(m) = a.get("mount") {
                    let mut bind = read::<bench::Mount>(m)?;
                    if bind.framing.is_none() {
                        bind.framing = Some(framing)
                    }
                    s.mounts.clear();
                    s.mount = Some(bind);
                }
                if let Some(m) = a.get("mounts") {
                    let mut bindings = read::<Vec<bench::Mount>>(m)?;
                    for bind in &mut bindings {
                        bind.framing.get_or_insert(framing);
                    }
                    s.mount = None;
                    s.mounts = bindings;
                }
                if let Some(q) = a.get("light") {
                    bench::patch(&mut s.light, q)?;
                    p.shading.sun = s.light.azimuth;
                    if let Some(e) = &mut p.environment {
                        Arc::make_mut(e).light = s.light.clone()
                    }
                    for l in &mut p.stack.layers {
                        if !l.strip.locked
                            && let crate::layers::Content::Effect(fx) = &mut l.content
                        {
                            fx.shading.sun = p.shading.sun;
                            if let Some(e) = &mut fx.environment {
                                Arc::make_mut(e).light = s.light.clone()
                            }
                        }
                    }
                }
                s.shadow = field(a, "shadow", s.shadow)?;
                s.holdout = field(a, "holdout", s.holdout)?;
                s.output = field(a, "output", s.output)?;
                s.check_scene()?;
                if *s == Stage::default() {
                    p.stage = None
                }
            }
        }
        "motion_apply" => {
            let actor = p.stage_mut().actor.get_or_insert_with(Actor::default);
            if a["mannequin"] == true {
                actor.model = None
            }
            let index = int(a, "index", 0);
            let source = if a["path"].is_string() {
                Clip::External(Arc::new(file(h, a, &["glb"])?), index)
            } else if let Some(k) = a["clip"].as_str() {
                if k == "rest" {
                    Clip::Rest
                } else {
                    Clip::Library(k.to_string())
                }
            } else if a["index"].is_number() {
                Clip::Embedded(index)
            } else {
                actor.clip.clone()
            };
            actor.play(source)?;
            actor.settings.in_place = field(a, "in_place", true)?;
            actor.settings.blend_frames = int(a, "blend_frames", 0);
            changed_length = field(a, "match_length", true)?;
        }
        "motion_edit" => {
            let actor = p.stage_mut().actor.as_mut().ok_or("先导入角色或选择动作")?;
            if a["clear"] == true {
                actor.settings = Default::default()
            }
            if let Some(values) = a.get("values") {
                bench::patch(&mut actor.settings, values)?
            }
            if let Some(edits) = a.get("edits") {
                actor
                    .settings
                    .edits
                    .extend(read::<Vec<motion::Edit>>(edits)?)
            }
            if let Some(cmd) = a.get("commands") {
                actor.apply_commands(cmd)?
            }
        }
        "glb_export" => {
            let stage = p.stage.as_ref().ok_or("请先载入舞台")?;
            let model = || stage.model.as_ref().ok_or("请先用 role=model 载入 GLB");
            let mode = a["mode"].as_str().unwrap_or("model");
            let path = h.path(a, true, &["glb"])?;
            let mask = if a["mask"] == true {
                if matches!(mode, "assembly" | "scene") {
                    return Err("组合模型不共用阵营色 UV，请分别导出蒙版".into());
                }
                let m = model()?.mask.as_ref().ok_or("当前模型未装载蒙版")?;
                let name = path.with_extension("mask.png");
                if name.exists() {
                    return Err("同名蒙版已存在".into());
                }
                Some((name, m))
            } else {
                None
            };
            let bytes = if mode == "scene" {
                stage.scene_glb(p)?
            } else {
                model()?.glb(p, mode)?
            };
            let written = storage::write_file(&path, |w| w.write_all(&bytes).map_err(err))?;
            let side = if let Some((name, m)) = mask {
                storage::write_file(&name, |w| w.write_all(&m.data.0).map_err(err))?;
                Some(storage::relative(h, &name)?)
            } else {
                None
            };
            let mut result = json!({"path":a["path"],"mode":mode,"mask":side,"bytes":written,"baked":mode!="source","frames":(mode!="source").then_some(p.last-p.first+1)});
            if mode == "scene" {
                let omitted = stage
                    .objects
                    .iter()
                    .filter_map(|(id, o)| (o.visible && o.phase.is_some()).then_some(id))
                    .collect::<Vec<_>>();
                if !omitted.is_empty() {
                    result["phase_omitted"] = json!(omitted);
                    result["warning"] =
                        json!("GLB 保留模型和动作，溶解材质仅在工作台工程和图像输出中生效。");
                }
            }
            return reply(result);
        }
        "glb_inspect" => {
            let s = p.stage.as_ref().ok_or("请先载入舞台")?;
            let model = match a["object"].as_str() {
                None | Some("model") => s.model.as_ref().ok_or("请先用 role=model 载入 GLB")?,
                Some(id) => match &s.objects.get(id).ok_or("找不到指定对象")?.source {
                    bench::ObjectSource::Model(v) => v,
                    bench::ObjectSource::Actor(_) => return Err("请选择 GLB 模型对象".into()),
                },
            };
            let count = int(a, "count", 64);
            if !(1..=256).contains(&count) {
                return Err("count=1..256".into());
            }
            return reply(model.inspect(frame, p.fps, int(a, "start", 0), count)?);
        }
        "glb_set" => {
            let model = p
                .stage_mut()
                .model
                .as_mut()
                .ok_or("请先用 role=model 载入 GLB")?;
            if let Some(q) = a.get("values") {
                let mut q = q.clone();
                if let Some(t) = q.as_object_mut().and_then(|v| v.remove("transform")) {
                    bench::patch(&mut model.settings.transform, &t)?
                }
                bench::patch(&mut model.settings, &q)?;
            }
            if a["clear_mask"] == true {
                model.mask = None
            }
            if a["mask"].is_string() {
                let path = h.path(&json!({"path":a["mask"]}), false, &["png"])?;
                model.mask = Some(Arc::new(bench::model::Mask::from_file(&path)?))
            }
            changed_length = a["match_length"] == true;
        }
        "glb_compare" => {
            use bench::model::Mode;
            let width = field(a, "width", 320u32)?;
            if !(64..=1024).contains(&width) || width % 8 != 0 {
                return Err("width 64..1024 divisible by 8".into());
            }
            let teams = field::<Vec<[u8; 3]>>(a, "teams", vec![])?;
            let modes = field::<Vec<Mode>>(
                a,
                "modes",
                if teams.is_empty() {
                    vec![Mode::Albedo, Mode::Lit]
                } else {
                    vec![Mode::Lit; teams.len()]
                },
            )?;
            if !(2..=4).contains(&modes.len()) || !teams.is_empty() && teams.len() != modes.len() {
                return Err("Use two to four modes or RGB teams".into());
            }
            let mut sheet = image::RgbaImage::new(width * modes.len() as u32, width);
            for (k, &mode) in modes.iter().enumerate() {
                let mut q = p.clone();
                let s = q.stage_mut();
                s.output = bench::Output::Models;
                s.mount = None;
                let model = s.model.as_mut().ok_or("请先用 role=model 载入 GLB")?;
                model.settings.mode = mode;
                if let Some(team) = teams.get(k) {
                    model.settings.team = Some(*team);
                    model.settings.ramp = None
                }
                let rgba = q.stage.as_ref().unwrap().render(&q, frame, width, vec![])?;
                let im = image::RgbaImage::from_raw(width, width, rgba).ok_or("Invalid image")?;
                image::imageops::replace(&mut sheet, &im, k as i64 * width as i64, 0)
            }
            return Ok((
                json!({"frame":frame,"order":modes,"teams":teams,"cell_size":width}),
                graphics::png(sheet)?,
            ));
        }
        _ => return Err("Unknown stage command".into()),
    }
    if changed_length {
        bench::match_length(p)?;
        v.frame = p.first
    }
    if !p.valid() {
        return Err("模型或挂点参数无效。若换了模型，请先解除旧挂点".into());
    }
    let mut out = info(p);
    out["timeline"] = json!({"first":p.first,"last":p.last,"frames":p.frames,"fps":p.fps});
    out["dry_run"] = json!(a["dry_run"] == true);
    reply(out)
}

#[cfg(test)]
mod scene_tests {
    use super::*;
    #[test]
    fn animated_phase_edits_are_atomic_and_do_not_displace_sockets() -> Res<()> {
        let h = Host::new(&std::env::temp_dir(), false, None)?;
        h.call(
            "scene_object",
            &json!({"id":"scout","new_scene":true,"mannequin":true,"clip":"rest",
            "phase":{"keys":{"2":0,"12":1},"axis":[-1,1,0],"noise":0.16}}),
        )?;
        let info = || {
            h.call("stage_info", &json!({"markers":false,"frame":7}))
                .map(|r| r.0["objects"]["scout"].clone())
        };
        let initial = info()?;
        assert_eq!(initial["phase_progress"], 0.5);
        assert_eq!(initial["phase"]["axis"][0], -1.);
        for bad in [
            json!({"axis":[0,0,0]}),
            json!({"keys":{}}),
            json!({"keys":{"8":2}}),
            json!({"width":1.1}),
            json!({"noise":-0.2}),
            json!({"noisee":0.2}),
            json!({"frequency":0}),
            json!({"emission":-1}),
            json!({"color":[300,125,1]}),
        ] {
            assert!(
                h.call("scene_object", &json!({"id":"scout","phase":bad}))
                    .is_err()
            );
            assert_eq!(info()?, initial);
        }
        h.call(
            "scene_object",
            &json!({"id":"scout","phase":{"width":0.13},"dry_run":true}),
        )?;
        assert_eq!(info()?, initial);
        h.call(
            "scene_object",
            &json!({"id":"scout","phase":{"width":0.13}}),
        )?;
        let updated = info()?;
        assert_ne!(updated["phase"]["width"], initial["phase"]["width"]);
        assert_eq!(updated["phase_progress"], 0.5);
        let p = h.view()?.p;
        let pixels = |t| {
            bench::scene_pass(&p, t, 144, "mask")
                .map(|a| a.chunks_exact(4).filter(|px| px[3] != 0).count())
        };
        assert_eq!(pixels(1)?, 0);
        assert!(pixels(7)? > 0 && pixels(7)? < pixels(12)?);
        assert!(bench::world_marker(&p, "scout/bone:hand_r", 1)?.is_finite());
        h.call("scene_object", &json!({"id":"scout","phase":{}}))?;
        assert!(info()?.get("phase").is_none());
        h.call("undo", &json!({}))?;
        assert_eq!(info()?, updated);
        Ok(())
    }
    #[test]
    fn scene_api_guards_edit_history_and_resolves_named_sockets() -> Res<()> {
        let root = std::env::temp_dir();
        let h = Host::new(&root, false, None)?;
        let request = json!({"id":"lead","new_scene":true,"mannequin":true,"clip":"rest",
            "keys":{"0":{"translation":[-0.1,0,0]},"9":{"translation":[0.2,0,0]}}});
        h.call("scene_object", &request)?;
        let mut dry =
            json!({"id":"wing","copy":"lead","values":{"transform":{"size":0.22}},"dry_run":true});
        h.call("scene_object", &dry)?;
        assert_eq!(h.view()?.p.stage.as_ref().unwrap().objects.len(), 1);
        dry["dry_run"] = json!(false);
        h.call("scene_object", &dry)?;
        h.call(
            "stage_update",
            &json!({"mounts":[
                {"name":"palm","target":"lead/bone:hand_r","follow_rotation":true},
                {"name":"alt","target":"wing/bone:hand_l","start":4,"follow_yaw":true}
            ]}),
        )?;
        let info = h
            .call("stage_info", &json!({"frame":5,"target":"mount:palm"}))?
            .0;
        assert_eq!(info["pose"]["world_matrix"].as_array().unwrap().len(), 16);
        let (pass, png) = h.call(
            "scene_pass",
            &json!({"pass":"depth","width":128,"probes":[{"x":64,"y":64}]}),
        )?;
        assert_eq!(pass["object_ids"]["lead"], 3);
        assert!(png.unwrap().starts_with(b"\x89PNG"));
        let before = h.view()?.p;
        assert!(
            h.call("scene_object", &json!({"id":"lead","remove":true}))
                .is_err()
        );
        assert!(
            h.call("scene_object", &json!({"id":"lead","parent":"lead/root"}))
                .is_err()
        );
        assert!(
            h.call("stage_update", &json!({"mount":{"target":"lead/node:999"}}))
                .is_err()
        );
        assert!(
            h.call("scene_object", &json!({"id":"new","path":"../outside.glb"}))
                .is_err()
        );
        assert_eq!(h.view()?.p, before);
        h.call("stage_update", &json!({"detach":true}))?;
        h.call("scene_object", &json!({"id":"lead","remove":true}))?;
        h.call("undo", &json!({}))?;
        assert_eq!(h.view()?.p.stage.as_ref().unwrap().objects.len(), 2);
        let ro = Host::new(&root, true, None)?;
        assert!(ro.call("scene_object", &request).is_err());
        Ok(())
    }
}
