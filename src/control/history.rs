// SPDX-License-Identifier: GPL-3.0-only
//! One immutable snapshot on disk, one reversible change in memory.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
use storage::{fingerprint, fresh_id, stamp};

pub(super) const TOOLS: &[(&str, bool, &str, &str)] = &[
    (
        "project_snapshot",
        false,
        "Save a named checkpoint (ordinary standalone project JSON) in the workspace library. Returns id, path and revision. No changes to the current scene.",
        "label:s note:s",
    ),
    (
        "project_history",
        true,
        "List persistent checkpoints and recent MCP transactions in this session. Newest first; count 1..100. Optionally inspect one checkpoint's recorded history by id.",
        "count:i id:s",
    ),
    (
        "project_restore",
        false,
        "Undoably restore a checkpoint id or a workspace project path. Optionally restore one layer by id, or group = colors, camera, curves, post, simulation, channels. Supports dry_run and if_revision.",
        "id:s path:s layer:i group:s dry_run:b",
    ),
    (
        "project_diff",
        true,
        "Compare workspace project or checkpoint paths. from is required, to defaults to the current project. Returns named paths and a bounded page of differences; assets are summarized.",
        "from:s! to:s start:i count:i",
    ),
    (
        "project_patch",
        false,
        "Atomic group of edits [{name,arguments,as?}]. Only in-memory edits are accepted. Refer to a created layer as $alias in id or layer. Set dry_run for a diff only. Supply if_revision from project_get to prevent overwriting concurrent edits.",
        "operations:objects! dry_run:b label:s",
    ),
];

pub(super) fn is_edit(n: &str) -> bool {
    patchable(n)
        || matches!(
            n,
            "undo"
                | "redo"
                | "simulation_reset"
                | "reference_match"
                | "effect_match"
                | "effect_create"
                | "effect_revision"
                | "effect_combine"
                | "event_apply"
                | "auto_fit"
                | "project_restore"
                | "project_patch"
                | "candidate_apply"
                | "project_open"
        )
}

fn patchable(n: &str) -> bool {
    matches!(
        n,
        "project_create"
            | "render_budget"
            | "asset_import"
            | "stage_update"
            | "scene_object"
            | "fluid_settings"
            | "field_bake"
            | "field_write"
            | "simulation_graph_set"
            | "simulation_patch"
            | "module_load"
            | "material_set"
            | "fracture_mesh"
            | "weapon_create"
            | "sprite_optimize"
            | "motion_apply"
            | "motion_edit"
            | "glb_set"
            | "liquid_engine"
            | "fluid_bake"
            | "sprite_finish"
            | "style_apply"
            | "target_fit"
            | "effect_repair"
            | "scene_light"
            | "parameter_set"
            | "curve_set"
            | "keyframe_set"
            | "keyframe_delete"
            | "timeline_set"
            | "rotation_set"
            | "simulation_set"
            | "mesh_import"
            | "mesh_select"
            | "mesh_remove"
            | "mesh_transform"
            | "mesh_set_role"
            | "mesh_animation"
            | "layer_add"
            | "layer_update"
            | "layer_pose"
            | "layer_duplicate"
            | "layer_reorder"
            | "layer_remove"
            | "particle_texture"
            | "vdb_import"
            | "post_set"
            | "graph_set"
            | "variant_apply"
            | "curve_transform"
            | "semantic_set"
            | "procedural_apply"
            | "module_insert"
    )
}

#[derive(Default)]
pub(super) struct Journal {
    pub number: u64,
    entries: VecDeque<Value>,
}

