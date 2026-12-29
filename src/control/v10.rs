// SPDX-License-Identifier: GPL-3.0-only
//! V10 program editing is an ordinary revision-guarded transaction. Media, custom
//! fields, and executable behavior are separate to keep small AI edits inspectable.
use super::*;
use crate::{
    colliders::World,
    fx_render::{self, Material, Renderer},
    simulation::{self, System},
};
use glam::Vec3;
mod sprite;
mod weapon;
use sprite::adaptive_finish;
pub(super) use weapon::TEMPLATES;
pub(super) const TOOLS: &[(&str, bool, &str, &str)] = &[
    (
        "simulation_graph_get",
        true,
        "Describe the programmable system (independent of graph_set image nodes). compact=true summarizes; emitter optionally selects one. vocabulary=true lists typed instructions, limits and renderer presets. Large fragments and textures are omitted by default.",
        "compact:b emitter:s vocabulary:b assets:b",
    ),
    (
        "module_compile",
        true,
        "Compile and type-check proposed system, or current graph + modules. No project change. Supports forward module references, expression checks, cost report and sample preview. Compile before simulation_graph_set.",
        "system:obj modules:obj sample:i",
    ),
    (
        "simulation_graph_set",
        false,
        "Replace the particle system in one transaction. system contains emitters, custom attributes, reusable modules, parameters, colliders and signals. clear=true detaches. particles_only=true hides ordinary layers. Use if_revision on live edits.",
        "system:obj clear:b particles_only:b dry_run:b",
    ),
    (
        "simulation_patch",
        false,
        "Edit one emitter by name via values object or remove=true. Top-level values if emitter is omitted. add=true to create. Merge recursively, arrays replace, null removes an optional property. Use if_revision and dry_run.",
        "emitter:s values:obj remove:b add:b dry_run:b",
    ),
    (
        "behavior_save",
        false,
        "Save the reusable typed module library and its variable declarations to a new workspace JSON file. Optional names selects module roots and their call dependencies.",
        "path:s! names:strings",
    ),
    (
        "module_load",
        false,
        "Import a typed module library from behavior_save, or a builtin behavior by preset (simulation_graph_get vocabulary=true lists behavior_presets). Existing different definitions require replace=true. Does not remove emitters.",
        "path:s preset:s replace:b dry_run:b",
    ),
    (
        "particle_inspect",
        true,
        "Inspect particle IDs, parents and typed per-particle attributes. Filter by ID or emitter and paginate.",
        "frame:i id:i emitter:s limit:i offset:i path:b",
    ),
    (
        "particle_trace",
        true,
        "Trace one stable particle by ID through its lifetime including velocity, events and custom attributes.",
        "id:i! frame:i first:i last:i step:i emitter:s path:b limit:i offset:i",
    ),
    (
        "event_trace",
        true,
        "Inspect event payloads, positions, normals, velocity, energy, material and parent IDs across an interval.",
        "frame:i first:i last:i step:i event:s emitter:s id:i limit:i offset:i",
    ),
    (
        "performance_profile",
        true,
        "Profile simulation steps, CPU and GPU cost, counters, budgets and checkpoints for a frame interval.",
        "frame:i first:i last:i step:i limit:i offset:i",
    ),
    (
        "simulation_validate",
        true,
        "Scan simulation for non-finite states, speed anomalies and exhausted budgets. Returns validation report, not aesthetic approval.",
        "frame:i first:i last:i step:i limit:i offset:i",
    ),
    (
        "simulation_compare",
        true,
        "Compare two simulation graphs using the same scene. other is a second system object. Report stable-ID differences.",
        "other:obj! frame:i first:i last:i step:i tolerance:n limit:i offset:i",
    ),
    (
        "material_set",
        false,
        "Edit renderer by emitter + index. create with add=true and kind=sprite|mesh|ribbon|beam|volume|decal|light|distortion. material edits shader, values edits renderer. texture, normal_map and mask import local PNG/APNG/GIF. remove=true deletes.",
        "emitter:s! index:i kind:s add:b remove:b preset:s material:obj values:obj texture:s mask:s normal_map:s dry_run:b",
    ),
    (
        "render_passes",
        true,
        "Render one programmable FX pass at final frame coordinates. pass=particles, alpha, depth, normals, emission, velocity or id. For actor/model passes use scene_pass. Use preview_frame for full composite.",
        "pass:s frame:i width:i",
    ),
    (
        "collision_probe",
        true,
        "Sample signed distance and surface normal for a world point. With to, sweep radius through moving colliders and return first hit, material, surface velocity and time within step.",
        "frame:i point:xyz! to:xyz radius:n",
    ),
    (
        "fracture_mesh",
        false,
        "Voronoi cut an imported mesh slot or box, release fragments according to contact area and impact distance. options={slot?,frame,start,parts,seed,impact,material:metal|glass|concrete,name,delay,power,gravity,lift,strength,secondary,smoke,intact}. Leaves editable renderers and event emitters.",
        "options:obj dry_run:b",
    ),
    (
        "sprite_optimize",
        false,
        "Tune sprites and finish for final game width without retiming. audit=true compares original and tuned frames (up to 12) at game size, including optional indexed SHP with diffusion 0..100 (default 30) and custom PAL. preview=true returns a side-by-side sheet. dry_run to inspect before commit.",
        "pixels:i! indexed:b strength:n audit:b frames:frames diffusion:i palette:s preview:b dry_run:b",
    ),
    (
        "weapon_create",
        false,
        "Create an editable weapon/effect timeline. family=twin,armor,naval,collapse,tesla,chrono,mushroom,salvo,weapon. Scale 0.16..4, energy 0.01..8, synchronized playback speed 0.1..10, style classic/furnace/ion/plasma, color RGB tint. Use seed for deterministic variants.",
        "family:s! seed:i size:size grid:grid energy:n scale:n speed:n style:s color:rgb dry_run:b",
    ),
    (
        "weapon_inspect",
        true,
        "List independently exportable weapon passes, timing, emitters and module dependencies in this project.",
        "",
    ),
    (
        "weapon_export",
        false,
        "Export separate weapon parts with the original synchronized timeline, plus an editable project and manifest. New directory. Poll render_status to completion.",
        "path:s! components:strings size:size directions:faces first:i last:i format:fmt",
    ),
];

