// SPDX-License-Identifier: GPL-3.0-only
//! Bounded search dimensions in the native parameter model. A dimension can
//! also address a single key (fire@16), an RGB channel or an active source.
use super::*;
use crate::layers::Content;
use std::collections::BTreeSet;

#[derive(Clone, Debug)]
enum Kind {
    Scalar,
    Color(String, usize),
    Key(usize, usize),
    Source,
    Strip,
}
#[derive(Clone, Debug)]
struct Axis {
    name: String,
    kind: Kind,
    integer: bool,
    low: f64,
    high: f64,
    current: f64,
}
impl Axis {
    fn limits(mut self, limits: &Value) -> Res<Self> {
        let [lo, hi] =
            read::<[f64; 2]>(limits).map_err(|_| format!("{}. Expected [min,max]", self.name))?;
        let eps = 1e-6;
        if lo < self.low - eps
            || hi > self.high + eps
            || lo > hi
            || self.integer && (lo.fract() != 0. || hi.fract() != 0.)
        {
            return Err(format!(
                "{} requires an ordered range within [{},{}]",
                self.name, self.low, self.high
            ));
        }
        self.low = lo;
        self.high = hi;
        Ok(self)
    }
    fn bound(&self, n: f64) -> f64 {
        let x = n.clamp(self.low, self.high);
        if self.integer { x.round() } else { x }
    }
    fn json(&self, n: f64) -> Value {
        if self.integer {
            json!(self.bound(n) as i64)
        } else {
            json!(self.bound(n) as f32)
        }
    }
}

