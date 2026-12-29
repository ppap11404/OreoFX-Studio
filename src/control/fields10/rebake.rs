// SPDX-License-Identifier: GPL-3.0-only
//! Explicit refresh of stale snapshots. A saved channel can only rebuild
//! itself. Never dispatch a command or accept a path from project data.
use super::*;

pub(super) const MAX_BATCHES: usize = 8;
pub(super) const MAX_KEYS: usize = 1024;

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Batch {
    source: String,
    layer: Option<u32>,
    emitter: Option<String>,
    prefix: String,
    first: usize,
    last: usize,
    step: usize,
    grid: usize,
    hold: bool,
    inject: bool,
}

struct Job {
    options: Value,
    outputs: Vec<String>,
    reads: Vec<String>,
    keys: usize,
}

pub(super) fn particle_binding(input: &ParticleInput) -> Option<String> {
    let attribute = input.attr.as_ref()?;
    Some(match input.component {
        Some(i) => format!("{attribute}.{}", ["x", "y", "z", "w"][i]),
        None => attribute.to_owned(),
    })
}

fn recipe<'a>(map: &'a Grids, name: &str) -> Res<&'a GridChannel> {
    let c = map.get(name).ok_or_else(|| {
        format!("Missing field {name:.48}. Use field_info to inspect available channels.")
    })?;
    if c.source == "custom" {
        return Err(format!(
            "{name} is a hand-authored field. Edit it with field_write, then refresh its consumers."
        ));
    }
    let r=c.stamp.as_ref().and_then(|s|s.recipe.as_ref()).ok_or_else(||
        format!("{name} has no saved bake recipe. Run field_bake once with the original source and options."))?;
    if !r.matches(name, c) || (c.injection != Injection::None && target(&r.input) != c.injection) {
        return Err(format!(
            "Unsafe field recipe for {name}. Rebuild this channel explicitly."
        ));
    }
    Ok(c)
}

impl Batch {
    fn from(c: &GridChannel) -> Self {
        // Called only after recipe() has checked this owner and its source.
        let stamp = c.stamp.as_ref().unwrap();
        let r = stamp.recipe.as_ref().unwrap();
        Self {
            source: c.source.clone(),
            layer: stamp.layer,
            emitter: r.emitter.clone(),
            prefix: r.prefix.clone(),
            first: c.keys[0].frame,
            last: c.keys.last().unwrap().frame,
            step: r.step,
            grid: c.grid,
            hold: c.hold,
            inject: c.injection != Injection::None,
        }
    }
    fn prepare(&self, p: &Project, map: &Grids, outputs: &[String], reads: &[String]) -> Res<Job> {
        if self.last >= p.frames {
            return Err(format!(
                "{} ends on frame {}, outside the current timeline. Re-bake with an explicit valid interval.",
                outputs[0], self.last
            ));
        }
        let mut names = vec![];
        let mut gains = BTreeMap::new();
        let mut attributes = BTreeMap::new();
        let mut average = vec![];
        let mut options = json!({"source":self.source,"grid":self.grid,"first":self.first,
            "last":self.last,"step":self.step,"prefix":self.prefix,"hold":self.hold,"inject":self.inject});
        for output in outputs {
            let c = &map[output];
            let r = c.stamp.as_ref().unwrap().recipe.as_ref().unwrap();
            let input = &r.input;
            if self.source == "colliders"
                && r.gain != 1.
                && !matches!(input.as_str(), "velocity" | "distance")
            {
                return Err(format!("Invalid gain for {output}"));
            }
            if let Some(attr) = &r.attribute {
                attributes.insert(input, attr);
            }
            if r.average == Some(true) {
                average.push(input);
            }
            gains.insert(input, r.gain);
            names.push(input.clone());
        }
        options["channels"] = json!(names);
        options["gain"] = json!(gains);
        let keys = &map[&outputs[0]].keys;
        let particles = match self.source.as_str() {
            "particles" => {
                if let Some(emitter) = &self.emitter {
                    if !p
                        .simulation
                        .as_ref()
                        .is_some_and(|s| s.emitters.iter().any(|e| &e.name == emitter))
                    {
                        return Err(format!(
                            "Missing source emitter {emitter} for {}",
                            outputs[0]
                        ));
                    }
                    options["emitter"] = json!(emitter);
                }
                options["attributes"] = json!(attributes);
                options["average"] = json!(average);
                particle_inputs(p, &options, &names)?
            }
            "liquid" => {
                let id = self.layer.ok_or("Missing liquid layer")?;
                let layer = p.stack.layer(id).ok_or("Missing liquid layer")?;
                if keys.iter().any(|k| !layer.strip.covers(k.frame, p.frames)) {
                    return Err(format!(
                        "Liquid layer {id} no longer covers all frames of {}",
                        outputs[0]
                    ));
                }
                options["layer"] = json!(id);
                BTreeMap::new()
            }
            "colliders" => {
                if !has_colliders(p, keys.iter().map(|k| k.frame)) {
                    return Err(NO_SURFACES.into());
                }
                BTreeMap::new()
            }
            "gas" => BTreeMap::new(),
            _ => return Err("Unsupported field refresh source".into()),
        };
        for (name, output) in names.iter().zip(outputs) {
            let c = &map[output];
            let width = match self.source.as_str() {
                "gas" => lookup(&GAS, name)?.1,
                "liquid" => lookup(&LIQUID, name)?.1,
                "colliders" => lookup(&COLLIDERS, name)?.1,
                "particles" => {
                    let attr = &particles[name];
                    if particle_binding(attr)
                        != c.stamp.as_ref().unwrap().recipe.as_ref().unwrap().attribute
                    {
                        return Err(format!(
                            "Particle attribute binding changed for {output}. Re-bake explicitly."
                        ));
                    }
                    attr.width
                }
                _ => return Err("Unsupported field refresh source".into()),
            };
            if width != c.components {
                return Err(format!(
                    "{output} changed from {} to {width} components. Re-bake explicitly.",
                    c.components
                ));
            }
        }
        Ok(Job {
            options,
            outputs: outputs.to_vec(),
            reads: reads.to_vec(),
            keys: keys.len(),
        })
    }
}

