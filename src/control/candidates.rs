// SPDX-License-Identifier: GPL-3.0-only
//! GPU-backed, bounded variation and fitting. Each search is isolated from
//! the active project. Only candidate_apply enters editor undo history.
use super::*;
use crate::review::{self, Card, Gallery};
use std::io::Write as _;
use std::time::Instant;
mod compare;
mod search;
mod space;
mod targets;
mod visual;

macro_rules! search_fields {
    ($extra:literal)=>{concat!("path:s! title:s count:i rounds:i keep:i verify:i seed:i strength:n vary_seed:b style:s layer:i bounds:obj locks:strings targets:obj constraints:obj reference:s features:strings reference_scale:n reference_clock:s palette:s sequence:b frames:frames samples:i poster:i width:i draft:b looping:b continuous:b measure_layer:b budget_seconds:n ",$extra)}
}
pub(super) const TOOLS: &[(&str, bool, &str, &str)] = &[
    (
        "effect_improve",
        false,
        "Run an autonomous multi-round visual search on the current project or from a reviewed candidate. Scores continuity and readability on simulated terrains. Accepts terrain names water, snow, night, grass, city or sand. Includes the original and reports failures. Poll render_status, then call effect_review and view its image. The project stays unchanged.",
        search_fields!("from:s id:s tags:strings terrains:strings min_visibility:n stop_score:n"),
    ),
    (
        "effect_review",
        true,
        "Compare baseline and alternatives at matching times on actual-size simulated terrain thumbnails. Returns image, visual metrics, diagnostic reasons and a proposed follow-up. The caller makes artistic judgments. Supply ids or use ranked choices. animation=true for GIF motion or add format=apng for lossless animation.",
        "path:s! ids:strings terrains:strings animation:b format:s samples:i image:b",
    ),
    (
        "effect_decide",
        false,
        "Record the visual reviewer's accept, reject, keep or revise decision, reason and adjustment tags. Include observed concerns and frame numbers. Returns a guarded next action. Never replaces the open project.",
        "path:s! id:s! decision:s! reason:s! tags:strings against:s next:s",
    ),
    (
        "generate_variants",
        false,
        "Render a deterministic set of multi-parameter variations to a new gallery (count per round 2..32, up to 96 total). Includes baseline. style = balanced, fire, smoke, wave, muzzle, energy, particles, lighting or timing. Lock parameters or supply bounds. Does not change the project. Poll render_status, then review_get.",
        search_fields!(""),
    ),
    (
        "optimize_parameters",
        false,
        "Fit by actual renders. Supply targets (width_px, width_tiles, peak_frame, tail_ratio, brightness, fire, smoke, branches, center_x_px, etc; samples:[{frame,width_px,...}]), constraints (min/max prefix) or reference path/profile with optional features. Bounds are {zoom:[min,max],\"fire@8\":[30,160]}. verify rechecks top N at project grid. Poll render_status and review_get.",
        search_fields!(""),
    ),
    (
        "refine_candidate",
        false,
        "Start a fresh gallery from a previous candidate (latest selection by default). Structured feedback tags give a first adjustment unless explicit bounds are set. Notes remain for the AI to interpret. Same search options as generate_variants. Poll render_status.",
        search_fields!("from:s! id:s tags:strings"),
    ),
    (
        "review_get",
        true,
        "Inspect a gallery folder while running or after restart. Returns ranking, constraints, feedback and a preview sheet over graphite or background=[R,G,B]. id returns one metric report. animation=true returns its GIF, format=apng preserves alpha. Inputs and outputs remain separate from the live scene.",
        "path:s! id:s start:i count:i image:b animation:b format:s background:rgb detail:b",
    ),
    (
        "review_compare",
        true,
        "Compare 2..4 variants in sync over graphite or background=[R,G,B]. Use animation=true for GIF or transparent APNG. frame selects the nearest rendered sample. difference=true shows A, B and amplified absolute difference.",
        "path:s! ids:strings! frame:i animation:b format:s background:rgb difference:b",
    ),
    (
        "review_submit",
        false,
        "Record select, keep, reject, adjust or note in the gallery without replacing the project. Optional against, note and tags: more_smoke, less_smoke, brighter, darker, stronger, softer, larger, smaller, faster, slower.",
        "path:s! id:s! action:s! note:s tags:strings against:s",
    ),
    (
        "candidate_apply",
        false,
        "Apply a chosen candidate in one undoable change. Defaults to a selected or top passing candidate. Inspect failed limits with dry_run and use an explicit id to intentionally adopt a failed result. Stale scenes require allow_changed=true and an explicit current if_revision. dry_run returns a diff only.",
        "path:s! id:s allow_changed:b dry_run:b",
    ),
];

