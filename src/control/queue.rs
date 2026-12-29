// SPDX-License-Identifier: GPL-3.0-only
//! A queue is an immutable plan plus append-only completion receipts. Failed,
//! interrupted or edited input is rendered to a fresh path on the next run.
use super::*;
pub(super) mod checkpoint;
pub(super) const TOOLS: &[(&str, bool, &str, &str)] = &[
    (
        "queue_plan",
        true,
        "Group up to 64 local projects by the actual solver inputs. Estimate VRAM, output and time, list reuse opportunities and blocking items. Run render_queue optimize=true to execute this order. No file changes.",
        "projects:projects!",
    ),
    (
        "render_resume",
        false,
        "Resume a render_queue folder after restart. Input and output fingerprints are checked. Changed, failed and incomplete items get new directories. Poll render_status.",
        "path:s!",
    ),
    (
        "queue_status",
        true,
        "Read a persistent render_queue plan and receipts. verify=true checks current input and all output bytes. No GPU is used.",
        "path:s! verify:b",
    ),
];

pub(super) fn active(h: &Host) -> bool {
    !h.0.cancel.load(Relaxed) && !h.0.closed.load(Relaxed)
}
pub(super) fn update(h: &Host, update: impl FnOnce(&mut Value)) {
    update(&mut h.0.job.lock().unwrap());
}
pub(super) fn launch(
    h: &Host,
    task: &str,
    path: &Value,
    mut info: Value,
    work: impl FnOnce(&Host) -> Res<Value> + Send + 'static,
) -> Res<Response> {
    let mut job = h.0.job.lock().unwrap();
    if job["state"] == "running" {
        return Err("Another job is running. Poll render_status.".into());
    }
    let id = int(&job, "job", 0) + 1;
    info["state"] = json!("running");
    info["progress"] = json!(0.);
    info["task"] = json!(task);
    info["job"] = json!(id);
    info["path"] = path.clone();
    info["started_ms"] = json!((storage::stamp() / 1_000_000) as u64);
    h.0.cancel.store(false, Relaxed);
    let host = Host(h.0.clone(), RequestScope::BackgroundJob);
    std::thread::Builder::new()
        .name(format!("oreofx-job-{id}"))
        .spawn(move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&host)))
                .unwrap_or_else(|_| {
                    Err("The job stopped unexpectedly. See the workspace for checkpoints.".into())
                });
            update(&host, |j| {
                j["finished_ms"] = json!((storage::stamp() / 1_000_000) as u64);
                match outcome {
                    Ok(value) => {
                        if let Some(fields) = value.as_object() {
                            for (k, v) in fields {
                                j[k] = v.clone()
                            }
                        }
                        j["state"] = json!("completed");
                        j["progress"] = json!(1.);
                    }
                    Err(e) => {
                        j["state"] = json!(if active(&host) { "failed" } else { "cancelled" });
                        j["error"] = json!(e);
                    }
                }
            });
            if let Source::Editor(_, ctx) = &host.0.source {
                ctx.request_repaint()
            }
        })
        .map_err(err)?;
    *job = info;
    reply(job.clone())
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan {
    schema: String,
    version: String,
    projects: Vec<String>,
    format: String,
    checkpoint: bool,
}
#[derive(serde::Serialize, serde::Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Receipt {
    index: usize,
    name: String,
    path: String,
    source: String,
    output: String,
    clipped: bool,
    frames: usize,
    reused_frames: usize,
    render_audit: Value,
}
fn open_plan(h: &Host, a: &Value) -> Res<(PathBuf, Plan)> {
    let dir = storage::directory(h, a["path"].as_str().ok_or("Expected a queue path")?, false)?;
    let plan: Plan = storage::load(&storage::child(&dir, "queue.json")?, 1024 * 1024)?;
    if plan.schema != "OreoFX.queue.1"
        || plan.projects.is_empty()
        || plan.projects.len() > 64
        || !matches!(plan.format.as_str(), "apng" | "sequence")
    {
        return Err("Not an Oreo FX render_queue folder".into());
    }
    Ok((dir, plan))
}
fn receipts(root: &Path) -> Res<Vec<Receipt>> {
    let mut files = storage::listed(root, "done")?;
    files.reverse();
    Ok(files
        .iter()
        .filter_map(|path| storage::load::<Receipt>(path, 32768).ok())
        .filter(|r| {
            r.path.starts_with("FX_")
                && !r.path.contains([':', '\\', '\0'])
                && r.path
                    .split('/')
                    .all(|c| !c.is_empty() && c != ".." && c != "." && !c.ends_with(['.', ' ']))
        })
        .collect())
}
fn input(h: &Host, source: &str, fmt: &str) -> Res<(Project, String, String)> {
    let file = h.path(&json!({"path":source}), false, &["json"])?;
    let p = crate::editor::load_project(&file)?;
    let key = storage::fingerprint(&(env!("CARGO_PKG_VERSION"), fmt, &p))?;
    Ok((
        p,
        key,
        file.file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned(),
    ))
}
fn reusable(
    root: &Path,
    entries: &[Receipt],
    idx: usize,
    signature: &str,
    mut active: impl FnMut() -> bool,
) -> Option<Receipt> {
    entries
        .iter()
        .find(|r| {
            r.index == idx
                && r.source == signature
                && checkpoint::digest(&root.join(&r.path), &mut active).is_ok_and(|d| d == r.output)
        })
        .cloned()
}
fn status(h: &Host, a: &Value, root: &Path, plan: &Plan) -> Res<Response> {
    let all = receipts(root)?;
    let verify = a["verify"] == true;
    let mut done = 0;
    let mut degraded = false;
    let mut items = vec![];
    for (k, file) in plan.projects.iter().enumerate() {
        let mut item = json!({"index":k,"project":file});
        let result = if verify {
            match input(h, file, &plan.format) {
                Ok((_, key, _)) => reusable(root, &all, k, &key, || !h.0.closed.load(Relaxed)),
                Err(e) => {
                    item["error"] = json!(e);
                    None
                }
            }
        } else {
            all.iter().find(|x| x.index == k).cloned()
        };
        if let Some(r) = result {
            done += 1;
            degraded |= r.render_audit["degraded"] == true;
            item["state"] = json!(if verify { "verified" } else { "recorded" });
            item["result"] = json!(r);
        } else {
            item["state"] = json!("pending")
        }
        items.push(item)
    }
    reply(
        json!({"plan":plan,"completed":done,"pending":items.len()-done,"items":items,"verified":verify,"degraded":degraded}),
    )
}