fn plan(
    p: &Project,
    map: &Grids,
    roots: &BTreeSet<String>,
    stale: &BTreeSet<String>,
) -> Res<Vec<Job>> {
    let mut queue = BTreeSet::new();
    for name in roots {
        recipe(map, name)?;
        if stale.contains(name) {
            queue.insert(name.clone());
        }
    }
    let mut pending = BTreeSet::new();
    let mut sources = BTreeMap::new();
    let mut batches = BTreeMap::<Batch, Vec<String>>::new();
    while let Some(name) = queue.pop_first() {
        if !pending.insert(name.clone()) {
            continue;
        }
        let c = recipe(map, &name)?;
        let key = Batch::from(c);
        // Recompile reads from the current system. A changed program may
        // have gained or dropped inputs since the last persisted snapshot.
        let reads = sources
            .entry((key.source.clone(), key.layer))
            .or_insert_with(|| bank::source_stamp(p, &key.source, key.layer).map(|s| s.reads))
            .as_ref()
            .map_err(|e| format!("Cannot rebuild {name}: {e}"))?;
        for dep in reads {
            if !map.contains_key(dep) {
                return Err(format!(
                    "Missing field {dep} read by {name}. Restore the input or update the program."
                ));
            }
            // A current manual input is a leaf, never a refresh target.
            if stale.contains(dep) {
                queue.insert(dep.clone());
            }
        }
        batches.entry(key).or_default().push(name);
    }
    let mut work = vec![];
    let mut samples = 0;
    for (key, names) in batches {
        let reads = sources[&(key.source.clone(), key.layer)].as_ref().unwrap();
        for outputs in names.chunks(16) {
            let job = key
                .prepare(p, map, outputs, reads)
                .map_err(|e| format!("Cannot refresh {}: {e}", outputs[0]))?;
            samples += job.keys;
            work.push(job);
            if work.len() > MAX_BATCHES || samples > MAX_KEYS {
                return Err(format!(
                    "Refresh exceeds {MAX_BATCHES} bake groups or {MAX_KEYS} sample frames. Select fewer output channels, starting upstream."
                ));
            }
        }
    }
    let mut ordered = vec![];
    while !work.is_empty() {
        let index = work
            .iter()
            .position(|job| job.reads.iter().all(|k| !pending.contains(k)));
        let Some(index) = index else {
            let names = pending.into_iter().collect::<Vec<_>>().join(", ");
            return Err(format!(
                "Cyclic field dependencies block {names}. Break feedback with separate input and output names or bake manually."
            ));
        };
        let job = work.remove(index);
        for name in &job.outputs {
            pending.remove(name);
        }
        ordered.push(job);
    }
    Ok(ordered)
}

