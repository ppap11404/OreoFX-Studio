// SPDX-License-Identifier: GPL-3.0-only
use super::*;
pub const PARAMS: [&str; crate::animation::NAMES.len()] = [
    "fire",
    "smoke",
    "shading.glow",
    "shading.sparks",
    "fx.trail",
    "fx.intensity",
    "fx.radius",
    "fx.width",
    "shading.breakup",
    "shading.billows",
    "detail",
    "light",
    "zoom",
    "yaw",
    "emission",
    "spread",
    "lift",
    "curl",
    "spikes",
    "wind",
    "shading.warmth",
    "shading.sun",
    "shading.shadow",
    "elevation",
    "offset",
    "fx.size",
    "fx.gravity",
    "fx.duration",
    "shading.ember",
    "flame",
    "shading.core",
    "ash",
    "decay",
    "fx.fan",
    "fx.gain.0",
    "fx.scale.0",
    "fx.gain.1",
    "fx.scale.1",
    "vortex",
    "variation",
    "scatter",
    "depth",
    "electric.power",
    "electric.ring",
    "electric.radial",
    "electric.shell",
    "electric.radius",
    "electric.height",
    "electric.shell_radius",
    "electric.width",
    "electric.roughness",
    "electric.branches",
    "electric.glow",
    "electric.speed",
    "electric.count",
    "electric.color",
    "electric.cloud",
    "electric.occlusion",
    "electric.scatter",
    "electric.white_flash",
    "electric.black_flash",
    "fx.vapor_lift",
    "orb.radius",
    "orb.height",
    "orb.spin",
    "orb.density",
    "orb.streak",
    "orb.core",
    "orb.breakup",
    "orb.power",
    "orb.rim",
    "orb.tint",
    "orb.hot",
    "pan",
    "fluid.fuel",
    "fluid.heat",
    "fluid.burn",
    "fluid.cool",
    "fluid.expansion",
    "fluid.eddy",
    "fluid.swirl",
    "fluid.radius",
    "fluid.center.0",
    "fluid.center.1",
    "fluid.center.2",
    "fluid.wind.0",
    "fluid.wind.1",
    "fluid.wind.2",
    "fluid.micro",
    "fluid.bounce",
    "fluid.penumbra",
    "fluid.oxygen",
    "fluid.transport",
    "fluid.cascade",
    "fluid.mixing",
    "fluid.scattering",
    "fluid.reconstruction",
];
pub const EXTRA: [&str; 21] = [
    "seed",
    "fx.wave",
    "fx.enabled.0",
    "fx.enabled.1",
    "fx.delay.0",
    "fx.delay.1",
    "shading.show_fire",
    "shading.show_smoke",
    "shading.show_sparks",
    "electric.enabled",
    "shading.mushroom",
    "shading.mist_tail",
    "fx.vapor",
    "orb.enabled",
    "fluid.jets_only",
    "fluid.advanced",
    "fluid.sparse",
    "fluid.refinement",
    "fluid.chemistry",
    "fluid.diffusion",
    "fluid.soot",
];
pub fn ptr(k: &str) -> String {
    format!("/{}", k.replace('.', "/"))
}
pub fn parameters(p: &Project) -> Value {
    let mut plain = p.clone();
    plain.scene = Default::default();
    plain.stack = Default::default();
    plain.stage = None;
    plain.simulation = None;
    plain.channels = None;
    plain.exchange = None;
    plain.environment = None;
    let now = json!(plain);
    let default = json!(Project::preset(p.preset));
    let bounds: [(f64, f64); PARAMS.len()] = [
        (0., 8.),
        (0., 10.),
        (0., 10.),
        (0., 10.),
        (0., 15.),
        (0., 10.),
        (0.04, 6.5),
        (0.05, 15.),
        (0., 10.),
        (0., 10.),
        (0., 9.),
        (0.04, 10.),
        (0.1, 10.),
        (-900., 900.),
        (0., 10.),
        (0.1, 7.),
        (0., 8.),
        (0., 10.),
        (0., 5.),
        (-5., 5.),
        (0.1, 8.),
        (-900., 900.),
        (0., 10.),
        (0., 450.),
        (-2.5, 2.5),
        (0.06, 15.),
        (0., 15.),
        (1., 180.),
        (0., 255.),
        (0., 255.),
        (0., 255.),
        (0., 255.),
        (0.1, 8.),
        (0.05, 6.),
        (0.01, 8.),
        (0.06, 6.),
        (0.01, 8.),
        (0.06, 6.),
        (0., 10.),
        (0., 5.),
        (0., 5.),
        (0., 5.),
        (0., 8.),
        (0., 3.),
        (0., 3.),
        (0., 3.),
        (0., 3.),
        (0., 2.),
        (0., 2.),
        (0.1, 6.),
        (0., 3.),
        (0., 3.),
        (0., 6.),
        (0., 5.),
        (1., 32.),
        (0., 255.),
        (0., 3.),
        (0., 4.),
        (0., 6.),
        (0., 1.),
        (0., 1.),
        (0., 2.),
        (0., 2.),
        (0., 2.),
        (-5., 5.),
        (0., 4.),
        (0., 4.),
        (0., 2.),
        (0., 3.),
        (0., 4.),
        (0., 255.),
        (0., 255.),
        (0., 255.),
        (-2.5, 2.5),
        (0., 6.),
        (0., 6.),
        (0., 6.),
        (0., 6.),
        (0., 6.),
        (0., 8.),
        (-8., 8.),
        (0.01, 3.),
        (-2., 2.),
        (-2., 2.),
        (-2., 2.),
        (-8., 8.),
        (-8., 8.),
        (-8., 8.),
        (0., 5.),
        (0., 5.),
        (0., 4.),
        (0., 5.),
        (0., 1.),
        (0., 2.),
        (0., 2.),
        (0., 2.),
        (0., 2.),
    ];
    let more: [&str; EXTRA.len()] = [
        "随机种子",
        "冲击波",
        "二次爆发",
        "三次爆发",
        "二次起始帧",
        "三次起始帧",
        "显示火焰",
        "显示烟雾",
        "显示粒子",
        "启用电流",
        "环形蘑菇云",
        "烟尾延长帧数",
        "白烟冲击波",
        "启用穹顶",
        "只用共享发射源",
        "高级流体求解",
        "跳过空区",
        "边缘局部细化",
        "分步燃烧",
        "温度扩散",
        "缺氧生烟",
    ];
    let mut map = json!({});
    for (i, k) in PARAMS.iter().chain(EXTRA.iter()).enumerate() {
        let path = ptr(k);
        let current = now.pointer(&path).unwrap();
        let range = match *k {
            "seed" => json!([0, 999999]),
            "fluid.refinement" | "fluid.chemistry" | "fluid.diffusion" | "fluid.soot" => {
                json!([0., 2.])
            }
            "shading.mist_tail" => json!([0, project::MAX_FRAMES - p.frames + p.shading.mist_tail]),
            "fx.delay.0" => json!([3, p.fx.delay[1] - 1]),
            "fx.delay.1" => json!([p.fx.delay[0] + 1, p.frames - 2]),
            _ => json!(bounds.get(i)),
        };
        let ty = if current.is_boolean() {
            "boolean"
        } else if current.is_array() {
            "rgb"
        } else if matches!(
            *k,
            "seed" | "shading.mist_tail" | "fx.duration" | "fx.delay.0" | "fx.delay.1"
        ) {
            "integer"
        } else {
            "number"
        };
        let name = crate::animation::NAMES
            .get(i)
            .copied()
            .unwrap_or_else(|| more[i - PARAMS.len()]);
        map[*k] = json!({"label":name,"type":ty,"range":range,"default":default.pointer(&path),"value":current,"curve":i<PARAMS.len(),"simulation":if i<PARAMS.len(){crate::animation::simulation(i)}else{matches!(*k,"seed"|"fx.enabled.0"|"fx.enabled.1"|"fx.delay.0"|"fx.delay.1"|"fluid.jets_only"|"fluid.advanced"|"fluid.chemistry"|"fluid.diffusion"|"fluid.soot")}});
    }
    map
}
fn schema(t: &str) -> Value {
    match t {
        "i" => json!({"type":"integer","minimum":0}),
        "n" => json!({"type":"number"}),
        "s" => json!({"type":"string","minLength":1}),
        "b" => json!({"type":"boolean"}),
        "obj" => json!({"type":"object"}),
        "teams" => json!({"type":"array","minItems":2,"maxItems":4,"items":schema("rgb")}),
        "objects" => json!({"type":"array","items":schema("obj"),"minItems":1,"maxItems":128}),
        "strings" => json!({"type":"array","items":schema("s"),"minItems":1,"maxItems":128}),
        "numbers" => json!({"type":"array","items":schema("n"),"minItems":1,"maxItems":128}),
        "handles" => json!({"type":"array","items":schema("n"),"minItems":4,"maxItems":4}),
        "rgb" => {
            json!({"type":"array","items":{"type":"integer","minimum":0,"maximum":255},"minItems":3,"maxItems":3})
        }
        "xyz" => json!({"type":"array","items":schema("n"),"minItems":3,"maxItems":3}),
        "frames" => json!({"type":"array","items":schema("i"),"minItems":1,"maxItems":32}),
        "keys" => {
            json!({"type":"array","maxItems":20480,"items":input("frame:i! percent:p! ease:ease handles:handles")})
        }
        "p" => json!({"type":"integer","minimum":0,"maximum":1000}),
        "ease" => json!({"type":"string","enum":["Smooth","Linear","Hold","Bezier"]}),
        "role" => json!({"type":"string","enum":["Solid","Emit","Both"]}),
        "dir" => json!({"type":"integer","enum":[8,16,32]}),
        "faces" => json!({"type":"integer","enum":[1,8,16,32]}),
        "grid" => json!({"type":"integer","enum":project::GRIDS}),
        "example" => json!({"type":"string","enum":crate::gallery::ITEMS.map(|e|e.id)}),
        "kind" => json!({"type":"string","enum":crate::layers::KINDS.map(|(k,_)|k)}),
        "template" => {
            json!({"type":"string","enum":["Stack","Energy","Flash","Dissolve","Stencil"]})
        }
        "indices" => json!({"type":"array","minItems":1,"maxItems":20480,"items":schema("i")}),
        "projects" => json!({"type":"array","minItems":1,"maxItems":64,"items":schema("s")}),
        "size" => json!({"type":"integer","enum":project::SIZES}),
        "curve" => json!({"type":"string","enum":&PARAMS[..]}),
        "fmt" => json!({"type":"string","enum":["apng","sequence"]}),
        _ => unreachable!(),
    }
}
fn input(fields: &str) -> Value {
    let mut props = json!({});
    let mut req = vec![];
    for x in fields.split_whitespace() {
        let (k, t) = x.split_once(':').unwrap();
        if t.ends_with('!') {
            req.push(k)
        }
        props[k] = schema(t.trim_end_matches('!'));
    }
    json!({"type":"object","properties":props,"required":req,"additionalProperties":false})
}
const TOOLS: &[(&str, bool, &str, &str)] = &[
    (
        "project_get",
        true,
        "Read current project, revision, named curves, mesh clips and playhead. compact=true returns key counts and layer summaries for large scenes.",
        "compact:b",
    ),
    (
        "preset_list",
        true,
        "List preset names with zero-based indexes and editable examples. Ten* projects include programmable systems, and may include GLBs, animations and fields. The gallery reports focus frames and layer ids.",
        "",
    ),
    (
        "project_create",
        false,
        "Start from a preset index (default 0) or use example from preset_list for a complete multi-layer setup. Undoable.",
        "preset:i example:example",
    ),
    (
        "project_open",
        false,
        "Open workspace JSON. Replaces current in-memory state with undo.",
        "path:s!",
    ),
    (
        "project_save",
        false,
        "Save a new self-contained JSON copy. Existing files are protected.",
        "path:s!",
    ),
    ("undo", false, "Undo one editor transaction.", ""),
    ("redo", false, "Redo one transaction.", ""),
    (
        "parameter_list",
        true,
        "Get parameter IDs, Chinese names, ranges, preset defaults and current values from an effect layer. Filter with names, prefix or changed=true to reduce context.",
        "layer:i names:strings prefix:s changed:b",
    ),
    (
        "parameter_set",
        false,
        "Apply a flat object of parameter IDs to values atomically. Use parameter_list first.",
        "values:obj! layer:i",
    ),
    (
        "curve_set",
        false,
        "Replace a track. Empty keys clear it. 100 percent is neutral.",
        "parameter:curve! keys:keys! layer:i",
    ),
    (
        "keyframe_set",
        false,
        "Add or change a key. Frame indexes start at zero. Default interpolation Smooth.",
        "parameter:curve! frame:i! percent:p! ease:ease handles:handles layer:i",
    ),
    (
        "keyframe_delete",
        false,
        "Remove one key.",
        "parameter:curve! frame:i! layer:i",
    ),
    (
        "timeline_set",
        false,
        "Set frame count 8..20480, inclusive playback interval, fps 1..300, size or playhead. Set apng_loop for infinite playback, loop_blend for seam overlap in frames. For programmed emitters use fps to change speed, frames with stretch=false to extend or trim.",
        "frames:i first:i last:i frame:i fps:i size:size stretch:b backwards:b loop_blend:i apng_loop:b",
    ),
    (
        "rotation_set",
        false,
        "Rotate effect in degrees with fixed world lighting. view is zero based.",
        "yaw:n faces:faces view:i reverse:b focus:n pitch:n",
    ),
    (
        "simulation_set",
        false,
        "Set final grid, draft_grid (0 follows final), wind-vortex axis or seed.",
        "grid:grid seed:i draft_grid:i axis:xyz",
    ),
    (
        "simulation_reset",
        false,
        "Discard simulation cache and recompute on demand.",
        "",
    ),
    (
        "mesh_import",
        false,
        "Load workspace OBJ, GLB with clips or baked Alembic ABC as the active mesh.",
        "path:s! role:role append:b",
    ),
    (
        "mesh_select",
        false,
        "Swap chosen slot with active slot 0. Re-read project_get after swapping. Import with append=true to keep earlier meshes (8 total).",
        "slot:i!",
    ),
    ("mesh_remove", false, "Remove active mesh.", ""),
    (
        "mesh_transform",
        false,
        "Set base pose or key a pose at frame. Rotation in degrees. Use remove to delete key.",
        "frame:i remove:b rotation:xyz offset:xyz scale:n power:n",
    ),
    (
        "mesh_set_role",
        false,
        "Set collider, emitter or both. replace suppresses built-in emission.",
        "role:role enabled:b fill:b replace:b",
    ),
    (
        "mesh_animation",
        false,
        "Set imported clip index, start frame, loop and speed 0..8.",
        "clip:i start:i looping:b speed:n",
    ),
    (
        "preview_frame",
        true,
        "Return one transparent PNG and bounds. Optional background RGB flattens only the preview. Width 64..1024 in multiples of 8. draft uses grid 128.",
        "frame:i width:i draft:b layer:i background:rgb",
    ),
    (
        "preview_sheet",
        true,
        "Return PNG contact sheet and metrics in frame order. Optional background RGB flattens only the preview. Up to 32 frames.",
        "frames:frames columns:i width:i draft:b layer:i background:rgb",
    ),
    (
        "preview_directions",
        true,
        "Inspect all directions side by side at one frame, keeping world light fixed.",
        "directions:dir frame:i columns:i width:i draft:b layer:i background:rgb",
    ),
    (
        "analyze_animation",
        true,
        "Scan inclusive interval. Report bounds, alpha, peak, clipping, empty frames and RA2 ground width.",
        "first:i last:i width:i draft:b layer:i",
    ),
    (
        "compare_reference",
        true,
        "Compare a frame with workspace PNG, GIF, JPEG or WebP (first frame). Returns reference and render.",
        "path:s! frame:i width:i draft:b",
    ),
    (
        "auto_fit",
        false,
        "Fit framing to target fraction of canvas (default 0.8) or reference silhouette. Verifies and commits best zoom.",
        "path:s frame:i width:i draft:b target:n",
    ),
    (
        "render_animation",
        false,
        "Start current view APNG file (.png) or PNG sequence (new directory). Poll render_status.",
        "path:s! format:fmt first:i last:i size:size layer:i",
    ),
    (
        "render_directions",
        false,
        "Render 8/16/32 directions to a new directory.",
        "path:s! directions:dir! format:fmt first:i last:i size:size layer:i",
    ),
    (
        "render_layers",
        false,
        "Export isolated fire, smoke, sparks and wave passes to a new directory. Disabled passes are transparent. Adds electric and orb passes when enabled.",
        "path:s! format:fmt first:i last:i size:size layer:i",
    ),
    (
        "render_shp",
        false,
        "Export current view to a new folder as FX.shp and 6-bit FX.pal. Defaults half size, transparency diffusion 30%. Optional 768-byte PAL.",
        "path:s! palette:s half:b diffusion:i first:i last:i size:size",
    ),
    (
        "render_status",
        true,
        "Get progress or result of latest export.",
        "job:i",
    ),
    (
        "render_cancel",
        false,
        "Cancel latest running export.",
        "job:i",
    ),
    (
        "workspace_list",
        true,
        "List supported assets and subfolders under a workspace directory. Files are workspace-relative. Page via start, count (1..500) and filter by query.",
        "directory:s start:i count:i query:s",
    ),
    (
        "session_info",
        true,
        "Read AI interface version, available workflows, progress, workspace policy and recent activity.",
        "",
    ),
];
type Entry = (&'static str, bool, &'static str, &'static str);

fn catalog() -> impl Iterator<Item = &'static Entry> {
    [
        TOOLS,
        super::reference_api::TOOLS,
        super::studio_api::TOOLS,
        super::history::TOOLS,
        super::library::TOOLS,
        super::candidates::TOOLS,
        super::motion::TOOLS,
        super::queue::TOOLS,
        super::creative::TOOLS,
        super::vision::TOOLS,
        super::cache_api::TOOLS,
        super::fitting::TOOLS,
        super::direction::TOOLS,
        super::delivery::TOOLS,
        super::game_test::TOOLS,
        super::workbench::TOOLS,
        super::fields10::TOOLS,
        super::v10::TOOLS,
        super::production::TOOLS,
        super::battlefx::TOOLS,
    ]
    .into_iter()
    .flatten()
}