pub(super) fn dispatch(h: &Host, n: &str, a: &Value, _: &Project) -> Res<Response> {
    if n == "queue_plan" {
        return reply(schedule(h, &read::<Vec<String>>(&a["projects"])?)?.1);
    }
    let (dest, plan, create) = if n == "render_queue" {
        let files: Vec<String> = read(&a["projects"])?;
        let projects = files
            .iter()
            .map(|file| storage::relative(h, &h.path(&json!({"path":file}), false, &["json"])?))
            .collect::<Res<Vec<_>>>()?;
        let projects = if a["optimize"] == true {
            schedule(h, &projects)?.0
        } else {
            projects
        };
        let plan = Plan {
            schema: "OreoFX.queue.1".into(),
            version: env!("CARGO_PKG_VERSION").into(),
            projects,
            format: a["format"].as_str().unwrap_or("apng").into(),
            checkpoint: field(a, "checkpoint", true)?,
        };
        (h.path(a, true, &[])?, plan, true)
    } else {
        let (dir, plan) = open_plan(h, a)?;
        if n == "queue_status" {
            return status(h, a, &dir, &plan);
        }
        (dir, plan, false)
    };
    let total = plan.projects.len();
    launch(
        h,
        n,
        &a["path"],
        json!({"items":total,"results":[],"skipped":0,"checkpoint":plan.checkpoint}),
        move |h| {
            if create {
                fs::create_dir(&dest).map_err(err)?;
                storage::new_json(&dest.join("queue.json"), &plan)?;
                storage::new_json(&dest.join("queue.lock"), &"OreoFX")?;
            }
            let hold = fs::File::open(storage::child(&dest, "queue.lock")?).map_err(err)?;
            hold.try_lock()
                .map_err(|_| "Queue is in use by another renderer")?;
            let records = receipts(&dest)?;
            let fmt = if plan.format == "sequence" {
                Format::Sequence
            } else {
                Format::Animation
            };
            let mut clipped = false;
            let mut degraded = false;
            let mut failed = 0;
            let mut skipped = 0;
            for (k, file) in plan.projects.iter().enumerate() {
                if !active(h) {
                    return Err("Cancelled".into());
                }
                update(h, |j| {
                    j["index"] = json!(k);
                    j["project"] = json!(file);
                    j["progress"] = json!(k as f64 / total as f64)
                });
                let result = (|| -> Res<Receipt> {
                    let (p, source, name) = input(h, file, &plan.format)?;
                    if let Some(r) = reusable(&dest, &records, k, &source, || active(h)) {
                        skipped += 1;
                        return Ok(r);
                    }
                    let mut spool = checkpoint::Cache::new(h, &dest, k, &source, plan.checkpoint)?;
                    let mut gpu = h.0.gpu.request()?;
                    let g = graphics::gpu(&h.0.gpu, &mut gpu, &p)?;
                    let audit = output::audit::Observe::begin();
                    let (path, clip) = crate::batch::render_with(
                        g,
                        &p,
                        &dest,
                        &name,
                        fmt,
                        |i, n| {
                            update(h, |j| {
                                j["progress"] =
                                    json!((k as f64 + i as f64 / n.max(1) as f64) / total as f64);
                                j["frame"] = json!(i);
                                j["frames"] = json!(n)
                            });
                            active(h)
                        },
                        &mut |q, i, w, on| spool.read(g, q, i, w, on),
                    )?;
                    drop(gpu);
                    let output = checkpoint::digest(&path, || active(h))?;
                    let path = path
                        .strip_prefix(&dest)
                        .map_err(err)?
                        .to_string_lossy()
                        .replace('\\', "/");
                    let r = Receipt {
                        index: k,
                        name,
                        path,
                        source,
                        output,
                        clipped: clip,
                        frames: p.scene.faces * (p.last + 1 - p.first),
                        reused_frames: spool.reused(),
                        render_audit: json!(audit.report()),
                    };
                    storage::new_json(
                        &dest.join(format!("{}.done", storage::fresh_id("item"))),
                        &r,
                    )?;
                    spool.clean();
                    Ok(r)
                })();
                let detail = match result {
                    Ok(r) => {
                        clipped |= r.clipped;
                        degraded |= r.render_audit["degraded"] == true;
                        json!(r)
                    }
                    Err(e) => {
                        failed += 1;
                        json!({"index":k,"project":file,"error":e})
                    }
                };
                update(h, |j| {
                    j["results"].as_array_mut().unwrap().push(detail);
                    j["skipped"] = json!(skipped);
                    j["degraded"] = json!(degraded);
                });
            }
            if failed > 0 {
                return Err(format!(
                    "{failed} item(s) failed. See results, fix inputs and use render_resume."
                ));
            }
            Ok(json!({"clipped":clipped,"skipped":skipped,"degraded":degraded}))
        },
    )
}