struct Context {
    id: u32,
    schema: Value,
    source: Value,
    frames: usize,
}
impl Context {
    fn new(p: &Project, id: u32) -> Res<Self> {
        p.stack.unlocked(id)?;
        let (schema, source, frames) = if id == 0 {
            (spec::parameters(p), Value::Null, p.frames)
        } else {
            let l = p.stack.layer(id).ok_or("Unknown layer")?;
            match &l.content {
                Content::Effect(e) => (spec::parameters(e), Value::Null, e.frames),
                Content::Particles(e) => {
                    let mut q = e.clone();
                    q.texture = None;
                    (Value::Null, json!(q), p.layer_source_length(id))
                }
                Content::Jet(e) => (
                    Value::Null,
                    json!({"radius":e.radius,"density":e.density,"heat":e.heat,"fuel":e.fuel,"swirl":e.swirl,"turbulence":e.turbulence,"velocity":e.velocity}),
                    p.layer_source_length(id),
                ),
                Content::Liquid(e) => (Value::Null, json!(e), p.layer_source_length(id)),
                Content::Vdb(_) => (Value::Null, Value::Null, p.layer_source_length(id)),
            }
        };
        Ok(Self {
            id,
            schema,
            source,
            frames,
        })
    }
    fn axis(&self, p: &Project, name: &str) -> Res<Axis> {
        let strip = p.stack.get(self.id).unwrap();
        let base_name = name.split('@').next().unwrap_or(name);
        if self.id != 0 && matches!(base_name, "zoom" | "pan" | "offset" | "yaw" | "elevation") {
            return Err("The parent camera overrides effect-layer cameras. Search pose.scale, pose.shift_x or pose.shift_y.".into());
        }
        let (kind, current, low, high, integer) = if let Some((k, f)) = name.rsplit_once('@') {
            let frame = f.parse::<usize>().map_err(err)?;
            let i = spec::PARAMS
                .iter()
                .position(|x| *x == k)
                .ok_or("Unknown animated parameter")?;
            if frame >= self.frames || self.schema[k]["type"] == "rgb" {
                return Err("Use a numeric curve key within the source timeline".into());
            }
            let q = effect(p, self.id).ok_or("Curve search requires an effect layer")?;
            (
                Kind::Key(i, frame),
                q.curves[i].sample(frame as f32).round() as f64,
                0.,
                crate::animation::KEY_MAX as f64,
                true,
            )
        } else if let Some((k, c)) = name.rsplit_once('.')
            && matches!(c, "r" | "g" | "b")
            && self.schema[k]["type"] == "rgb"
        {
            let channel = match c {
                "r" => 0,
                "g" => 1,
                _ => 2,
            };
            (
                Kind::Color(k.into(), channel),
                self.schema[k]["value"][channel].as_f64().unwrap(),
                0.,
                255.,
                true,
            )
        } else if matches!(
            name,
            "pose.scale"
                | "pose.opacity"
                | "pose.gain"
                | "pose.shift_x"
                | "pose.shift_y"
                | "playback"
        ) {
            if matches!(name, "pose.opacity" | "pose.gain") && !strip.keys.is_empty() {
                return Err("Use an unkeyed strip for pose search".into());
            }
            let (v, l, h) = match name {
                "pose.shift_x" | "pose.shift_y" => (0., -2., 2.),
                "pose.scale" => {
                    let mut low = 0.01_f64;
                    let mut high = 16_f64;
                    for key in strip.keys.values() {
                        let ratio = strip.pose.scale as f64 / key.scale as f64;
                        low = low.max(0.01 * ratio);
                        high = high.min(16. * ratio);
                    }
                    (strip.pose.scale, low, high)
                }
                "pose.opacity" => (strip.pose.opacity, 0., 1.),
                "pose.gain" => (strip.pose.gain, 0., 10.),
                _ => (strip.speed, 0.01, 10.),
            };
            (Kind::Strip, v as f64, l, h, false)
        } else if self.schema[name]["value"].is_number() && name != "shading.mist_tail" {
            let spec = &self.schema[name];
            let [lo, hi] = read::<[f64; 2]>(&spec["range"])?;
            (
                Kind::Scalar,
                spec["value"].as_f64().unwrap(),
                lo,
                hi,
                spec["type"] == "integer",
            )
        } else {
            let v = self
                .source
                .pointer(&spec::ptr(name))
                .and_then(Value::as_f64)
                .ok_or_else(|| format!("Unavailable search axis {name}"))?;
            let jet = self.source.get("velocity").is_some();
            let (lo, hi) = match name {
                _ if self.source.get("cells").is_some() => {
                    let (_, _, min, max, _) = crate::liquid::CONTROLS
                        .iter()
                        .find(|q| q.0 == name)
                        .ok_or_else(|| format!("Unsupported liquid axis {name}"))?;
                    (*min as f64, *max as f64)
                }
                "count" => (0., 60000.),
                "duration" => (0., project::MAX_FRAMES as f64),
                "life" => (1., 240.),
                "radius" if jet => (0.001, 2.),
                "radius" | "height" | "width" | "flow" | "occlusion" => (0., 4.),
                "size" => (0.01, 256.),
                "spread" => (0., 180.),
                "trail" => (0., 32.),
                "opacity" | "drag" | "bounce" | "softness" => (0., 1.),
                "glow" => (0., 5.),
                "speed" | "lift" => (-0.5, 0.5),
                "turbulence" if !jet => (0., 0.04),
                "turbulence" | "density" | "heat" | "fuel" => (0., 10.),
                "swirl" => (-10., 10.),
                "vortex" | "velocity.0" | "velocity.1" | "velocity.2" => (-1., 1.),
                _ => return Err(format!("Unsupported source axis {name}")),
            };
            (
                Kind::Source,
                v,
                lo,
                hi,
                matches!(name, "count" | "duration"),
            )
        };
        Ok(Axis {
            name: name.into(),
            kind,
            integer,
            current,
            low,
            high,
        })
    }
}
fn effect(p: &Project, id: u32) -> Option<&Project> {
    if id == 0 {
        return Some(p);
    }
    if let Content::Effect(e) = &p.stack.layer(id)?.content {
        Some(e)
    } else {
        None
    }
}
fn source_axis(p: &mut Project, id: u32, k: &str, v: f32) -> Res<()> {
    let l = p.stack.layer_mut(id).ok_or("Unknown source")?;
    match &mut l.content {
        Content::Liquid(q) => *q.channel(k).ok_or("Unknown liquid axis")? = v,
        Content::Particles(q) => match k {
            "count" => q.count = v as u32,
            "duration" => q.duration = v as u32,
            "life" => q.life = v,
            "radius" => q.radius = v,
            "height" => q.height = v,
            "width" => q.width = v,
            "flow" => q.flow = v,
            "occlusion" => q.occlusion = v,
            "size" => q.size = v,
            "spread" => q.spread = v,
            "trail" => q.trail = v,
            "opacity" => q.opacity = v,
            "drag" => q.drag = v,
            "bounce" => q.bounce = v,
            "softness" => q.softness = v,
            "glow" => q.glow = v,
            "speed" => q.speed = v,
            "lift" => q.lift = v,
            "turbulence" => q.turbulence = v,
            "vortex" => q.vortex = v,
            _ => return Err(format!("No particle axis {k}")),
        },
        Content::Jet(q) => match k {
            "radius" => q.radius = v,
            "turbulence" => q.turbulence = v,
            "density" => q.density = v,
            "heat" => q.heat = v,
            "fuel" => q.fuel = v,
            "swirl" => q.swirl = v,
            "velocity.0" => q.velocity[0] = v,
            "velocity.1" => q.velocity[1] = v,
            "velocity.2" => q.velocity[2] = v,
            _ => return Err(format!("No jet axis {k}")),
        },
        _ => return Err("No source controls".into()),
    }
    Ok(())
}