impl Journal {
    pub fn record(&mut self, n: &str, before: &str, after: &str, a: &Value) {
        self.number += 1;
        let mut entry = json!({"number":self.number,"time_ms":(stamp()/1_000_000) as u64,
            "tool":n,"before":before,"after":after});
        if let Some(label) = a["label"].as_str() {
            entry["label"] = json!(label.chars().take(100).collect::<String>());
        }
        if let Some(ops) = a["operations"].as_array() {
            entry["steps"] = json!(ops.iter().map(|op| &op["name"]).collect::<Vec<_>>());
        }
        if let Some(m) = a["values"].as_object() {
            entry["fields"] = json!(m.keys().take(100).collect::<Vec<_>>());
        }
        if self.entries.len() >= 128 {
            self.entries.pop_front();
        }
        self.entries.push_back(entry);
    }
}

fn snapshot(h: &Host, a: &Value, v: &View) -> Res<Response> {
    let label = storage::text(
        a["label"].as_str().unwrap_or(project::PRESETS[v.p.preset]),
        100,
    )?;
    let note = a["note"]
        .as_str()
        .map(|s| storage::text(s, 1500))
        .transpose()?;
    let dir = storage::shelf(h, "snapshots", true)?.ok_or("Cannot create checkpoint directory")?;
    let id = fresh_id("v");
    let path = dir.join(format!("{id}.json"));
    let journal = h.0.history.lock().unwrap();
    let info = json!({"id":id,"label":label,"note":note,"path":storage::relative(h,&path)?,
        "revision":fingerprint(&v.p)?,"change_number":journal.number,"frame":v.frame,
        "time_ms":(stamp()/1_000_000) as u64});
    let meta = json!({"header":info,"transactions":journal.entries});
    drop(journal);
    storage::new_json(&path, &v.p)?;
    if let Err(e) = storage::new_json(&dir.join(format!("{id}.meta")), &meta) {
        let _ = fs::remove_file(&path);
        return Err(e);
    }
    reply(info)
}

fn metadata(h: &Host, id: &str) -> Res<Value> {
    let path = format!("{}/snapshots/{}.meta", storage::LIB, storage::key(id)?);
    let value: Value = storage::load(&h.path(&json!({"path":path}), false, &["meta"])?, 2 << 20)?;
    if value["header"]["id"] != id {
        return Err("Invalid checkpoint metadata".into());
    }
    Ok(value)
}

fn list(h: &Host, a: &Value) -> Res<Response> {
    if let Some(id) = a["id"].as_str() {
        return reply(metadata(h, id)?);
    }
    let count = int(a, "count", 25);
    if !(1..=100).contains(&count) {
        return Err("Expected count 1..100".into());
    }
    let mut recent = Vec::new();
    if let Some(dir) = storage::shelf(h, "snapshots", false)? {
        for file in storage::listed(&dir, "meta")?.iter().rev().take(count) {
            if let Ok(v) = storage::load::<Value>(file, 2 << 20) {
                recent.push(v["header"].clone());
            }
        }
    }
    let l = h.0.history.lock().unwrap();
    reply(json!({"change_number":l.number,"snapshots":recent,
        "transactions":l.entries.iter().rev().take(count).collect::<Vec<_>>() }))
}

fn project(h: &Host, path: &str) -> Res<Project> {
    crate::editor::load_project(&h.path(&json!({"path":path}), false, &["json"])?)
}