fn gallery(h: &Host, a: &Value, key: &str) -> Res<(PathBuf, Gallery)> {
    let folder = storage::directory(h, a[key].as_str().ok_or("Expected gallery folder")?, false)?;
    let list = Gallery::load(&folder)?;
    Ok((folder, list))
}
fn pick<'a>(g: &'a Gallery, dir: &Path, a: &Value) -> Res<&'a Card> {
    if let Some(id) = a["id"].as_str() {
        g.find(id)
    } else {
        g.pick(dir)
    }
}

fn feedback(p: &mut Project, a: &Value, tags: &[String]) -> Res<()> {
    if tags.is_empty() {
        return Ok(());
    }
    let locks: Vec<String> = field(a, "locks", vec![])?;
    if a.get("bounds").is_some() || !locks.is_empty() {
        if a.get("tags").is_some() {
            return Err("Use tags or explicit bounds/locks to avoid conflicting edits".into());
        }
        return Ok(());
    }
    let id = field(a, "layer", 0u32)?;
    p.stack.unlocked(id)?;
    let mut values = json!({});
    let mut scale = 1.;
    let mut speed = 1.;
    let mut light = 1.;
    for tag in tags {
        if visual::liquid_adjust(p, id, tag)? {
            continue;
        }
        match tag.as_str() {
            "more_smoke" => values["smoke_weight"] = json!(0.23),
            "less_smoke" => values["smoke_weight"] = json!(-0.23),
            "stronger" => values["impact"] = json!(0.25),
            "softer" => values["impact"] = json!(-0.25),
            "brighter" => light *= 1.16,
            "darker" => light /= 1.16,
            "larger" => scale *= 1.13,
            "smaller" => scale /= 1.13,
            "faster" => speed *= 1.18,
            "slower" => speed /= 1.18,
            _ => return Err(format!("Unknown feedback tag {tag}")),
        }
    }
    if !values.as_object().unwrap().is_empty() {
        creative::semantic(p, &json!({"layer":id,"values":values,"mode":"relative"}))?;
    }
    let strip = p.stack.get_mut(id).unwrap();
    if speed != 1. {
        strip.speed = (strip.speed * speed).clamp(0., 10.);
    }
    if id == 0 {
        p.zoom = (p.zoom * scale).clamp(0.1, 10.);
        p.light = (p.light * light).clamp(0.04, 10.);
    } else {
        for pose in std::iter::once(&mut strip.pose).chain(strip.keys.values_mut()) {
            pose.scale = (pose.scale * scale).clamp(0.01, 16.);
            pose.gain = (pose.gain * light).clamp(0., 10.);
        }
    }
    if !p.valid() {
        return Err("These edits exceed project limits".into());
    }
    Ok(())
}