pub(super) fn summary(s: &System) -> Value {
    json!({"seed":s.seed,"backend":s.backend,"max_particles":s.max_particles,"max_events":s.max_events,
    "curves":s.curves.keys().collect::<Vec<_>>(),"parameters":s.parameters.keys().collect::<Vec<_>>(),
    "attributes":s.attributes.keys().collect::<Vec<_>>(),"modules":s.modules.keys().collect::<Vec<_>>(),
    "colliders":s.colliders.len(),"signals":s.signals.len(),"emitters":s.emitters.iter().map(|e|
        json!({"name":e.name,"enabled":e.enabled,"visible":e.visible,"start":e.start,"end":e.end,"count":e.count,"duration":e.duration,
        "life":e.life,"source":e.source,"on":e.on,"marker":e.marker,"renderers":e.renderers.iter().map(|r|r.kind).collect::<Vec<_>>()})).collect::<Vec<_>>()})
}
pub(super) fn describe(s: &System, a: &Value) -> Res<Value> {
    if a["compact"] == true && a.get("emitter").is_none() {
        return Ok(summary(s));
    }
    let mut view = s.clone();
    if let Some(name) = a["emitter"].as_str() {
        view.emitters.retain(|e| e.name == name);
        if view.emitters.is_empty() {
            return Err(format!("No emitter {name}"));
        }
    }
    let mut assets = vec![];
    if a["assets"] != true {
        for e in &mut view.emitters {
            for (i, r) in e.renderers.iter_mut().enumerate() {
                let m = &mut r.material;
                for (name, t) in [
                    ("texture", m.texture.take()),
                    ("mask", m.mask.take()),
                    ("normal_map", m.normal_map.take()),
                ] {
                    if let Some(t) = t {
                        assets.push(json!({"emitter":e.name,"index":i,"map":name,"file":t.name,"width":t.width,"height":t.height,"frames":t.len()}))
                    }
                }
                if let Some(f) = r.fragments.take() {
                    assets.push(json!({"emitter":e.name,"index":i,"parts":f.len()}))
                }
            }
        }
    }
    Ok(
        json!({"system":view,"omitted_assets":assets,"use_patch_to_preserve_assets":!assets.is_empty()}),
    )
}

