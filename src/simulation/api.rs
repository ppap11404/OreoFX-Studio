// SPDX-License-Identifier: GPL-3.0-only
//! Read-only AI and batch diagnostics. Return finite values and explicit
//! limits; never serialize a complete world merely to inspect one particle.
use super::*;
use compiler::Program;

pub(super) fn serialize_attrs<S: serde::Serializer>(p: &Payload, s: S) -> Result<S::Ok, S::Error> {
    p.schema.to_json(&p.data).serialize(s)
}
pub fn vocabulary() -> Value {
    json!({
        "version":1,
        "coordinates":"World positions, +Y up, world units per frame, radians for angle/spin. Shape spread in degrees. World RGBA is linear.",
        "system":System::default(),"emitter":Emitter::default(),
        "stages":["system_spawn","system_update","emitter_spawn","emitter_update","event","spawn","update","collision","after","death"],
        "ordering":"Update and integrate existing particles, resolve contacts, run after, birth scheduled particles, dispatch same-frame events breadth first. Children update next frame.",
        "backend":["cpu","auto","gpu"],
        "gpu":"Strict gpu runs update bytecode, forces, integration and peer spatial hash. Sorted impulse resolution and scene contacts run on CPU. Auto independently selects update and broad phase. Device failure in auto replays from frame 0 on CPU.",
        "auto_gpu":{"live_per_emitter":kernel::AUTO_LIVE,"update_instructions":kernel::AUTO_CODE,"peer_live":kernel::AUTO_PEERS},
        "shapes":["point","sphere","surface","hemisphere","ring","cone","box","mesh"],
        "attributes":{"types":["float","int","bool","vec2","vec3","vec4"],"example":{"temperature":850,"charge":{"type":"int","default":3},"wet":false,"wind":[0,0.01,0]}},
        "variables":{
            "write":["position","velocity","life","color","angle","size","spin","energy","<attribute>"],
            "read":["id","index","parent","frame","seed","age","t","speed","normal","hits","event_velocity","distance","hit_speed","material","water","depth","pi","tau"],
            "context":["system.<parameter>","emitter.<variable>","emitter.position","emitter.velocity","emitter.rate","curve.<name>","fps","seconds"],
            "components":"xyzw, rgba. Reads can reorder. Writes must be contiguous."
        },
        "ops":{
            "set/add/mul/min/max":{"target":"variable or component","value":"literal, vector of expressions, or expression"},
            "force":{"value":"velocity increment"},"sample":{"channel":"field name","target":"numeric variable"},
            "call":{"module":"name"},"emit":{"event":"custom event"},"kill":{},
            "when":"Optional scalar/boolean condition on any operation"
        },
        "functions":"vec2 vec3 vec4 abs sqrt floor ceil round fract exp log sign sin cos saturate length normalize noise rand pow min max step atan2 dot cross clamp mix smoothstep if select",
        "events":["birth","collision","water","peer","death","<custom>"],
        "curves":{"pulse":{"clock":"life","keys":[{"frame":0,"percent":100,"ease":"Smooth"},{"frame":100,"percent":0,"ease":"Linear"}]}},
        "limits":{"emitters":96,"attributes":32,"parameters":16,"variables":16,"channels":12,"curves":16,"keys":8192,
            "modules":128,"call_depth":8,"ops_per_stage":256,"bytecode_per_stage":512,
            "trail":128,"signals":8192,"particles":262144,"events_per_frame":32768,"depth":12,
            "scene_impacts_per_particle":contacts::MAX_IMPACTS,"peer_candidates":contacts::MAX_PAIRS,
            "peer_hits":262144,"validation_scene_samples":2048},
        "example":{"attributes":{"heat":800},"modules":{"cool":[{"op":"set","target":"heat","value":"max(0,heat-25)"}]},
            "emitters":[{"name":"debris","count":8,"life":40,"position":[0,-0.3,0],"spread":50,
                "speed":0.045,"gravity":[0,-0.003,0],"collide":true,
                "update":[{"op":"call","module":"cool"},{"op":"set","target":"color.a","value":"1-t"}],
                "renderers":[{"kind":"sprite"}]},
                {"name":"sparks","count":3,"source":"debris","on":"collision","speed":0.02,"spread":50,
                "align_normal":true,"life":8,"trail":3,"renderers":[{"kind":"ribbon"}]}],
            "colliders":[{"shape":"plane"}]}
    })
}
fn number(a: &Value, name: &str, default: usize) -> Res<usize> {
    a.get(name).map_or(Ok(default), |v| {
        v.as_u64()
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| format!("Expected nonnegative integer {name}"))
    })
}
fn string<'a>(a: &'a Value, name: &str) -> Res<Option<&'a str>> {
    a.get(name)
        .map(|v| v.as_str().ok_or_else(|| format!("Expected string {name}")))
        .transpose()
}
fn item(q: &Particle, sys: &System, path: bool) -> Value {
    let mut v = json!({
        "id":q.id,"emitter":sys.emitters[q.emitter].name,"index":q.index,"parent":q.parent,
        "depth":q.depth,"age":q.age,"life":q.life,"t":q.value("t").x,
        "position":q.pos.to_array(),"velocity":q.vel.to_array(),"speed":q.vel.length(),
        "angle":q.angle.to_array(),"spin":q.spin.to_array(),"size":q.size,"color":q.color.to_array(),
        "material":q.material,"hits":q.hits,"normal":q.normal.to_array(),
        "event_velocity":q.event_velocity.to_array(),"hit_speed":q.hit_speed,"water":q.water,
        "energy":q.energy,"distance":q.distance,"attributes":q.custom.to_json(&q.attrs),
    });
    if path {
        v["path"] = json!(q.path.iter().map(|v| v.to_array()).collect::<Vec<_>>());
    }
    v
}