fn execute(h: &Host, p: &Project, jobs: &[Job]) -> Res<Project> {
    let mut temp = p.clone();
    for job in jobs {
        if h.0.closed.load(Relaxed) {
            return Err("Field refresh cancelled".into());
        }
        // Consumers must use the link computed from any new upstream
        // injection. No intermediate state escapes this private project.
        if matches!(job.options["source"].as_str(), Some("gas" | "liquid")) {
            super::refresh(h, &mut temp)?;
        }
        let next = acquire(h, &temp, &job.options, true).map_err(|e| {
            format!(
                "Could not refresh {}. No changes applied. {e}",
                job.outputs.join(", ")
            )
        })?;
        let prior = temp.channels.as_ref().unwrap().map();
        for name in &job.outputs {
            let c = recipe(&next, name)?;
            let old = &prior[name];
            if Batch::from(c) != Batch::from(old)
                || c.components != old.components
                || c.stamp.as_ref().unwrap().recipe != old.stamp.as_ref().unwrap().recipe
            {
                return Err(format!(
                    "Rebuilt field {name} no longer matches its original recipe. No changes applied."
                ));
            }
        }
        temp.channels = Some(Arc::new(Channels::new(next)?));
    }
    super::refresh(h, &mut temp)?;
    Ok(temp)
}