fn arguments((name, ro, _, fields): &Entry) -> Value {
    let mut value = input(fields);
    if matches!(*name, "battlefx_plan" | "battlefx_bake") {
        super::battlefx::describe(&mut value);
    }
    if !ro
        && !matches!(
            *name,
            "render_cancel" | "experience_write" | "review_submit" | "render_resume"
        )
    {
        value["properties"]["if_revision"] = json!({"type":"string","minLength":1,
            "description":"Optional project revision from project_get. Reject stale edits before execution."});
    }
    value
}

pub(super) fn tool_count(ro: bool) -> usize {
    catalog().filter(|(_, r, _, _)| !ro || *r).count()
}
pub fn tools(ro: bool) -> Vec<Value> {
    catalog()
        .filter(|(_, r, _, _)| !ro || *r)
        .map(|entry| {
            let (n, r, d, _) = *entry;
            let mut schema=arguments(entry);
            let optional_output=r&&schema["properties"].get("out").is_some();
            if ro&&optional_output{schema["properties"].as_object_mut().unwrap().remove("out");}
            let read_only=r&&(!optional_output||ro);
            let destructive=matches!(n,"experience_write"|"cache_manage"|"render_cancel");
            json!({"name":n,"description":d,"inputSchema":schema,
            "annotations":{"readOnlyHint":read_only,"destructiveHint":destructive,"openWorldHint":false}})
        })
        .collect()
}