pub(super) struct Space {
    layer: u32,
    axes: Vec<Axis>,
    seed: u32,
    vary: bool,
    only_layer: bool,
    style: String,
}
fn noise(seed: u32, sequence: usize, axis: usize) -> f64 {
    let mut x = seed.wrapping_add((sequence as u32).wrapping_mul(0x9e3779b9))
        ^ (axis as u32).wrapping_mul(0x85ebca6b);
    x = (x ^ (x >> 16)).wrapping_mul(0x7feb352d);
    x = (x ^ (x >> 15)).wrapping_mul(0x846ca68b);
    (x ^ (x >> 16)) as f64 / u32::MAX as f64
}

fn defaults(
    ctx: &Context,
    p: &Project,
    style: &str,
    fit: bool,
    targets: &targets::Objective,
) -> Vec<String> {
    let mut layout = vec![];
    if fit && ctx.id != 0 {
        if targets.wants(&["width_px", "height_px", "width_tiles", "coverage"]) {
            layout.push("pose.scale")
        }
        if targets.wants(&["center_x_px"]) {
            layout.push("pose.shift_x")
        }
        if targets.wants(&["center_y_px"]) {
            layout.push("pose.shift_y")
        }
    }
    if ctx.source.is_object() {
        if !layout.is_empty() {
            return layout.into_iter().map(str::to_owned).collect();
        }
        return if ctx.source.get("cells").is_some() {
            vec![
                "speed",
                "spread",
                "turbulence",
                "tension",
                "foam",
                "glint",
                "mist",
            ]
        } else if ctx.source.get("velocity").is_some() {
            vec![
                "radius",
                "density",
                "fuel",
                "velocity.1",
                "turbulence",
                "swirl",
            ]
        } else {
            vec![
                "count",
                "speed",
                "size",
                "life",
                "spread",
                "opacity",
                "glow",
                "turbulence",
            ]
        }
        .into_iter()
        .map(str::to_owned)
        .collect();
    }
    let Some(q) = effect(p, ctx.id) else {
        if layout.is_empty() {
            layout.push("playback")
        }
        return layout.into_iter().map(str::to_owned).collect();
    };
    let mut names = layout;
    if fit {
        if ctx.id == 0
            && targets.wants(&[
                "width_px",
                "height_px",
                "width_tiles",
                "coverage",
                "normalized_coverage",
            ])
        {
            names.push("zoom")
        }
        if ctx.id == 0 && targets.wants(&["center_x_px"]) {
            names.push("pan")
        }
        if ctx.id == 0 && targets.wants(&["center_y_px"]) {
            names.push("offset")
        }
        if targets.wants(&[
            "peak_frame",
            "tail_ratio",
            "first_visible",
            "last_visible",
            "peak_light_frame",
            "fire_peak_frame",
            "smoke_peak_frame",
            "normalized_coverage",
            "motion",
        ]) {
            names.push("playback")
        }
        if targets.wants(&["fire", "smoke", "brightness", "contrast", "overexposed"]) {
            if q.orb.enabled {
                names.extend(["orb.power", "orb.core", "orb.density"])
            }
            if q.electric.enabled {
                names.extend(["electric.power", "electric.width", "electric.glow"])
            }
            if q.shading.show_fire || q.shading.show_smoke {
                names.extend(["light", "fire", "smoke", "shading.glow"])
            }
            if q.fx.wave {
                names.push("fx.intensity")
            }
        }
        if targets.wants(&["branches", "complexity"]) {
            names.extend(["spikes", "shading.breakup", "shading.billows", "detail"])
        }
        if targets.wants(&["red", "green", "blue"]) {
            if q.orb.enabled {
                names.extend(["orb.tint.r", "orb.tint.g", "orb.tint.b"])
            } else if q.electric.enabled {
                names.extend(["electric.color.r", "electric.color.g", "electric.color.b"])
            } else {
                names.extend(["flame.r", "flame.g", "flame.b", "ash.r", "ash.g", "ash.b"])
            }
        }
        if !names.is_empty() {
            return names.into_iter().map(str::to_owned).collect();
        }
    }
    if style == "timing" {
        names.extend(["playback", "decay", "fluid.burn", "fx.duration"])
    }
    if style == "lighting" {
        names.extend([
            "light",
            "shading.glow",
            "shading.shadow",
            "shading.warmth",
            "detail",
        ])
    }
    if q.orb.enabled && matches!(style, "balanced" | "energy") {
        names.extend([
            "orb.radius",
            "orb.streak",
            "orb.power",
            "orb.breakup",
            "orb.core",
            "orb.spin",
            "orb.density",
        ])
    }
    if q.electric.enabled && matches!(style, "balanced" | "energy") {
        names.extend([
            "electric.power",
            "electric.branches",
            "electric.roughness",
            "electric.glow",
            "electric.width",
            "electric.scatter",
        ])
    }
    if q.fx.wave && matches!(style, "balanced" | "wave" | "muzzle") {
        names.extend(["fx.radius", "fx.intensity", "fx.width", "fx.duration"]);
        if q.fx.vapor {
            names.push("fx.vapor_lift")
        }
    }
    if q.shading.show_fire && matches!(style, "balanced" | "fire" | "muzzle") {
        names.extend([
            "fire",
            "shading.warmth",
            "shading.glow",
            "shading.breakup",
            "spikes",
            "detail",
            "fluid.burn",
            "fluid.eddy",
        ])
    }
    if q.shading.show_smoke && matches!(style, "balanced" | "smoke") {
        names.extend([
            "smoke",
            "shading.shadow",
            "shading.billows",
            "lift",
            "curl",
            "decay",
            "detail",
            "fluid.micro",
        ])
    }
    if q.shading.show_sparks && matches!(style, "balanced" | "particles" | "muzzle") {
        names.extend(["shading.sparks", "fx.trail", "fx.size", "fx.fan"])
    }
    if names.is_empty() {
        names.extend([if ctx.id == 0 { "zoom" } else { "pose.scale" }, "playback"])
    }
    let mut seen = BTreeSet::new();
    names
        .into_iter()
        .filter(|k| seen.insert(*k))
        .map(str::to_owned)
        .collect()
}

