// SPDX-License-Identifier: GPL-3.0-only
//! A bake is an immutable snapshot. Track which inputs produced it without
//! letting diagnostic metadata invalidate the gas or particle state cache.
use super::channels::{Stamp, hash_value};
use crate::project::Project;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

// The world marker "center" is identity both with and without a stage.
// Starting a lighting-only stage cannot change it.
fn stage_marker(key: &str) -> bool {
    !matches!(key, "" | "center")
}

// These flags route an existing obstacle into another solver. They do
// not alter the sampled shape, the contact response or particle motion.
fn clear_solver_flags(c: &mut crate::colliders::Collider) {
    c.gas = false;
    c.liquid = false;
}

// World queries use the unrotated scene. Only the referenced mesh slots
// and rigid attachment transforms can affect a collision surface. In
// particular, changing the camera, lighting, particle graph or gas must not
// expire a surface bake. Reuse the cached content hash of large mesh clips.
fn surface_driver(p: &Project) -> Result<[u8; 32], String> {
    let mut colliders = p
        .simulation
        .as_ref()
        .ok_or("Missing colliders")?
        .colliders
        .clone();
    let mut slots = Vec::new();
    let mut markers = false;
    for c in &mut colliders {
        clear_solver_flags(c);
        if c.shape == crate::colliders::Shape::Mesh {
            // Slot zero is the selected mesh. Project::select_mesh remaps
            // references when changing selection, so hash in first-use order.
            let slot = c.mesh;
            c.mesh = slots.iter().position(|&k| k == slot).unwrap_or_else(|| {
                slots.push(slot);
                slots.len() - 1
            });
        }
        markers |= stage_marker(&c.marker);
        // Contact response only affects a sweep, never a surface query.
        c.bounce = 1.;
        c.friction = 0.;
        c.stick = 0.;
    }
    let meshes = if slots.is_empty() {
        None
    } else {
        let mut scene = p.clone();
        scene.stage = None;
        scene.scene = Default::default();
        for index in slots {
            let m = p.scene.all().nth(index).ok_or("Missing collider mesh")?;
            let mut geometry = m.clone();
            geometry.role = crate::mesh::Role::Solid;
            geometry.base.power = 1.;
            for key in geometry.keys.values_mut() {
                key.power = 1.;
            }
            scene.scene.insert(geometry, true)?;
        }
        Some(crate::colliders::signature(&scene))
    };
    let anchors = p
        .stage
        .as_ref()
        .filter(|_| markers)
        .map(|s| (crate::colliders::stage_key(s), p.fps));
    hash_value(&("colliders-v1", colliders, meshes, anchors))
}

fn particle_driver(p: &Project, reads: &mut Vec<String>) -> Result<[u8; 32], String> {
    let system = p.simulation.as_ref().ok_or("Missing particle system")?;
    let report = crate::simulation::compile(system)?;
    for emitter in report["emitters"]
        .as_array()
        .ok_or("Missing compiled emitters")?
    {
        if emitter["enabled"] == true {
            for key in emitter["fields"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                reads.push(key.to_owned())
            }
        }
    }
    reads.sort_unstable();
    reads.dedup();
    let inputs = reads
        .iter()
        .map(|name| {
            (
                name,
                p.channels
                    .as_ref()
                    .and_then(|b| b.map().get(name))
                    .map(|c| c.samples_digest()),
            )
        })
        .collect::<BTreeMap<_, _>>();
    let geometry = (report["uses_scene_mesh"] == true
        || report["uses_colliders"] == true
        || report["uses_markers"] == true)
        .then(|| {
            if p.stage.is_none() {
                return crate::colliders::signature(p);
            }
            let mut scene = p.clone();
            let markers = system
                .emitters
                .iter()
                .any(|e| e.enabled && stage_marker(&e.marker))
                || (report["uses_colliders"] == true
                    && system.colliders.iter().any(|c| stage_marker(&c.marker)));
            if !markers {
                scene.stage = None;
            }
            crate::colliders::signature(&scene)
        });
    let mut graph = (**system).clone();
    // Without continuous collision tests, any surface dependence comes
    // through sampled channels above. Renumbering an unused collider mesh
    // when selecting another asset cannot change these particles.
    if report["uses_colliders"] != true {
        graph.colliders.clear();
    } else {
        graph.colliders.iter_mut().for_each(clear_solver_flags);
    }
    for e in &mut graph.emitters {
        e.visible = true;
        e.renderers.clear()
    }
    let seed = if graph.seed == 0 { p.seed } else { graph.seed };
    hash_value(&("particles-v1", graph, inputs, geometry, seed, p.fps))
}

fn gas_inputs(p: &Project, reads: &mut Vec<String>) {
    if let Some(b) = &p.channels {
        reads.extend(
            b.map()
                .iter()
                .filter(|(_, c)| c.injection != super::Injection::None)
                .map(|(k, _)| k.clone()),
        )
    }
}