#[derive(Default, Serialize)]
struct Comparison {
    matched: usize,
    only_a: usize,
    only_b: usize,
    different_identity: usize,
    max_position_error: f32,
    max_velocity_error: f32,
    max_color_error: f32,
    max_scalar_error: f32,
    max_attribute_error: f32,
    max_event_error: f32,
    position_rms: f64,
    different_events: usize,
}
impl Comparison {
    fn compare(a: &Snapshot, b: &Snapshot, va: &System, vb: &System) -> Self {
        let mut s = Self::default();
        let mut it = a.particles.iter().peekable();
        let mut jt = b.particles.iter().peekable();
        while let (Some(x), Some(y)) = (it.peek(), jt.peek()) {
            if x.id < y.id {
                s.only_a += 1;
                it.next();
                continue;
            }
            if y.id < x.id {
                s.only_b += 1;
                jt.next();
                continue;
            }
            let dx = x.pos.distance(y.pos);
            if va.emitters[x.emitter].name != vb.emitters[y.emitter].name
                || x.index != y.index
                || x.parent != y.parent
                || x.depth != y.depth
                || x.hits != y.hits
                || x.material != y.material
                || x.water != y.water
                || x.custom.by_name != y.custom.by_name
                || x.path.len() != y.path.len()
            {
                s.different_identity += 1;
            }
            s.max_position_error = s.max_position_error.max(dx);
            for (&u, &v) in x.path.iter().zip(&y.path) {
                s.max_position_error = s.max_position_error.max(u.distance(v));
            }
            s.position_rms += (dx as f64).powi(2);
            s.max_velocity_error = s.max_velocity_error.max(x.vel.distance(y.vel));
            s.max_color_error = s
                .max_color_error
                .max((x.color - y.color).abs().max_element());
            s.max_scalar_error = s
                .max_scalar_error
                .max((x.size - y.size).abs())
                .max((x.life - y.life).abs())
                .max((x.age - y.age).abs())
                .max((x.distance - y.distance).abs())
                .max((x.energy - y.energy).abs())
                .max((x.hit_speed - y.hit_speed).abs())
                .max(x.normal.distance(y.normal))
                .max(x.event_velocity.distance(y.event_velocity))
                .max(x.angle.distance(y.angle))
                .max(x.spin.distance(y.spin));
            for (&vx, &vy) in x.attrs.iter().zip(&y.attrs) {
                s.max_attribute_error = s.max_attribute_error.max((vx - vy).abs().max_element());
            }
            s.matched += 1;
            it.next();
            jt.next();
        }
        s.only_a += it.count();
        s.only_b += jt.count();
        s.position_rms = (s.position_rms / (s.matched.max(1) as f64)).sqrt();
        s.different_events = a.events.len().abs_diff(b.events.len());
        for (x, y) in a.events.iter().zip(&b.events) {
            if x.id != y.id
                || x.parent != y.parent
                || x.event != y.event
                || x.emitter != y.emitter
                || x.depth != y.depth
                || x.collider != y.collider
                || x.material != y.material
                || x.water != y.water
                || x.attrs.schema.by_name != y.attrs.schema.by_name
            {
                s.different_events += 1;
                continue;
            }
            s.max_event_error = s
                .max_event_error
                .max((x.energy - y.energy).abs())
                .max(Vec3::from(x.position).distance(y.position.into()))
                .max(Vec3::from(x.velocity).distance(y.velocity.into()))
                .max(Vec3::from(x.normal).distance(y.normal.into()));
            for (&vx, &vy) in x.attrs.data.iter().zip(&y.attrs.data) {
                s.max_event_error = s.max_event_error.max((vx - vy).abs().max_element());
            }
        }
        s
    }
    fn same(&self, tol: f32) -> bool {
        self.only_a + self.only_b + self.different_events + self.different_identity == 0
            && [
                self.max_position_error,
                self.max_velocity_error,
                self.max_color_error,
                self.max_scalar_error,
                self.max_attribute_error,
                self.max_event_error,
            ]
            .into_iter()
            .all(|e| e <= tol)
    }
}
fn checks(p: &Project, sys: &System, s: &Snapshot) -> Res<Value> {
    let world = if sys
        .emitters
        .iter()
        .any(|e| e.enabled && e.collide && e.penetration == 0.)
    {
        Some(crate::colliders::World::build(p, s.frame)?)
    } else {
        None
    };
    let eligible = s
        .particles
        .iter()
        .filter(|q| {
            let e = &sys.emitters[q.emitter];
            e.collide && e.penetration == 0. && q.age > 0.
        })
        .count();
    let mut eligible_seen = 0usize;
    let mut penetrations = 0;
    let mut center_inside = 0;
    let mut tunneling = 0;
    let mut allowed = 0;
    let mut newborn = 0;
    let mut penetration_ids = vec![];
    let mut max_overlap = 0f32;
    let mut checked = 0usize;
    let mut kinetic = 0f64;
    let mut peak_kinetic = 0f64;
    let mut peak_kinetic_id = None;
    let mut energy_ids = vec![];
    let mut negative_energy = 0;
    let mut saturated_energy = 0;
    let mut over_range = 0;
    let mut speed = 0f32;
    let mut speed_id = None;
    let mut issues = vec![];
    let mut ids = vec![];
    let mut prev = 0;
    for q in &s.particles {
        if q.id <= prev
            || q.id <= q.parent
            || q.age < 0.
            || q.age >= q.life
            || q.path.last() != Some(&q.pos)
            || !q.pos.is_finite()
            || !q.vel.is_finite()
            || !q.energy.is_finite()
            || !q.color.is_finite()
            || q.attrs.iter().any(|v| !v.is_finite())
        {
            if ids.len() < 32 {
                ids.push(q.id);
            }
        }
        prev = q.id;
        let v = q.vel.length();
        if v > speed {
            speed = v;
            speed_id = Some(q.id);
        }
        let k = contacts::kinetic(q, q.vel);
        kinetic += k;
        if k > peak_kinetic {
            peak_kinetic = k;
            peak_kinetic_id = Some(q.id);
        }
        if q.energy < 0. || q.energy >= vm::MAX_VALUE || k > vm::MAX_VALUE as f64 {
            negative_energy += usize::from(q.energy < 0.);
            saturated_energy += usize::from(q.energy >= vm::MAX_VALUE);
            over_range += usize::from(k > vm::MAX_VALUE as f64);
            if energy_ids.len() < 32 {
                energy_ids.push(q.id);
            }
        }
        let e = &sys.emitters[q.emitter];
        if !e.collide {
            continue;
        }
        if e.penetration > 0. {
            allowed += 1;
            continue;
        }
        if q.age == 0. {
            newborn += 1;
            continue;
        }
        let Some(w) = &world else {
            continue;
        };
        // Evenly spaced IDs avoid systematically ignoring later emitters.
        let ordinal = eligible_seen;
        eligible_seen += 1;
        if eligible > 2048 && ordinal != checked * (eligible - 1) / 2047 {
            continue;
        }
        checked += 1;
        let (d, _) = w.sample(q.pos);
        let r = contacts::radius(q, e);
        let tolerance = (r * 0.001).max(1e-5);
        let overlap = d < r - tolerance;
        // Never trace a straight chord through a reflected trajectory.
        let crossing = !q.world_hit
            && d > r + tolerance
            && w.sweep(q.prior, q.pos, r).is_some_and(|hit| hit.t < 0.9999);
        if overlap || crossing {
            penetrations += 1;
            center_inside += usize::from(d < -tolerance);
            tunneling += usize::from(crossing);
            max_overlap = max_overlap.max(r - d);
            if penetration_ids.len() < 32 {
                penetration_ids.push(q.id);
            }
        }
    }
    if !ids.is_empty() {
        issues.push("invalid_particle_state");
    }
    if s.profile.dropped_particles > 0 {
        issues.push("particle_budget");
    }
    if s.profile.dropped_events > s.profile.truncated_records {
        issues.push("event_budget");
    }
    if s.profile.depth_limited > 0 {
        issues.push("depth_budget");
    }
    let mut warnings = vec![];
    if s.profile.truncated_records > 0 {
        warnings.push("event_log_truncated");
    }
    if penetrations > 0 {
        warnings.push("possible_penetration");
    }
    if s.profile.contact_limit > 0 {
        warnings.push("contact_limit");
    }
    if s.profile.passive_energy_gains > 0 {
        warnings.push("passive_contact_energy_gain");
    }
    if negative_energy > 0 {
        warnings.push("negative_energy");
    }
    if saturated_energy > 0 || over_range > 0 {
        warnings.push("energy_range");
    }
    if speed > 2. {
        warnings.push("speed_exceeds_domain_per_frame");
    }
    if s.profile.fallback.is_some() {
        warnings.push("gpu_fallback");
    }
    Ok(json!({
        "frame":s.frame,"live":s.particles.len(),"issues":issues,"warnings":warnings,
        "invalid_ids":ids, "max_speed":speed,"fastest_id":speed_id,
        "collider_checks":checked,"possible_penetrations":penetrations,
        "unsampled_particles":eligible.saturating_sub(checked),
        "intentional_pass_through":allowed,"newborn_exempt":newborn,
        "possible_tunneling":tunneling,"centers_inside":center_inside,
        "max_overlap":max_overlap,"penetration_ids":penetration_ids,
        "contact_limit":s.profile.contact_limit,
        "energy":{"total_kinetic":kinetic,"max_kinetic":peak_kinetic,"max_kinetic_id":peak_kinetic_id,
            "negative":negative_energy,"saturated":saturated_energy,"kinetic_over_range":over_range,"ids":energy_ids,
            "passive_gains":s.profile.passive_energy_gains,"max_passive_gain":s.profile.max_passive_energy_gain,
            "gain_id":s.profile.energy_gain_id,"driven_gains":s.profile.driven_energy_gains},
        "dropped_particles":s.profile.dropped_particles,"dropped_events":s.profile.dropped_events,
        "truncated_records":s.profile.truncated_records,
        "depth_limited":s.profile.depth_limited,
    }))
}