pub(super) fn run(h: &Host, p: &mut Project, a: &Value) -> Res<Response> {
    if a.as_object().is_none_or(|v| {
        v.keys().any(|k| {
            !matches!(
                k.as_str(),
                "source" | "channels" | "dry_run" | "if_revision"
            )
        })
    }) {
        return Err("source=refresh accepts only channels, dry_run and if_revision. To change bake options use an explicit source.".into());
    }
    let dry = field(a, "dry_run", false)?;
    let before = summary(p);
    let stale: BTreeSet<String> = read(&before["stale_channels"])?;
    let roots = if let Some(raw) = a.get("channels") {
        let names: Vec<String> = read(raw)?;
        let set: BTreeSet<String> = names.iter().cloned().collect();
        if names.is_empty()
            || names.len() > 24
            || set.len() != names.len()
            || names.iter().any(|n| !bank::valid_name(n))
        {
            return Err("Choose 1..24 unique existing fully qualified output channel names".into());
        }
        set
    } else {
        stale.clone()
    };
    let jobs = if roots.is_empty() {
        vec![]
    } else {
        let map = p.channels.as_ref().ok_or("The field bank is empty")?.map();
        plan(p, map, &roots, &stale)?
    };
    let names = jobs
        .iter()
        .flat_map(|q| q.outputs.iter().cloned())
        .collect::<Vec<_>>();
    let groups=jobs.iter().map(|q|json!({"source":q.options["source"],"outputs":q.outputs,"reads":q.reads,
        "first":q.options["first"],"last":q.options["last"],"grid":q.options["grid"],"sample_frames":q.keys})).collect::<Vec<_>>();
    let mut result = if dry || jobs.is_empty() {
        before
    } else {
        let next = execute(h, p, &jobs)?;
        let report = summary(&next);
        for name in &names {
            if report["channels"][name]["stale"] != false {
                return Err(format!(
                    "Field {name} remained stale. No changes applied. Check current input bindings."
                ));
            }
        }
        *p = next;
        report
    };
    result["refresh"] = json!({"dry_run":dry,"requested":roots,"planned":names,"groups":groups,
        "upstream":names.iter().filter(|n|!roots.contains(*n)).collect::<Vec<_>>(),
        "unchanged":roots.difference(&stale).collect::<Vec<_>>(),
        "refreshed":if dry {Vec::new()} else {names.clone()},
        "sample_frames":jobs.iter().map(|j|j.keys).sum::<usize>()});
    reply(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reference::Temp;

    #[test]
    fn refresh_saved_recipes_target_upstream_and_preserve_brush() -> Res<()> {
        let root = Temp::new();
        let h = Host::new(&root.0, false, None)?;
        h.call(
            "simulation_graph_set",
            &json!({"system":{"backend":"cpu","attributes":{"gap":0},
            "emitters":[{"name":"pilot","position":[0.25,0.,0.],"count":3,"update":[
                {"op":"sample","channel":"wall.distance","target":"gap"}
            ]}],"colliders":[{"shape":"sphere","radius":0.35}]}}),
        )?;
        h.call(
            "field_bake",
            &json!({"source":"colliders","prefix":"wall.","first":0,"last":3,
            "step":2,"channels":["distance","normal"],"grid":9}),
        )?;
        let args = json!({"source":"particles","emitter":"pilot","prefix":"dust.","first":0,"last":3,
            "channels":["charge","tint","weight"],"attributes":{"charge":"gap","tint":"color.g","weight":"color.a"},
            "average":["charge","tint"],"gain":{"charge":2.,"tint":0.5,"weight":0.8},"hold":true,"inject":false,"grid":7,"step":2});
        let initial = h.call("field_bake", &args)?.0;
        let snapshot =
            |name: &str| h.view().unwrap().p.channels.unwrap().map()[name].samples_digest();
        let old = snapshot("dust.charge");
        assert_eq!(initial["channels"]["dust.charge"]["recipe"]["gain"], 2.);
        assert_eq!(
            initial["channels"]["dust.charge"]["recipe"]["average"],
            true
        );
        h.call(
            "field_write",
            &json!({"channel":"dust.tint","shape":"uniform","grid":4,"value":[7.]}),
        )?;
        let brush = snapshot("dust.tint");
        h.call("project_save", &json!({"path":"fields.json"}))?;
        h.call("project_open", &json!({"path":"fields.json"}))?;
        h.call(
            "simulation_patch",
            &json!({"values":{"colliders":[{"shape":"sphere","radius":0.5}]}}),
        )?;
        let ask = json!({"source":"refresh","channels":["dust.charge"]});
        let mut preview = ask.clone();
        preview["dry_run"] = json!(true);
        let plan = h.call("field_bake", &preview)?.0;
        assert_eq!(
            plan["refresh"]["planned"],
            json!(["wall.distance", "dust.charge"])
        );
        assert_eq!(plan["refresh"]["refreshed"], json!([]));
        assert_eq!(plan["refresh"]["sample_frames"], 6);
        assert_eq!(old, snapshot("dust.charge"));
        let part = h.call("field_bake", &ask)?.0;
        assert_eq!(part["refresh"]["upstream"], json!(["wall.distance"]));
        assert_eq!(part["refresh"]["refreshed"], plan["refresh"]["planned"]);
        assert_eq!(
            part["stale_channels"],
            json!(["dust.weight", "wall.normal"])
        );
        let new = snapshot("dust.charge");
        assert_ne!(new, old);
        let all = h.call("field_bake", &json!({"source":"refresh"}))?.0;
        assert_eq!(all["stale_channels"], json!([]));
        assert_eq!(snapshot("dust.tint"), brush);
        let fresh = h.call("field_bake", &ask)?.0;
        assert_eq!(fresh["refresh"]["unchanged"], json!(["dust.charge"]));
        assert_eq!(fresh["revision"], all["revision"]);
        assert!(
            h.call(
                "field_bake",
                &json!({"source":"refresh","channels":["dust.tint"]})
            )
            .is_err()
        );
        h.call("field_bake", &args)?;
        assert_eq!(new, snapshot("dust.charge"));
        Ok(())
    }

    #[test]
    fn refresh_rechecks_dependencies_and_untrusted_input() -> Res<()> {
        let root = Temp::new();
        let h = Host::new(&root.0, false, None)?;
        let graph = |input: &str| {
            json!({"system":{"backend":"cpu","attributes":{"heat":0},
            "emitters":[{"name":"pilot","update":[{"op":"sample","target":"heat","channel":input}]}]}})
        };
        h.call("simulation_graph_set", &graph("loop.count"))?;
        h.call(
            "field_bake",
            &json!({"source":"particles","emitter":"pilot","grid":5,"prefix":"loop.",
            "channels":["count"],"inject":false,"first":0,"last":1}),
        )?;
        let ask = json!({"source":"refresh"});
        let error = || h.call("field_bake", &ask).unwrap_err();
        assert!(error().contains("Cyclic"));
        h.call("simulation_graph_set", &graph("external"))?;
        assert!(error().contains("Missing field external"));
        h.call(
            "field_write",
            &json!({"channel":"external","shape":"uniform","grid":4,"value":[1.]}),
        )?;
        let done = h.call("field_bake", &ask)?.0;
        assert_eq!(done["channels"]["loop.count"]["reads"], json!(["external"]));
        assert_eq!(done["stale_channels"], json!([]));
        for arg in [
            json!({"source":"refresh","first":0}),
            json!({"source":"refresh","channels":[]}),
            json!({"source":"refresh","channels":["missing"]}),
            json!({"source":"refresh","grid":4}),
        ] {
            assert!(h.call("field_bake", &arg).is_err());
        }
        let bank = serde_json::to_value(h.view()?.p.channels).unwrap();
        for (k, v) in [
            ("prefix", json!("elsewhere.")),
            ("input", json!("oops")),
            ("command", json!("project_open")),
            ("source", json!("refresh")),
            ("step", json!(0)),
            ("gain", json!(1e8)),
        ] {
            let mut bad = bank.clone();
            bad["loop.count"]["stamp"]["recipe"][k] = v;
            assert!(serde_json::from_value::<Channels>(bad).is_err(), "{k}");
        }
        h.call(
            "simulation_graph_set",
            &json!({"system":{"emitters":[{"name":"other"}]}}),
        )?;
        assert!(error().contains("Missing source emitter"));
        Ok(())
    }

    #[test]
    fn refresh_rolls_back_on_second_group_and_bounds_work() -> Res<()> {
        let root = Temp::new();
        let h = Host::new(&root.0, false, None)?;
        h.call(
            "simulation_graph_set",
            &json!({"system":{"emitters":[{}],"colliders":[{"shape":"sphere","material":8}]}}),
        )?;
        let add = |prefix: &str, channel: &str| {
            h.call(
                "field_bake",
                &json!({"source":"colliders","grid":5,
            "channels":[channel],"first":0,"last":1,"prefix":prefix}),
            )
        };
        add("a.", "distance")?;
        add("b.", "material")?;
        h.call(
            "simulation_patch",
            &json!({"values":{"colliders":[{"shape":"sphere","material":u32::MAX,"radius":0.5}]}}),
        )?;
        let before = h.view()?.p.channels;
        let ask = json!({"source":"refresh"});
        let err = h.call("field_bake", &ask).unwrap_err();
        assert!(err.contains("b.material"), "{err}");
        assert_eq!(h.view()?.p.channels, before);
        let mut p = h.view()?.p;
        let mut map = current(&p);
        map.get_mut("b.material")
            .unwrap()
            .stamp
            .as_mut()
            .unwrap()
            .recipe = None;
        p.channels = Some(Arc::new(Channels::new(map)?));
        assert!(
            bake(&h, &mut p, &ask)
                .unwrap_err()
                .contains("no saved bake recipe")
        );
        for i in 0..MAX_BATCHES {
            add(&format!("f{i}."), "distance")?;
        }
        h.call(
            "simulation_patch",
            &json!({"values":{"colliders":[{"shape":"sphere","material":8,"radius":0.75}]}}),
        )?;
        let error = h.call("field_bake", &ask).unwrap_err();
        assert!(error.contains("bake groups"), "{error}");
        Ok(())
    }
}
