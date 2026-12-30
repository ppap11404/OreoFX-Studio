// SPDX-License-Identifier: GPL-3.0-only
//! Authoring bridge to the public oreo.fx/1 data format. No engine binaries
//! are loaded or launched. One shader, one active page per layer, one clock.
use super::*;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
mod atlas;
mod bundle;
mod detail;
mod pixels;
mod preview;
mod source;
#[cfg(test)]
mod tests;

const SCHEMA: &str = "oreofx.bake/1";
const MAX_PIXELS: u32 = 24 << 20;
const MAX_PAGE_BYTES: usize = 16 << 20;
const MAX_PAGES: usize = 32;
const MAX_INPUT_FRAMES: usize = 20_480;
const TIERS: [&str; 3] = ["high", "medium", "low"];

pub(super) const TOOLS: &[(&str, bool, &str, &str)] = &[
    (
        "battlefx_plan",
        true,
        "Preflight the current project, another workspace project, or up to eight synchronized directories of numbered transparent PNGs. No render, shader execution or write. Report input frame ranges, anchors, trigger, ticks and output caps before battlefx_bake.",
        "project:s layers:objects motion:s effect:s binding:obj first:i last:i fps:n impact:i ticks_per_second:n radius:n anchor:numbers scale:n tiers:strings budgets:obj keep:indices detail:obj",
    ),
    (
        "battlefx_bake",
        false,
        "Bake new Forge BattleFX projects. Render the active view at project quality, load project JSON, or use layers of RGBA PNGs. Motion adaptive, impact protected, cropped without moving anchors. Independent high, medium and low projects. Poll render_status, then battlefx_check and battlefx_frame. No game launch or override of existing files.",
        "path:s! project:s layers:objects motion:s effect:s binding:obj first:i last:i fps:n impact:i ticks_per_second:n radius:n anchor:numbers scale:n tiers:strings budgets:obj keep:indices detail:obj",
    ),
    (
        "battlefx_check",
        true,
        "Check a completed battlefx_bake folder, including file hashes, atlas dimensions, timing, stage paths and crop geometry. Returns all tiers unless tier is high, medium or low. Follow with fx_validate in the game's trusted Studio.",
        "path:s! tier:s verify_sources:b",
    ),
    (
        "battlefx_frame",
        true,
        "Inspect an assembled transparent frame from a baked tier using the source frame number (fractional allowed), timing curve and anchor. Uses detail if present. Pass detail=false for a base fallback comparison. This is an atlas preview, not a game capture. width 64..1024 limits the longer edge.",
        "path:s! tier:s frame:n! width:i detail:b",
    ),
];