pub(super) fn dispatch(h: &Host, n: &str, a: &Value, v: &mut View) -> Res<Response> {
    match n {
        "effect_improve" => {
            let args = visual::setup(h, v, a)?;
            let n = if args.get("from").is_some() {
                "refine_candidate"
            } else {
                "generate_variants"
            };
            dispatch(h, n, &args, v)
        }
        "effect_review" => visual::review(h, a),
        "effect_decide" => visual::decide(h, a),
        "generate_variants" | "optimize_parameters" | "refine_candidate" => {
            let mut base_revision = storage::fingerprint(&v.p)?;
            let mut ancestry = Value::Null;
            let mut p = if n == "refine_candidate" {
                let (dir, list) = gallery(h, a, "from")?;
                let card = pick(&list, &dir, a)?;
                base_revision = list.base_revision.clone();
                let mut p = card.project(&dir)?;
                let replies = list.feedback(&dir)?;
                let latest = replies.iter().find(|e| {
                    e.id == card.id
                        && !e.tags.is_empty()
                        && matches!(e.action.as_str(), "adjust" | "select" | "keep")
                });
                let tags = field(
                    a,
                    "tags",
                    latest.map(|e| e.tags.clone()).unwrap_or_default(),
                )?;
                feedback(&mut p, a, &tags)?;
                ancestry = json!({"revision":card.revision,"run":list.run,"id":card.id,"source":a["from"],"tags":tags,"explicit_ranges":a["bounds"].is_object()||a["locks"].is_array()});
                p
            } else {
                v.p.clone()
            };
            if !p.valid() || !p.visible() {
                return Err("Use a valid, visible project".into());
            }
            // All views share lighting; just the active view participates in ranking.
            if p.scene.view >= p.scene.faces {
                p.scene.view = 0
            }
            let dir = h.path(a, true, &[])?;
            let plan = search::Plan::new(h, n, a, p, base_revision, ancestry)?;
            let init = plan.status();
            queue::launch(h, n, &a["path"], init, move |h| plan.run(h, &dir))
        }
        _ => {
            let (dir, g) = gallery(h, a, "path")?;
            match n {
                "review_get" => compare::read_gallery(&dir, &g, a),
                "review_compare" => compare::compare(&dir, &g, a),
                "review_submit" => {
                    let event = g.submit(
                        &dir,
                        a["id"].as_str().unwrap(),
                        a["action"].as_str().unwrap(),
                        a["note"].as_str().unwrap_or_default(),
                        field(a, "tags", vec![])?,
                        a["against"].as_str().map(str::to_owned),
                    )?;
                    reply(json!({"feedback":event}))
                }
                "candidate_apply" => {
                    let card = pick(&g, &dir, a)?;
                    if !card.passed && a.get("id").is_none() && a["dry_run"] != true {
                        return Err("No passing selection. Inspect the constraints with review_get, then explicitly choose an id to apply a failed result.".into());
                    }
                    let p = card.project(&dir)?;
                    let rev = storage::fingerprint(&v.p)?;
                    let stale = rev != g.base_revision
                        && g.brief["origin"]["revision"] != rev
                        && rev != card.revision
                        && !g.cards.iter().any(|other| other.revision == rev);
                    if stale
                        && a["dry_run"] != true
                        && !(a["allow_changed"] == true && a["if_revision"] == rev)
                    {
                        return Err("Scene changed. Inspect a dry_run, then pass allow_changed=true and a fresh if_revision.".into());
                    }
                    let diff = history::difference(&v.p, &p, 0, 64)?;
                    if a["dry_run"] != true {
                        v.p = p;
                        v.frame = card.poster
                    }
                    reply(
                        json!({"id":card.id,"score":card.score,"passed":card.passed,"all_met":card.stats["all_met"],"verified":card.verified,"frame":card.poster,"stale":stale,"diff":diff,"dry_run":a["dry_run"]==true}),
                    )
                }
                _ => Err("Unknown candidate tool".into()),
            }
        }
    }
}

#[test]
fn light_feedback_does_not_thaw_frozen_clip() {
    let mut p = Project::preset(0);
    let id = p.add_layer("orb", 0).unwrap();
    p.stack.get_mut(id).unwrap().speed = 0.;
    feedback(&mut p, &json!({"layer":id}), &["brighter".into()]).unwrap();
    let layer = p.stack.get(id).unwrap();
    assert_eq!(layer.speed, 0.);
    assert!(layer.pose.gain > 1.);
}