fn merge(value: &mut Value, patch: &Value) {
    if let (Some(o), Some(m)) = (value.as_object_mut(), patch.as_object()) {
        for (k, v) in m {
            if v.is_null() {
                o.remove(k);
            } else {
                merge(o.entry(k.clone()).or_insert(Value::Null), v)
            }
        }
    } else {
        *value = patch.clone();
    }
}
fn merged<T: serde::Serialize + serde::de::DeserializeOwned>(obj: &T, update: &Value) -> Res<T> {
    let mut raw = serde_json::to_value(obj).map_err(err)?;
    merge(&mut raw, update);
    serde_json::from_value(raw).map_err(err)
}
fn graph(p: &Project) -> Res<&System> {
    p.simulation
        .as_deref()
        .ok_or("No programmable particle system. Use simulation_graph_set or weapon_create.".into())
}
fn frame(p: &Project, a: &Value, f: usize) -> Res<usize> {
    let t = int(a, "frame", f);
    if t >= p.frames {
        Err("Frame outside project".into())
    } else {
        Ok(t)
    }
}
fn commit(p: &mut Project, s: System, a: &Value) -> Res<Response> {
    s.check_bindings(p)?;
    let compiled = simulation::compile(&s)?;
    let response = json!({"dry_run":a["dry_run"]==true,"compiled":compiled,"graph":summary(&s)});
    p.simulation = Some(Arc::new(s));
    if field(a, "particles_only", false)? {
        p.stack.base.enabled = false;
        for l in &mut p.stack.layers {
            l.strip.enabled = false
        }
        p.stack.graph.enabled = false;
    }
    reply(response)
}
const MAT_PRESETS: [&str; 10] = [
    "steel", "brass", "glass", "ember", "smoke", "energy", "plasma", "ripple", "dissolve", "scorch",
];
fn material_preset(name: &str) -> Res<Material> {
    read(&match name {
        "steel" => {
            json!({"illuminate":1,"roughness":0.28,"metal":0.85,"rim":0.12,"tint":[0.41,0.49,0.57,1]})
        }
        "brass" => {
            json!({"illuminate":1,"roughness":0.27,"metal":0.72,"rim":0.18,"tint":[0.82,0.43,0.14,1]})
        }
        "glass" => {
            json!({"illuminate":0.7,"roughness":0.12,"rim":4.4,"distortion":0.14,"tint":[0.51,0.82,1,0.58],"blend":"refract"})
        }
        "ember" => json!({"emission":2,"temperature":1950,"glow":0.82,"blend":"add"}),
        "smoke" => {
            json!({"illuminate":1,"turbulence":1.25,"frequency":2.65,"flow":[0.01,-0.027,0.012],"tint":[0.27,0.23,0.19,0.78]})
        }
        "energy" => json!({"emission":1.4,"blend":"screen","rim":1.7,"fresnel":2.4,"glow":1.35}),
        "plasma" => {
            json!({"emission":1.5,"blend":"add","glow":0.82,"turbulence":1.14,"tint":[0.11,0.47,1,1]})
        }
        "ripple" => {
            json!({"distortion":0.076,"blend":"refract","rim":0.95,"softness":0.34,"tint":[0.74,0.89,1,0.4]})
        }
        "dissolve" => {
            json!({"dissolve":0.42,"turbulence":0.93,"frequency":3.9,"edge":0.093,"emission":0.62})
        }
        "scorch" => {
            json!({"blend":"multiply","tint":[0.1,0.055,0.03,0.8],"turbulence":1.77,"frequency":3.2})
        }
        _ => return Err(format!("Unknown preset {name}: {MAT_PRESETS:?}")),
    })
}
fn material(h: &Host, a: &Value, s: &mut System) -> Res<()> {
    let e = s
        .emitters
        .iter_mut()
        .find(|e| a["emitter"] == e.name)
        .ok_or("Unknown emitter")?;
    let i = int(
        a,
        "index",
        if a["add"] == true {
            e.renderers.len()
        } else {
            0
        },
    );
    if a["remove"] == true {
        if a["add"] == true
            || [
                "kind",
                "material",
                "values",
                "mask",
                "texture",
                "preset",
                "normal_map",
            ]
            .iter()
            .any(|k| a.get(k).is_some())
        {
            return Err("Conflicting renderer edits. Remove separately.".into());
        }
        if i >= e.renderers.len() {
            return Err("Unknown renderer".into());
        }
        e.renderers.remove(i);
        if e.renderers.is_empty() {
            e.visible = false;
        }
        return Ok(());
    }
    if a["add"] == true || (e.renderers.is_empty() && i == 0) {
        if i > e.renderers.len() {
            return Err("Index beyond renderer list".into());
        }
        if e.renderers.is_empty() {
            e.visible = true;
        }
        e.renderers.insert(i, Renderer::default());
    }
    let r = e.renderers.get_mut(i).ok_or("Invalid renderer index")?;
    if let Some(k) = a.get("kind") {
        r.kind = read(k)?
    }
    if let Some(k) = a["preset"].as_str() {
        r.material = material_preset(k)?
    }
    if let Some(v) = a.get("values") {
        *r = merged(r, v)?
    }
    if let Some(v) = a.get("material") {
        r.material = merged(&r.material, v)?
    }
    let m = &mut r.material;
    for (key, t) in [
        ("texture", &mut m.texture),
        ("normal_map", &mut m.normal_map),
        ("mask", &mut m.mask),
    ] {
        if let Some(name) = a[key].as_str() {
            if name.is_empty() {
                *t = None;
                continue;
            }
            let path = h.path(&json!({"path":name}), false, &["png", "apng", "gif"])?;
            *t = Some(crate::particles::load_texture(&[path])?);
        }
    }
    Ok(())
}
fn library(s: &System, names: Option<&Value>) -> Res<Value> {
    let mut modules = s.modules.clone();
    if let Some(names) = names {
        let mut stack: Vec<String> = read(names)?;
        let mut keep = std::collections::BTreeSet::new();
        while let Some(k) = stack.pop() {
            if !keep.insert(k.clone()) {
                continue;
            }
            let ops = s.modules.get(&k).ok_or_else(|| format!("No module {k}"))?;
            stack.extend(
                ops.iter()
                    .filter(|o| o.op == "call")
                    .map(|o| o.module.clone()),
            );
        }
        modules.retain(|k, _| keep.contains(k));
    }
    if modules.is_empty() {
        return Err("No reusable behavior modules".into());
    }
    Ok(
        json!({"schema":"oreo.behaviors/1","modules":modules,"attributes":s.attributes,"parameters":s.parameters,"curves":s.curves}),
    )
}
macro_rules! embedded_behaviors {
    ($($name:literal),+ $(,)?) => {
        const LIBRARY:&[(&str,&str)]=&[$(($name,include_str!(concat!("../../examples/Ten/Behaviors/",$name,".json")))),+];
    };
}
embedded_behaviors!(
    "magnetic_capture",
    "burning_debris",
    "evaporating_drops",
    "molten_metal",
    "ground_shock",
    "surface_current",
    "smoke_discharge",
    "region_trigger",
    "thermal_trigger",
    "water_crossing"
);
fn presets() -> Vec<&'static str> {
    ["spin", "cooling", "embers"]
        .into_iter()
        .chain(LIBRARY.iter().map(|pair| pair.0))
        .collect()
}
fn builtin_behavior(k: &str) -> Res<Value> {
    Ok(match k {
        "cooling" => {
            json!({"schema":"oreo.behaviors/1","attributes":{"heat":2100},"modules":{"cooling":[{"op":"mul","target":"heat","value":0.95},{"op":"set","target":"color.a","value":"1-t*t"}]}})
        }
        "embers" => {
            json!({"schema":"oreo.behaviors/1","modules":{"embers":[{"op":"emit","event":"ember","when":"t < 0.7 && rand(frame+42) < 0.12"}]}})
        }
        "spin" => {
            json!({"schema":"oreo.behaviors/1","modules":{"spin":[{"op":"set","target":"spin","value":"vec3(rand(-0.25,0.25),rand(-0.41,0.41),rand(-0.17,0.17))"}]}})
        }
        _ => serde_json::from_str(
            LIBRARY
                .iter()
                .find(|pair| pair.0 == k)
                .ok_or_else(|| format!("Expected one of {:?}", presets()))?
                .1,
        )
        .map_err(err)?,
    })
}
fn import_behavior(s: &mut System, data: Value, replace: bool) -> Res<()> {
    if data["schema"] != "oreo.behaviors/1" {
        return Err("Unknown behavior library schema".into());
    }
    // Compare typed declarations, so omitted defaults cannot cause a conflict
    // on the second import. Never copy or round-trip embedded geometry here.
    if !data["modules"].is_object() {
        return Err("Expected a module library".into());
    }
    macro_rules! load {
        ($key:ident) => {
            if let Some(entries) = data.get(stringify!($key)) {
                let map = entries.as_object().ok_or("Expected object")?;
                for (name, v) in map {
                    let value = read(v)?;
                    if !replace && s.$key.get(name).is_some_and(|old| old != &value) {
                        return Err(format!("Conflict {}.{name}", stringify!($key)));
                    }
                    s.$key.insert(name.clone(), value);
                }
            }
        };
    }
    load!(attributes);
    load!(parameters);
    load!(curves);
    load!(modules);
    Ok(())
}
fn load_behavior(h: &Host, s: &mut System, a: &Value) -> Res<()> {
    if a.get("path").is_some() == a.get("preset").is_some() {
        return Err("Choose one path or preset".into());
    }
    let data: Value = if let Some(k) = a["preset"].as_str() {
        builtin_behavior(k)?
    } else {
        storage::load(&h.path(a, false, &["json"])?, 4 << 20)?
    };
    import_behavior(s, data, a["replace"] == true)
}