pub(super) fn describe(input: &mut Value) {
    let p = &mut input["properties"];
    let pair = json!({"type":"array","items":{"type":"number"},"minItems":2,"maxItems":2,"description":"Anchor in original image pixel coordinates from top left"});
    p["anchor"] = pair.clone();
    p["scale"]["description"] = json!(
        "Unzoomed game pixels per input pixel, independent of the tier and crop. Defaults to 1."
    );
    p["project"]["description"] =
        json!("Workspace project JSON. Omit both project and layers for the active project.");
    p["motion"]["description"] = json!(
        "Optional motion.json. rate, impact and matching space/origin supply defaults; numeric columns/rings are exported as companion curves."
    );
    p["impact"]["description"] =
        json!("Global impact frame to protect. Does not create another hit or delay the event.");
    p["tiers"]["items"]["enum"] = json!(TIERS);
    p["tiers"]["maxItems"] = json!(3);
    p["keep"]["description"] = json!("Additional source-frame IDs required in every tier.");
    p["ticks_per_second"]["description"] =
        json!("Logical ticks per second for this effect, default 45. Source fps is separate.");
    p["layers"] = json!({"type":"array","minItems":1,"maxItems":8,"items":{
      "type":"object","additionalProperties":false,"required":["directory"],
      "properties":{
        "directory":{"type":"string","description":"Workspace directory of sequential, numbered RGBA PNGs. Trailing digits are global frame numbers."},
        "prefix":{"type":"string","description":"Exact filename stem before the trailing digits, including separator"},
        "name":{"type":"string","description":"Unique short ASCII layer ID"},
        "anchor":pair,
        "stage":{"type":"string","enum":["ground","world","body"]},
        "pass":{"type":"integer","maximum":3},
        "sensitivity":{"type":"string","enum":["none","flash","distortion","shake"]},
        "scale":{"type":"number","description":"Overrides global display scale"},
        "weight":{"type":"number","description":"Relative share of atlas pixels, 0.05..20, default 1"}
    }}});
    p["binding"] = json!({"type":"object","additionalProperties":false,"required":["event"],"properties":{
        "event":{"type":"string","enum":EVENTS},
        "name":{"type":"string","description":"Exact game event name or signal. Omission matches all events of this type."},
        "replaceNative":{"type":"boolean","description":"Only for a named standalone animation"},
        "delay":{"type":"integer","maximum":54000},
        "cell":{"type":"array","minItems":2,"maxItems":2,"items":{"type":"integer","maximum":65535}},
        "waypoint":{"type":"integer","maximum":65535}
    },"description":"Single client-only binding. Default is a signal named after the effect. start needs a cell or waypoint."});
    let limits = json!({"type":"object","additionalProperties":false,"required":[],"properties":{
        "pixels":{"type":"integer","maximum":MAX_PIXELS,"description":"All atlas canvases in this tier, including unused cells."},
        "edge":{"type":"integer","maximum":1792,"description":"Maximum long edge of one cropped tile, pixels."},
        "frames":{"type":"integer","maximum":512,"description":"Target unique frames per layer. Required frames take priority."},
        "impact_frames":{"type":"integer","maximum":32,"description":"Consecutive frames to retain starting with impact."}
    }});
    p["budgets"] = json!({"type":"object","additionalProperties":false,"required":[],
        "properties":{"high":limits,"medium":limits,"low":limits}});
    p["detail"] = json!({"type":"object","additionalProperties":false,"required":[],
    "description":"Opt in to optional streamed detail pages for high only. Requires a Forge with material.detail support. Default omitted for older targets.",
    "properties":{
        "layers":{"type":"array","items":{"type":"string"},"minItems":1,"maxItems":8,
            "description":"Explicit main layer IDs. One or two recommended. May be omitted with a single input."},
            "mode":{"type":"string","enum":["adaptive","all_frames"],
                "description":"adaptive leaves the base unchanged. all_frames uses base stride rate from first visible through one trailing blank, preserving every offline frame in detail."},
        "rate":{"type":"integer","minimum":1,"maximum":4,"description":"HD intervals per base interval. 2 by default."},
        "edge":{"type":"integer","minimum":8,"maximum":2048,"description":"Maximum HD tile edge, 1024 by default. No upscaling."},
        "pixels":{"type":"integer","minimum":4096,"maximum":detail::MAX_PIXELS,"description":"Total additional page canvases. Default 96 Mi pixels."}
    }});
}
const EVENTS: [&str; 16] = [
    "start",
    "launch",
    "detonate",
    "fire",
    "weapon",
    "wreck",
    "preview",
    "depart",
    "arrive",
    "strike",
    "shield",
    "transport",
    "projectile",
    "animation",
    "object",
    "signal",
];

