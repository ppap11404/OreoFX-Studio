// SPDX-License-Identifier: GPL-3.0-only
//! One request creates a reproducible project snapshot, RGBA export, decoded
//! pixel checks and optional terrain preview / palette export. Stage receipts
//! are append-only and invalidated by a changed input or changed output.
use super::*;
use queue::checkpoint::{Cache, digest};
use serde::{Deserialize, Serialize};

pub(super) const TOOLS: &[(&str, bool, &str, &str)] = &[
    (
        "effect_info",
        true,
        "Report capabilities, interface compatibility, editable families and end-to-end tool sequences. Set min_interface to detect an older server.",
        "min_interface:s",
    ),
    (
        "effect_deliver",
        false,
        "Save an immutable snapshot and export with resume support. path is a new folder. Defaults to the current project, or supply project JSON path, from gallery with id, or create object using effect_create options. Official grid, all project directions, APNG by default. Decodes the outputs, compares to the project and writes a report. Optional preview with scene settings and optional single-view SHP (half, diffusion=30, generated custom PAL). Poll render_status then effect_status.",
        "path:s! name:s project:s from:s id:s create:obj format:s preview:b scene:obj shp:b half:b diffusion:i compare:b expect_fade:b checkpoint:b",
    ),
    (
        "effect_status",
        true,
        "Inspect a delivery or improvement gallery after restart. verify=true checks delivery hashes. No rendering, no file writes.",
        "path:s! verify:b",
    ),
    (
        "effect_resume",
        false,
        "Resume an effect_deliver folder, using its saved snapshot. Recheck output hashes, reuse verified stages and checkpoints, allocate fresh names for changed artifacts. Poll render_status.",
        "path:s!",
    ),
];
const SCHEMA: &str = "OreoFX.delivery.1";
const PLAN: &str = "Delivery.json";
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    schema: String,
    version: String,
    revision: String,
    name: String,
    format: String,
    checkpoint: bool,
    compare: bool,
    expect_fade: bool,
    shp: bool,
    half: bool,
    diffusion: u8,
    scene: Option<Value>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    stage: String,
    plan: String,
    artifact: String,
    digest: String,
    summary: Value,
    stamp: u64,
}
fn name(s: &str) -> Res<&str> {
    if s.trim() != s
        || s.is_empty()
        || s.chars().count() > 64
        || !s
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | ' '))
        || [
            "delivery",
            "con",
            "prn",
            "aux",
            "nul",
            "com1",
            "lpt1",
            "scene",
            "validate",
            "index",
            "shp",
            "sequence",
            "directions",
        ]
        .contains(&s.to_lowercase().as_str())
    {
        return Err("Use 1..64 letters, digits, underscores, spaces or hyphens for name".into());
    }
    Ok(s)
}
impl Plan {
    fn validate(&self, p: &Project) -> Res<()> {
        name(&self.name)?;
        if self.schema != SCHEMA
            || self.version != env!("CARGO_PKG_VERSION")
            || self.revision != storage::fingerprint(p)?
        {
            return Err(
                "Delivery header, version or snapshot changed. Start a new delivery.".into(),
            );
        }
        if !p.valid() || !p.visible() {
            return Err("Select a visible, valid project".into());
        }
        if !["apng", "sequence"].contains(&self.format.as_str()) {
            return Err("Choose format=apng or sequence".into());
        }
        if self.shp && p.scene.faces != 1 {
            return Err(
                "Single-view SHP only. Render the RGBA directions or select one direction.".into(),
            );
        }
        if self.diffusion > 100 {
            return Err("Expected diffusion 0..100".into());
        }
        if let Some(s) = &self.scene {
            spec::validate("scene_preview", s, false)?;
            if s.as_object()
                .ok_or("Expected scene options")?
                .keys()
                .any(|k| {
                    matches!(
                        k.as_str(),
                        "path"
                            | "out"
                            | "layer"
                            | "draft"
                            | "palette"
                            | "directions"
                            | "source"
                            | "sequence"
                    )
                })
            {
                return Err("Scene input and destination come from the delivery".into());
            }
        }
        Ok(())
    }
    fn open(dir: &Path) -> Res<(Self, Project)> {
        let plan: Self = storage::load(&storage::child(dir, PLAN)?, 256 * 1024)?;
        name(&plan.name)?;
        let p = crate::editor::load_project(&storage::child(dir, &format!("{}.json", plan.name))?)?;
        plan.validate(&p)?;
        Ok((plan, p))
    }
    fn stages(&self) -> Vec<&'static str> {
        let mut stages = vec!["render", "validate"];
        if self.scene.is_some() {
            stages.push("scene")
        }
        if self.shp {
            stages.extend(["shp", "palette_check"])
        }
        stages
    }
}
fn records(dir: &Path, plan: &Plan, verify: bool, active: impl Fn() -> bool) -> Res<Vec<Receipt>> {
    let id = storage::fingerprint(plan)?;
    let mut records = vec![];
    for file in fs::read_dir(dir).map_err(err)? {
        let file = file.map_err(err)?;
        let label = file.file_name().to_string_lossy().into_owned();
        if !label.starts_with("stage-") || !label.ends_with(".done") {
            continue;
        }
        let Ok(path) = storage::child(dir, &label) else {
            continue;
        };
        let Ok(r) = storage::load::<Receipt>(&path, 512 * 1024) else {
            continue;
        };
        if r.plan != id
            || r.artifact.is_empty()
            || r.artifact.contains(['/', '\\', ':', '\0'])
            || r.artifact.starts_with('.')
            || !plan.stages().contains(&r.stage.as_str())
        {
            continue;
        }
        records.push(r)
    }
    records.sort_by_key(|r| std::cmp::Reverse(r.stamp));
    let mut results = vec![];
    for stage in plan.stages() {
        for r in records.iter().filter(|r| r.stage == stage) {
            let path = dir.join(&r.artifact);
            if !active() {
                return Err("Cancelled".into());
            }
            if path.canonicalize().ok() != Some(path.clone())
                || verify && digest(&path, &active).as_ref() != Ok(&r.digest)
            {
                continue;
            }
            results.push(r.clone());
            break;
        }
    }
    Ok(results)
}
fn summarize(plan: &Plan, receipts: &[Receipt]) -> Value {
    let todo = plan
        .stages()
        .into_iter()
        .filter(|s| !receipts.iter().any(|r| &r.stage == s))
        .collect::<Vec<_>>();
    let mut files = json!({"project":format!("{}.json",plan.name)});
    let mut reports = json!({});
    for r in receipts {
        files[&r.stage] = json!(r.artifact);
        reports[&r.stage] = r.summary.clone();
    }
    // Only the newest receipt for each stage is authoritative after a resume.
    // Decoding can exactly match the project even if its simulation ran out
    // of particles. Do not send a degraded result straight into the game.
    let latest = reports.as_object().unwrap();
    let valid = todo.is_empty() && latest.values().all(|s| s["valid"] != false);
    let degraded = latest.values().any(|s| s["render_audit"]["degraded"] == true);
    let next = if !todo.is_empty() {
        "effect_resume"
    } else if valid && !degraded {
        "effect_game_test"
    } else {
        "effect_revision"
    };
    json!({"schema":SCHEMA,"revision":plan.revision,"files":files,"stages":reports,
        "pending":todo,"complete":todo.is_empty(),"valid":valid,"degraded":degraded,"next":next})
}
pub(super) fn status(h: &Host, a: &Value) -> Res<Response> {
    let dir = storage::directory(h, a["path"].as_str().ok_or("Expected folder")?, false)?;
    if dir.join(crate::review::FILE).is_file() {
        let g = crate::review::Gallery::load(&dir)?;
        let chosen = g.pick(&dir).ok().map(|c| c.id.clone());
        return reply(
            json!({"task":g.task,"state":g.state,"completed":g.cards.len(),"planned":g.planned,"top":g.top,"trend":g.trend,
            "suggested":chosen,"feedback":g.feedback(&dir)?.into_iter().take(20).collect::<Vec<_>>(),"next":"effect_review"}),
        );
    }
    let (plan, _) = Plan::open(&dir)?;
    let verified = a["verify"] == true;
    let r = records(&dir, &plan, verified, || !h.0.closed.load(Relaxed))?;
    let mut out = summarize(&plan, &r);
    out["verified_hashes"] = json!(verified);
    out["path"] = a["path"].clone();
    reply(out)
}
fn info(a: &Value) -> Res<Response> {
    let current = (5u32, 1u32);
    if let Some(s) = a["min_interface"].as_str() {
        let (x, y) = s.split_once('.').unwrap_or((s, "0"));
        if (
            x.parse::<u32>().map_err(err)?,
            y.parse::<u32>().map_err(err)?,
        ) > current
        {
            return Err(
                "Requested interface not available. Upgrade Studio and its MCP binary.".into(),
            );
        }
    }
    reply(
        json!({"product":"Oreo Workbench","version":env!("CARGO_PKG_VERSION"),"ai_interface":"5.1",
        "battlefx":{"schema":"oreo.fx/1","workflow":["battlefx_plan","battlefx_bake","render_status","battlefx_check","battlefx_frame"],"input":["project","numbered_rgba_png"],"tiers":["high","medium","low"],
            "detail":{"optional":true,"tier":"high","modes":["adaptive","all_frames"],"max_rate":4,"requires":"Forge material.detail"}},
        "features":["editable_reference_fit","continuous_search","client_visual_review","local_revision","gas_512","liquid","events","game_bridge","checkpoint_delivery","motion_desk","glb_viewer","oreo_mask","model_sockets","game_motion","production_fit","light_probes","flip_apic","stage_mounts","programmable_simulation","particle_events","gpu_particles","field_channels","materials","fracture","scene_objects","weapon_pipeline","battlefx_bake"],
        "families":["splash","underwater","jet","explosion","smoke","vapor","muzzle","electric","chrono"],
        "weapon_families":super::v10::TEMPLATES,
        "system_examples":crate::gallery::ITEMS.iter().filter(|e|e.id.starts_with("Ten")).map(|e|json!({"example":e.id,"title":e.title,"frame":e.focus})).collect::<Vec<_>>(),
        "renderers":["sprite","mesh","ribbon","beam","light","volume","decal","distortion"],
        "simulation_workflow":["project_create example or weapon_create family","simulation_graph_get vocabulary=true","module_compile","simulation_patch dry_run=true","simulation_patch","particle_inspect / event_trace / field_probe","simulation_validate","render_passes / preview_sheet","sprite_optimize","weapon_inspect","weapon_export or render_animation","render_status","export_validate"],
        "limits":{"frames":project::MAX_FRAMES,"grids":project::GRIDS,"directions":[1,8,16,32],"drops":[128,48000],"surface_grid":[64,384],"liquid_substeps":[1,5]},
        "liquid_parameters":crate::liquid::CONTROLS,
        "read_first":["session_info","project_get","parameter_list"],
        "workflow":["effect_create or effect_match","effect_combine / event_apply","effect_improve","render_status","effect_review","effect_decide","effect_revision","effect_deliver","render_status","effect_status","effect_game_test"],
        "review":"The MCP client inspects the image and decides. Metrics are technical estimates. No external model requests are made."}),
    )
}

