// SPDX-License-Identifier: GPL-3.0-only
//! Editor-native art controls and bounded, declarative FX recipes.
use super::*;
use std::io::Read as _;

mod animation;
mod expression;
mod script;
mod semantic;
mod syntax;

pub(super) const TOOLS: &[(&str, bool, &str, &str)] = &[
    (
        "creative_info",
        true,
        "Get semantic profiles, resolved control ranges, FX script language, limits, coordinate system and inline examples.",
        "",
    ),
    (
        "semantic_set",
        false,
        "Tune an effect with profile he/fuel/smoke/muzzle or values power, fragmentation, smoke_weight, roll, impact, burn_duration, realism. Absolute 0..1 or relative -1..1. Returns the individual parameter changes. Use dry_run first.",
        "layer:i profile:s values:obj mode:s strength:n dry_run:b",
    ),
    (
        "procedural_check",
        true,
        "Compile and validate a version 1 FX recipe without changing the project. Give one of script or workspace JSON path. Returns generated IDs, counts, field statistics and warnings. See creative_info.",
        "script:obj path:s inputs:obj seed:i",
    ),
    (
        "procedural_apply",
        false,
        "Compile an FX recipe into editable layers, jets, particles, trajectories, curves and baked volume fields atomically. Provide script or workspace JSON path. Use procedural_check or dry_run first.",
        "script:obj path:s inputs:obj seed:i dry_run:b",
    ),
];

const MAX_BYTES: usize = 128 * 1024;

fn keys(v: &Value, allowed: &[&str]) -> Res<()> {
    let map = v.as_object().ok_or("Expected an object")?;
    for key in map.keys() {
        if !allowed.contains(&key.as_str()) {
            return Err(format!(
                "Unknown property {key:.64}. Expected {}",
                allowed.join(", ")
            ));
        }
    }
    Ok(())
}

pub(super) fn semantic(p: &mut Project, a: &Value) -> Res<Value> {
    semantic::apply(p, a)
}

fn info() -> Value {
    json!({
        "semantic":semantic::info(),
        "version":1,
        "syntax":"JSON {version:1, seed?:uint32, inputs?:numeric_object, ops:[...]}. Pass script OR a workspace-relative .json path. inputs and seed arguments override declared values.",
        "arguments":syntax::info(),
        "ops":{
            "let":"name, value. Bind one number in the current block.",
            "repeat":"count, as, do:[...]. Zero-based index, lexical scope per iteration.",
            "if":"test, then:[...], else?:[...]. Nonzero is true.",
            "semantic":"Options as in semantic_set (no dry_run).",
            "set":"layer? (default 0), values? or strip? as in layer_update. Cannot unlock layers or import assets.",
            "layer":"kind, preset?, strip?, values?, as?. Same fields as layer_add. as binds its stable numeric ID.",
            "emit":"Polar jet: name?, as?, angle?, pitch?, distance?, height?, speed?, start?, duration?, values? (jet coefficients).",
            "wind":"layer?, center?, radius?, wind?, axis?, eddy?, swirl?. Solver-space wind and vortex.",
            "stage":"layer?, index (2 or 3), frame, gain?, scale?, enabled?. Use 3 <= second < third <= frames-2.",
            "motion":"layer?, from?, to?, step?, ease?, position?, rotation?, scale?, gain?, opacity?, tint?. Bake strip-local pose channels, preserving unrelated keys.",
            "curve":"layer?, parameter, percent, from?, to?, step?, ease?. Replace a source-time effect/particle track. 100 neutral, 0..1000.",
            "field":"as?, layer? (existing jet; omitted creates a jet), strip?, values?, density? and/or velocity?:[x,y,z], grid?, from?, to?, step?. Bakes a local lattice with grid 7..33 (default 7), up to 524288 cells per field. Default single key F0. Density 0..8, velocity is local acceleration, each axis -0.25..0.25."
        },
        "layer_kinds":crate::layers::KINDS,
        "expressions":{
            "prefix":"Use a leading = for arithmetic in numeric slots. Ordinary strings are literals. Comparisons return 0 or 1.",
            "variables":"inputs, let, as, pi, tau, frames, fps, seed, base.<parameter> at recipe start (including RGB .0/.1/.2).",
            "animation":"frame is the sample number, t spans 0..1 on the requested range, seconds=frame/fps, curve.<parameter> samples the current main effect in percent. Fields add local x,y,z in [-1,1] and radius r.",
            "operators":"+ - * / % ^ ! < <= > >= == != && || ( )",
            "geometry":"bezier(t,p0,p1,p2,p3), length(x,y,z), signed distances sphere(x,y,z,r), torus(x,y,z,ring,tube) with +Y axis, box(x,y,z,hx,hy,hz), smooth union smin(a,b,k). Example density =1-smoothstep(-.08,.17,torus(x,y,z,.62,.15))",
            "functions":"sin cos sind cosd rad deg atan2 abs sqrt log exp sign floor ceil round fract min max pow mix clamp step smoothstep if(test,yes,no) rand() rand(lo,hi) noise(x)",
            "angles":"Rotation in degrees, +Y up. emit angle 0 faces -Z; +90 faces +X. Distances are solver units relative to the effect origin; velocity units per frame."
        },
        "samples":"from..to inclusive, step defaults to 1, always includes the last frame. Ease Linear (default), Smooth, Hold or Bezier for parameter curves.",
        "limits":{"json_bytes":MAX_BYTES,"expression_bytes":512,"tokens":128,"expression_depth":24,"expression_steps":expression::BUDGET,
            "ops":script::MAX_OPS,"edits":script::MAX_EDITS,"expanded_values":script::MAX_VALUES,"nesting":script::MAX_DEPTH,"repeat":128,"inputs":64,"keys":script::MAX_KEYS,
            "layers":crate::layers::MAX_LAYERS,"jets":crate::layers::MAX_JETS,"fields":crate::procedural::MAX_SOURCES,"keys_per_field":crate::procedural::MAX_KEYS},
        "example":{"version":1,"seed":73,"inputs":{"arms":5},"ops":[
            {"op":"semantic","profile":"he","values":{"smoke_weight":0.42}},
            {"op":"repeat","as":"i","count":"=arms","do":[
                {"op":"emit","angle":"=360*i/arms+rand(-9,9)","pitch":"=rand(12,45)","speed":0.045,"duration":4}
            ]},
            {"op":"curve","parameter":"smoke","from":0,"to":"=frames-1","step":4,"percent":"=120*(1-smoothstep(.62,1,t))"}
        ]}
    })
}