#[derive(Clone, Deserialize, Debug, Serialize)]
#[serde(deny_unknown_fields)]
struct LayerInput {
    directory: String,
    prefix: Option<String>,
    name: Option<String>,
    anchor: Option<[f64; 2]>,
    scale: Option<f64>,
    weight: Option<f64>,
    stage: Option<String>,
    pass: Option<u8>,
    sensitivity: Option<String>,
}
#[derive(Clone, Deserialize, Debug, Serialize, Default)]
#[serde(deny_unknown_fields)]
struct BudgetInput {
    pixels: Option<u32>,
    edge: Option<u32>,
    frames: Option<usize>,
    impact_frames: Option<usize>,
}
#[derive(Clone, Copy, Deserialize, Serialize, Debug, PartialEq)]
struct Budget {
    pixels: u32,
    edge: u32,
    frames: usize,
    impact_frames: usize,
}
impl Budget {
    fn get(t: &str, a: BudgetInput) -> Res<Self> {
        let (px, edge, count, impact) = match t {
            "high" => (22 << 20, 768, 144, 8),
            "medium" => (10 << 20, 512, 80, 5),
            "low" => (4 << 20, 320, 40, 3),
            _ => return Err("Unknown tier".into()),
        };
        let b = Self {
            pixels: a.pixels.unwrap_or(px),
            edge: a.edge.unwrap_or(edge),
            frames: a.frames.unwrap_or(count),
            impact_frames: a.impact_frames.unwrap_or(impact),
        };
        b.validate()?;
        Ok(b)
    }
    fn validate(&self) -> Res<()> {
        if !(4096..=MAX_PIXELS).contains(&self.pixels)
            || !(8..=1792).contains(&self.edge)
            || !(2..=512).contains(&self.frames)
            || self.impact_frames > 32
        {
            return Err("Expected pixels 4096..25165824, edge 8..1792, frames 2..512 and impact_frames 0..32".into());
        }
        Ok(())
    }
}

