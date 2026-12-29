// SPDX-License-Identifier: GPL-3.0-only
//! Editable recipes contain ordinary system data. Component exports mute
//! renderers and keep event producers alive, so a child's timing never shifts.
use super::*;
use std::collections::{BTreeMap, BTreeSet};
pub(in crate::control) const TEMPLATES: [&str; 9] = [
    "weapon", "twin", "armor", "naval", "collapse", "tesla", "chrono", "mushroom", "salvo",
];
fn recipe(family: &str) -> Res<(&'static str, usize, f32, f32)> {
    macro_rules! recipe {
        ($k:literal) => {
            include_str!(concat!("../../../examples/Ten/Recipes/", $k, ".json"))
        };
    }
    Ok(match family {
        "weapon" => (recipe!("Weapon"), 66, 1.04, -0.134),
        "twin" => (recipe!("Twin"), 42, 1.16, -0.078),
        "armor" => (recipe!("Armor"), 72, 0.97, -0.026),
        "naval" => (recipe!("Naval"), 74, 0.84, -0.105),
        "collapse" => (recipe!("Collapse"), 86, 0.65, -0.02),
        "tesla" => (recipe!("Tesla"), 56, 0.91, -0.015),
        "chrono" => (recipe!("Chrono"), 85, 0.94, -0.04),
        "mushroom" => (recipe!("Mushroom"), 96, 0.87, -0.05),
        "salvo" => (recipe!("Salvo"), 76, 1.02, 0.101),
        _ => return Err(format!("Unknown family. Select {TEMPLATES:?}")),
    })
}
#[derive(Debug, Clone, Copy, Default, serde::Deserialize, serde::Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Style {
    #[default]
    Classic,
    Furnace,
    Ion,
    Plasma,
}
impl Style {
    fn accents(self) -> Option<([u8; 3], [u8; 3], [u8; 3])> {
        match self {
            Style::Classic => None,
            Style::Furnace => Some(([136, 37, 9], [255, 99, 18], [255, 231, 160])),
            Style::Ion => Some(([20, 70, 129], [25, 193, 249], [201, 255, 255])),
            Style::Plasma => Some(([71, 21, 146], [167, 88, 255], [252, 202, 255])),
        }
    }
}
fn look(p: &mut Project, s: &mut System, a: &Value, energy: f32) -> Res<Value> {
    let style = field::<Style>(a, "style", Style::Classic)?;
    let color = field::<[u8; 3]>(a, "color", [255; 3])?;
    let speed = field::<f32>(a, "speed", 1.)?;
    if !(0.1..=10.).contains(&speed) {
        return Err("Expected speed 0.1..10".into());
    }
    // Keep launch, exhaust, contact, delayed feedback and terminal frame
    // perfectly registered. Playback speed is a clock, not extra impulse.
    p.fps = (30. * speed).round() as u16;
    let tint = color.map(|c| (c as f32 / 255.).powi(2));
    let pigment =
        |a: [u8; 3]| std::array::from_fn(|i| (a[i] as f32 * color[i] as f32 / 255.).round() as u8);
    if let Some((edge, middle, hot)) = style.accents() {
        p.shading.ember = edge;
        p.flame = middle;
        p.shading.core = hot;
        p.orb.rim = edge;
        p.orb.tint = middle;
        p.orb.hot = hot;
        p.electric.color = middle;
    }
    p.shading.ember = pigment(p.shading.ember);
    p.flame = pigment(p.flame);
    p.shading.core = pigment(p.shading.core);
    p.orb.rim = pigment(p.orb.rim);
    p.orb.tint = pigment(p.orb.tint);
    p.orb.hot = pigment(p.orb.hot);
    p.electric.color = pigment(p.electric.color);
    for e in &mut s.emitters {
        // Keep unlit bodywork, smoke and casings on their physical palette.
        if let Some((_, hot, core)) = style.accents() {
            let energy_source = e.renderers.iter().any(|r| {
                r.material.emission > 0.
                    || matches!(r.kind, fx_render::Kind::Beam | fx_render::Kind::Light)
            });
            if energy_source {
                let strength = e.color.iter().copied().take(3).fold(0f32, f32::max);
                let hue = if e.name.starts_with("flash") {
                    core
                } else {
                    hot
                };
                for (c, byte) in e.color.iter_mut().zip(hue) {
                    *c = strength * (byte as f32 / 255.).powi(2);
                }
                for r in &mut e.renderers {
                    // A fixed hot blackbody multiplier otherwise removes blue.
                    r.material.temperature = 0.;
                    if r.material.emission > 0. {
                        r.material.tint[..3].fill(1.);
                    }
                }
            }
        }
        for (c, t) in e.color.iter_mut().zip(tint) {
            *c = (*c * t * energy.sqrt()).min(64.)
        }
        e.speed *= energy.powf(0.24);
        e.size *= energy.powf(0.18);
    }
    Ok(
        json!({"style":style,"energy":energy,"color":color,"fps":p.fps,
        "requested_speed":speed,"actual_speed":p.fps as f32/30.,"seconds":p.frames as f32/p.fps as f32}),
    )
}
pub(super) fn create(a: &Value) -> Res<(Project, Value)> {
    let family = a["family"].as_str().ok_or("Missing family")?;
    let (program, frames, zoom, offset) = recipe(family)?;
    let seed = field::<u32>(a, "seed", 27146)?;
    if seed > 999999 {
        return Err("Expected seed 0..999999".into());
    }
    let mut p: Project = match family {
        "mushroom" => {
            serde_json::from_str(include_str!("../../../examples/Crown61.json")).map_err(err)?
        }
        "naval" => crate::liquid::project("splash", seed)?,
        "chrono" => Project::preset(6),
        _ => {
            let mut q = Project::default();
            q.stack.base.enabled = false;
            q
        }
    };
    let mut s: System = serde_json::from_str(program).map_err(err)?;
    let scale = field::<f32>(a, "scale", 1.)?;
    let energy = field::<f32>(a, "energy", 1.)?;
    if !(0.16..=4.).contains(&scale) || !(0.01..=8.).contains(&energy) {
        return Err("Expected scale 0.16..4, energy 0.01..8".into());
    }
    p.resize(frames);
    p.first = 0;
    p.last = frames - 1;
    p.fps = 30;
    p.size = field(a, "size", 512)?;
    p.grid = field(a, "grid", 192)?;
    p.scene.faces = 1;
    p.scene.view = 0;
    p.seed = seed;
    p.brief = format!("Oreo 10 / {family}");
    p.zoom = zoom * scale;
    p.offset = offset * scale;
    p.pan = 0.;
    p.curves[12] = Default::default();
    if family == "mushroom" {
        p.shading.mist_tail = 35;
        p.fluid.profile("cinematic")?;
        p.fluid.micro_roll = 1.2;
        p.fluid.grain = 1.14;
        p.fluid.scatter_passes = 3;
        p.fluid.front = 1.13;
        p.fluid.phase = 0.27;
        p.fluid.soot = 0.56;
        p.fluid.refinement = 1.11;
        p.emission = 0.68;
        p.smoke = 1.49;
        p.fire = 1.09;
        p.detail = 1.14;
        p.light = 1.18;
        p.shading.glow = 0.165;
        p.shading.shadow = 1.48;
        p.shading.billows = 1.67;
        p.shading.warmth = 1.06;
        p.shading.core = [255, 185, 99];
        p.ash = [112, 110, 107];
    }
    if family == "chrono" {
        p.orb.power = 0.69;
        p.orb.density = 0.63;
        p.orb.core = 0.72;
        p.orb.breakup = 0.95;
        p.orb.streak = 0.82;
        p.orb.tint = [70, 183, 226];
        p.orb.hot = [206, 255, 247];
        p.orb.rim = [27, 64, 180];
    }
    if family == "weapon" {
        p.yaw = 56.;
    }
    if family == "salvo" {
        p.yaw = -18.;
    }
    if family == "twin" {
        p.yaw = 112.;
    }
    if family == "armor" {
        p.yaw = 17.;
    }
    if family == "tesla" {
        p.yaw = -8.;
    }
    if family == "naval" {
        p.stack.base.enabled = false;
    }
    p.finish.fade_out = 6;
    // Default variants follow the project seed. A user-set nonzero system
    // seed remains an explicit lock for future camera and layer studies.
    s.seed = 0;
    let style = look(&mut p, &mut s, a, energy)?;
    p.simulation = Some(Arc::new(s));
    if family == "collapse" {
        crate::fracture::apply(
            &mut p,
            crate::fracture::Plan {
                seed,
                start: 6,
                name: "structure".into(),
                center: [0., -0.038, 0.],
                half: [0.214, 0.313, 0.207],
                impact: Some([-0.085, -0.12, 0.19]),
                parts: 43,
                power: 0.043 * energy.powf(0.24),
                strength: 0.68,
                gravity: 0.0034,
                lift: 0.021,
                intact: true,
                delay: 10,
                ..Default::default()
            },
            &mut || true,
        )?;
    }
    let s = graph(&p)?;
    let compiled = simulation::compile(s)?;
    if !p.valid() {
        return Err("Invalid template, duration or render settings".into());
    }
    let info = json!({"family":family,"look":style,"frames":frames,"seed":seed,"grid":p.grid,"size":p.size,
        "graph":summary(s),"compiled":compiled,"components":components(&p)?.keys().collect::<Vec<_>>(),"dry_run":a["dry_run"]==true});
    Ok((p, info))
}
fn groups(p: &Project) -> Res<BTreeMap<String, Vec<usize>>> {
    let mut map = BTreeMap::new();
    let s = graph(p)?;
    for (i, e) in s.emitters.iter().enumerate() {
        if !e.enabled
            || !e.visible
            || (!e.renderers.is_empty() && !e.renderers.iter().any(|r| r.enabled))
        {
            continue;
        }
        let name = e.name.split('_').next().unwrap_or_default();
        let name = if !name.is_empty()
            && name.len() < 64
            && name.bytes().all(|v| v.is_ascii_alphanumeric() || v == b'-')
            && !["all", "layers", "project", "manifest"].contains(&name)
        {
            name.to_string()
        } else {
            format!("emitter{i:02}")
        };
        map.entry(name).or_insert_with(Vec::new).push(i);
    }
    if p.stack.base.enabled || p.stack.layers.iter().any(|l| l.strip.enabled) {
        map.insert("layers".into(), vec![]);
    }
    Ok(map)
}
fn components(p: &Project) -> Res<BTreeMap<String, Vec<usize>>> {
    let s = graph(p)?;
    let mut map = groups(p)?;
    // Lights and warps are receiver-dependent. Grouped with visible geometry
    // they still affect it. Standalone they cannot write any coverage.
    map.retain(|name, indices| {
        name == "layers"
            || indices.iter().any(|&i| {
                let e = &s.emitters[i];
                e.renderers.is_empty()
                    || e.renderers.iter().any(|r| {
                        r.enabled
                            && !matches!(
                                r.kind,
                                fx_render::Kind::Light | fx_render::Kind::Distortion
                            )
                            && r.material.blend != fx_render::Blend::Erase
                    })
            })
    });
    Ok(map)
}
pub(super) fn inspect(p: &Project) -> Res<Value> {
    let parts = components(p)?;
    let sys = graph(p)?;
    let mut composite_only = groups(p)?;
    composite_only.retain(|k, _| !parts.contains_key(k));
    Ok(
        json!({"graph":summary(sys),"components":parts,"composite_only":composite_only,
        "composite_note":"Lights, erosion and distortion without coverage need an underlying scene. Use render_animation for the composite.","project_first":p.first,"project_last":p.last,
        "timing":"Source frames, zero-based. Muted emitters continue to deliver events. Group is emitter name prefix before underscore.",
        "dependencies":sys.emitters.iter().map(|e|json!({"name":e.name,"source":e.source,"event":e.on,"mount":e.marker,
            "modules":e.update.iter().chain(&e.spawn).chain(&e.after).chain(&e.event).chain(&e.death).chain(&e.collision).filter(|op|op.op=="call").map(|op|op.module.as_str()).collect::<BTreeSet<_>>() })).collect::<Vec<_>>()}),
    )
}
fn isolate(p: &Project, indices: &[usize], layers: bool) -> Project {
    let mut q = p.clone();
    if let Some(stage) = &mut q.stage {
        Arc::make_mut(stage).output = crate::bench::Output::Effects;
    }
    if layers {
        q.retain_obstacles();
        q.simulation = None;
    } else {
        q.stack.base.enabled = false;
        for layer in &mut q.stack.layers {
            layer.strip.enabled = false;
        }
        q.stack.graph.enabled = false;
        if let Some(s) = &mut q.simulation {
            for (i, e) in Arc::make_mut(s).emitters.iter_mut().enumerate() {
                if !indices.contains(&i) {
                    e.visible = false;
                }
            }
        }
    }
    q
}
pub(super) fn export(h: &Host, p: &Project, a: &Value) -> Res<Response> {
    let mut q = p.clone();
    q.select_output_range(int(a, "first", q.first), int(a, "last", q.last));
    q.size = field(a, "size", q.size)?;
    let faces = int(a, "directions", 1);
    if faces == 1 {
        q.yaw = (q.yaw + q.scene.angle()).rem_euclid(360.);
    }
    q.scene.faces = faces;
    q.scene.view = 0;
    if q.first >= q.last {
        return Err("Export at least two frames, first < last.".into());
    }
    if !q.valid() {
        return Err("Invalid export timeline".into());
    }
    let all = components(&q)?;
    let keys: Vec<String> = field(a, "components", all.keys().cloned().collect())?;
    if keys.is_empty()
        || keys.iter().collect::<BTreeSet<_>>().len() != keys.len()
        || keys.iter().any(|k| !all.contains_key(k))
    {
        return Err(format!("Expected unique components from {:?}", all.keys()));
    }
    let dest = h.path(a, true, &[])?;
    let fmt = if a["format"] == "sequence" {
        Format::Sequence
    } else {
        Format::Animation
    };
    let mut job = h.0.job.lock().unwrap();
    if job["state"] == "running" {
        return Err("Export already running".into());
    }
    let id = int(&job, "job", 0) + 1;
    let passes = keys.len();
    let count = q.last - q.first + 1;
    *job = json!({"task":"weapon_export","state":"running","path":a["path"],"progress":0.0,"job":id,"components":keys,"frames":count*passes*faces});
    h.0.cancel.store(false, Relaxed);
    let host = h.clone();
    std::thread::spawn(move || {
        let result=std::panic::catch_unwind(std::panic::AssertUnwindSafe(||->Res<Value>{
            fs::create_dir(&dest).map_err(err)?;
            let mut source=q.clone();
            if let Some((first,last))=source.finish_span.take(){(source.first,source.last)=(first,last);}
            storage::new_json(&dest.join("project.json"),&source)?;
            let mut guard=host.0.gpu.request()?;
            let mut clips=vec![];let mut clipped=false;let mut empty=vec![];
            for (k,name) in keys.iter().enumerate(){
                let pass=isolate(&q,&all[name],name=="layers");
                let path=if faces>1||fmt==Format::Sequence{format!("{k:02}_{name}")}else{format!("{k:02}_{name}.png")};
                let g=graphics::gpu(&host.0.gpu,&mut guard,&pass)?;
                let observation=output::audit::Observe::begin();
                let mut visible=0usize;let mut first_visible=None;let mut last_visible=None;
                let clip=output::render_with(g,&pass,&dest.join(&path),fmt,|i,n|{
                    let mut job=host.0.job.lock().unwrap();
                    job["progress"]=json!((k as f64+i as f64/n.max(1) as f64)/passes as f64);
                    job["current"]=json!(name);
                    !host.0.cancel.load(Relaxed)&&!host.0.closed.load(Relaxed)
                },&mut |project,frame,width,active|{
                    let bytes=g.frame_checked(project,frame,width,active)?;
                    if width>0 && bytes.chunks_exact(4).any(|pixel|pixel[3]!=0){
                        visible+=1;
                        first_visible=Some(first_visible.map_or(frame,|t:usize|t.min(frame)));
                        last_visible=Some(last_visible.map_or(frame,|t:usize|t.max(frame)));
                    }
                    Ok(bytes)
                })?;
                if visible==0{empty.push(name.clone());}
                clipped|=clip;
                clips.push(json!({"name":name,"path":path,"clipped":clip,"indices":all[name],
                    "render_audit":observation.report(),"visible_frames":visible,"first_visible":first_visible,"last_visible":last_visible,"empty":visible==0}));
            }
            let degraded=clips.iter().any(|c|c["render_audit"]["degraded"]==true);
            let result=json!({"schema":"oreo.weapon/1","degraded":degraded,"first":q.first,"last":q.last,"fps":q.fps,"size":q.size,"faces":faces,
                "components":clips,"empty_components":empty,"clipped":clipped,"source":"project.json"});
            storage::new_json(&dest.join("manifest.json"),&result)?;Ok(result)
        })).unwrap_or_else(|_|Err("Weapon export aborted".into()));
        let mut job = host.0.job.lock().unwrap();
        match result {
            Ok(report) => {
                job["state"] = json!("completed");
                job["progress"] = json!(1.0);
                job["result"] = report;
            }
            Err(err) => {
                job["state"] = json!(if host.0.cancel.load(Relaxed) {
                    "cancelled"
                } else {
                    "failed"
                });
                job["error"] = json!(err);
            }
        }
    });
    reply(job.clone())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_make_separate_clips_that_can_contribute_coverage() {
        let (p, _) = create(&json!({"family":"chrono"})).unwrap();
        let info = inspect(&p).unwrap();
        assert!(info["composite_only"]["rift"].is_array());
        assert!(info["components"].get("rift").is_none());
        assert!(info["components"].get("layers").is_some());
    }
    #[test]
    fn variants_retime_the_whole_timeline_and_preserve_launch_frames() {
        let (raw, _) = create(&json!({"family":"weapon"})).unwrap();
        let (blue, doc) = create(&json!({"family":"weapon","style":"ion","speed":1.5})).unwrap();
        assert_eq!(blue.fps, 45);
        assert_eq!(doc["look"]["actual_speed"], 1.5);
        let a = &raw.simulation.as_ref().unwrap().emitters;
        let b = &blue.simulation.as_ref().unwrap().emitters;
        assert!(
            a.iter()
                .zip(b)
                .all(|(x, y)| x.start == y.start && x.life == y.life && x.velocity == y.velocity)
        );
        assert!(
            b.iter()
                .any(|e| e.name.starts_with("flash") && e.color[2] > e.color[0])
        );
        for value in [
            json!({"style":"unknown"}),
            json!({"speed":0}),
            json!({"scale":0.05}),
        ] {
            let mut q = value;
            q["family"] = "weapon".into();
            assert!(create(&q).is_err())
        }
        for name in TEMPLATES {
            assert!(
                create(&json!({"family":name,"scale":0.16})).is_ok(),
                "{name}"
            );
        }
    }
    #[test]
    fn recipes_compile_and_roundtrip() {
        for family in TEMPLATES {
            let (p, _) =
                create(&json!({"family":family})).unwrap_or_else(|e| panic!("{family}: {e}"));
            let q: Project = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
            assert!(q.valid(), "{family}");
            assert!(
                q.simulation
                    .as_ref()
                    .is_some_and(|s| !s.emitters.is_empty())
            );
        }
    }
}