pub(super) fn dispatch(h: &Host, n: &str, a: &Value, v: &mut View) -> Res<Response> {
    let p = &mut v.p;
    let active = &mut || !h.0.closed.load(Relaxed);
    let t = frame(p, a, v.frame)?;
    match n {
        "simulation_graph_get" => {
            let mut info = if let Some(s) = p.simulation.as_ref() {
                describe(s, a)?
            } else {
                json!({"system":null})
            };
            if a["vocabulary"] == true {
                info["vocabulary"] = simulation::vocabulary();
                info["materials"] = json!(MAT_PRESETS);
                info["renderer_defaults"] = json!(Renderer::default());
                info["collider_defaults"] = json!(crate::colliders::Collider::default());
                info["default_centers"] =
                    json!({"plane":[0,-0.385,0],"water":[0,-0.36,0],"other":[0,0,0]});
                info["behavior_presets"] = json!(presets());
                info["weapon_templates"] = json!(weapon::TEMPLATES);
            }
            reply(info)
        }
        "simulation_graph_set" | "module_compile" => {
            if n == "simulation_graph_set" && a["clear"] == true {
                if a.get("system").is_some() {
                    return Err("Cannot clear and set a graph at once".into());
                }
                p.simulation = None;
                return reply(json!({"cleared":true}));
            }
            let mut s = match a.get("system") {
                Some(val) => read::<System>(val)?,
                None if n == "module_compile" => {
                    p.simulation.as_deref().cloned().unwrap_or_default()
                }
                None => return Err("Missing system".into()),
            };
            if let Some(m) = a.get("modules") {
                s.modules.extend(read::<
                    std::collections::BTreeMap<String, Vec<simulation::Op>>,
                >(m)?)
            }
            if n == "module_compile" {
                s.check_bindings(p)?;
                let mut result = simulation::compile(&s)?;
                if a.get("sample").is_some() {
                    let frame = int(a, "sample", 0);
                    if frame >= p.frames {
                        return Err("Sample outside project".into());
                    }
                    let mut q = p.clone();
                    q.simulation = Some(Arc::new(s));
                    let snap = simulation::snapshot_active(&q, frame, active)?;
                    result["sample"] =
                        json!({"frame":frame,"profile":snap.profile,"live":snap.particles.len()});
                }
                reply(result)
            } else {
                commit(p, s, a)
            }
        }
        "simulation_patch" => {
            let mut s = graph(p)?.clone();
            if let Some(name) = a["emitter"].as_str() {
                let index = s.emitters.iter().position(|e| e.name == name);
                if a["remove"] == true {
                    if a.get("values").is_some() || a["add"] == true {
                        return Err("Conflicting emitter edit".into());
                    }
                    s.emitters.remove(index.ok_or("Missing emitter")?);
                } else {
                    let values = a.get("values").ok_or("Missing values")?;
                    if a["add"] == true {
                        if index.is_some() {
                            return Err("Emitter already exists".into());
                        }
                        let mut e: simulation::Emitter = read(values)?;
                        e.name = name.into();
                        s.emitters.push(e)
                    } else {
                        let e = &mut s.emitters
                            [index.ok_or("Unknown emitter. Use add=true to create.")?];
                        *e = merged(e, values)?;
                    }
                }
            } else {
                if a["add"] == true || a["remove"] == true {
                    return Err("Expected emitter name".into());
                }
                s = merged(&s, a.get("values").ok_or("Missing values")?)?;
            }
            commit(p, s, a)
        }
        "module_load" | "material_set" => {
            let mut s = p.simulation.as_deref().cloned().unwrap_or_default();
            if n == "module_load" {
                load_behavior(h, &mut s, a)?
            } else {
                material(h, a, &mut s)?
            }
            commit(p, s, a)
        }
        "behavior_save" => {
            let obj = library(graph(p)?, a.get("names"))?;
            let path = h.path(a, true, &["json"])?;
            let bytes = storage::new_json(&path, &obj)?;
            reply(
                json!({"path":a["path"],"bytes":bytes,"names":obj["modules"].as_object().unwrap().keys().collect::<Vec<_>>()}),
            )
        }
        "collision_probe" => {
            let point = Vec3::from(read::<[f32; 3]>(&a["point"])?);
            let world = World::build(p, t)?;
            let at = world.nearest(point);
            let (d, n) = at
                .map(|s| (s.distance, s.normal))
                .unwrap_or((f32::MAX, Vec3::ZERO));
            let mut report = json!({"frame":t,"distance":if d==f32::MAX{None}else{Some(d)},"normal":n.to_array()});
            if let Some(surface) = at {
                report["collider"] = json!(surface.collider);
                report["material"] = json!(surface.material);
                report["water"] = json!(surface.water);
                report["velocity"] = json!(surface.velocity.to_array());
            }
            if let Some(v) = a.get("to") {
                let radius = field::<f32>(a, "radius", 0.)?;
                if !(0.0..=32.).contains(&radius) {
                    return Err("Expected radius 0..32".into());
                }
                let end = Vec3::from(read::<[f32; 3]>(v)?);
                report["hit"]=world.sweep(point,end,radius).map(|h|json!({"position":h.position.to_array(),"normal":h.normal.to_array(),
                    "velocity":h.velocity.to_array(),"t":h.t,"material":h.material,"water":h.water,"collider":h.collider})).unwrap_or(Value::Null);
            }
            reply(report)
        }
        "fracture_mesh" => reply(crate::fracture::apply(
            p,
            field(a, "options", crate::fracture::Plan::default())?,
            active,
        )?),
        "sprite_optimize" => adaptive_finish(h, p, a),
        "weapon_create" => {
            let (project, info) = weapon::create(a)?;
            v.frame = project.first;
            v.p = project;
            reply(info)
        }
        "weapon_inspect" => reply(weapon::inspect(p)?),
        "weapon_export" => weapon::export(h, p, a),
        "render_passes" => {
            let n = field::<u32>(a, "width", p.size)?;
            if !(32..=1024).contains(&n) {
                return Err("Expected width 32..1024".into());
            }
            let pass = a["pass"].as_str().unwrap_or("particles");
            let pixels = fx_render::render_pass(p, t, n, pass, active)?;
            let image = image::RgbaImage::from_raw(n, n, pixels).ok_or("Invalid pass size")?;
            Ok((
                json!({"pass":pass,"frame":t,"width":n,"source":"programmable_particles"}),
                graphics::png(image)?,
            ))
        }
        "particle_inspect" if a.get("frame").is_none() => {
            let mut q = a.clone();
            q["frame"] = json!(t);
            reply(simulation::query(p, n, &q, active)?)
        }
        _ => reply(simulation::query(p, n, a, active)?),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn onboard_behaviors_are_compatible_typed_and_idempotent() {
        let mut s = System::default();
        for k in presets() {
            let data = builtin_behavior(k).unwrap();
            assert!(data["modules"][k].is_array());
            import_behavior(&mut s, data.clone(), false).unwrap();
            let checkpoint = s.clone();
            import_behavior(&mut s, data, false).unwrap();
            assert_eq!(s, checkpoint);
        }
        simulation::compile(&s).unwrap();
        assert!(builtin_behavior("bad").is_err());
        let module = library(&s, Some(&json!(["ground_shock"]))).unwrap();
        assert!(module["modules"]["ground_shock_seed"].is_array());
    }
}