fn source(h: &Host, a: &Value) -> Res<Value> {
    match (a.get("script"), a.get("path")) {
        (Some(raw), None) => {
            if serde_json::to_vec(raw).map_err(err)?.len() > MAX_BYTES {
                return Err("Recipe exceeds 128 KiB".into());
            }
            Ok(raw.clone())
        }
        (None, Some(path)) => {
            let raw = path.as_str().ok_or("Expected a relative JSON path")?;
            if raw.contains(':')
                || Path::new(raw).components().any(|c| {
                    !matches!(
                        c,
                        std::path::Component::Normal(_) | std::path::Component::CurDir
                    )
                })
            {
                return Err("Use a workspace-relative JSON path".into());
            }
            let path = h.path(a, false, &["json"])?;
            let file = std::fs::File::open(path).map_err(err)?;
            if !file.metadata().map_err(err)?.is_file() {
                return Err("Expected a regular JSON file".into());
            }
            let mut bytes = Vec::new();
            file.take((MAX_BYTES + 1) as u64)
                .read_to_end(&mut bytes)
                .map_err(err)?;
            if bytes.len() > MAX_BYTES {
                return Err("Recipe exceeds 128 KiB".into());
            }
            serde_json::from_slice(bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes))
                .map_err(err)
        }
        _ => Err("Provide exactly one of script or path".into()),
    }
}

pub(super) fn dispatch(h: &Host, n: &str, a: &Value, p: &mut Project, _f: usize) -> Res<Response> {
    match n {
        "creative_info" => reply(info()),
        "semantic_set" => reply(semantic(p, a)?),
        "procedural_check" | "procedural_apply" => {
            let raw = source(h, a)?;
            let dry = n == "procedural_check" || field(a, "dry_run", false)?;
            let mut draft = p.clone();
            let mut result = script::compile(h, &mut draft, &raw, a)?;
            script::active(h)?;
            if !draft.valid() {
                return Err("Compiled recipe would produce an invalid project".into());
            }
            result["dry_run"] = json!(dry);
            result["changed"] = json!(draft != *p);
            if !dry {
                *p = draft;
            }
            reply(result)
        }
        _ => Err("Unknown creative tool".into()),
    }
}
#[cfg(test)]
mod tests;