pub(super) fn dispatch(h: &Host, n: &str, a: &Value, v: &View) -> Res<Response> {
    if n == "effect_info" {
        return info(a);
    }
    let create = n == "effect_deliver";
    let path = a["path"].as_str().ok_or("Expected a delivery directory")?;
    let (dir, plan, p) = if create {
        if ["project", "from", "create"]
            .iter()
            .filter(|k| a.get(**k).is_some())
            .count()
            > 1
        {
            return Err("Choose project, from or create".into());
        }
        let p = if let Some(args) = a.get("create") {
            spec::validate("effect_create", args, false)?;
            if args.get("if_revision").is_some() {
                return Err("Guard the parent request instead".into());
            }
            let mut scene = View {
                p: Project::default(),
                frame: 0,
            };
            direction::dispatch(h, "effect_create", args, &mut scene)?;
            scene.p
        } else if let Some(file) = a.get("project") {
            crate::editor::load_project(&h.path(&json!({"path":file}), false, &["json"])?)?
        } else if let Some(folder) = a["from"].as_str() {
            let dir = storage::directory(h, folder, false)?;
            let g = crate::review::Gallery::load(&dir)?;
            let c = if let Some(id) = a["id"].as_str() {
                g.find(id)?
            } else {
                g.pick(&dir)?
            };
            if !c.verified || !c.passed {
                return Err("Select a passing final-grid candidate".into());
            }
            c.project(&dir)?
        } else {
            v.p.clone()
        };
        if a.get("id").is_some() && a.get("from").is_none() {
            return Err("id requires from".into());
        }
        let dir = h.path(a, true, &[])?;
        let label = a["name"]
            .as_str()
            .or_else(|| dir.file_name()?.to_str().filter(|s| name(s).is_ok()))
            .unwrap_or("Effect");
        let mut scene = a.get("scene").cloned().unwrap_or_else(|| json!({}));
        let preview = field(a, "preview", true)?;
        if !preview && a.get("scene").is_some() {
            return Err("Scene options require preview".into());
        }
        if scene.get("scale").is_none() {
            scene["scale"] = json!((192. / p.size as f32).min(1.));
        }
        if scene.get("backgrounds").is_none() {
            scene["backgrounds"] = if direction::liquid_layer(&p).is_some() {
                json!(["water"])
            } else {
                json!(["grass"])
            }
        }
        let plan = Plan {
            schema: SCHEMA.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            revision: storage::fingerprint(&p)?,
            name: name(label)?.into(),
            format: field(a, "format", "apng".to_string())?,
            checkpoint: field(a, "checkpoint", true)?,
            compare: field(a, "compare", true)?,
            expect_fade: field(
                a,
                "expect_fade",
                !p.stack.apng_loop && p.last + 1 == p.frames,
            )?,
            shp: a["shp"] == true,
            half: field(a, "half", true)?,
            diffusion: field(a, "diffusion", 30)?,
            scene: preview.then_some(scene),
        };
        plan.validate(&p)?;
        (dir, plan, p)
    } else {
        let dir = storage::directory(h, path, false)?;
        let (plan, p) = Plan::open(&dir)?;
        (dir, plan, p)
    };
    let init = json!({"stages":plan.stages(),"revision":plan.revision,"frames":(p.last-p.first+1)*p.scene.faces});
    queue::launch(h, n, &a["path"], init, move |h| {
        if create {
            fs::create_dir(&dir).map_err(err)?;
            storage::new_json(&dir.join(format!("{}.json", plan.name)), &p)?;
            storage::new_json(&dir.join(PLAN), &plan)?;
        }
        let lock = fs::File::open(storage::child(&dir, PLAN)?).map_err(err)?;
        lock.try_lock_shared()
            .map_err(|_| "Cannot open delivery".to_owned())?;
        let mutex_path = dir.join("delivery.lock");
        if !mutex_path.exists() {
            let _ = fs::File::create_new(&mutex_path);
        }
        let mutex = fs::File::open(storage::child(&dir, "delivery.lock")?).map_err(err)?;
        mutex
            .try_lock()
            .map_err(|_| "Another process is producing this delivery".to_owned())?;
        run(h, dir, &plan, &p)
    })
}

