// SPDX-License-Identifier: GPL-3.0-only
pub(crate) mod battlefx;
mod cache_api;
mod candidates;
mod commands;
mod creative;
mod delivery;
mod direction;
mod fitting;
mod game_test;
mod graphics;
mod history;
mod library;
mod motion;
mod production;
mod queue;
mod reference_api;
pub(crate) mod shp;
mod spec;
pub(crate) mod storage;
mod studio_api;
mod transport;
#[cfg(test)]
pub(crate) mod v3_test;
mod vision;
mod workbench;
mod fields10;
mod v10;
use crate::{
    gpu::Gpu,
    mesh::Mesh,
    output::{self, Format},
    project::{self, Project},
};
pub use commands::cli;
pub(crate) use commands::{config, run};
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering::Relaxed},
        mpsc,
    },
    time::Duration,
};
pub(crate) use transport::Server;
type Res<T> = Result<T, String>;
type Response = (Value, Option<Vec<u8>>);

pub(crate) fn isolate_component(p: &mut Project, source: u32, label: &str) -> Res<()> {
    let effect = studio_api::effect_mut(p, source)?;
    effect.shading.show_fire &= label == "fire";
    effect.shading.show_smoke &= label == "smoke";
    effect.shading.show_sparks &= label == "sparks";
    effect.fx.wave &= label == "wave";
    effect.electric.enabled &= label == "electric";
    effect.orb.enabled &= label == "orb";
    p.retain_obstacles();
    p.simulation = None;
    Ok(())
}
fn err(x: impl std::fmt::Display) -> String {
    x.to_string()
}
fn read<T: serde::de::DeserializeOwned>(v: &Value) -> Res<T> {
    serde_json::from_value(v.clone()).map_err(err)
}
fn field<T: serde::de::DeserializeOwned>(v: &Value, k: &str, d: T) -> Res<T> {
    if v[k].is_null() { Ok(d) } else { read(&v[k]) }
}
fn int(v: &Value, k: &str, d: usize) -> usize {
    v[k].as_u64().map_or(d, |i| i as usize)
}
fn reply(v: Value) -> Res<Response> {
    Ok((v, None))
}
#[derive(Clone, PartialEq)]
pub(crate) struct View {
    pub p: Project,
    pub frame: usize,
}
pub(crate) enum Event {
    Read(mpsc::Sender<View>),
    Change {
        before: Box<View>,
        after: Box<View>,
        action: String,
        ack: mpsc::Sender<Res<()>>,
        deadline: std::time::Instant,
    },
}
struct Local {
    view: View,
    undo: VecDeque<View>,
    redo: Vec<View>,
}
enum Source {
    Headless(Mutex<Box<Local>>),
    Editor(mpsc::Sender<Event>, eframe::egui::Context),
}
struct Core {
    root: PathBuf,
    ro: bool,
    source: Source,
    gate: Mutex<()>,
    history: Mutex<history::Journal>,
    log: Mutex<VecDeque<String>>,
    gpu: crate::gpu::Shared,
    job: Mutex<Value>,
    cancel: AtomicBool,
    closed: AtomicBool,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum RequestScope {
    Client,
    BackgroundJob,
}
#[derive(Clone)]
struct Host(Arc<Core>, RequestScope);
impl Host {
    // A job shares the client's GPU and workspace. Its cancellation flag must
    // never terminate a different, synchronous inspector on that connection.
    fn inspecting(&self) -> bool {
        !self.0.closed.load(Relaxed)
            && (self.1 == RequestScope::Client || !self.0.cancel.load(Relaxed))
    }
    fn new(
        root: &Path,
        ro: bool,
        source: Option<(
            mpsc::Sender<Event>,
            eframe::egui::Context,
            crate::gpu::Shared,
        )>,
    ) -> Res<Self> {
        if !root.is_dir() {
            return Err("Choose an existing workspace folder".into());
        }
        let gpu = source
            .as_ref()
            .map(|item| item.2.clone())
            .unwrap_or_default();
        let source = match source {
            Some((tx, ctx, _)) => Source::Editor(tx, ctx),
            None => Source::Headless(Mutex::new(Box::new(Local {
                view: View {
                    p: Project::preset(0),
                    frame: 0,
                },
                undo: Default::default(),
                redo: vec![],
            }))),
        };
        Ok(Self(
            Arc::new(Core {
                root: root.canonicalize().map_err(err)?,
                ro,
                source,
                gate: Mutex::new(()),
                history: Default::default(),
                log: Default::default(),
                gpu,
                job: Mutex::new(json!({"job":0,"state":"idle"})),
                cancel: false.into(),
                closed: false.into(),
            }),
            RequestScope::Client,
        ))
    }
    fn path(&self, v: &Value, write: bool, ext: &[&str]) -> Res<PathBuf> {
        let path = v["path"].as_str().ok_or("Expected path")?;
        if path.contains('\0')
            || path.starts_with(r"\\")
            || path.starts_with("//")
            || path.split(['/', '\\']).any(|s| {
                s == ".."
                    || s.ends_with(' ')
                    || s.ends_with('.') && s != "."
                    || s.contains(':') && !(s.len() == 2 && s.ends_with(':'))
            })
        {
            return Err("Use a normal workspace path".into());
        }
        let p = self.0.root.join(path);
        let name = p
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or("Expected filename")?;
        let stem = name.split('.').next().unwrap().trim().to_ascii_uppercase();
        if name.contains(':')
            || matches!(
                stem.as_str(),
                "CON" | "AUX" | "PRN" | "NUL" | "CONOUT$" | "CONIN$"
            )
            || stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT"))
        {
            return Err("Reserved filename".into());
        }
        if !ext.is_empty()
            && !ext.contains(
                &p.extension()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_ascii_lowercase()
                    .as_str(),
            )
        {
            return Err(format!("Expected extension {ext:?}"));
        }
        let out = if write {
            if self.0.ro {
                return Err("Read-only session".into());
            }
            let parent = p
                .parent()
                .ok_or("Missing parent")?
                .canonicalize()
                .map_err(err)?;
            if !parent.starts_with(&self.0.root) {
                return Err("Outside workspace".into());
            }
            let out = parent.join(name);
            if out.symlink_metadata().is_ok() {
                return Err("Output already exists. Choose a new name.".into());
            }
            out
        } else {
            let file = p.canonicalize().map_err(err)?;
            if !file.starts_with(&self.0.root)
                || !file.is_file()
                || file.metadata().map_err(err)?.len() > 268435456
            {
                return Err("Expected workspace file up to 256 MiB".into());
            }
            file
        };
        Ok(out)
    }
    fn preview_gpu(&self) -> Res<std::sync::MutexGuard<'_, Option<Gpu>>> {
        if let Ok(g) = self.0.gpu.try_lock() {
            return Ok(g);
        }
        if matches!(self.0.source, Source::Editor(..))
            && self.0.job.lock().unwrap()["state"] != "running"
        {
            // The displayed preview yields at a frame boundary. Both APIs
            // reuse one GPU so high-resolution scenes never allocate twice.
            return self.0.gpu.request();
        }
        Err("GPU busy, poll render_status or wait for local rendering".into())
    }
    fn view(&self) -> Res<View> {
        match &self.0.source {
            Source::Headless(l) => Ok(l.lock().unwrap().view.clone()),
            Source::Editor(tx, ctx) => {
                let (s, r) = mpsc::channel();
                tx.send(Event::Read(s)).map_err(err)?;
                ctx.request_repaint();
                r.recv_timeout(Duration::from_secs(5)).map_err(err)
            }
        }
    }
    fn commit(&self, before: View, after: View, n: &str) -> Res<()> {
        after.p.check_bindings()?;
        if !after.p.valid() {
            return Err(
                "Invalid project. Check parameter_list, frame range, mesh or clip bounds.".into(),
            );
        }
        if self.0.closed.load(Relaxed) {
            return Err("Closed".into());
        }
        match &self.0.source {
            Source::Headless(l) => {
                let mut local = l.lock().unwrap();
                match n {
                    "undo" => {
                        local.view = local.undo.pop_back().ok_or("Nothing to undo")?;
                        local.redo.push(before)
                    }
                    "redo" => {
                        local.view = local.redo.pop().ok_or("Nothing to redo")?;
                        local.undo.push_back(before)
                    }
                    _ => {
                        if before.p != after.p {
                            local.undo.push_back(before);
                            local.redo.clear();
                            if local.undo.len() > 100 {
                                local.undo.pop_front();
                            }
                        }
                        local.view = after;
                    }
                }
                Ok(())
            }
            Source::Editor(tx, ctx) => {
                let (s, r) = mpsc::channel();
                let timeout = Duration::from_secs(5);
                tx.send(Event::Change {
                    before: Box::new(before),
                    after: Box::new(after),
                    action: n.into(),
                    ack: s,
                    deadline: std::time::Instant::now() + timeout,
                })
                .map_err(err)?;
                ctx.request_repaint();
                r.recv_timeout(timeout).map_err(err)?
            }
        }
    }
    fn call(&self, n: &str, a: &Value) -> Res<Response> {
        let r = self.dispatch(n, a);
        let mut log = self.0.log.lock().unwrap();
        if log.len() >= 24 {
            log.pop_front();
        }
        log.push_back(format!(
            "{}  {}",
            if r.is_ok() { "OK" } else { "ERR" },
            n.chars().take(48).collect::<String>()
        ));
        if let Source::Editor(_, ctx) = &self.0.source {
            ctx.request_repaint()
        }
        r
    }
    fn dispatch(&self, n: &str, a: &Value) -> Res<Response> {
        spec::validate(n, a, self.0.ro)?;
        if self.0.closed.load(Relaxed) {
            return Err("Disconnected".into());
        }
        match n {
            "preset_list" => {
                return reply(json!({"presets":project::PRESETS,
                "examples":crate::gallery::ITEMS.map(|e|json!({"id":e.id,"title":e.title,"features":e.note,"focus":e.focus,"layer":e.layer}))}));
            }
            "workspace_list" => return storage::workspace_list(self, a),
            "game_test_info" => return game_test::dispatch(self, n, a),
            "effect_status" => return delivery::status(self, a),
            "session_info" => {
                let ro = self.0.ro;
                let job = self.0.job.lock().unwrap();
                return reply(
                    json!({"version":env!("CARGO_PKG_VERSION"),"ai_interface":"5.1","read_only":ro,
                    "live":matches!(self.0.source,Source::Editor(..)),"recent":*self.0.log.lock().unwrap(),
                    "tools":spec::tool_count(ro),"job":{"job":job["job"],"state":job["state"],"task":job["task"],"progress":job["progress"]},
                    "workspace":"relative paths, zero-based inclusive frame intervals, new output names",
                    "workflows":if ro{json!(["project_get","parameter_list","module_search","preview_animation","reference_profile","analyze_quality","scene_preview","review_get","export_validate"])}
                    else{json!(["simulation_graph_get → module_compile → simulation_graph_set → particle_trace → simulation_validate → render_passes",
                        "weapon_create → weapon_inspect → weapon_export",
                        "battlefx_plan → battlefx_bake → render_status → battlefx_check → battlefx_frame",
                        "effect_create → event_apply → effect_improve → effect_review → effect_decide → effect_revision",
                        "reference_decompose → effect_match → effect_combine → effect_revision",
                        "effect_deliver → render_status → effect_status → effect_game_test",
                        "project_snapshot → project_patch → project_diff → project_restore",
                        "module_search → module_preview → module_insert","creative_info → semantic_set / procedural_check → procedural_apply",
                        "reference_profile → optimize_parameters → render_status",
                        "generate_variants → review_get → review_submit → refine_candidate → candidate_apply",
                        "render_estimate → render_queue → queue_status → render_resume",
                        "preview_animation → analyze_quality → scene_preview → project_save → render_animation → export_validate"])}}),
                );
            }
            "render_status" | "render_cancel" => {
                let j = self.0.job.lock().unwrap();
                if !a["job"].is_null() && a["job"] != j["job"] {
                    return Err("Job no longer available".into());
                }
                if n == "render_cancel" && j["state"] == "running" {
                    self.0.cancel.store(true, Relaxed)
                }
                return reply(j.clone());
            }
            _ => {}
        }
        let _gate = self
            .0
            .gate
            .try_lock()
            .map_err(|_| "Busy, retry after current operation")?;
        let before = self.view()?;
        let editing = history::is_edit(n) && a["dry_run"] != true;
        let guarded = a["if_revision"].as_str();
        let revision = if editing || guarded.is_some() || n == "project_get" {
            storage::fingerprint(&before.p)?
        } else {
            String::new()
        };
        if guarded.is_some_and(|id| id != revision) {
            return Err(format!(
                "Stale project revision. Current {revision}. Read project_get and reconcile changes."
            ));
        }
        let mut v = before.clone();
        let (mut out, image) = self.execute(n, a, &mut v)?;
        if editing && !matches!(n, "undo" | "redo" | "fluid_bake") {
            fields10::refresh(self,&mut v.p)?;
        }
        if n == "project_get" {
            out["revision"] = json!(revision);
            out["change_number"] = json!(self.0.history.lock().unwrap().number);
        } else if editing {
            let historic = matches!(n, "undo" | "redo");
            let mut after = if historic {
                String::new()
            } else {
                storage::fingerprint(&v.p)?
            };
            self.commit(before, v, n)?;
            if historic {
                after = storage::fingerprint(&self.view()?.p)?;
            }
            let mut journal = self.0.history.lock().unwrap();
            if after != revision {
                journal.record(n, &revision, &after, a);
            }
            out["revision"] = json!(after);
            out["change_number"] = json!(journal.number);
        }
        Ok((out, image))
    }