fn restore(h: &Host, a: &Value, v: &mut View) -> Res<()> {
    let (source, frame) = match (a["id"].as_str(), a["path"].as_str()) {
        (Some(id), None) => {
            let meta = metadata(h, id)?;
            let p = project(h, &format!("{}/snapshots/{id}.json", storage::LIB))?;
            if meta["header"]["revision"] != fingerprint(&p)? {
                return Err("Checkpoint contents changed. Open the edited JSON explicitly.".into());
            }
            (p, int(&meta["header"], "frame", 0))
        }
        (None, Some(path)) => (project(h, path)?, v.frame),
        _ => return Err("Choose exactly one checkpoint id or project path".into()),
    };
    let p = &mut v.p;
    match (a.get("layer"), a["group"].as_str()) {
        (None, None) => {
            *p = source;
            v.frame = frame.clamp(p.first, p.last);
        }
        (Some(_), Some(_)) => return Err("Choose a layer or group, not both".into()),
        (Some(id), None) => {
            let id: u32 = read(id)?;
            p.stack.unlocked(id)?;
            if id == 0 {
                if p.frames != source.frames {
                    return Err("Base layer restore needs equal timeline lengths".into());
                }
                let mut base = source.flat();
                base.first = p.first;
                base.last = p.last;
                base.fps = p.fps;
                base.grid = p.grid;
                base.size = p.size;
                base.stack = std::mem::take(&mut p.stack);
                base.stack.base = source.stack.base.clone();
                base.scene = source.scene;
                base.stage = p.stage.clone();
                base.simulation = p.simulation.clone();
                base.channels = p.channels.clone();
                base.exchange = p.exchange.clone();
                base.brief = p.brief.clone();
                base.finish = p.finish.clone();
                base.environment = p.environment.clone();
                if let Some(s)=&base.simulation {s.check_bindings(&base)?;}
                *p = base;
            } else {
                let layer = source
                    .stack
                    .layer(id)
                    .ok_or("Missing layer in checkpoint")?;
                *p.stack.layer_mut(id).ok_or("Missing current layer")? = layer.clone();
            }
        }
        (None, Some("simulation")) => {
            if let Some(s)=&source.simulation {s.check_bindings(p)?;}
            p.simulation=source.simulation;
        }
        (None, Some("channels")) => p.channels=source.channels,
        (None, Some("post")) => p.stack.post = source.stack.post,
        (None, Some("camera")) => {
            p.stack.unlocked(0)?;
            p.scene.focus = source.scene.focus;
            p.scene.pitch = source.scene.pitch;
            p.zoom = source.zoom;
            p.pan = source.pan;
            p.offset = source.offset;
            p.yaw = source.yaw;
            p.elevation = source.elevation;
            p.scene.faces = source.scene.faces;
            p.scene.view = source.scene.view;
            p.scene.reverse = source.scene.reverse;
        }
        (None, Some("colors")) => {
            p.stack.unlocked(0)?;
            p.flame = source.flame;
            p.ash = source.ash;
            p.shading.ember = source.shading.ember;
            p.shading.core = source.shading.core;
            p.shading.warmth = source.shading.warmth;
            p.electric.color = source.electric.color;
            p.orb.tint = source.orb.tint;
            p.orb.hot = source.orb.hot;
            p.orb.rim = source.orb.rim;
        }
        (None, Some("curves")) => {
            p.stack.unlocked(0)?;
            if p.frames != source.frames {
                return Err("Curve restore needs equal timeline lengths".into());
            }
            p.curves = source.curves;
        }
        _ => return Err("Expected group colors, camera, curves, post, simulation or channels".into()),
    }
    Ok(())
}