fn artifact(dir: &Path, base: &str, suffix: &str) -> PathBuf {
    let path = dir.join(format!("{base}{suffix}"));
    if path.symlink_metadata().is_ok() {
        dir.join(format!("{}{suffix}", storage::fresh_id(base)))
    } else {
        path
    }
}
fn concise(r: &Value) -> Value {
    let mut s = json!({});
    for k in [
        "valid",
        "format",
        "frame_count",
        "fps",
        "directions",
        "size",
        "clipped",
        "visible",
        "peak_frame",
        "looping",
        "tail_ratio",
        "score",
        "mismatches",
        "comparison",
        "issues",
        "source",
        "samples",
        "views_failed",
        "backgrounds",
    ] {
        if r.get(k).is_some() {
            s[k] = r[k].clone()
        }
    }
    if let Some(issues) = s["issues"].as_array_mut() {
        issues.truncate(12);
    }
    s
}

fn run(h: &Host, dir: PathBuf, plan: &Plan, p: &Project) -> Res<Value> {
    let live = || queue::active(h);
    let mut records = records(&dir, plan, true, live)?;
    let mut reused = vec![];
    let mut new_render = false;
    let mut new_shp = false;
    let stages = plan.stages();
    let mut total_reused = 0;
    let plan_hash = storage::fingerprint(plan)?;
    for (k, &stage) in stages.iter().enumerate() {
        if !live() {
            return Err("Cancelled".into());
        }
        let fresh = match stage {
            "validate" | "scene" => new_render,
            "palette_check" => new_shp || new_render,
            _ => false,
        };
        if !fresh && records.iter().any(|r| r.stage == stage) {
            reused.push(stage);
            continue;
        }
        records.retain(|r| r.stage != stage);
        queue::update(h, |j| {
            j["stage"] = json!(stage);
            j["progress"] = json!(k as f32 / stages.len() as f32);
            j["reused"] = json!(reused)
        });
        let tick = |i: usize, n: usize| {
            queue::update(h, |j| {
                j["frame"] = json!(i);
                j["frames"] = json!(n);
                j["progress"] = json!((k as f64 + i as f64 / n.max(1) as f64) / stages.len() as f64)
            });
            live()
        };
        let path_for = |stage: &str| -> Res<String> {
            let file = &records
                .iter()
                .find(|r| r.stage == stage)
                .ok_or("Incomplete stage")?
                .artifact;
            storage::relative(h, &dir.join(file))
        };
        let (path, summary) = match stage {
            "render" => {
                let observation=output::audit::Observe::begin();
                let mut spool = Cache::new(h, &dir, 0, &plan_hash, plan.checkpoint)?;
                let mut slot = h.0.gpu.request()?;
                let gpu = graphics::gpu(&h.0.gpu, &mut slot, p)?;
                let sequence = plan.format == "sequence";
                let path = if p.scene.faces > 1 {
                    artifact(&dir, "Directions", "")
                } else if sequence {
                    artifact(&dir, "Sequence", "")
                } else {
                    artifact(&dir, &plan.name, ".png")
                };
                let format = if sequence {
                    Format::Sequence
                } else {
                    Format::Animation
                };
                let clipped =
                    output::render_with(gpu, p, &path, format, tick, &mut |q, i, w, on| {
                        spool.read(gpu, q, i, w, on)
                    })?;
                total_reused = spool.reused();
                spool.clean();
                new_render = true;
                (
                    path,
                    json!({"clipped":clipped,"views":p.scene.faces,"frames":p.last+1-p.first,"grid":p.grid,"reused_frames":total_reused,"render_audit":observation.report()}),
                )
            }
            "shp" => {
                let observation=output::audit::Observe::begin();
                let path = artifact(&dir, "Indexed", "");
                let mut slot = h.0.gpu.request()?;
                let gpu = graphics::gpu(&h.0.gpu, &mut slot, p)?;
                let clipped =
                    shp::render(gpu, p, &path, None, plan.half, plan.diffusion as f32, tick)?;
                new_shp = true;
                (
                    path,
                    json!({"clipped":clipped,"half":plan.half,"diffusion":plan.diffusion,"custom_palette":true,"render_audit":observation.report()}),
                )
            }
            "validate" | "palette_check" => {
                let is_shp = stage == "palette_check";
                let target = artifact(
                    &dir,
                    if is_shp { "Palette-check" } else { "Validate" },
                    ".json",
                );
                let side = if is_shp && plan.half {
                    p.size / 2
                } else {
                    p.size
                };
                let mut args = json!({"path":path_for("render")?,"out":storage::relative(h,&target)?,"count":1,"expect_fade":plan.expect_fade,
                        "expected":{"frames":p.last+1-p.first,"width":side,"height":side}});
                if is_shp {
                    args["path"] = json!(format!("{}/FX.shp", path_for("shp")?));
                    args["palette"] = json!(format!("{}/FX.pal", path_for("shp")?));
                    args["fps"] = json!(p.fps);
                    args["source"] = json!(path_for("render")?);
                } else {
                    if p.scene.faces > 1 {
                        args["expected"]["directions"] = json!(p.scene.faces);
                    }
                    if plan.format == "sequence" {
                        args["fps"] = json!(p.fps);
                    } else {
                        args["expected"]["fps"] = json!(p.fps);
                    }
                    if plan.compare {
                        args["compare_project"] = json!(true);
                        args["expected"]["max_alpha_mae"] = json!(0.);
                        args["expected"]["max_premultiplied_rgb_mae"] = json!(0.);
                    }
                }
                let report = vision::dispatch(h, "export_validate", &args, p, 0)?.0;
                (target, concise(&report))
            }
            "scene" => {
                let mut args = plan.scene.clone().unwrap();
                args["path"] = json!(path_for("render")?);
                if plan.format == "sequence" {
                    args["fps"] = json!(p.fps);
                }
                let path = artifact(&dir, "Scene", ".png");
                args["out"] = json!(storage::relative(h, &path)?);
                let info = vision::dispatch(h, "scene_preview", &args, p, 0)?.0;
                (path, concise(&info))
            }
            _ => return Err("Unexpected stage".into()),
        };
        let r = Receipt {
            stage: stage.into(),
            plan: plan_hash.clone(),
            artifact: path.file_name().unwrap().to_string_lossy().into_owned(),
            digest: digest(&path, live)?,
            stamp: (storage::stamp() / 1000) as u64,
            summary,
        };
        storage::new_json(
            &dir.join(format!("{}.done", storage::fresh_id("stage"))),
            &r,
        )?;
        records.push(r);
        queue::update(h, |j| j["last_completed"] = json!(stage));
    }
    let mut r = summarize(plan, &records);
    r["reused"] = json!(reused);
    r["reused_frames"] = json!(total_reused);
    r["stage"] = json!("finished");
    Ok(r)
}

