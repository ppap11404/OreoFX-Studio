// SPDX-License-Identifier: GPL-3.0-only
mod commands;
mod graphics;
mod shp;
mod spec;
mod transport;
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
    log: Mutex<VecDeque<String>>,
    gpu: Mutex<Option<Gpu>>,
    job: Mutex<Value>,
    cancel: AtomicBool,
    closed: AtomicBool,
}
#[derive(Clone)]
struct Host(Arc<Core>);
impl Host {
    fn new(
        root: &Path,
        ro: bool,
        source: Option<(mpsc::Sender<Event>, eframe::egui::Context)>,
    ) -> Res<Self> {
        if !root.is_dir() {
            return Err("Choose an existing workspace folder".into());
        }
        let source = match source {
            Some((tx, ctx)) => Source::Editor(tx, ctx),
            None => Source::Headless(Mutex::new(Box::new(Local {
                view: View {
                    p: Project::preset(0),
                    frame: 0,
                },
                undo: Default::default(),
                redo: vec![],
            }))),
        };
        Ok(Self(Arc::new(Core {
            root: root.canonicalize().map_err(err)?,
            ro,
            source,
            gate: Mutex::new(()),
            log: Default::default(),
            gpu: Default::default(),
            job: Mutex::new(json!({"job":0,"state":"idle"})),
            cancel: false.into(),
            closed: false.into(),
        })))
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
            "preset_list" => return reply(json!({"presets":project::PRESETS})),
            "workspace_list" => {
                let mut names = Vec::new();
                for item in fs::read_dir(&self.0.root).map_err(err)?.flatten() {
                    if !item.file_type().is_ok_and(|t| t.is_file()) {
                        continue;
                    }
                    let path = item.path();
                    let ext = path
                        .extension()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_ascii_lowercase();
                    if matches!(
                        ext.as_str(),
                        "json"
                            | "obj"
                            | "glb"
                            | "abc"
                            | "png"
                            | "webp"
                            | "jpg"
                            | "jpeg"
                            | "gif"
                            | "pal"
                            | "shp"
                            | "apng"
                    ) {
                        names.push(item.file_name().to_string_lossy().to_string());
                        if names.len() > 500 {
                            break;
                        }
                    }
                }
                let more = names.len() > 500;
                names.truncate(500);
                names.sort();
                return reply(json!({"files":names,"truncated":more}));
            }
            "session_info" => {
                return reply(
                    json!({"version":env!("CARGO_PKG_VERSION"),"read_only":self.0.ro,"live":matches!(self.0.source,Source::Editor(..)),"recent":*self.0.log.lock().unwrap()}),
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
        let mut v = before.clone();
        let p = &mut v.p;
        let f = int(a, "frame", v.frame);
        if n != "timeline_set" && f >= p.frames {
            return Err("Frame outside timeline".into());
        }
        let mut out = json!({"ok":true});
        let mut png = None;
        match n {
            "project_get" => {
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
                let mut q = json!(p);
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
            "parameter_list" => return reply(spec::parameters(p)),
            "project_save" => {
                use std::io::Write;
                let dest = self.path(a, true, &["json"])?;
                let data = serde_json::to_vec(p).map_err(err)?;
                if data.len() > 268435456 {
                    return Err("Project exceeds 256 MiB".into());
                }
                fs::File::create_new(&dest)
                    .and_then(|mut w| w.write_all(&data))
                    .map_err(err)?;
                return reply(json!({"saved":a["path"],"bytes":data.len()}));
            }
            "project_create" => {
                let i = int(a, "preset", 0);
                if i >= project::PRESETS.len() {
                    return Err("Unknown preset".into());
                }
                *p = Project::preset(i);
                v.frame = p.first;
            }
            "project_open" => {
                *p = crate::editor::load_project(&self.path(a, false, &["json"])?)?;
                v.frame = p.first;
            }
            "parameter_set" => {
                if let Some(value) = a["values"].get("shading.mist_tail") {
                    let extra: usize = read(value)?;
                    if extra > project::MAX_FRAMES - p.frames + p.shading.mist_tail {
                        return Err("Smoke tail exceeds timeline limit".into());
                    }
                    p.set_mist_tail(extra);
                    v.frame = v.frame.clamp(p.first, p.last);
                    out["frames"] = json!(p.frames);
                }
                let scene = std::mem::take(&mut p.scene);
                let mut q = json!(p);
                for (k, x) in a["values"].as_object().unwrap() {
                    if !spec::PARAMS
                        .iter()
                        .chain(spec::EXTRA.iter())
                        .any(|s| *s == k)
                    {
                        return Err(format!("Unknown parameter {k}"));
                    }
                    *q.pointer_mut(&spec::ptr(k))
                        .ok_or("Parameter unavailable")? = x.clone();
                }
                *p = read(&q)?;
                p.scene = scene;
            }
            "keyframe_set" | "keyframe_delete" | "curve_set" => {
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
                        )
                    }
                } else if n == "keyframe_set" {
                    t.set(
                        f,
                        read(&a["percent"])?,
                        field(a, "ease", Default::default())?,
                    )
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
                p.resize(len);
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
                out["angle"] = json!(p.evaluated(f).yaw);
            }
            "simulation_set" => {
                p.grid = field(a, "grid", p.grid)?;
                p.seed = field(a, "seed", p.seed)?;
            }
            "simulation_reset" => {
                *self.0.gpu.try_lock().map_err(|_| "Rendering")? = None;
            }
            "mesh_import" => {
                let mut c = Mesh::load(&self.path(a, false, &["obj", "abc", "glb"])?, p.fps)?;
                c.role = field(a, "role", c.role)?;
                out["mesh"] = json!(c.mesh.name);
                p.scene.insert(c, a["append"] == true)?;
            }
            "mesh_remove" => p.scene.remove(),
            "mesh_select" => p.scene.select(int(a, "slot", 0))?,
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
        self.commit(before, v, n)?;
        Ok((out, png))
    }
}