fn gas_driver(p: &Project, reads: &mut Vec<String>) -> Result<[u8; 32], String> {
    if !p.solver() {
        return Err("No active gas solver".into());
    }
    gas_inputs(p, reads);
    // Mirror Project::same_simulation. Keep the renderer, scene direction,
    // auxiliary tracks and post-processing out of the source identity.
    let curves = p
        .curves
        .iter()
        .enumerate()
        .filter(|(i, _)| crate::animation::simulation(*i))
        .collect::<Vec<_>>();
    let jets = p.stack.injectors().collect::<Vec<_>>();
    let geometry = p.scene.enabled().collect::<Vec<_>>();
    let exchange = p
        .exchange
        .as_ref()
        .filter(|q| !q.options.auto || q.enabled(p))
        .map(|q| (&q.driver, &q.options));
    let base = hash_value(&(
        "gas-v1",
        p.crown_source(),
        super::gas_signature(p),
        exchange,
        p.grid,
        p.fluid.simulation(),
        (!jets.is_empty()).then(|| (p.frames, p.stack.solo())),
        jets,
        (
            p.scene.focus,
            p.scene.pitch,
            (!geometry.is_empty()).then_some(p.fps),
            geometry,
        ),
        (
            p.seed,
            p.preset,
            p.spread,
            p.lift,
            p.curl,
            p.spikes,
            p.wind,
            p.decay,
            p.variation,
            p.vortex,
            p.emission,
        ),
        (p.fx.enabled, p.fx.fan, p.fx.delay, p.fx.gain, p.fx.scale),
        curves,
    ))?;
    // A live water exchange also receives the liquid obstacle geometry.
    // A frozen exchange consumes only its saved packets. Preserve the exact
    // driver when no obstacle affects either active source.
    let gas = crate::colliders::Obstacles::gas(p).map(|o| o.stamp());
    let liquid = exchange
        .filter(|(_, options)| options.auto)
        .and_then(|(_, options)| p.stack.layer(options.layer))
        .filter(|l| matches!(&l.content,crate::layers::Content::Liquid(e) if e.collision))
        .and_then(|_| crate::colliders::Obstacles::liquid(p))
        .map(|o| o.stamp());
    if gas.is_none() && liquid.is_none() {
        return Ok(base);
    }
    hash_value(&("gas-obstacles-v1", base, gas, liquid))
}

pub(crate) fn source_stamp(p: &Project, source: &str, layer: Option<u32>) -> Result<Stamp, String> {
    let mut reads = Vec::new();
    let bytes = match source {
        "particles" => particle_driver(p, &mut reads)?,
        "gas" => gas_driver(p, &mut reads)?,
        "colliders" => surface_driver(p)?,
        "liquid" => {
            let id = layer.ok_or("Missing liquid source")?;
            // Automatic water/gas exchange follows the injected fields.
            // A manual exchange remains a deliberately frozen snapshot.
            if p.exchange
                .as_ref()
                .is_some_and(|q| q.options.layer == id && q.options.auto && q.enabled(p))
            {
                gas_inputs(p, &mut reads);
            }
            crate::liquid::fields::source_stamp(p, id)?
        }
        _ => return Err("No stamp for an editable field".into()),
    };
    Ok(Stamp {
        driver: bytes.iter().map(|b| format!("{b:02x}")).collect(),
        layer,
        reads,
        sampling: Default::default(),
        recipe: None,
    })
}

pub(crate) fn info(p: &Project) -> Value {
    let Some(fields) = &p.channels else {
        return json!({"channels":{},"count":0,"encoded_bytes":0,"decoded_bytes":0,"stale_channels":[]});
    };
    let mut out = fields.info();
    let mut expected = BTreeMap::new();
    let mut stale = BTreeSet::new();
    for (name, c) in fields.map() {
        out["channels"][name]["has_recipe"] =
            json!(c.stamp.as_ref().is_some_and(|s| s.recipe.is_some()));
        if let Some(saved) = &c.stamp {
            if let Some(recipe) = &saved.recipe {
                out["channels"][name]["recipe"] = json!(recipe);
            }
            let current = expected
                .entry((&c.source, saved.layer))
                .or_insert_with(|| source_stamp(p, &c.source, saved.layer).ok());
            if current
                .as_ref()
                .is_none_or(|now| now.driver != saved.driver || now.reads != saved.reads)
                || c.keys.last().unwrap().frame >= p.frames
            {
                stale.insert(name.clone());
            }
            out["channels"][name]["reads"] = json!(saved.reads);
            if let Some(layer) = saved.layer {
                out["channels"][name]["layer"] = json!(layer);
            }
            if let Some(now) = current.as_ref() {
                if now.reads != saved.reads {
                    out["channels"][name]["current_reads"] = json!(now.reads);
                }
            }
            out["channels"][name]["feedback"] = json!(
                saved.reads.contains(name)
                    || current.as_ref().is_some_and(|now| now.reads.contains(name))
            );
        }
    }
    // Downstream samples remain usable, but expose transitive staleness so
    // a client can rebuild particles before their captured smoke fields.
    loop {
        let before = stale.len();
        for (name, c) in fields.map() {
            if c.stamp
                .as_ref()
                .is_some_and(|s| s.reads.iter().any(|key| stale.contains(key)))
            {
                stale.insert(name.clone());
            }
        }
        if before == stale.len() {
            break;
        }
    }
    for (name, c) in fields.map() {
        out["channels"][name]["stale"] = if c.stamp.is_some() || c.source == "custom" {
            json!(stale.contains(name))
        } else {
            Value::Null
        };
    }
    out["stale_channels"] = json!(stale);
    out
}
