// SPDX-License-Identifier: GPL-3.0-only
//! High-level actions share the editor's transaction boundary. They do not
//! call the public Host::call recursively or expose half-edited scenes.
use super::*;
use crate::{
    layers::{Blend, Content},
    liquid,
    preserve::{Hold, Region},
};
mod combine;
pub(super) mod revision;
#[cfg(test)]
mod tests;

pub(super) const TOOLS: &[(&str, bool, &str, &str)] = &[
    (
        "effect_create",
        false,
        "Create a complete editable scene by family: splash (surface explosion), underwater (gas cavity + water), jet (liquid stream), explosion, smoke, muzzle, vapor, electric, chrono, gas, or the name of an embedded gallery scene. Optional liquid object edits physical/material controls. Optional operations use project_patch syntax. Use dry_run and if_revision when replacing a current project.",
        "family:s! seed:i frames:i size:size fps:i grid:grid directions:faces liquid:obj operations:objects dry_run:b",
    ),
    (
        "effect_revision",
        false,
        "Apply operations or a candidate as one undoable revision. Protect layers via layers:[ids], locks:[seed,sun,lighting,colors,camera,motion,timing,curves,mesh]. regions:[{first,last,rect:[x,y,w,h],channel:pixels|alpha|color|fire|smoke,feather}] hold original rendered regions at all resolutions. policy=hold|verify. checks:[{first,last,rect,width,view,max_error,max_mae,channel}] compare renders and reject violations. Optional baseline=project JSON. sync_events=true recomputes the event chain after edits. release=true removes previous visual holds. Dry run is supported.",
        "operations:objects from:s id:s regions:objects layers:indices locks:strings policy:s checks:objects baseline:s release:b sync_events:b dry_run:b",
    ),
    (
        "effect_combine",
        false,
        "Combine parts from editable projects without modifying source files. Optional base path replaces the scene. Each part has path, layers:[ids] (default [0]), optional component=fire|smoke|electric|wave|orb|sparks, start, duration, position, rotation, tint, scale, gain, opacity, extend and blend. Use layer_list and project_get first. The output is one editable transaction.",
        "base:s parts:objects! operations:objects dry_run:b",
    ),
    (
        "event_apply",
        false,
        "Compile sequenced events into editable tracks. Supply template=detonation|breach|impact and optional source layer, events:[{id,kind,after|layer,trigger,delay,duration,position,drift,rotation,tint,energy,scale,opacity,follow,liquid}], or reuse the embedded plan. Trigger=start|end|breakout|contact|collision|apex|ground. Rejects manual overwrites unless overwrite=true. detach=true keeps all generated layers.",
        "template:s events:objects layer:i power:n seed:i extend:b overwrite:b detach:b dry_run:b",
    ),
    (
        "event_inspect",
        true,
        "Inspect the stored event plan, generated layer IDs, source times and manual overrides. Physical triggers are measured in the simulation. Call event_apply with dry_run to re-evaluate.",
        "",
    ),
    (
        "liquid_info",
        true,
        "Inspect a liquid layer. Return current settings, units, active curves and optional physical samples (contacts, bubble breakout, maximum height, pressure-wave footprint). Frames are source frame indices.",
        "layer:i frames:indices",
    ),
];