pub fn query(p: &Project, name: &str, a: &Value, active: &mut dyn FnMut() -> bool) -> Res<Value> {
    let sys = p.simulation.as_ref().ok_or("No simulation graph")?;
    let frame = number(a, "frame", 0)?;
    let first = number(a, "first", frame)?;
    let last = number(
        a,
        "last",
        if a.get("frame").is_some() {
            frame
        } else {
            p.last
        },
    )?;
    let step = number(a, "step", 1)?;
    if (name != "particle_inspect" && first > last)
        || last >= p.frames
        || frame >= p.frames
        || !(1..=crate::project::MAX_FRAMES).contains(&step)
    {
        return Err("Invalid frame interval or step".into());
    }
    let id = a
        .get("id")
        .map(|_| number(a, "id", 0).and_then(|n| u32::try_from(n).map_err(|e| e.to_string())))
        .transpose()?;
    let emitter = string(a, "emitter")?;
    if emitter.is_some_and(|n| !n.is_empty() && !sys.emitters.iter().any(|e| e.name == n)) {
        return Err("Unknown emitter".into());
    }
    let filter = string(a, "event")?;
    let path = match a.get("path") {
        None => false,
        Some(Value::Bool(b)) => *b,
        _ => return Err("path is a boolean".into()),
    };
    let default = if name == "particle_inspect" { 32 } else { 256 };
    let limit = number(a, "limit", default)?;
    let offset = number(a, "offset", 0)?;
    if !(1..=2048).contains(&limit) {
        return Err("Expected a limit of 1..2048".into());
    }
    let accepts = |q: &&Particle| {
        id.is_none_or(|id| q.id == id) && emitter.is_none_or(|n| sys.emitters[q.emitter].name == n)
    };
    if name == "particle_inspect" {
        let s = snapshot_active(p, frame, active)?;
        let total = s.particles.iter().filter(accepts).count();
        let particles: Vec<_> = s
            .particles
            .iter()
            .filter(accepts)
            .skip(offset)
            .take(limit)
            .map(|q| item(q, sys, path))
            .collect();
        let c = Program::new(sys)?;
        let contexts: BTreeMap<_, _> = sys
            .emitters
            .iter()
            .zip(&c.emitters)
            .zip(&s.contexts)
            .map(|((e, code), context)| (e.name.as_str(), code.vars.to_json(context)))
            .collect();
        return Ok(
            json!({"frame":frame,"total":total,"particles":particles,"profile":s.profile,
            "parameters":c.globals.to_json(&s.globals),"emitter_variables":contexts,
            "offset":offset,"truncated":offset.saturating_add(limit)<total}),
        );
    }
    if name == "particle_trace" && id.is_none() {
        return Err("particle_trace requires id".into());
    }
    let other = if name == "simulation_compare" {
        let graph: System = serde_json::from_value(
            a.get("other")
                .ok_or("Expected other simulation graph")?
                .clone(),
        )
        .map_err(|e| e.to_string())?;
        Program::new(&graph)?;
        let mut other = p.clone();
        other.simulation = Some(Arc::new(graph));
        Some(other)
    } else {
        None
    };
    let tolerance = match a.get("tolerance") {
        Some(v) => v
            .as_f64()
            .filter(|n| (0.0..=1e4).contains(n))
            .ok_or("Invalid tolerance")? as f32,
        None => 0.0001,
    };
    let mut valid = true;
    let mut total = 0usize;
    let mut rows = vec![];
    let mut peak = 0;
    let mut peak_us = 0;
    let mut total_us = 0u64;
    let mut births = 0;
    let mut drops = 0;
    let mut records = 0;
    let mut dispatches = 0;
    let mut gpu_us = 0u64;
    let mut cpu_particles = 0;
    let mut gpu_particles = 0;
    let mut transfer_bytes = 0u64;
    let mut fallback_frames = 0;
    let mut fallback = None;
    let mut peak_gpu_buffer = 0;
    let mut peak_gpu_readback = 0;
    let mut motion_dispatches = 0;
    let mut motion_emitters = 0;
    let mut motion_particles = 0;
    let mut peer_dispatches = 0;
    let mut peer_gpu_us = 0u64;
    let mut peer_broad_us = 0u64;
    let mut peer_transfer_bytes = 0u64;
    let mut peer_checks = 0u64;
    let mut peer_hits = 0u64;
    let mut world_sweeps = 0u64;
    let mut contact_limit = 0;
    let mut warning_counts = BTreeMap::<String, usize>::new();
    let mut possible_penetrations = 0u64;
    let mut peak_kinetic = 0f64;
    let mut depth_limited = 0;
    let mut issues = vec![];
    let mut terminal = None;
    for t in (first..=last).step_by(step) {
        let s = snapshot_active(p, t, active)?;
        peak = peak.max(s.particles.len());
        peak_us = peak_us.max(s.profile.advance_us);
        total_us += s.profile.advance_us;
        births += s.profile.births;
        drops += s.profile.dropped_events + s.profile.dropped_particles;
        records += s.profile.truncated_records;
        dispatches += s.profile.dispatches;
        gpu_us += s.profile.gpu_us;
        cpu_particles += s.profile.cpu_particles;
        gpu_particles += s.profile.gpu_particles;
        transfer_bytes += s.profile.gpu_transfer_bytes as u64;
        fallback_frames += usize::from(s.profile.fallback.is_some());
        if fallback.is_none()
            && let Some(reason) = &s.profile.fallback
        {
            fallback = Some(json!({"first_sampled_frame":t,"reason":reason}));
        }
        peak_gpu_buffer = peak_gpu_buffer.max(s.profile.gpu_buffer_bytes);
        peak_gpu_readback = peak_gpu_readback.max(s.profile.gpu_readback_bytes);
        motion_dispatches += s.profile.motion_dispatches;
        motion_emitters += s.profile.motion_emitters;
        motion_particles += s.profile.motion_particles;
        peer_dispatches += s.profile.peer_dispatches;
        peer_gpu_us += s.profile.peer_gpu_us;
        peer_broad_us += s.profile.peer_broad_us;
        peer_transfer_bytes += s.profile.peer_transfer_bytes as u64;
        peer_checks += s.profile.peer_checks as u64;
        peer_hits += s.profile.peer_hits as u64;
        world_sweeps += s.profile.world_sweeps as u64;
        contact_limit += s.profile.contact_limit;
        depth_limited += s.profile.depth_limited;
        let mut output = |row: Value| {
            if total >= offset && rows.len() < limit {
                rows.push(row);
            }
            total += 1;
        };
        match name {
            "particle_trace" => {
                if let Some(end) = s.events.iter().find(|event| {
                    event.id == id.unwrap()
                        && event.event == "death"
                        && emitter.is_none_or(|n| n == event.emitter)
                }) {
                    terminal = Some(end.clone());
                }
                if let Ok(i) = s.particles.binary_search_by_key(&id.unwrap(), |q| q.id)
                    && accepts(&&s.particles[i])
                {
                    let mut v = item(&s.particles[i], sys, path);
                    v["frame"] = json!(t);
                    v["events"] = json!(
                        s.events
                            .iter()
                            .filter(|event| event.id == id.unwrap())
                            .map(|event| &event.event)
                            .collect::<Vec<_>>()
                    );
                    output(v);
                }
            }
            "event_trace" => {
                for ev in &s.events {
                    if id.is_none_or(|n| ev.id == n || ev.parent == n)
                        && emitter.is_none_or(|n| ev.emitter == n)
                        && filter.is_none_or(|n| ev.event == n)
                    {
                        if total >= offset && rows.len() < limit {
                            rows.push(json!(ev));
                        }
                        total += 1;
                    }
                }
            }
            "performance_profile" => output(json!({"frame":t,"profile":s.profile})),
            "simulation_validate" => {
                let row = checks(p, sys, &s)?;
                for warning in row["warnings"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                {
                    *warning_counts.entry(warning.to_string()).or_default() += 1;
                }
                possible_penetrations += row["possible_penetrations"].as_u64().unwrap_or_default();
                peak_kinetic =
                    peak_kinetic.max(row["energy"]["total_kinetic"].as_f64().unwrap_or_default());
                if row["issues"].as_array().is_some_and(|v| !v.is_empty()) {
                    valid = false;
                    if issues.len() < 32 {
                        issues.push(json!({"frame":t,"issues":row["issues"]}));
                    }
                }
                output(row);
            }
            "simulation_compare" => {
                let second = other.as_ref().unwrap();
                let rhs = snapshot_active(second, t, active)?;
                let cmp = Comparison::compare(&s, &rhs, sys, second.simulation.as_deref().unwrap());
                let same = cmp.same(tolerance);
                valid &= same;
                output(json!({"frame":t,"same":same,"delta":cmp}));
            }
            _ => return Err(format!("Unknown simulation query {name:.64}")),
        }
    }
    let mut report = json!({
        "first":first,"last":last,"step":step,"total":total,"offset":offset,
        "truncated":offset.saturating_add(rows.len())<total,
        "sampled_peak_live":peak,"sampled_births":births,"sampled_drops":drops,
        "sampled_dispatches":dispatches,"sampled_peak_us":peak_us,"sampled_total_us":total_us,
        "sampled_cpu_particles":cpu_particles,"sampled_gpu_particles":gpu_particles,
        "sampled_gpu_us":gpu_us,"sampled_gpu_transfer_bytes":transfer_bytes,
        "sampled_fallback_frames":fallback_frames,"sampled_depth_limited":depth_limited,
        "sampled_budget_drops":drops - records,"truncated_event_records":records
    });
    if name == "simulation_validate" {
        report["valid"] = json!(valid);
        report["issues"] = json!(issues);
        report["warning_frames"] = json!(warning_counts);
        report["sampled_possible_penetrations"] = json!(possible_penetrations);
        report["sampled_peak_total_kinetic"] = json!(peak_kinetic);
        report["contact_limit"] = json!(contact_limit);
    }
    if name == "particle_trace" {
        report["death"] = json!(terminal);
    }
    if name == "simulation_compare" {
        report["same"] = json!(valid);
        report["tolerance"] = json!(tolerance);
    }
    if name == "performance_profile" {
        report["sampled_first_fallback"] = json!(fallback);
        report["sampled_peak_gpu_buffer_bytes"] = json!(peak_gpu_buffer);
        report["sampled_peak_gpu_readback_bytes"] = json!(peak_gpu_readback);
        report["sampled_motion_dispatches"] = json!(motion_dispatches);
        report["sampled_motion_emitters"] = json!(motion_emitters);
        report["sampled_motion_particles"] = json!(motion_particles);
        report["sampled_peer_dispatches"] = json!(peer_dispatches);
        report["sampled_peer_gpu_us"] = json!(peer_gpu_us);
        report["sampled_peer_broad_us"] = json!(peer_broad_us);
        report["sampled_peer_transfer_bytes"] = json!(peer_transfer_bytes);
        report["sampled_peer_checks"] = json!(peer_checks);
        report["sampled_peer_hits"] = json!(peer_hits);
        report["sampled_world_sweeps"] = json!(world_sweeps);
        report["sampled_contact_limit"] = json!(contact_limit);
        report["timing"] = json!({
            "unit":"wall microseconds at original simulation time",
            "gpu_us":"complete update and peer GPU paths including host packing, submission, readback and row ordering",
            "host_phase_us":"other host stages, excludes GPU path and checkpoint storage",
            "update_backend":"cpu, gpu, mixed across emitters, or no_update when no live particle requires integration",
            "peer_backend":"cpu, gpu for hash build and neighbor search, or inactive. Impulses always resolve on host in stable order.",
            "collision_us":"includes peer_broad_us and peer_gpu_us. These timings overlap gpu_us.",
            "gpu_transfer_bytes":"uniform, program, particle and peer uploads + readbacks",
            "motion_dispatches":"compact GPU integration batches across emitters without update bytecode, included in dispatches",
            "gpu_buffer_bytes":"estimated persistent simulation GPU buffer capacity for the active kernels. Excludes staging, allocator, driver, graphics, fluids and separately listed MAP_READ capacity.",
            "gpu_readback_bytes":"shared host-visible readback capacity, independent of transfer size"
        });
    }
    report[match name {
        "event_trace" => "events",
        "particle_trace" => "trace",
        _ => "frames",
    }] = Value::Array(rows);
    Ok(report)
}