    // Apply to a private view. A transaction can execute many allowed edits
    // without exposing intermediate states to the live editor or undo stack.
    fn execute(&self, n: &str, a: &Value, v: &mut View) -> Res<Response> {
        if battlefx::TOOLS.iter().any(|t| t.0 == n) {
            return battlefx::dispatch(self, n, a, &v.p);
        }
        if production::TOOLS.iter().any(|t| t.0 == n) {
            return production::dispatch(self, n, a, v);
        }
        if v10::TOOLS.iter().any(|t| t.0 == n) {
            return v10::dispatch(self, n, a, v);
        }
        if fields10::TOOLS.iter().any(|t| t.0 == n) {
            return fields10::dispatch(self, n, a, v);
        }
        if workbench::TOOLS.iter().any(|t| t.0 == n) {
            return workbench::dispatch(self, n, a, v);
        }
        if delivery::TOOLS.iter().any(|t| t.0 == n) {
            return delivery::dispatch(self, n, a, v);
        }
        if direction::TOOLS.iter().any(|t| t.0 == n) {
            return direction::dispatch(self, n, a, v);
        }
        if n == "effect_game_tune" {
            return game_test::tune(self, a, &v.p);
        }
        if n == "effect_game_test" {
            return game_test::dispatch(self, n, a);
        }
        if fitting::TOOLS.iter().any(|t| t.0 == n) {
            let r = fitting::dispatch(self, n, a, &mut v.p, v.frame)?;
            if n == "effect_match" {
                if !v.p.valid() {
                    return Err("Invalid fitted project".into());
                }
                v.frame = int(&r.0, "focus_frame", v.frame).clamp(v.p.first, v.p.last);
            }
            return Ok(r);
        }
        if history::TOOLS.iter().any(|t| t.0 == n) {
            return history::dispatch(self, n, a, v);
        }
        if candidates::TOOLS.iter().any(|t| t.0 == n) {
            return candidates::dispatch(self, n, a, v);
        }
        if library::TOOLS.iter().any(|t| t.0 == n) {
            return library::dispatch(self, n, a, v);
        }
        if queue::TOOLS.iter().any(|t| t.0 == n) {
            return queue::dispatch(self, n, a, &v.p);
        }
        if motion::TOOLS.iter().any(|t| t.0 == n) {
            return motion::dispatch(self, n, a, &v.p);
        }
        let p = &mut v.p;
        let f = int(a, "frame", v.frame);
        if !matches!(n, "timeline_set" | "keyframe_set" | "keyframe_delete") && f >= p.frames {
            return Err("Frame outside timeline".into());
        }
        let mut out = json!({"ok":true});
        let mut png = None;
        if n.starts_with("mesh_") {
            p.stack.unlocked(0)?;
        }
        match n {
            _ if vision::TOOLS.iter().any(|t| t.0 == n) => {
                return vision::dispatch(self, n, a, p, f);
            }
            _ if cache_api::TOOLS.iter().any(|t| t.0 == n) => {
                return cache_api::dispatch(self, n, a, p, f);
            }
            _ if creative::TOOLS.iter().any(|t| t.0 == n) => {
                (out, png) = creative::dispatch(self, n, a, p, f)?;
                v.frame = v.frame.clamp(p.first, p.last);
            }
            "render_queue" => return queue::dispatch(self, n, a, p),
            "render_vdb" | "render_tracks" => return self.render(n, a, p.clone()),
            _ if studio_api::TOOLS.iter().any(|t| t.0 == n) => {
                (out, png) = self.studio(n, a, p, f)?;
                if matches!(n, "layer_list" | "layer_get" | "preview_variants") {
                    return Ok((out, png));
                }
                v.frame = v.frame.clamp(p.first, p.last);
            }
            "reference_analyze" | "reference_compare" | "reference_export" => {
                return self.reference_call(n, a, p, f);
            }
            "reference_match" => {
                (out, png) = self.reference_call(n, a, p, f)?;
                v.frame = v.frame.clamp(p.first, p.last);
            }
            "project_get" => {
                if a["compact"] == true {
                    let stack = studio_api::summary(p);
                    let counts = spec::PARAMS
                        .iter()
                        .zip(&p.curves)
                        .filter(|(_, t)| !t.keys().is_empty())
                        .map(|(k, t)| (k.to_string(), t.keys().len()))
                        .collect::<std::collections::BTreeMap<_, _>>();
                    return reply(
                        json!({"frame":v.frame,"preset_name":project::PRESETS[p.preset],
                        "project":{"preset":p.preset,"frames":p.frames,"first":p.first,"last":p.last,"fps":p.fps,"grid":p.grid,
                            "size":p.size,"seed":p.seed,"faces":p.scene.faces,"view":p.scene.view,"mesh_count":p.scene.all().count(),
                            "curve_key_counts":counts,"layers":stack["layers"],"graph_enabled":p.stack.graph.enabled,
                            "simulation":p.simulation.as_ref().map(|s| v10::summary(s)), "has_channels":p.channels.is_some(),
                            "brief":p.brief,"stage":p.stage.as_ref().map(|s|s.info()),"visible":p.visible()}}),
                    );
                }
                let slots=p.scene.all().enumerate().map(|(i,c)|json!({"slot":i,"name":c.mesh.name,"enabled":c.enabled,"role":c.role,"base":c.base,"keys":c.keys})).collect::<Vec<_>>();
                p.scene.others.clear();
                let mesh = p.scene.collider.take().map(|c| {
                    let clips = c
                        .mesh
                        .clips
                        .iter()
                        .map(|clip| {
                            json!({
                                "name":clip.name,"frames":clip.frames.len()
                            })
                        })
                        .collect::<Vec<_>>();
                    json!({
                        "name":c.mesh.name,"clips":clips,"fps":c.mesh.fps,
                        "role":c.role,"base":c.base,"keys":c.keys,"enabled":c.enabled,
                        "fill":c.fill,"replace":c.replace,"looping":c.looping,
                        "speed":c.speed,"start":c.start,"clip":c.clip
                    })
                });
                let summary = studio_api::summary(p);
                p.stack = Default::default();
                let stage = p.stage.take().map(|s| s.info());
                let simulation = p.simulation.take().map(|s| v10::summary(&s));
                let has_channels = p.channels.take().is_some();
                let mut q = json!(p);
                q["simulation"] = json!(simulation);
                q["has_channels"] = json!(has_channels);
                q["stage"] = json!(stage);
                q["stack"] = summary;
                q["scene"] = json!(p.scene);
                q["curves"] = Value::Object(
                    spec::PARAMS
                        .iter()
                        .zip(&p.curves)
                        .filter(|(_, t)| t.frames().next().is_some())
                        .map(|(k, t)| (k.to_string(), json!(t)))
                        .collect(),
                );
                return reply(
                    json!({"project":q,"frame":v.frame,"mesh":mesh,"meshes":slots,"preset_name":project::PRESETS[p.preset]}),
                );
            }
            "parameter_list" => {
                let mut fields =
                    spec::parameters(studio_api::effect_mut(p, field(a, "layer", 0)?)?);
                let names: Vec<String> = field(a, "names", vec![])?;
                if let Some(k) = names.iter().find(|k| fields.get(*k).is_none()) {
                    return Err(format!("Unknown parameter {k}"));
                }
                let prefix = a["prefix"].as_str().unwrap_or_default();
                fields.as_object_mut().unwrap().retain(|k, v| {
                    k.starts_with(prefix)
                        && (names.is_empty() || names.contains(k))
                        && (a["changed"] != true || v["value"] != v["default"])
                });
                return reply(fields);
            }
            "project_save" => {
                let dest = self.path(a, true, &["json"])?;
                let bytes = storage::new_json(&dest, p)
                    .map_err(|e| format!("无法保存工程 {}  {e}", a["path"]))?;
                return reply(
                    json!({"saved":a["path"],"bytes":bytes,"revision":storage::fingerprint(p)?}),
                );
            }
            "project_create" => {
                if let Some(id) = a["example"].as_str() {
                    if a.get("preset").is_some() {
                        return Err("Choose one preset or example".into());
                    }
                    let item = crate::gallery::ITEMS
                        .iter()
                        .find(|e| e.id == id)
                        .ok_or("Unknown example")?;
                    *p = item.project()?;
                    v.frame = item.focus;
                } else {
                    let i = int(a, "preset", 0);
                    if i >= project::PRESETS.len() {
                        return Err("Unknown preset".into());
                    }
                    *p = Project::preset(i);
                    v.frame = p.first;
                }
                out["frame"] = json!(v.frame);
            }
            "project_open" => {
                *p = crate::editor::load_project(&self.path(a, false, &["json"])?)?;
                v.frame = p.first;
            }
            "parameter_set" => {
                let id = field(a, "layer", 0)?;
                p.stack.unlocked(id)?;
                let q = studio_api::effect_mut(p, id)?;
                studio_api::patch_effect(q, &a["values"])?;
                let seed = q.seed;
                out["frames"] = json!(q.frames);
                if id != 0 {
                    p.stack.get_mut(id).unwrap().seed = seed;
                }
                v.frame = v.frame.clamp(p.first, p.last);
            }
            "keyframe_set" | "keyframe_delete" | "curve_set" => {
                let id = field(a, "layer", 0)?;
                p.stack.unlocked(id)?;
                let p = studio_api::effect_mut(p, id)?;
                if n != "curve_set" && f >= p.frames {
                    return Err("Keyframe outside source timeline".into());
                }
                let i = spec::PARAMS
                    .iter()
                    .position(|k| *k == a["parameter"])
                    .unwrap();
                let t = &mut p.curves[i];
                if n == "curve_set" {
                    *t = Default::default();
                    for key in a["keys"].as_array().unwrap() {
                        let k = int(key, "frame", 0);
                        if k >= p.frames || t.has(k) {
                            return Err("Duplicate or out-of-range frame".into());
                        }
                        t.set(
                            k,
                            read(&key["percent"])?,
                            field(key, "ease", Default::default())?,
                        );
                        if !key["handles"].is_null() {
                            t.set_handles(k, read(&key["handles"])?)?;
                        }
                    }
                } else if n == "keyframe_set" {
                    t.set(
                        f,
                        read(&a["percent"])?,
                        field(a, "ease", Default::default())?,
                    );
                    if !a["handles"].is_null() {
                        t.set_handles(f, read(&a["handles"])?)?;
                    }
                } else {
                    if !t.has(f) {
                        return Err("Key not found".into());
                    }
                    t.remove(f)
                }
                out["keys"] = json!(t);
            }
            "timeline_set" => {
                let len = int(a, "frames", p.frames);
                if !(8..=project::MAX_FRAMES).contains(&len) {
                    return Err("Expected 8..20480 frames".into());
                }
                if a["stretch"] == true {
                    p.stretch(len)?;
                } else {
                    p.resize(len);
                }
                p.stack.backwards = field(a, "backwards", p.stack.backwards)?;
                p.stack.apng_loop = field(a, "apng_loop", p.stack.apng_loop)?;
                p.stack.loop_blend = int(a, "loop_blend", p.stack.loop_blend.min(len / 2));
                if p.stack.loop_blend > len / 2 {
                    return Err("Loop overlap exceeds half of timeline".into());
                }
                p.first = int(a, "first", p.first);
                p.last = int(a, "last", p.last);
                p.fps = field(a, "fps", p.fps)?;
                p.size = field(a, "size", p.size)?;
                if p.first >= p.last || p.last >= p.frames {
                    return Err("Expected first < last < frames".into());
                }
                v.frame = int(a, "frame", v.frame.clamp(p.first, p.last));
                if !(p.first..=p.last).contains(&v.frame) {
                    return Err("Playhead outside playback interval".into());
                }
                out["frame"] = json!(v.frame);
            }
            "rotation_set" => {
                p.yaw = field(a, "yaw", p.yaw)?;
                let s = &mut p.scene;
                s.faces = int(a, "faces", s.faces);
                s.view = int(a, "view", s.view.min(s.faces - 1));
                s.reverse = field(a, "reverse", s.reverse)?;
                s.focus = field(a, "focus", s.focus)?;
                s.pitch = field(a, "pitch", s.pitch)?;
                out["angle"] = json!(p.evaluated(p.source_head(f)).yaw);
            }
            "simulation_set" => {
                p.grid = field(a, "grid", p.grid)?;
                p.stack.draft = field(a, "draft_grid", p.stack.draft)?;
                if a["seed"].is_number() || a["axis"].is_array() {
                    p.stack.unlocked(0)?;
                }
                p.fluid.axis = field(a, "axis", p.fluid.axis)?;
                p.seed = field(a, "seed", p.seed)?;
            }
            "simulation_reset" => {
                *self.0.gpu.try_lock().map_err(|_| "Rendering")? = None;
            }
            "mesh_import" => {
                let mut c = Mesh::load(&self.path(a, false, &["obj", "abc", "glb"])?, p.fps)?;
                c.role = field(a, "role", c.role)?;
                out["mesh"] = json!(c.mesh.name);
                p.insert_mesh(c, a["append"] == true)?;
            }
            "mesh_remove" => p.remove_mesh()?,
            "mesh_select" => p.select_mesh(int(a, "slot", 0))?,
            "mesh_transform" | "mesh_set_role" | "mesh_animation" => {
                let c = p.scene.collider.as_mut().ok_or("Import a mesh first")?;
                if n == "mesh_transform" {
                    let base = a["frame"].is_null();
                    let mut pose = if base { c.base } else { c.pose(f) };
                    pose.offset = field(a, "offset", pose.offset)?;
                    pose.rotation = field(a, "rotation", pose.rotation)?;
                    pose.scale = field(a, "scale", pose.scale)?;
                    pose.power = field(a, "power", pose.power)?;
                    if a["remove"] == true {
                        if base || c.keys.remove(&f).is_none() {
                            return Err("Expected existing mesh key frame".into());
                        }
                    } else if base {
                        c.base = pose
                    } else {
                        c.keys.insert(f, pose);
                    }
                }
                c.enabled = field(a, "enabled", c.enabled)?;
                c.role = field(a, "role", c.role)?;
                c.replace = field(a, "replace", c.replace)?;
                c.fill = field(a, "fill", c.fill)?;
                c.looping = field(a, "looping", c.looping)?;
                c.speed = field(a, "speed", c.speed)?;
                c.clip = int(a, "clip", c.clip);
                c.start = int(a, "start", c.start);
                if c.start >= p.frames && !a["start"].is_null() {
                    return Err("Start outside timeline".into());
                }
            }
            "undo" | "redo" => {}
            _ if n.starts_with("render_") => return self.render(n, a, p.clone()),
            _ => {
                (out, png) = self.preview(n, a, p, f)?;
                if n != "auto_fit" {
                    return Ok((out, png));
                }
            }
        }
        Ok((out, png))
    }
}