pub(super) fn dispatch(h: &Host, n: &str, a: &Value, v: &mut View) -> Res<Response> {
    let before = v.p.clone();
    let mut report = match n {
        "effect_create" => create(h, a, v)?,
        "effect_revision" => revision::apply(h, a, v)?,
        "effect_combine" => combine::apply(h, a, v)?,
        "event_apply" => events(h, a, v)?,
        "event_inspect" => return reply(event_info(&v.p)),
        "liquid_info" => {
            let id = field(a, "layer", liquid_layer(&v.p).unwrap_or(0))?;
            let l = v.p.stack.layer(id).ok_or("Select a liquid layer first")?;
            let Content::Liquid(q) = &l.content else {
                return Err("Expected a liquid layer".into());
            };
            let mut info = studio_api::detail(&v.p, id)?;
            info["coordinates"] = json!(
                "Local +Y up; water level Y=0; nozzle in model units; heading/pitch in degrees; source clock in frames."
            );
            if let Some(source) = &q.source {
                info["mesh_source"] = json!({"name":source.mesh,"ready":source.find(&v.p.scene).is_some(),
                    "status":if source.find(&v.p.scene).is_some() {"ready"}else{"Expected one enabled emitting mesh with this name. Emission paused."}});
            }
            if let Some(frames) = a.get("frames") {
                let f: Vec<usize> = read(frames)?;
                info["samples"] =
                    liquid::diagnose(q, &v.p, &l.strip, &f, || !h.0.closed.load(Relaxed))?;
            }
            return reply(info);
        }
        _ => return Err("Unknown direction operation".into()),
    };
    if !v.p.valid() {
        return Err("Result does not satisfy project constraints. Changes rolled back.".into());
    }
    v.frame = v.frame.clamp(v.p.first, v.p.last);
    report["frame"] = json!(v.frame);
    report["dry_run"] = json!(a["dry_run"] == true);
    report["result_revision"] = json!(storage::fingerprint(&v.p)?);
    report["diff"] = history::difference(&before, &v.p, 0, 42)?;
    reply(report)
}
pub(super) fn liquid_layer(p: &Project) -> Option<u32> {
    p.stack
        .layers
        .iter()
        .find(|l| matches!(l.content, Content::Liquid(_)))
        .map(|l| l.strip.id)
}
fn load(h: &Host, path: &str) -> Res<Project> {
    crate::editor::load_project(&h.path(&json!({"path":path}), false, &["json"])?)
}
fn ops(h: &Host, a: &Value, v: &mut View) -> Res<Value> {
    if a.get("operations").is_none() {
        return Ok(Value::Null);
    }
    Ok(history::dispatch(
        h,
        "project_patch",
        &json!({"operations":a["operations"]}),
        v,
    )?
    .0)
}
fn create(h: &Host, a: &Value, v: &mut View) -> Res<Value> {
    if v.p.stack.iter().any(|s| s.locked) {
        return Err("Unlock the project before replacing it".into());
    }
    let name = a["family"]
        .as_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let seed: u32 = field(a, "seed", 712693)?;
    if seed > 999999 {
        return Err("Seed must be in 0..999999".into());
    }
    let (mut p, focus) = match name.as_str() {
        "splash" | "water" | "surface" | "underwater" | "stream" | "jet" | "water_jet" => (
            liquid::project(&name, seed)?,
            match name.as_str() {
                "underwater" => 18,
                "splash" | "water" | "surface" => 15,
                _ => 32,
            },
        ),
        "gas" | "smoke" => {
            let mut p = Project::preset(2);
            p.fluid.advanced = true;
            (p, 24)
        }
        "explosion" | "cinder" | "muzzle" | "muzzle8" | "vapor" | "vapor7" | "electric"
        | "jade" | "chrono" | "shift" => {
            let (data, i) = match name.as_str() {
                "muzzle" | "muzzle8" => (include_str!("../../../examples/Studio3/Muzzle8.json"), 3),
                "vapor" | "vapor7" => (include_str!("../../../examples/Studio3/Vapor7.json"), 2),
                "electric" | "jade" => (include_str!("../../../examples/Studio3/Jade.json"), 17),
                "chrono" | "shift" => (include_str!("../../../examples/Studio3/Shift.json"), 35),
                _ => (include_str!("../../../examples/Studio3/Cinder.json"), 9),
            };
            let mut p: Project = serde_json::from_str(data).map_err(err)?;
            if name == "explosion" {
                p.fluid.advanced = true;
                p.fluid.chemistry = 1.;
                p.fluid.diffusion = 0.55;
                p.fluid.refinement = 1.;
                p.fluid.soot = 0.62;
            }
            (p, i)
        }
        _ => {
            let ex = crate::gallery::ITEMS
                .into_iter()
                .find(|item| item.id.eq_ignore_ascii_case(&name))
                .ok_or("Unknown family; see effect_create or preset_list")?;
            (ex.project()?, ex.focus)
        }
    };
    if a.get("seed").is_some() {
        p.seed = seed;
        for layer in &mut p.stack.layers {
            let s = if matches!(layer.content, Content::Liquid(_)) {
                seed
            } else {
                (seed + 7919 * layer.strip.id.wrapping_rem(25000)) % 1_000_000
            };
            layer.strip.seed = s;
            if let Content::Effect(f) = &mut layer.content {
                f.seed = s;
            }
        }
    }
    let layer = liquid_layer(&p);
    if let Some(settings) = a.get("liquid") {
        let id = layer.ok_or("Liquid settings require splash, underwater or jet")?;
        h.studio(
            "layer_update",
            &json!({"id":id,"values":settings}),
            &mut p,
            0,
        )?;
    }
    if let Some(t) = a.get("frames") {
        let len: usize = read(t)?;
        if !(2..=project::MAX_FRAMES).contains(&len) {
            return Err("Output requires 2..20480 frames".into());
        }
        if len != p.last - p.first + 1 {
            p.stretch(len.max(8))?;
            p.first = 0;
            p.last = len - 1;
        }
    }
    p.size = field(a, "size", p.size)?;
    p.fps = field(a, "fps", p.fps)?;
    p.grid = field(a, "grid", p.grid)?;
    p.scene.faces = field(a, "directions", p.scene.faces)?;
    p.scene.view = 0;
    if !p.valid() {
        return Err("Check frame rate, size, grid or liquid controls".into());
    }
    v.p = p;
    v.frame = focus.clamp(v.p.first, v.p.last);
    let changes = ops(h, a, v)?;
    Ok(
        json!({"family":name,"id":layer.unwrap_or(0),"frames":v.p.last-v.p.first+1,
        "size":v.p.size,"grid":v.p.grid,"fps":v.p.fps,"directions":v.p.scene.faces,"changes":changes,
        "layers":studio_api::summary(&v.p)["layers"]}),
    )
}

fn event_info(p: &Project) -> Value {
    json!({"plan":p.stack.events,"modified":p.stack.events.as_ref().map(|e|e.modified(p)),
        "templates":["detonation","impact","breach"],"kinds":crate::cues::KINDS,
        "triggers":["start","end","breakout","contact","collision","apex","ground"]})
}
fn events(h: &Host, a: &Value, v: &mut View) -> Res<Value> {
    use crate::cues::Recipe;
    if a["detach"] == true {
        v.p.stack.events = None;
        return Ok(event_info(&v.p));
    }
    let id = field(a, "layer", liquid_layer(&v.p).unwrap_or(0))?;
    let mut plan =
        v.p.stack
            .events
            .as_deref()
            .cloned()
            .unwrap_or_else(|| Recipe::new(v.p.seed));
    if let Some(name) = a["template"].as_str() {
        if a.get("events").is_some() {
            return Err("Choose template or events".into());
        }
        plan.events = Recipe::template(name, id, plan.seed)?.events;
    }
    if let Some(q) = a.get("events") {
        plan.events = read(q)?;
    }
    plan.seed = field(a, "seed", plan.seed)?;
    plan.power = field(a, "power", plan.power)?;
    plan.bake(
        &mut v.p,
        a["extend"] == true,
        a["overwrite"] == true,
        &mut || !h.0.closed.load(Relaxed),
    )?;
    Ok(event_info(&v.p))
}