#[test]
fn delivery_checks_the_latest_render_and_palette_audits_separately_from_decoding() {
    let plan = Plan {
        schema: SCHEMA.into(),
        version: env!("CARGO_PKG_VERSION").into(),
        revision: "test".into(),
        name: "clip".into(),
        format: "apng".into(),
        checkpoint: true,
        compare: true,
        expect_fade: false,
        shp: true,
        half: true,
        diffusion: 30,
        scene: None,
    };
    let receipt = |stage: &str, summary: Value| Receipt {
        stage: stage.into(), plan: "test".into(), artifact: stage.into(),
        digest: "test".into(), summary, stamp: 0,
    };
    let draw = |stage, degraded: bool| receipt(stage, json!({"render_audit":{"degraded":degraded}}));
    let mut all = vec![
        draw("render", true),
        receipt("validate", json!({"valid":true})),
        draw("shp", false),
    ];
    assert_eq!(summarize(&plan, &all)["next"], "effect_resume");
    all.push(receipt("palette_check", json!({"valid":true})));
    let report = summarize(&plan, &all);
    assert_eq!(report["valid"], true);
    assert_eq!(report["degraded"], true);
    assert_eq!(report["next"], "effect_revision");
    all.push(draw("render", false));
    assert_eq!(summarize(&plan, &all)["next"], "effect_game_test");
    all.push(draw("shp", true));
    assert_eq!(summarize(&plan, &all)["next"], "effect_revision");
    all.push(draw("shp", false));
    all.push(receipt("validate", json!({"valid":false})));
    let report = summarize(&plan, &all);
    assert_eq!(report["degraded"], false);
    assert_eq!(report["valid"], false);
    assert_eq!(report["next"], "effect_revision");
}