// Summarize binary payloads even if assets have identical dimensions/names.
fn describe(p: &Project) -> Res<Value> {
    let mut plain = p.flat();
    plain.scene.faces = p.scene.faces;
    plain.scene.view = p.scene.view;
    plain.scene.reverse = p.scene.reverse;
    plain.scene.focus = p.scene.focus;
    plain.scene.pitch = p.scene.pitch;
    plain.scene.wire = p.scene.wire;
    plain.environment = None;
    let mut result = json!(plain);
    result["brief"] = json!(p.brief);
    result["finish"] = json!(p.finish);
    if let Some(s)=&p.simulation {
        // Compare scalar edits at their exact paths without serializing the
        // entire texture atlas / Voronoi geometry into the response.
        let mut q=v10::describe(s,&json!({}))?;
        result["simulation"]=q["system"].take();
        if q["use_patch_to_preserve_assets"]==true {
            result["simulation_assets"]=q["omitted_assets"].take();
        }
        result["simulation_id"]=json!(fingerprint(&**s)?);
    }
    if let Some(channels)=&p.channels {
        let mut info=json!({});
        for (name,field) in channels.map() {
            let mut item=field.info();
            item["content_id"]=json!(fingerprint(field)?);
            info[name]=item;
        }
        result["channels"]=info;
        result["channels_id"]=json!(fingerprint(&**channels)?);
    }
    if let Some(s) = &p.stage {
        result["stage"] = s.info();
        result["stage_id"] = json!(fingerprint(&**s)?)
    }
    if let Some(s) = &p.environment {
        result["environment"] = s.info();
        result["environment_id"] = json!(fingerprint(&**s)?)
    }
    if let Some(s) = &p.exchange {
        result["exchange"] = json!(fingerprint(&**s)?)
    }
    result["curves"] = studio_api::detail(p, 0)?["effect"]["curves"].take();
    result["meshes"] = json!(
        p.scene
            .all()
            .map(|c| Ok(json!({"name":c.mesh.name,"base":c.base,
        "enabled":c.enabled,"role":c.role,"keys":c.keys,"asset":fingerprint(&c.mesh)?})))
            .collect::<Res<Vec<_>>>()?
    );
    result["scene_id"] = json!(fingerprint(&p.scene)?);
    result["post"] = json!(p.stack.post);
    result["graph"] = json!(p.stack.graph);
    if let Some(q) = &p.stack.events {
        result["events"] = json!(q);
    }
    if let Some(h) = &p.stack.hold {
        result["held"] = json!({"baseline":fingerprint(&*h.baseline)?,"regions":h.regions});
    }
    result["playback"] = json!({"backwards":p.stack.backwards,"loop_blend":p.stack.loop_blend,
        "draft":p.stack.draft,"apng_loop":p.stack.apng_loop});
    result["order"] = json!(p.stack.iter().map(|s| s.id).collect::<Vec<_>>());
    result["base"] = json!(p.stack.base);
    let mut layers = json!({});
    for l in &p.stack.layers {
        let mut info = studio_api::detail(p, l.strip.id)?;
        if !l.solver() {
            info["source_id"] = json!(fingerprint(&l.content)?);
        }
        layers[l.strip.id.to_string()] = info;
    }
    result["layers"] = layers;
    Ok(result)
}

fn compact(v: &Value) -> Value {
    let bytes = serde_json::to_vec(v).unwrap_or_default();
    if bytes.len() <= 900 {
        v.clone()
    } else {
        json!({"bytes":bytes.len(),"summary":true})
    }
}
pub(super) fn difference(from: &Project, to: &Project, start: usize, count: usize) -> Res<Value> {
    if !(1..=256).contains(&count) {
        return Err("Expected count 1..256".into());
    }
    let mut page = Vec::new();
    let mut total = 0;
    fn visit(path: &str, a: &Value, b: &Value, emit: &mut impl FnMut(&str, &Value, &Value)) {
        if a == b {
            return;
        }
        if let (Some(a), Some(b)) = (a.as_object(), b.as_object()) {
            for key in a.keys().chain(b.keys()).collect::<BTreeSet<_>>() {
                visit(
                    &format!("{path}/{key}"),
                    a.get(key).unwrap_or(&Value::Null),
                    b.get(key).unwrap_or(&Value::Null),
                    emit,
                );
            }
            return;
        }
        if let (Some(x), Some(y)) = (a.as_array(), b.as_array())
            && x.len() == y.len()
            && x.first().is_some_and(Value::is_object)
        {
            for (i, (l, r)) in x.iter().zip(y).enumerate() {
                visit(&format!("{path}/{i}"), l, r, emit);
            }
            return;
        }
        emit(path, a, b)
    }
    if from != to {
        visit("", &describe(from)?, &describe(to)?, &mut |path, l, r| {
            if total >= start && page.len() < count {
                page.push(json!({"path":path,"before":compact(l),"after":compact(r)}));
            }
            total += 1;
        });
    }
    Ok(
        json!({"from":fingerprint(from)?,"to":fingerprint(to)?,"total":total,"start":start,"changes":page}),
    )
}