pub fn validate(n: &str, v: &Value, ro: bool) -> Res<()> {
    let entry = catalog().find(|x| x.0 == n).ok_or("Unknown tool")?;
    if ro && (!entry.1 || v.get("out").is_some()) {
        return Err("Read-only session".into());
    }
    check(v, &arguments(entry), n)
}
fn check(v: &Value, s: &Value, k: &str) -> Res<()> {
    let ok = match s["type"].as_str().unwrap() {
        "integer" => v
            .as_u64()
            .is_some_and(|u| u <= s["maximum"].as_u64().unwrap_or(u32::MAX as u64)),
        "number" => v.is_number(),
        "boolean" => v.is_boolean(),
        "string" => v.as_str().is_some_and(|x| !x.is_empty()),
        "object" => {
            let o = v.as_object().ok_or("Expected object")?;
            if let Some(m) = s["properties"].as_object() {
                for key in s["required"].as_array().unwrap() {
                    if !o.contains_key(key.as_str().unwrap()) {
                        return Err(format!("Missing {key}"));
                    }
                }
                for (key, x) in o {
                    check(
                        x,
                        m.get(key).ok_or_else(|| format!("Unknown field {key}"))?,
                        key,
                    )?;
                }
            }
            true
        }
        "array" => {
            let a = v.as_array().ok_or("Expected array")?;
            for x in a {
                check(x, &s["items"], k)?
            }
            (s["minItems"].as_u64().unwrap_or(0)..=s["maxItems"].as_u64().unwrap_or(20480))
                .contains(&(a.len() as u64))
        }
        _ => false,
    };
    if !ok || s["enum"].as_array().is_some_and(|e| !e.contains(v)) {
        Err(format!("Invalid {k}, expected {s}"))
    } else {
        Ok(())
    }
}