#[derive(Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
struct Request {
    project: Option<String>,
    layers: Vec<LayerInput>,
    motion: Option<String>,
    effect: Option<String>,
    binding: Option<Value>,
    first: Option<u32>,
    last: Option<u32>,
    fps: Option<f64>,
    impact: Option<u32>,
    ticks_per_second: Option<f64>,
    radius: Option<f64>,
    anchor: Option<[f64; 2]>,
    scale: Option<f64>,
    tiers: Option<Vec<String>>,
    budgets: BTreeMap<String, BudgetInput>,
    keep: Vec<u32>,
    detail: Option<detail::Options>,
}
fn identifier(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        && !s.contains("..")
        && !s.starts_with('.')
        && !s.ends_with('.')
}
fn binding_for(effect: &str, requested: Option<Value>, has_world: bool) -> Res<Value> {
    let mut b = requested.unwrap_or_else(|| json!({"event":"signal","name":effect}));
    let event = b["event"].as_str().ok_or("Missing BattleFX event")?;
    if !EVENTS.contains(&event)
        || !identifier(effect)
        || b["name"].as_str().is_some_and(|s| !identifier(s))
        || matches!(event, "animation" | "object") && b["name"].is_null()
        || b["replaceNative"] == true && (event != "animation" || !has_world)
    {
        return Err("Invalid BattleFX ID or event. Native replacement needs a named animation and an unmasked non-ground layer.".into());
    }
    let starts = usize::from(!b["cell"].is_null()) + usize::from(!b["waypoint"].is_null());
    if starts != usize::from(event == "start") {
        return Err("Only start accepts and requires exactly one cell or waypoint".into());
    }
    b["effect"] = json!(effect);
    Ok(b)
}
#[derive(Clone, Serialize, Deserialize, Debug)]
struct Clock {
    first: u32,
    last: u32,
    fps: f64,
    ticks_per_second: f64,
    duration: u32,
    impact: Option<u32>,
    keep: Vec<u32>,
}
impl Clock {
    fn period(&self) -> f64 {
        (self.last + 1 - self.first) as f64
    }
    fn position(&self, id: u32) -> f64 {
        (id - self.first) as f64 / self.period()
    }
}
struct Plan {
    project: Option<Box<Project>>,
    layers: Vec<source::Input>,
    clock: Clock,
    radius: f64,
    tiers: Vec<(String, Budget)>,
    effect: String,
    binding: Value,
    warnings: Vec<String>,
    motion: Value,
    detail: Option<detail::Spec>,
}
impl Plan {
    fn summary(&self) -> Value {
        let layers: Vec<_> = self
            .layers
            .iter()
            .map(|l| {
                json!({
                    "layer":l.name,"first":l.first,"last":l.last(),"canvas":l.size,"stage":l.stage,
                    "anchor":l.anchor,"scale":l.scale,"count":l.len
                })
            })
            .collect();
        json!({"schema":SCHEMA,"format":"oreo.fx/1","source":if self.project.is_some(){"project"}else{"png"},
            "layers":layers,"clock":self.clock,"radius":self.radius,"effect":self.effect,"binding":self.binding,
            "tiers":self.tiers.iter().cloned().collect::<BTreeMap<_,_>>(),"warnings":self.warnings,"detail":self.detail,
            "decoded_input_pixels":self.layers.iter().map(|l|l.len as u64*l.size[0] as u64*l.size[1] as u64).sum::<u64>(),
            "impact_tick":self.clock.impact.filter(|i| (self.clock.first..=self.clock.last).contains(i)).map(|i| self.clock.position(i)*self.clock.duration as f64),
            "limits":{"pages":MAX_PAGES,"track_keys":32,"texture_bytes":MAX_PAGE_BYTES,"texture_edge":4096,"total_pixels":MAX_PIXELS},
            "next":"battlefx_bake"})
    }
}
pub(super) fn dispatch(h: &Host, n: &str, a: &Value, active: &Project) -> Res<Response> {
    if matches!(n, "battlefx_check" | "battlefx_frame") {
        return preview::inspect(h, n, a);
    }
    let mut recipe = a.clone();
    let obj = recipe.as_object_mut().ok_or("Expected object")?;
    obj.remove("path");
    obj.remove("if_revision");
    let plan = source::plan(h, read(&recipe)?, active)?;
    let info = plan.summary();
    if n == "battlefx_plan" {
        return reply(info);
    }
    let dir = h.path(a, true, &[])?;
    queue::launch(h, n, &a["path"], json!({"plan":info}), move |h| {
        bundle::bake(h, dir, plan, recipe)
    })
}
struct Run<'a> {
    host: &'a Host,
    editor: Option<(&'a Gpu, &'a dyn Fn(usize, usize) -> bool)>,
}
impl Run<'_> {
    fn progress(&self, stage: &str, at: usize, n: usize, p: f64) -> Res<()> {
        let p = p.clamp(0., 1.);
        if let Some((_, tick)) = self.editor {
            if !tick((p * 1000.) as usize, 1000) {
                return Err("已取消导出".into());
            }
        } else {
            if !queue::active(self.host) {
                return Err("Cancelled".into());
            }
            queue::update(self.host, |j| {
                j["stage"] = json!(stage);
                j["step"] = json!(at);
                j["total"] = json!(n);
                j["progress"] = json!(p);
            });
        }
        Ok(())
    }
}

/// The export worker already owns its GPU. Reacquiring the preview pool
/// here would deadlock. No extra process, HTTP service or GPU is opened.
pub(crate) fn editor_bake(
    gpu: &Gpu,
    p: &Project,
    path: &Path,
    tick: &dyn Fn(usize, usize) -> bool,
) -> Res<(bool, String)> {
    let parent = path.parent().ok_or("请选择父目录")?;
    let leaf = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("输出目录无效")?;
    let h = Host::new(parent, false, None)?;
    let out = h.path(&json!({"path":leaf}), true, &[])?;
    let plan = source::plan(&h, Request::default(), p)?;
    let baked = bundle::generate(
        &Run {
            host: &h,
            editor: Some((gpu, tick)),
        },
        out,
        plan,
        json!({}),
    )?;
    let clipped = baked["sources"][0]["clipped_frames"].as_u64().unwrap_or(0) > 0;
    let warning = if baked["render_audit"]["degraded"] == true {
        "渲染发生降级，请查看 Bake.json".to_owned()
    } else {
        String::new()
    };
    Ok((clipped, warning))
}