fn patch(h: &Host, a: &Value, v: &mut View) -> Res<Value> {
    let mut aliases = BTreeMap::<String, u32>::new();
    let mut results = vec![];
    for (i, step) in a["operations"]
        .as_array()
        .ok_or("Expected operations")?
        .iter()
        .enumerate()
    {
        let name = step["name"].as_str().ok_or("Missing operation name")?;
        let run = || -> Res<Value> {
            if !patchable(name) {
                return Err(format!("{name} cannot run inside a project transaction"));
            }
            if step
                .as_object()
                .unwrap()
                .keys()
                .any(|key| !matches!(key.as_str(), "name" | "arguments" | "as"))
            {
                return Err("Expected name, arguments and optional as".into());
            }
            let mut args = step.get("arguments").cloned().unwrap_or_else(|| json!({}));
            if args.get("if_revision").is_some() || args.get("dry_run").is_some() {
                return Err("Put dry_run and if_revision on the whole patch".into());
            }
            for k in ["layer", "id"] {
                if let Some(alias) = args[k].as_str().and_then(|s| s.strip_prefix('$')) {
                    args[k] = json!(aliases.get(alias).ok_or("Unknown layer alias")?);
                }
            }
            spec::validate(name, &args, false)?;
            let (result, _) = h.execute(name, &args, v)?;
            if !v.p.valid() || v.frame >= v.p.frames {
                return Err("Invalid intermediate project or frame".into());
            }
            Ok(result)
        };
        let mut run = run;
        let result = run().map_err(|e| format!("Step {} ({name}) rolled back: {e}", i + 1))?;
        // A new scene may immediately recycle the numeric IDs of its predecessor.
        if matches!(name,"project_create"|"weapon_create") || step["arguments"]["new_scene"] == true
            || name == "module_insert" && result["mode"] == "replace" {
            aliases.clear()
        } else {
            aliases.retain(|_, id| v.p.stack.get(*id).is_some())
        }
        if let Some(alias) = step.get("as") {
            let label = storage::key(alias.as_str().ok_or("Expected alias string")?)?;
            let id: u32 = read(&result["id"]).map_err(|_| "Alias requires a returned layer id")?;
            if aliases.insert(label.to_owned(), id).is_some() {
                return Err("Duplicate layer alias".into());
            }
        }
        results.push(json!({"name":name,"id":result["id"],"ids":result["ids"],"frame":v.frame}));
    }
    Ok(json!({"steps":results,"aliases":aliases}))
}

pub(super) fn dispatch(h: &Host, n: &str, a: &Value, v: &mut View) -> Res<Response> {
    match n {
        "project_snapshot" => snapshot(h, a, v),
        "project_history" => list(h, a),
        "project_diff" => {
            let from = project(h, a["from"].as_str().ok_or("Expected from")?)?;
            let other = a["to"].as_str().map(|p| project(h, p)).transpose()?;
            reply(difference(
                &from,
                other.as_ref().unwrap_or(&v.p),
                int(a, "start", 0),
                int(a, "count", 64),
            )?)
        }
        "project_restore" | "project_patch" => {
            let original = v.p.clone();
            let mut report = if n == "project_patch" {
                patch(h, a, v)?
            } else {
                restore(h, a, v)?;
                json!({})
            };
            if !v.p.valid() {
                return Err("Result is not a valid project. No changes were committed.".into());
            }
            v.p.check_bindings()?;
            report["diff"] = difference(&original, &v.p, 0, 64)?;
            report["dry_run"] = json!(a["dry_run"] == true);
            report["frame"] = json!(v.frame);
            reply(report)
        }
        _ => Err("Unknown transaction".into()),
    }
}
