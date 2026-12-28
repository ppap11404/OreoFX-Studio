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
        "Bake two-way gas-liquid exchange for a forward liquid layer (including time ramps) and a 1x base solver (up to 512 frames). start_fire enables the primary explosion. options accepts steam/quench/impulse/wind/evaporation 0..5 and passes 1..3. Re-bake after simulation edits or clear explicitly.",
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
        "Inspect visible stage sources, socket list and per-frame attachment pixel/world positions. Actor markers use bone:hand_r, GLB targets are model, node:ID, node:unique name and socket:name.",
        "frame:i markers:b",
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
        "Combine actor, GLB model and current FX. Mount object has target, start, end, pivot (default [.5,.5]), offset (stage XYZ, local=true for socket axes), size, front, follow. follow_yaw=true inherits horizontal node rotation (+Z reference) with optional heading degrees. The muzzle preset emits toward -Z at heading=0. framing defaults to camera [zoom,pan,offset] at bind. Moving the camera later will not move the effect off its socket. output=composite/models/effects. Set detach=true to release. Remove actor or model explicitly. Light accepts azimuth, elevation, exposure, key, bounce, sky, ambient, spill.",
        "mount:obj detach:b output:s remove:s shadow:b light:obj brief:s clear_brief:b dry_run:b",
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
        "Write a new GLB. mode=model bakes the active node animation, keys, visibility and sockets in model space. assembly joins the character, held model and synchronized animation on the selected timeline. source preserves original file bytes. Separate .mask.png is copied for non-assembly exports with mask=true. FX remain image layers.",
        "path:s! mode:s mask:b",
    ),
    (
        "glb_inspect",
        true,
        "GLB scene report with node hierarchy, material slots, map types, animated transforms, original bounds, mask coverage, frame and node pagination. Use node:<index> for duplicate names. Units are GLB local, world transform is before camera or attachments.",
        "frame:i start:i count:i",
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
                opt = read(q)?
            }
            opt.layer = field(a, "layer", direction::liquid_layer(p).unwrap_or(0))?;
            let mut lock = h.preview_gpu()?;
            let gpu = graphics::gpu(&h.0.gpu, &mut lock, p)?;
            let mut result = gpu.exchange(p, opt, &|| !h.0.closed.load(Relaxed))?;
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
            if ["remove", "detach", "mount", "light", "shadow", "output"]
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
                    s.mount = None
                }
                if let Some(m) = a.get("mount") {
                    let mut bind = read::<bench::Mount>(m)?;
                    if bind.framing.is_none() {
                        bind.framing = Some(framing)
                    }
                    s.mount = Some(bind)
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
                s.output = field(a, "output", s.output)?;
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
            let model = p
                .stage
                .as_ref()
                .and_then(|s| s.model.as_ref())
                .ok_or("请先用 role=model 载入 GLB")?;
            let mode = a["mode"].as_str().unwrap_or("model");
            let path = h.path(a, true, &["glb"])?;
            let mask = if a["mask"] == true {
                if mode == "assembly" {
                    return Err("组合模型不共用阵营色 UV，请分别导出蒙版".into());
                }
                let m = model.mask.as_ref().ok_or("当前模型未装载蒙版")?;
                let name = path.with_extension("mask.png");
                if name.exists() {
                    return Err("同名蒙版已存在".into());
                }
                Some((name, m))
            } else {
                None
            };
            let bytes = model.glb(p, mode)?;
            let written = storage::write_file(&path, |w| w.write_all(&bytes).map_err(err))?;
            let side = if let Some((name, m)) = mask {
                storage::write_file(&name, |w| w.write_all(&m.data.0).map_err(err))?;
                Some(storage::relative(h, &name)?)
            } else {
                None
            };
            return reply(
                json!({"path":a["path"],"mode":mode,"mask":side,"bytes":written,"baked":mode!="source","frames":(mode!="source").then_some(p.last-p.first+1)}),
            );
        }
        "glb_inspect" => {
            let model = p
                .stage
                .as_ref()
                .and_then(|s| s.model.as_ref())
                .ok_or("请先用 role=model 载入 GLB")?;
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