impl Space {
    pub(super) fn new(
        p: &Project,
        a: &Value,
        objective: &targets::Objective,
        fit: bool,
    ) -> Res<Self> {
        let layer = field(a, "layer", 0_u32)?;
        let ctx = Context::new(p, layer)?;
        let style = a["style"].as_str().unwrap_or("balanced");
        if !matches!(
            style,
            "balanced"
                | "fire"
                | "smoke"
                | "energy"
                | "wave"
                | "muzzle"
                | "lighting"
                | "particles"
                | "timing"
        ) {
            return Err("style = balanced, fire, smoke, energy, wave, muzzle, lighting, particles or timing".into());
        }
        let strength = field(a, "strength", 0.42_f64)?;
        if !(0.01..=1.).contains(&strength) {
            return Err("strength must be 0.01..1".into());
        }
        let locks: Vec<String> = field(a, "locks", vec![])?;
        for name in &locks {
            if !matches!(name.as_str(), "seed" | "colors" | "curves")
                && ctx.schema[name]["type"] != "rgb"
                && ctx.axis(p, name).is_err()
            {
                return Err(format!("Unknown lock {name}"));
            }
        }
        let explicit = a.get("bounds").is_some();
        let names: Vec<String> = if let Some(bounds) = a["bounds"].as_object() {
            bounds.keys().cloned().collect()
        } else {
            defaults(&ctx, p, style, fit, objective)
        };
        if names.is_empty() || explicit && names.len() > 32 {
            return Err("Use 1..32 search axes".into());
        }
        let mut axes = vec![];
        for name in names {
            let mut axis = ctx.axis(p, &name)?;
            if locks.iter().any(|k| {
                k == &name
                    || name.starts_with(&format!("{k}@"))
                    || matches!(&axis.kind,Kind::Color(key,_) if key==k)
                    || (k == "curves" && matches!(axis.kind, Kind::Key(..)))
                    || (k == "colors" && matches!(axis.kind, Kind::Color(..)))
            }) {
                if explicit {
                    return Err(format!("Both locked and searched: {name}"));
                }
                continue;
            }
            if explicit {
                axis = axis.limits(&a["bounds"][&name])?
            } else {
                let size = (axis.high - axis.low).abs();
                let scale = match name.as_str() {
                    "pan" | "offset" | "pose.shift_x" | "pose.shift_y" => 0.8,
                    "playback" | "zoom" | "pose.scale" if fit => axis.current.abs() * 1.7,
                    _ => axis.current.abs().max(size * 0.025),
                };
                let radius = (strength * scale).max(if axis.integer { 1. } else { 0. });
                axis.low = (axis.current - radius).max(axis.low);
                axis.high = (axis.current + radius).min(axis.high);
                if axis.integer {
                    axis.low = axis.low.ceil();
                    axis.high = axis.high.floor()
                }
                if axis.low >= axis.high {
                    continue;
                }
            }
            axes.push(axis)
        }
        let vary = field(a, "vary_seed", !fit && !explicit)? && !locks.iter().any(|s| s == "seed");
        if vary && axes.iter().any(|axis| axis.name == "seed") {
            return Err("Use seed bounds or vary_seed, not both".into());
        }
        if !vary && axes.is_empty() {
            return Err("No unlocked search axes".into());
        }
        Ok(Self {
            layer,
            axes,
            seed: field(a, "seed", p.seed)?,
            vary,
            only_layer: a.get("layer").is_some(),
            style: style.into(),
        })
    }