/// Group jobs with the longest common simulation histories. Tie-break on
/// device/grid reuse, shortest remaining job, then original input position.
/// The selected order is part of queue.json and stable across resumes.
fn schedule(h: &Host, files: &[String]) -> Res<(Vec<String>, Value)> {
    if !(1..=64).contains(&files.len()) {
        return Err("Use 1..64 projects".into());
    }
    let mut remaining = Vec::new();
    let mut rows = vec![];
    let mut order = vec![];
    let mut peak = 0u64;
    let mut images = 0u64;
    let mut mib = 0u64;
    let mut time = 0.;
    let mut blocked = vec![];
    for (i, file) in files.iter().enumerate() {
        let (p, _, _) = input(h, file, "apng")?;
        let chain = crate::gpu::cache::lineage(&p)?;
        let e = h.0.gpu.render_estimate(None, &p, p.first, p.last);
        let sec = e["estimated_seconds"].as_f64().unwrap_or_default();
        time += sec;
        images += e["output_images"].as_u64().unwrap_or_default();
        mib += e["rgba_output_mib"].as_u64().unwrap_or_default();
        let vram = e["total_planned_mib"].as_u64();
        peak = peak.max(vram.unwrap_or(0));
        if vram.is_none() || e["fits"] == false {
            blocked.push(file.clone())
        }
        remaining.push((i, chain, p.grid, sec, vram));
    }
    let mut prev = vec![];
    let mut grid = 0u32;
    let mut reuse = 0;
    while !remaining.is_empty() {
        let rank = |k: usize| {
            let (i, c, g, t, _) = &remaining[k];
            let n = prev.iter().zip(c).take_while(|(x, y)| *x == *y).count();
            (
                n,
                *g == grid,
                std::cmp::Reverse((t * 1000.) as u64),
                std::cmp::Reverse(*i),
            )
        };
        let winner = (0..remaining.len()).max_by_key(|i| rank(*i)).unwrap();
        let prefix = rank(winner).0;
        reuse += prefix;
        let (i, c, g, sec, vram) = remaining.swap_remove(winner);
        rows.push(
            json!({"input_index":i,"project":files[i],"grid":g,"shared_steps":prefix,
       "estimated_seconds":sec,"total_planned_mib":vram}),
        );
        order.push(files[i].clone());
        prev = c;
        grid = g;
    }
    let v = json!({"projects":order,"items":rows,"blocked":blocked,"peak_planned_mib":peak,"rgba_output_mib":mib,
 "images":images,"estimated_seconds_cold":time,"reuse_opportunities":reuse,
 "note":"Shared steps are opportunities. Actual hits depend on cache budget, pinned frames and validated checkpoints."});
    Ok((order, v))
}