    pub(super) fn description(&self) -> Value {
        let mut bounds = json!({});
        for axis in &self.axes {
            bounds[&axis.name] = json!([axis.low, axis.high])
        }
        json!({"layer":self.layer,"style":self.style,"seed":self.seed,"vary_seed":self.vary,"bounds":bounds})
    }
    pub(super) fn baseline(&self) -> Value {
        let mut values = json!({});
        for axis in &self.axes {
            values[&axis.name] = json!(axis.current)
        }
        values
    }
    pub(super) fn within(&self, changes: &Value) -> bool {
        self.axes.iter().all(|x| {
            changes[&x.name]
                .as_f64()
                .is_some_and(|n| n >= x.low - 1e-6 && n <= x.high + 1e-6)
        })
    }
    pub(super) fn propose(
        &self,
        p: &Project,
        parent: &review::Card,
        round: usize,
        slot: usize,
        sequence: usize,
    ) -> Res<(Project, Value)> {
        let mut values = json!({});
        let guided = parent.stats["suggest"].as_object();
        let step = 0.53_f64.powi(round as i32);
        let exploit = if round == 0 { slot == 1 } else { slot == 0 };
        for (i, axis) in self.axes.iter().enumerate() {
            let x = parent.changes[&axis.name].as_f64().unwrap_or(axis.current);
            let noise = noise(self.seed, sequence, i + 3);
            let movement = (axis.high - axis.low) * step;
            let suggestion = guided
                .and_then(|g| g.get(&axis.name))
                .and_then(Value::as_f64);
            let proposed = if exploit && suggestion.is_some() {
                suggestion.unwrap()
            } else if exploit && guided.is_some_and(|g| !g.is_empty()) {
                x
            } else if round == 0 {
                // Antithetic, stratified probes on each dimension.
                let j = if slot % 2 == 0 { 1. - noise } else { noise };
                let unit = match slot {
                    1 if self.axes.len() == 1 => 0.5,
                    2 if self.axes.len() == 1 => 0.,
                    3 if self.axes.len() == 1 => 1.,
                    _ => (j + (slot as f64 * 0.61803398875)).fract(),
                };
                axis.low + unit * movement
            } else {
                let base = suggestion.map_or(x, |v| x * 0.7 + v * 0.3);
                base + (noise * 2. - 1.) * movement * 0.58
            };
            values[&axis.name] = axis.json(proposed);
        }
        if self.vary {
            let seed = if round > 0 && slot % 3 != 2 {
                parent.changes["_seed"]
                    .as_u64()
                    .map(|s| s as u32)
                    .unwrap_or(p.seed)
            } else {
                (noise(self.seed, sequence, 1) * 999999.) as u32
            };
            values["_seed"] = json!(seed);
        }
        let q = self.materialize(p, &values)?;
        Ok((q, values))
    }
    fn materialize(&self, p: &Project, values: &Value) -> Res<Project> {
        let seed = values["_seed"].as_u64().map(|s| s as u32);
        let mut q = if let Some(seed) = seed
            && !self.only_layer
        {
            crate::batch::seeded(p, seed)
        } else {
            p.clone()
        };
        let mut changes = json!({});
        if self.only_layer
            && let Some(seed) = seed
        {
            if self.layer == 0 {
                q.seed = seed
            } else {
                let layer = q.stack.layer_mut(self.layer).unwrap();
                layer.strip.seed = seed;
                if let Content::Effect(e) = &mut layer.content {
                    e.seed = seed
                }
            }
        }
        for axis in &self.axes {
            let k = &axis.name;
            let val = values[k].clone();
            let n = val.as_f64().ok_or("Expected a numeric probe")?;
            match &axis.kind {
                Kind::Key(i, frame) => {
                    let curve = &mut studio_api::effect_mut(&mut q, self.layer)?.curves[*i];
                    curve.set(*frame, n as u16, curve.ease(*frame))
                }
                Kind::Scalar => changes[k] = val,
                Kind::Color(key, idx) => {
                    if changes[key].is_null() {
                        let flat = effect(&q, self.layer).unwrap().flat();
                        changes[key] = json!(flat).pointer(&spec::ptr(key)).unwrap().clone();
                    }
                    changes[key][*idx] = val
                }
                Kind::Strip => {
                    let strip = q.stack.get_mut(self.layer).unwrap();
                    match k.as_str() {
                        "pose.scale" => {
                            let ratio = n as f32 / strip.pose.scale;
                            for key in strip.keys.values_mut() {
                                key.scale *= ratio
                            }
                            strip.pose.scale = n as f32;
                        }
                        "pose.shift_x" | "pose.shift_y" => {
                            let camera = p.evaluated(p.source_head(p.first));
                            let (right, up, _) = camera.basis();
                            let dir = if k == "pose.shift_x" { right } else { -up };
                            let delta = (dir * (n as f32 / camera.zoom.max(0.1))).to_array();
                            for pose in
                                std::iter::once(&mut strip.pose).chain(strip.keys.values_mut())
                            {
                                for (v, d) in pose.position.iter_mut().zip(delta) {
                                    *v += d
                                }
                            }
                        }
                        "pose.opacity" => strip.pose.opacity = n as f32,
                        "pose.gain" => strip.pose.gain = n as f32,
                        _ => strip.speed = n as f32,
                    }
                }
                Kind::Source => source_axis(&mut q, self.layer, k, n as f32)?,
            }
        }
        if changes.as_object().is_some_and(|obj| !obj.is_empty()) {
            let e = studio_api::effect_mut(&mut q, self.layer)?;
            studio_api::patch_effect(e, &changes)?;
            let seed = e.seed;
            if self.layer != 0 {
                q.stack.get_mut(self.layer).unwrap().seed = seed
            }
        }
        if !q.valid() {
            return Err(
                "Probe exceeds project limits. Check coupled bounds or layer timing.".into(),
            );
        }
        Ok(q)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_search_axes_in_every_preset() {
        let temp = crate::reference::Temp::new();
        let h = Host::new(&temp.0, false, None).unwrap();
        for n in 0..project::PRESETS.len() {
            let p = Project::preset(n);
            let objective =
                targets::Objective::new(&h, &p, &json!({}), &mut vec![p.first, p.last], false)
                    .unwrap();
            for style in [
                "balanced",
                "energy",
                "fire",
                "smoke",
                "lighting",
                "wave",
                "timing",
                "muzzle",
                "particles",
            ] {
                let space = Space::new(&p, &json!({"style":style}), &objective, false).unwrap();
                let mut axes = json!({});
                for dim in &space.axes {
                    axes[&dim.name] = dim.json((dim.low + dim.high) * 0.5)
                }
                let q = space
                    .materialize(&p, &axes)
                    .unwrap_or_else(|e| panic!("preset={n} style={style} {axes} {e}"));
                assert_eq!(q.shading.sun, p.shading.sun);
                assert_eq!(q.ash, p.ash);
                assert_eq!(q.yaw, p.yaw);
            }
        }
    }
}
