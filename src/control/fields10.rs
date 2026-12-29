// SPDX-License-Identifier: GPL-3.0-only
//! In-session field inspection and transactional exchange. A bake freezes
//! the prior input bank and publishes *all* requested channels together.
use super::*;
use crate::field::{self as bank, Channels, GridChannel, GridKey, Injection};
use glam::{Vec3, Vec4};
use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};
type Grids = BTreeMap<String, GridChannel>;
mod rebake;

pub(super) const TOOLS: &[(&str, bool, &str, &str)] = &[
    (
        "fluid_settings",
        false,
        "Configure a gas solver on the project or layer. profile=cinematic | burst | oil | wood | mist | fast. Optional values patches Fluid, for example {adaptive_steps:4,front:1.2,scatter_passes:3,phase:0.35}. See field_info. Keeps existing jets and curves.",
        "layer:i profile:s values:obj dry_run:b",
    ),
    (
        "field_info",
        true,
        "Inspect volumes, supported channels, shared colliders, current gas settings and budgets. stale_channels lists snapshots to rebuild explicitly with field_bake. Check reads and rebuild upstream first. Gas probes use the primary solver's local frame in [-1,1]^3.",
        "",
    ),
    (
        "field_write",
        false,
        "Create a custom channel in the simulation volume. channel name and value list with 1..4 components. shape=sphere,box,torus,uniform,vortex,sdf_sphere,sdf_box. Optional keys=[{frame,center,value,radius,...}] are linearly interpolated. injection=density,temperature,fuel,velocity,oxygen or none. clear=true removes one named channel or all. Grid 4..64.",
        "channel:s value:numbers shape:s center:xyz radius:n extent:xyz width:n axis:xyz falloff:n grid:i keys:objects hold:b injection:s gain:n clear:b dry_run:b",
    ),
    (
        "field_bake",
        false,
        "Bake selected channels on grid 4..64. source=gas (native reads), particles (optional emitter), liquid (layer ID), colliders (distance, normal, velocity, present; optional material 0..32767, collider, water). first..last inclusive, step and hold. Particles default to injecting density, temperature, velocity, fuel. attributes maps channels to particle attributes or components like color.a. average lists averaged channels (vectors by default). gain maps channels to scale factors. Prefix separates names. Replaces same-name channels atomically. source=refresh rebuilds stale saved outputs in dependency order. Optional channels are full saved names. dry_run=true validates and returns the refresh plan without solving. No other bake options in refresh mode.",
        "source:s! channels:strings grid:i layer:i first:i last:i step:i hold:b prefix:s emitter:s inject:b attributes:obj average:strings gain:obj dry_run:b",
    ),
    (
        "field_probe",
        true,
        "Probe one point [x,y,z] or points as flat xyz triples in [-1,1]. source=gas reads native solver fields. colliders queries live world distance, normal, velocity, material, collider, water, present. Use present=0 for no active surface. bank reads saved channels. liquid and particles sample a temporary grid 4..64 without writing a bake. Optional layer for liquid or emitter for particles.",
        "source:s frame:i point:xyz points:numbers channels:strings channel:s grid:i layer:i emitter:s attributes:obj average:strings gain:obj",
    ),
    (
        "field_slice",
        true,
        "Render a scalar or vector cross section. source=gas (live), colliders (live surface, defaults to distance), bank (saved), liquid (optional layer) or particles (optional emitter). Liquid/particle queries use a temporary grid 4..64. axis=x,y,z is the plane normal, position -1..1. size 32..512. component=x,y,z,w or magnitude. scale fixes the color range.",
        "source:s channel:s axis:s position:n frame:i size:i component:s scale:n grid:i layer:i emitter:s attributes:obj average:strings gain:obj",
    ),
];

const GAS: [(&str, usize, usize); 10] = [
    ("velocity", 0, 3),
    ("pressure", 3, 1),
    ("density", 4, 1),
    ("temperature", 5, 1),
    ("fuel", 6, 1),
    ("tracer", 7, 1),
    ("oxygen", 8, 1),
    ("reaction", 9, 1),
    ("vorticity", 10, 1),
    ("speed", 11, 1),
];
const LIQUID: [(&str, usize, usize); 6] = [
    ("velocity", 0, 3),
    ("wetness", 3, 1),
    ("distance", 4, 1),
    ("foam", 5, 1),
    ("height", 6, 1),
    ("mist", 7, 1),
];
const COLLIDERS: [(&str, usize, usize); 7] = [
    ("distance", 0, 1),
    ("normal", 1, 3),
    ("velocity", 4, 3),
    ("material", 7, 1),
    ("collider", 8, 1),
    ("water", 9, 1),
    ("present", 10, 1),
];
const FAR_DISTANCE: f32 = 4.; // More than the diagonal of the probe volume.
const COLLIDER_WORK: usize = 64_000_000;
const COLLIDER_TRIANGLES: usize = 128_000_000;
const COLLIDER_BUILD: usize = 16_000_000;
const NO_SURFACES: &str = "No active collider on the sampled frames. Check simulation_graph_set.system.colliders, enable mesh slots or change the interval.";

const PARTICLES: [&str; 5] = ["density", "temperature", "fuel", "velocity", "count"];

pub(super) fn refresh(h: &Host, p: &mut Project) -> Res<()> {
    let Some(link) = p.exchange.as_ref().filter(|x| x.options.auto) else {
        return Ok(());
    };
    if p.stack.layer(link.options.layer).is_none() {
        p.exchange = None;
        return Ok(());
    }
    if !link.enabled(p) || !link.stale(p) {
        return Ok(());
    }
    let options = link.options.clone();
    let mut lock = h.preview_gpu()?;
    let gpu = graphics::gpu(&h.0.gpu, &mut lock, p)?;
    gpu.exchange(p, options, &mut || !h.0.closed.load(Relaxed))?;
    Ok(())
}
fn summary(p: &Project) -> Value {
    bank::info(p)
}
fn current(p: &Project) -> BTreeMap<String, GridChannel> {
    p.channels
        .as_ref()
        .map(|b| b.map().clone())
        .unwrap_or_default()
}
fn size(a: &Value) -> Res<usize> {
    let n = field(a, "grid", 32usize)?;
    if !(4..=64).contains(&n) {
        return Err("Choose grid 4..64".into());
    }
    Ok(n)
}
fn centers(n: usize) -> Vec<Vec3> {
    (0..n.pow(3))
        .map(|i| {
            (Vec3::new((i % n) as f32, (i / n % n) as f32, (i / (n * n)) as f32) + 0.5)
                * (2. / n as f32)
                - 1.
        })
        .collect()
}
fn publish(p: &mut Project, data: BTreeMap<String, GridChannel>) -> Res<Response> {
    p.channels = if data.is_empty() {
        None
    } else {
        Some(Arc::new(Channels::new(data)?))
    };
    reply(summary(p))
}
#[derive(Clone, serde::Deserialize, serde::Serialize)]
#[serde(default, deny_unknown_fields)]
struct Brush {
    frame: usize,
    shape: String,
    value: Vec<f32>,
    center: [f32; 3],
    radius: f32,
    extent: [f32; 3],
    width: f32,
    axis: [f32; 3],
    falloff: f32,
}
impl Default for Brush {
    fn default() -> Self {
        Self {
            frame: 0,
            shape: "sphere".into(),
            value: vec![1.],
            center: [0.; 3],
            radius: 0.4,
            extent: [0.5; 3],
            width: 0.09,
            axis: [0., 1., 0.],
            falloff: 0.07,
        }
    }
}
impl Brush {
    fn key(&self, points: &[Vec3], frames: usize) -> Res<GridKey> {
        let axis = Vec3::from(self.axis)
            .try_normalize()
            .ok_or("Nonzero axis required")?;
        let extent = Vec3::from(self.extent);
        let n = self.value.len();
        if self.frame >= frames
            || !(1..=4).contains(&n)
            || !(0.001..=12.).contains(&self.radius)
            || !(0.001..=12.).contains(&self.width)
            || !(0.0..=4.).contains(&self.falloff)
            || !axis.is_finite()
            || self.extent.iter().any(|v| !(0.001..=12.).contains(v))
            || self.center.iter().any(|v| v.abs() > 12. || !v.is_finite())
            || self.value.iter().any(|v| v.abs() > 1e6 || !v.is_finite())
        {
            return Err("Invalid brush frame, vector, shape dimensions or falloff".into());
        }
        if self.shape == "vortex" && n != 3 || self.shape.starts_with("sdf_") && n != 1 {
            return Err("Vortex needs a 3-component value, SDF needs a scalar".into());
        }
        let mut out = Vec::with_capacity(n * points.len());
        for p in points {
            let q = *p - Vec3::from(self.center);
            let h = q.dot(axis);
            let radial = q - h * axis;
            let d = match self.shape.as_str() {
                "sphere" | "sdf_sphere" | "vortex" => q.length() - self.radius,
                "box" | "sdf_box" => {
                    let l = q.abs() - extent;
                    l.max(Vec3::ZERO).length() + l.max_element().min(0.)
                }
                "torus" => h.hypot(radial.length() - self.radius) - self.width,
                "uniform" => -10.,
                _ => return Err("Unknown field shape".into()),
            };
            let k = if self.shape.starts_with("sdf_") {
                d
            } else if self.falloff == 0. {
                f32::from(d <= 0.)
            } else {
                let t = (0.5 - 0.5 * d / self.falloff).clamp(0., 1.);
                t * t * (3. - 2. * t)
            };
            if self.shape == "vortex" {
                let v = axis.cross(radial) * k / self.radius * Vec3::from_slice(&self.value);
                out.extend(v.to_array());
            } else {
                out.extend(self.value.iter().map(|v| v * k));
            }
        }
        GridKey::new(self.frame, &out)
    }
}
fn write(h: &Host, p: &mut Project, a: &Value) -> Res<Response> {
    let mut data = current(p);
    let name = match a.get("channel") {
        Some(v) => v
            .as_str()
            .filter(|n| bank::valid_name(n))
            .ok_or("Use a nonempty channel name up to 48 ASCII letters, digits, ., - or _")?,
        None => "",
    };
    if a["clear"] == true {
        if name.is_empty() {
            data.clear()
        } else if data.remove(name).is_none() {
            return Err("Unknown channel".into());
        }
        return publish(p, data);
    }
    if !bank::valid_name(name) {
        return Err("Use a channel name up to 48 letters, digits, ., - or _".into());
    }
    let grid = size(a)?;
    let mut params = json!({});
    for k in [
        "shape", "value", "center", "radius", "extent", "width", "axis", "falloff",
    ] {
        if let Some(v) = a.get(k) {
            params[k] = v.clone()
        }
    }
    let brush = read::<Brush>(&params)?;
    let points = centers(grid);
    let mut keys = vec![];
    let mut components = brush.value.len();
    if let Some(list) = a.get("keys") {
        let list = list.as_array().ok_or("keys must be an array")?;
        if list.is_empty() || list.len() > 128 {
            return Err("Use 1..128 keys".into());
        }
        for node in list {
            if h.0.closed.load(Relaxed) {
                return Err("Channel creation cancelled".into());
            }
            let mut b = brush.clone();
            if node.get("frame").is_none() {
                return Err("Key requires frame".into());
            }
            crate::bench::patch(&mut b, node)?;
            if keys.is_empty() {
                components = b.value.len()
            }
            if !(1..=4).contains(&components)
                || b.value.len() != components
                || components * points.len() * list.len() > bank::CHANNEL_BUDGET
            {
                return Err("Inconsistent component count or oversized field".into());
            }
            keys.push(b.key(&points, p.frames)?);
        }
    } else {
        keys.push(brush.key(&points, p.frames)?)
    }
    data.insert(
        name.into(),
        GridChannel {
            source: "custom".into(),
            stamp: None,
            grid,
            components,
            keys,
            hold: field(a, "hold", true)?,
            gain: field(a, "gain", 1.)?,
            injection: field(a, "injection", Injection::None)?,
        },
    );
    publish(p, data)
}
fn lookup<'a>(array: &'a [(&str, usize, usize)], name: &str) -> Res<(usize, usize)> {
    array
        .iter()
        .find(|q| q.0 == name)
        .map(|q| (q.1, q.2))
        .ok_or_else(|| format!("Unknown field {name:.48}"))
}
fn target(name: &str) -> Injection {
    match name {
        "density" => Injection::Density,
        "temperature" => Injection::Temperature,
        "fuel" => Injection::Fuel,
        "velocity" => Injection::Velocity,
        "oxygen" => Injection::Oxygen,
        _ => Injection::None,
    }
}
fn samples(gpu: &Gpu, p: &Project, f: usize, points: &[Vec3], h: &Host) -> Res<Vec<[f32; 12]>> {
    gpu.sample_gas(p, f, points, &mut || !h.0.closed.load(Relaxed))
}
fn gas(h: &Host, p: &Project, f: usize, points: &[Vec3]) -> Res<Vec<[f32; 12]>> {
    let mut lock = h.preview_gpu()?;
    let gpu = graphics::gpu(&h.0.gpu, &mut lock, p)?;
    samples(gpu, p, f, points, h)
}
fn amplitudes(a: &Value, k: &str, names: &[String]) -> Res<BTreeMap<String, f32>> {
    let v: BTreeMap<String, f32> = field(a, k, BTreeMap::new())?;
    if v.iter()
        .any(|(s, x)| !names.contains(s) || !x.is_finite() || x.abs() > 1e6)
    {
        return Err("Gain must name selected channels with finite multipliers up to ±1e6".into());
    }
    Ok(v)
}
// Resolve each attribute once before touching the simulation. Scalars,
// vectors and single components of either can all feed the same bake.
struct ParticleInput {
    attr: Option<String>,
    component: Option<usize>,
    width: usize,
    average: bool,
}
fn particle_inputs(
    p: &Project,
    a: &Value,
    names: &[String],
) -> Res<BTreeMap<String, ParticleInput>> {
    let s = p
        .simulation
        .as_ref()
        .ok_or("Set a simulation graph first")?;
    let attrs: BTreeMap<String, String> = field(a, "attributes", BTreeMap::new())?;
    let mean: Option<Vec<String>> = field(a, "average", None)?;
    if attrs
        .keys()
        .chain(mean.iter().flatten())
        .any(|name| !names.contains(name))
    {
        return Err("attributes and average must name selected channels".into());
    }
    let mut inputs = BTreeMap::new();
    for name in names {
        let key = attrs.get(name).unwrap_or(name);
        let (attr, component) = if let Some((attr, k)) = key.rsplit_once('.') {
            let c = match k {
                "x" | "r" => 0,
                "y" | "g" => 1,
                "z" | "b" => 2,
                "w" | "a" => 3,
                _ => return Err("Use .x, .y, .z, .w or the equivalent RGBA component".into()),
            };
            (attr, Some(c))
        } else {
            (key.as_str(), None)
        };
        let (attr, width) = if let Some(n) = s.particle_width(attr) {
            if component.is_some_and(|c| c >= n) {
                return Err(format!(
                    "Particle attribute {attr:.48} has only {n} components"
                ));
            }
            (
                Some(attr.to_owned()),
                if component.is_some() { 1 } else { n },
            )
        } else if !attrs.contains_key(name) && PARTICLES.contains(&name.as_str()) {
            (None, 1)
        } else {
            return Err(format!("Unknown particle attribute {key:.48}"));
        };
        let average = mean.as_ref().map_or(width > 1, |m| m.contains(name));
        inputs.insert(
            name.clone(),
            ParticleInput {
                attr,
                component,
                width,
                average,
            },
        );
    }
    Ok(inputs)
}
// Quadratic B-spline splat with partition of unity. Compute each weight
// once per particle. Average vectors by occupied mass, fading dry cells so
// a nearly absent sample cannot kick stagnant gas at the full stream speed.
fn deposit(
    h: &Host,
    p: &Project,
    a: &Value,
    frames: &[usize],
    channels: &mut BTreeMap<String, GridChannel>,
    gains: &BTreeMap<String, f32>,
    inputs: &BTreeMap<String, ParticleInput>,
) -> Res<()> {
    let s = p
        .simulation
        .as_ref()
        .ok_or("Set a simulation graph first")?;
    let filter = a
        .get("emitter")
        .map(|key| {
            let name = key.as_str().ok_or("Expected emitter name")?;
            s.emitters
                .iter()
                .position(|e| e.name == name)
                .ok_or("Unknown source emitter")
        })
        .transpose()?;
    let n = size(a)?;
    let mut work = 0usize;
    for &t in frames {
        let frame = crate::simulation::snapshot_active(p, t, &mut || !h.0.closed.load(Relaxed))?;
        let mut mass = vec![0.; n.pow(3)];
        let mut values = inputs
            .iter()
            .map(|(name, src)| (name, src, Vec4::ZERO, vec![0.; mass.len() * src.width]))
            .collect::<Vec<_>>();
        for particle in &frame.particles {
            if filter.is_some_and(|i| i != particle.emitter)
                || particle.pos.abs().max_element() > 1.
            {
                continue;
            }
            work += 1;
            if work > 8_000_000 {
                return Err(
                    "Particle bake over 8M samples, reduce the interval or select an emitter"
                        .into(),
                );
            }
            if work.is_multiple_of(4096) && h.0.closed.load(Relaxed) {
                return Err("Particle bake cancelled".into());
            }
            let cell = (particle.pos + 1.) * (n as f32 * 0.5) - 0.5;
            let nearest = cell.round();
            let delta = cell - nearest;
            let base = nearest.as_ivec3();
            let lo = Vec3::splat(0.5) - delta;
            let hi = Vec3::splat(0.5) + delta;
            let weights = [
                0.5 * lo * lo,
                Vec3::splat(0.75) - delta * delta,
                0.5 * hi * hi,
            ];
            for (_, src, value, _) in &mut values {
                let v = src
                    .attr
                    .as_ref()
                    .map_or(Vec4::ONE, |key| particle.value(key));
                *value = src.component.map_or(v, |i| Vec4::splat(v[i]));
            }
            for z in 0..3 {
                for y in 0..3 {
                    for x in 0..3 {
                        let q = base + glam::IVec3::new(x as i32 - 1, y as i32 - 1, z as i32 - 1);
                        if q.min_element() < 0 || q.max_element() >= n as i32 {
                            continue;
                        }
                        let index = q.x as usize + n * (q.y as usize + n * q.z as usize);
                        let w = weights[x].x * weights[y].y * weights[z].z;
                        mass[index] += w;
                        for (_, src, value, out) in &mut values {
                            for i in 0..src.width {
                                out[index * src.width + i] += w * value[i];
                            }
                        }
                    }
                }
            }
        }
        for (name, input, _, mut out) in values {
            let gain = gains.get(name).copied().unwrap_or(1.);
            for (i, v) in out.iter_mut().enumerate() {
                *v *= if input.average {
                    gain / mass[i / input.width].max(1.)
                } else {
                    gain
                };
            }
            channels
                .get_mut(name)
                .unwrap()
                .keys
                .push(GridKey::new(t, &out)?);
        }
    }
    Ok(())
}
fn bake(h: &Host, p: &mut Project, a: &Value) -> Res<Response> {
    if a["source"] == "refresh" {
        return rebake::run(h, p, a);
    }
    let map = acquire(h, p, a, true)?;
    publish(p, map)
}
fn has_colliders(p: &Project, mut frames: impl Iterator<Item = usize>) -> bool {
    let Some(system) = p.simulation.as_ref() else {
        return false;
    };
    frames.any(|t| {
        system.colliders.iter().any(|c| {
            t >= c.start
                && c.end.is_none_or(|end| t <= end)
                && (c.shape != crate::colliders::Shape::Mesh
                    || p.scene.all().nth(c.mesh).is_none_or(|m| m.enabled))
        })
    })
}
// A diagnostic frame follows the same splat, normalization and packing path
// as a later bake, while retaining access to the original simulation inputs.
fn acquire(h: &Host, p: &Project, a: &Value, merge: bool) -> Res<Grids> {
    let source = a["source"]
        .as_str()
        .ok_or("Choose gas, particles, liquid or colliders")?;
    let defaults = match source {
        "gas" => vec!["temperature", "velocity", "density", "fuel"],
        "particles" => vec!["density", "temperature", "fuel", "velocity"],
        "liquid" => vec!["wetness", "distance", "velocity", "foam"],
        "colliders" => vec!["distance", "normal", "velocity", "present"],
        _ => return Err("Choose gas, particles, liquid or colliders".into()),
    };
    let first = field(a, "first", p.first)?;
    let last = field(a, "last", p.last)?;
    let step = field(a, "step", 1usize)?;
    if step == 0 || step > project::MAX_FRAMES || first > last || last >= p.frames {
        return Err("Invalid bake interval".into());
    }
    let mut frames: Vec<_> = (first..=last).step_by(step).collect();
    if frames.last() != Some(&last) {
        frames.push(last)
    }
    if frames.len() > 512 {
        return Err("Use up to 512 sample frames".into());
    }
    let n = size(a)?;
    let inject = field(a, "inject", source == "particles")?;
    let names: Vec<String> = field(
        a,
        "channels",
        defaults.into_iter().map(String::from).collect::<Vec<_>>(),
    )?;
    let prefix = field(a, "prefix", String::new())?;
    let gains = amplitudes(a, "gain", &names)?;
    if names.is_empty() || names.len() > 16 {
        return Err("Select 1..16 channels".into());
    }
    if source != "liquid" && a.get("layer").is_some() {
        return Err("layer is only for liquid. Use emitter for particles".into());
    }
    if source == "colliders" {
        if inject && !names.iter().any(|k| k == "velocity") {
            return Err("Only collider velocity can be injected into gas".into());
        }
        for (k, gain) in &gains {
            if *gain != 1. && !matches!(k.as_str(), "velocity" | "distance") {
                return Err("Collider gain only applies to distance or velocity".into());
            }
        }
    }
    let particles = if source == "particles" {
        particle_inputs(p, a, &names)?
    } else {
        if ["attributes", "average", "emitter"]
            .iter()
            .any(|&k| a.get(k).is_some())
        {
            return Err("attributes, average and emitter are particle-only options".into());
        }
        BTreeMap::new()
    };
    let mut channels = BTreeMap::new();
    for name in &names {
        if !bank::valid_name(name)
            || !bank::valid_name(&format!("{prefix}{name}"))
            || channels.contains_key(name)
        {
            return Err(
                "Use unique channel names up to 48 ASCII letters, digits, ., - and _".into(),
            );
        }
        let components = match source {
            "gas" => lookup(&GAS, name)?.1,
            "liquid" => lookup(&LIQUID, name)?.1,
            "colliders" => lookup(&COLLIDERS, name)?.1,
            _ => particles[name].width,
        };
        let injection = if inject {
            target(name)
        } else {
            Injection::None
        };
        if injection != Injection::None && injection.components() != components {
            return Err(format!(
                "Injection {name} requires {} components, choose an attribute component or set inject=false",
                injection.components()
            ));
        }
        channels.insert(
            name.clone(),
            GridChannel {
                grid: n,
                components,
                source: source.into(),
                stamp: None,
                injection,
                gain: 1.,
                hold: field(a, "hold", false)?,
                keys: vec![],
            },
        );
    }
    let component_count = channels.values().map(|v| v.components).sum::<usize>();
    let mut map = if merge { current(p) } else { Grids::new() };
    for name in &names {
        map.remove(&format!("{prefix}{name}"));
    }
    if map.len() + names.len() > 24 {
        return Err("The field bank holds up to 24 channels".into());
    }
    for (key, c) in &map {
        if c.injection != Injection::None && channels.values().any(|v| v.injection == c.injection) {
            return Err(format!(
                "{key} already writes this physical input. Use inject=false or remove the other binding first"
            ));
        }
    }
    let remaining = map
        .values()
        .map(|v| v.grid.pow(3) * v.components * v.keys.len())
        .sum::<usize>();
    if component_count * n.pow(3) * frames.len() + remaining > bank::CHANNEL_BUDGET {
        return Err("Decoded field bank would exceed 128 MiB. Increase step, reduce grid or clear unused channels".into());
    }
    let mut layer = None;
    let points = centers(n);
    if source == "particles" {
        deposit(h, p, a, &frames, &mut channels, &gains, &particles)?;
    } else if source == "gas" {
        let mut lock = h.preview_gpu()?;
        let gpu = graphics::gpu(&h.0.gpu, &mut lock, p)?;
        for &t in &frames {
            let data = samples(gpu, p, t, &points, h)?;
            extract(&data, &GAS, &mut channels, t, &gains)?;
        }
    } else if source == "colliders" {
        if !has_colliders(p, frames.iter().copied()) {
            return Err(NO_SURFACES.into());
        }
        let mut budget = ColliderBudget::default();
        for &t in &frames {
            let data = budget.sample(h, p, t, &points, None)?;
            extract(&data, &COLLIDERS, &mut channels, t, &gains)?;
        }
        if !budget.active {
            return Err(NO_SURFACES.into());
        }
    } else {
        let id = field(
            a,
            "layer",
            direction::liquid_layer(p).ok_or("Missing liquid layer")?,
        )?;
        layer = Some(id);
        let prepared = if p
            .exchange
            .as_ref()
            .is_some_and(|link| link.options.auto && (!link.enabled(p) || link.stale(p)))
        {
            let mut lock = h.preview_gpu()?;
            let gpu = graphics::gpu(&h.0.gpu, &mut lock, p)?;
            gpu.current_exchange(p, &mut || !h.0.closed.load(Relaxed))?
        } else {
            None
        };
        crate::liquid::fields::sample(
            prepared.as_ref().unwrap_or(p),
            id,
            &frames,
            n,
            &points,
            &mut || !h.0.closed.load(Relaxed),
            |t, data, mask| {
                extract(&data, &LIQUID, &mut channels, t, &gains)?;
                GridChannel::attach_liquid_mask(&mut channels, mask)
            },
        )?;
    }
    let stamp = merge
        .then(|| bank::source_stamp(p, source, layer))
        .transpose()?;
    for (name, mut channel) in channels {
        channel.stamp = stamp.clone();
        if let Some(saved) = &mut channel.stamp {
            let r = saved.recipe.get_or_insert_default();
            r.input = name.clone();
            r.prefix = prefix.clone();
            r.step = step;
            r.gain = gains.get(&name).copied().unwrap_or(1.);
            if let Some(src) = particles.get(&name) {
                r.emitter = a["emitter"].as_str().map(str::to_owned);
                r.attribute = rebake::particle_binding(src);
                r.average = Some(src.average);
            }
        }
        if source == "colliders" {
            channel.set_surface_sampling(&name);
        }
        channel.keys.sort_unstable_by_key(|k| k.frame);
        if source == "liquid" {
            channel.compact_liquid_mask();
        }
        map.insert(format!("{prefix}{name}"), channel);
    }
    Ok(map)
}
fn extract<const N: usize>(
    data: &[[f32; N]],
    indices: &[(&str, usize, usize)],
    channels: &mut BTreeMap<String, GridChannel>,
    frame: usize,
    gains: &BTreeMap<String, f32>,
) -> Res<()> {
    for (name, c) in channels {
        let (start, n) = lookup(indices, name)?;
        let gain = gains.get(name).copied().unwrap_or(1.);
        let mut values = Vec::with_capacity(data.len() * n);
        for row in data {
            values.extend(row[start..start + n].iter().map(|v| *v * gain));
        }
        let key = if c.source == "colliders" && GridChannel::surface_category(name) {
            GridKey::categorical(frame, &values)?
        } else {
            GridKey::new(frame, &values)?
        };
        c.keys.push(key);
    }
    Ok(())
}
// Work limits are per request, not per channel or frame. Weight large BVHs
// by depth, then bound the actual triangle tests separately. This allows
// high-resolution slices of ordinary meshes but limits overlapping triangles
// and the cost of repeatedly rebuilding an animated tree.
struct ColliderBudget {
    units: usize,
    tests: usize,
    faces: usize,
    active: bool,
}
impl Default for ColliderBudget {
    fn default() -> Self {
        Self {
            units: COLLIDER_WORK,
            tests: COLLIDER_TRIANGLES,
            faces: COLLIDER_BUILD,
            active: false,
        }
    }
}
impl ColliderBudget {
    fn sample(
        &mut self,
        h: &Host,
        p: &Project,
        frame: usize,
        points: &[Vec3],
        mut materials: Option<&mut Vec<u32>>,
    ) -> Res<Vec<[f32; 12]>> {
        if h.0.closed.load(Relaxed) {
            return Err("Collider field query cancelled".into());
        }
        if let Some(system) = &p.simulation {
            for c in &system.colliders {
                if c.shape == crate::colliders::Shape::Mesh
                    && frame >= c.start
                    && c.end.is_none_or(|last| frame <= last)
                    && let Some(m) = p.scene.all().nth(c.mesh).filter(|m| m.enabled)
                {
                    let triangles = m.geometry(frame, p.fps).faces.len();
                    self.faces = self.faces.checked_sub(triangles).ok_or(
                        "Collider field build exceeds 16M faces. Simplify meshes or reduce sampled frames.",
                    )?;
                }
            }
        }
        let world = crate::colliders::World::build(p, frame)?;
        let units = points.len().saturating_mul(world.query_cost().max(1));
        self.units = self.units.checked_sub(units).ok_or(
            "Collider field query exceeds 64M weighted samples. Reduce grid, frames or collider count.",
        )?;
        let mut rows = Vec::with_capacity(points.len());
        for (i, &pos) in points.iter().enumerate() {
            if i.is_multiple_of(256) && h.0.closed.load(Relaxed) {
                return Err("Collider field query cancelled".into());
            }
            let mut row = [0.; 12];
            let material = if let Some(s) = world.nearest_bounded(pos, &mut self.tests)? {
                self.active = true;
                row[0] = s.distance;
                row[1..4].copy_from_slice(&s.normal.to_array());
                row[4..7].copy_from_slice(&s.velocity.to_array());
                row[7] = s.material as f32;
                row[8] = s.collider as f32;
                row[9] = u8::from(s.water) as f32;
                row[10] = 1.;
                s.material
            } else {
                row[0] = FAR_DISTANCE;
                row[8] = -1.;
                0
            };
            if let Some(ids) = &mut materials {
                // A native probe preserves all 32 material bits.
                ids.push(material);
            }
            rows.push(row);
        }
        Ok(rows)
    }
}

// Native gas reads use the simulation textures. Native collider reads use
// the world BVH once per position, sharing the hit between all channels.
// Borrow persisted volumes. Ephemeral particle and liquid samples never
// replace the bank seen by a particle's own sample() instruction.
enum Source<'a> {
    Gas(usize),
    Colliders,
    Grids(Cow<'a, Grids>),
}
enum Column<'a> {
    Native(usize, usize, Option<usize>),
    Grid(&'a GridChannel),
}
impl Column<'_> {
    fn dims(&self) -> usize {
        match self {
            Self::Native(_, n, _) => *n,
            Self::Grid(g) => g.components,
        }
    }
    fn grid(&self) -> Option<usize> {
        match self {
            Self::Native(_, _, grid) => *grid,
            Self::Grid(g) => Some(g.grid),
        }
    }
    fn sample(&self, frame: usize, point: Vec3, native: &[[f32; 12]], index: usize) -> Vec4 {
        match self {
            Self::Grid(grid) => grid.at(frame, point),
            Self::Native(k, n, _) => {
                let mut v = [0.; 4];
                v[..*n].copy_from_slice(&native[index][*k..*k + *n]);
                Vec4::from(v)
            }
        }
    }
}
impl<'a> Source<'a> {
    fn new(
        h: &Host,
        p: &'a Project,
        a: &Value,
        source: &str,
        frame: usize,
        names: &[String],
    ) -> Res<Self> {
        let controls = ["grid", "layer", "emitter", "attributes", "average", "gain"];
        if matches!(source, "gas" | "bank" | "colliders")
            && controls.iter().any(|k| a.get(*k).is_some())
        {
            return Err("Temporary sampling controls only apply to particles and liquid".into());
        }
        match source {
            "gas" => Ok(Self::Gas(p.grid as usize)),
            "colliders" => Ok(Self::Colliders),
            "bank" => Ok(Self::Grids(Cow::Borrowed(
                p.channels.as_ref().ok_or("The field bank is empty")?.map(),
            ))),
            "liquid" | "particles" => {
                let mut request = json!({"source":source,"channels":names,"inject":false,"first":frame,"last":frame});
                for key in controls {
                    if let Some(v) = a.get(key) {
                        request[key] = v.clone();
                    }
                }
                Ok(Self::Grids(Cow::Owned(acquire(h, p, &request, false)?)))
            }
            _ => Err("Choose gas, particles, liquid, colliders or bank".into()),
        }
    }
    fn native(
        &self,
        h: &Host,
        p: &Project,
        frame: usize,
        points: &[Vec3],
        materials: Option<&mut Vec<u32>>,
    ) -> Res<Vec<[f32; 12]>> {
        match self {
            Self::Gas(_) => gas(h, p, frame, points),
            Self::Colliders => ColliderBudget::default().sample(h, p, frame, points, materials),
            Self::Grids(_) => Ok(vec![]),
        }
    }
    fn column(&self, name: &str) -> Res<Column<'_>> {
        match self {
            Self::Gas(grid) => lookup(&GAS, name).map(|(i, n)| Column::Native(i, n, Some(*grid))),
            Self::Colliders => lookup(&COLLIDERS, name).map(|(i, n)| Column::Native(i, n, None)),
            Self::Grids(grids) => grids
                .get(name)
                .map(Column::Grid)
                .ok_or_else(|| format!("Missing channel {name:.48}")),
        }
    }
}
fn probe(h: &Host, p: &Project, a: &Value, frame: usize) -> Res<Response> {
    let source = a["source"].as_str().unwrap_or("gas");
    if a.get("points").is_some() && a.get("point").is_some() {
        return Err("Use either point or points".into());
    }
    if a.get("channels").is_some() && a.get("channel").is_some() {
        return Err("Use either channel or channels".into());
    }
    let positions: Vec<f32> = field(a, "points", field(a, "point", vec![0., -0.36, 0.])?)?;
    if positions.is_empty()
        || !positions.len().is_multiple_of(3)
        || positions.len() > 126
        || positions.iter().any(|v| !(-1.0..=1.).contains(v))
    {
        return Err("Expected flat XYZ triples in [-1,1]".into());
    }
    let positions = positions
        .chunks_exact(3)
        .map(Vec3::from_slice)
        .collect::<Vec<_>>();
    let names: Vec<String> = if let Some(name) = a["channel"].as_str() {
        vec![name.into()]
    } else if let Some(v) = a.get("channels") {
        read(v)?
    } else {
        match source {
            "gas" => GAS.iter().map(|k| k.0.to_string()).collect(),
            "liquid" => LIQUID.iter().map(|k| k.0.to_string()).collect(),
            "colliders" => COLLIDERS.iter().map(|k| k.0.to_string()).collect(),
            "particles" => PARTICLES.iter().map(|&k| k.to_string()).collect(),
            "bank" => p
                .channels
                .as_ref()
                .ok_or("The field bank is empty")?
                .map()
                .keys()
                .cloned()
                .collect(),
            _ => return Err("Choose gas, particles, liquid, colliders or bank".into()),
        }
    };
    if names.is_empty()
        || names.len() > 24
        || names.iter().collect::<BTreeSet<_>>().len() != names.len()
    {
        return Err("Select 1..24 unique channels".into());
    }
    let inputs = Source::new(h, p, a, source, frame, &names)?;
    let columns = names
        .iter()
        .map(|k| inputs.column(k))
        .collect::<Res<Vec<_>>>()?;
    let grids = names
        .iter()
        .zip(&columns)
        .map(|(name, v)| (name, v.grid()))
        .collect::<BTreeMap<_, _>>();
    let mut materials = Vec::new();
    let data = inputs.native(h, p, frame, &positions, Some(&mut materials))?;
    let mut out = vec![];
    for (i, &point) in positions.iter().enumerate() {
        let mut values = json!({});
        for (name, column) in names.iter().zip(&columns) {
            let v = column.sample(frame, point, &data, i).to_array();
            values[name] = if source == "colliders" && name == "material" {
                json!(materials[i])
            } else if source == "colliders" && GridChannel::surface_category(name) {
                json!(v[0] as i32)
            } else if column.dims() == 1 {
                json!(v[0])
            } else {
                json!(&v[..column.dims()])
            };
        }
        out.push(json!({"point":point.to_array(),"values":values}));
    }
    reply(json!({"source":source,"frame":frame,"samples":out,"grids":grids}))
}
fn heatmap(v: f32, signed: bool) -> [u8; 4] {
    let t = v.abs().min(1.);
    let a = Vec3::new(11., 16., 26.);
    let b = if v < 0. {
        Vec3::new(43., 117., 255.)
    } else if signed {
        Vec3::new(241., 85., 47.)
    } else {
        Vec3::new(20., 172., 182.)
    };
    let c = if v < 0. {
        Vec3::new(144., 248., 255.)
    } else {
        Vec3::new(255., 242., 166.)
    };
    let rgb = if t < 0.45 {
        a.lerp(b, t / 0.45)
    } else {
        b.lerp(c, (t - 0.45) / 0.55)
    };
    [rgb.x as u8, rgb.y as u8, rgb.z as u8, 255]
}
fn slice(h: &Host, p: &Project, a: &Value, frame: usize) -> Res<Response> {
    let source = a["source"].as_str().unwrap_or("gas");
    let name = a["channel"].as_str().unwrap_or(match source {
        "particles" => "density",
        "liquid" | "colliders" => "distance",
        _ => "temperature",
    });
    let axis = a["axis"].as_str().unwrap_or("z");
    let position = field(a, "position", 0f32)?;
    let size = field(a, "size", 256usize)?;
    if !(32..=512).contains(&size) || !(-1.0..=1.).contains(&position) {
        return Err("Slice size must be 32..512 and position in [-1,1]".into());
    }
    let inputs = Source::new(h, p, a, source, frame, &[name.to_owned()])?;
    let column = inputs.column(name)?;
    let dims = column.dims();
    let component = a["component"]
        .as_str()
        .unwrap_or(if dims == 1 { "x" } else { "magnitude" });
    let coord = match component {
        "x" => Some(0),
        "y" if dims >= 2 => Some(1),
        "z" if dims >= 3 => Some(2),
        "w" if dims >= 4 => Some(3),
        "magnitude" => None,
        _ => return Err("Invalid slice component".into()),
    };
    let mut points = Vec::with_capacity(size * size);
    for y in 0..size {
        for x in 0..size {
            let u = (x as f32 + 0.5) * (2. / size as f32) - 1.;
            let v = 1. - (y as f32 + 0.5) * (2. / size as f32);
            points.push(match axis {
                "x" => Vec3::new(position, v, u),
                "y" => Vec3::new(u, position, v),
                "z" => Vec3::new(u, v, position),
                _ => return Err("Slice axis must be x, y or z".into()),
            });
        }
    }
    let data = inputs.native(h, p, frame, &points, None)?;
    let mut values = Vec::with_capacity(points.len());
    for (i, &pos) in points.iter().enumerate() {
        let q = column.sample(frame, pos, &data, i);
        values.push(coord.map_or_else(|| q.length(), |k| q[k]));
    }
    let lo = values.iter().copied().fold(f32::INFINITY, f32::min);
    let hi = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let scale = field(a, "scale", hi.abs().max(lo.abs()).max(1e-6))?;
    if !scale.is_finite() || scale <= 0. {
        return Err("Expected positive scale".into());
    }
    let img = image::RgbaImage::from_fn(size as u32, size as u32, |x, y| {
        image::Rgba(heatmap(
            values[x as usize + size * y as usize] / scale,
            lo < 0.,
        ))
    });
    Ok((
        json!({"frame":frame,"source":source,"channel":name,"axis":axis,"position":position,"size":size,
       "component":component,"min":lo,"max":hi,"scale":scale,"negative":"blue","grid":column.grid()}),
        graphics::png(img)?,
    ))
}

pub(super) fn dispatch(h: &Host, n: &str, a: &Value, v: &mut View) -> Res<Response> {
    let p = &mut v.p;
    let f = field(a, "frame", v.frame)?;
    if f >= p.frames {
        return Err("Frame outside timeline".into());
    }
    match n {
        "fluid_settings" => {
            let layer = field(a, "layer", 0u32)?;
            let effect = studio_api::effect_mut(p, layer)?;
            let mut fluid = effect.fluid;
            if let Some(profile) = a["profile"].as_str() {
                fluid.profile(profile)?;
            }
            if let Some(values) = a.get("values") {
                crate::bench::patch(&mut fluid, values)?;
            }
            if !fluid.valid() {
                return Err("Gas settings exceed supported limits".into());
            }
            effect.fluid = fluid;
            reply(json!({"layer":layer,"fluid":fluid}))
        }
        "field_info" => {
            let mut info = summary(p);
            info["gas"] = json!(GAS.map(|q| q.0));
            info["liquid"] = json!(LIQUID.map(|q| q.0));
            info["particles"] = json!(PARTICLES);
            info["colliders"] = json!(COLLIDERS.map(|q| q.0));
            info["collider_query"] = json!({
                "space":"world", "native_grid":null,
                "rule":"minimum signed distance; unfilled and open meshes are unsigned",
                "inactive":{"present":0,"distance":FAR_DISTANCE,"collider":-1},
                "bake_material_id":[0,32767], "velocity_units":"world/frame"
            });
            let objects = p
                .simulation
                .as_ref()
                .map(|s| s.colliders.as_slice())
                .unwrap_or_default();
            let selected = |enabled: fn(&crate::colliders::Collider) -> bool| {
                objects
                    .iter()
                    .enumerate()
                    .filter_map(|(i, c)| enabled(c).then_some(i))
                    .collect::<Vec<_>>()
            };
            let layers=p.stack.layers.iter().filter_map(|l| {
                let crate::layers::Content::Liquid(water)=&l.content else {return None};
                Some(json!({"id":l.strip.id,"collision":water.collision,"active":p.stack.active(&l.strip)}))
            }).collect::<Vec<_>>();
            info["shared_colliders"] = json!({
                "source":"simulation_graph_set.system.colliders",
                "gas":"Set gas:true on each obstacle for primary gas.",
                "liquid":"Set liquid:true on each obstacle and layer_update.values.collision:true on the receiving liquid layer.",
                "defaults":{"gas":false,"liquid":false},
                "gas_indices":selected(|c| c.gas),
                "liquid_indices":selected(|c| c.liquid),
                "liquid_layers":layers,
                "sampling":"field_probe, field_slice and field_bake use all active colliders, independent of the solver flags."
            });
            info["fluid"] = json!(p.fluid);
            info["profiles"] = json!(["cinematic", "burst", "oil", "wood", "mist", "fast"]);
            info["solver_ranges"] = json!({
                "material":["standard","flash","oil","wood"],
                "adaptive_steps":[1,8],"courant":[0.5,8.0],"front":[0,2],"micro_roll":[0,2],
                "scatter_passes":[1,5],"phase":[-0.8,0.8],"volume_blur":[0,2],"grain":[0,2],
                "refinement":[0,2],"chemistry":[0,2],"soot":[0,2],"diffusion":[0,2]
            });
            info["injection_components"] =
                json!({"density":1,"temperature":1,"fuel":1,"velocity":3,"oxygen":1});
            if let Some(s) = &p.simulation {
                info["particle_attributes"] = json!(
                    s.attributes
                        .keys()
                        .map(|n| (n, s.particle_width(n)))
                        .collect::<BTreeMap<_, _>>()
                );
            }
            info["capacity"] = json!({"grid":[4,64],"channels":24,"sample_keys":512,
                "brush_keys":128,"probe_points":42,"slice_size":[32,512],
                "decoded_mib":128,"encoded_mib":104,"flow_grid":bank::RES,
                "collider_query_units":COLLIDER_WORK,"collider_triangle_tests":COLLIDER_TRIANGLES,
                "collider_build_faces":COLLIDER_BUILD,"refresh_groups":rebake::MAX_BATCHES,
                "refresh_sample_frames":rebake::MAX_KEYS});
            info["coordinate_space"] =
                json!("[-1, 1] nominal solver volume, +Y up; scalar components use x");
            reply(info)
        }
        "field_write" => write(h, p, a),
        "field_bake" => bake(h, p, a),
        "field_probe" => probe(h, p, a, f),
        "field_slice" => slice(h, p, a, f),
        _ => Err("Unknown field operation".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reference::Temp;
    #[test]
    fn v10_shared_obstacles_only_expire_receiving_solvers() -> Res<()> {
        let root = Temp::new();
        let h = Host::new(&root.0, false, None)?;
        let id = h
            .call(
                "layer_add",
                &json!({"kind":"splash","values":{"collision":true}}),
            )?
            .0["id"]
            .as_u64()
            .unwrap() as u32;
        let gas_before = bank::source_stamp(&h.view()?.p, "gas", None)?.driver;
        h.call(
            "simulation_graph_set",
            &json!({"system":{"backend":"cpu",
            "emitters":[{"name":"splash","position":[0.,0.3,0.],"collide":true}],
            "colliders":[{"shape":"sphere","center":[0.,-0.2,0.],"radius":0.2}]}}),
        )?;
        for (source, name) in [("colliders", "distance"), ("particles", "count")] {
            h.call(
                "field_bake",
                &json!({"source":source,"channels":[name],"grid":5,
                "first":0,"last":0,"inject":false}),
            )?;
        }
        let signatures = |p: &Project| -> Res<[String; 4]> {
            Ok([
                bank::source_stamp(p, "gas", None)?.driver,
                bank::source_stamp(p, "liquid", Some(id))?.driver,
                bank::source_stamp(p, "particles", None)?.driver,
                bank::source_stamp(p, "colliders", None)?.driver,
            ])
        };
        let initial = signatures(&h.view()?.p)?;
        assert_eq!(
            gas_before, initial[0],
            "inactive obstacles must preserve the driver"
        );
        let route =
            |gas: bool, liquid: bool| -> Res<[String; 4]> {
                h.call("simulation_patch",&json!({"values":{"colliders":[
                {"shape":"sphere","center":[0.,-0.2,0.],"radius":0.2,"gas":gas,"liquid":liquid}
            ]}}))?;
                let info = h.call("field_info", &json!({}))?.0;
                let shared = &info["shared_colliders"];
                assert_eq!(
                    shared["gas_indices"],
                    if gas { json!([0]) } else { json!([]) }
                );
                assert_eq!(
                    shared["liquid_indices"],
                    if liquid { json!([0]) } else { json!([]) }
                );
                assert_eq!(shared["liquid_layers"][0]["id"], id);
                assert_eq!(info["stale_channels"], json!([]));
                let now = signatures(&h.view()?.p)?;
                assert_eq!(&now[2..], &initial[2..]);
                Ok(now)
            };
        let gas = route(true, false)?;
        assert_ne!(gas[0], initial[0]);
        assert_eq!(gas[1], initial[1]);
        let water = route(false, true)?;
        assert_eq!(water[0], initial[0]);
        assert_ne!(water[1], initial[1]);
        let both = route(true, true)?;
        assert_eq!(both[0], gas[0]);
        assert_eq!(both[1], water[1]);
        let mut p = h.view()?.p;
        p.yaw = 124.;
        p.scene.faces = 16;
        p.scene.view = 3;
        assert_eq!(signatures(&p)?, both);
        Arc::make_mut(p.simulation.as_mut().unwrap()).colliders[0].radius = 0.4;
        let moved = signatures(&p)?;
        for (left, right) in moved.iter().zip(&both) {
            assert_ne!(left, right);
        }
        h.call(
            "layer_update",
            &json!({"id":id,"values":{"collision":false}}),
        )?;
        let disabled = route(false, false)?;
        assert_eq!(route(false, true)?, disabled);
        let info = h.call("field_info", &json!({}))?.0;
        assert_eq!(
            info["shared_colliders"]["liquid_layers"][0]["collision"],
            false
        );
        Ok(())
    }

    #[test]
    fn v10_collider_probe_saved_fields_and_program() -> Res<()> {
        let root = Temp::new();
        let h = Host::new(&root.0, false, None)?;
        let before = h.call("field_probe", &json!({"source":"colliders"}))?.0;
        assert_eq!(before["samples"][0]["values"]["present"], 0);
        assert_eq!(before["samples"][0]["values"]["distance"], FAR_DISTANCE);
        assert_eq!(before["samples"][0]["values"]["collider"], -1);
        assert!(
            h.call(
                "field_bake",
                &json!({"source":"colliders","first":0,"last":0,"grid":4})
            )
            .is_err()
        );
        h.call("simulation_graph_set",&json!({"system":{"backend":"cpu","attributes":{"n":[0,0,0],"d":0},
            "emitters":[{"name":"probe","marker":"center","position":[0.25,0.,0.],"spawn":[
                {"op":"sample","target":"n","channel":"wall.normal"},
                {"op":"sample","target":"d","channel":"wall.distance"}
            ]}],"colliders":[
                {"shape":"sphere","marker":"center","radius":0.375,"material":32766,"velocity":[0.0625,0.,0.],"end":2},
                {"shape":"water","material":16384,"end":2}
            ]}}))?;
        let read = h
            .call(
                "field_probe",
                &json!({"source":"colliders","frame":1,
            "points":[0.25,0.,0.,0.,-0.75,0.]}),
            )?
            .0;
        let q = &read["samples"][0]["values"];
        assert_eq!(q["distance"], -0.1875);
        assert_eq!(q["normal"], json!([1., 0., 0.]));
        assert_eq!(q["velocity"], json!([0.0625, 0., 0.]));
        assert_eq!(q["material"], 32766);
        assert_eq!(q["collider"], 0);
        assert_eq!(read["samples"][1]["values"]["water"], 1);
        assert!(read["grids"]["distance"].is_null());
        let (sheet, png) = h.call(
            "field_slice",
            &json!({"source":"colliders","frame":1,"size":96}),
        )?;
        assert!(sheet["min"].as_f64().unwrap() < 0. && sheet["max"].as_f64().unwrap() > 0.);
        assert!(sheet["grid"].is_null() && image::load_from_memory(&png.unwrap()).is_ok());
        assert!(h.view()?.p.channels.is_none());
        let bake_surface = json!({"source":"colliders","grid":9,"first":0,"last":3,"prefix":"wall.",
            "channels":["distance","normal","material","velocity","collider","water","present"]});
        let report = h.call("field_bake", &bake_surface)?.0;
        assert_eq!(report["stale_channels"], json!([]));
        assert_eq!(report["channels"]["wall.normal"]["sampling"], "unit_vector");
        assert_eq!(report["channels"]["wall.material"]["sampling"], "nearest");
        let p = h.view()?.p;
        assert_eq!(bank::gas_signature(&p), None);
        let pos = Vec3::new(0.25, 0.02, 0.04);
        assert!((bank::sample(&p, 0, "wall.normal", pos).length() - 1.).abs() < 1e-5);
        assert_eq!(bank::sample(&p, 0, "wall.material", pos).x, 32766.);
        assert_eq!(
            bank::sample(&p, 0, "wall.material", -Vec3::Y * 0.75).x,
            16384.
        );
        assert_eq!(bank::sample(&p, 3, "wall.collider", pos).x, -1.);
        assert_eq!(bank::sample(&p, 3, "wall.present", pos).x, 0.);
        assert!((bank::sample(&p, 3, "wall.distance", pos).x - FAR_DISTANCE).abs() < 1e-5);
        let snap = crate::simulation::snapshot(&p, 0)?;
        assert_eq!(snap.particles.len(), 1);
        assert!((snap.particles[0].value("n").x - 1.).abs() < 1e-5);
        assert!((snap.particles[0].value("d").x + 0.125).abs() < 0.0001);
        let derived = h
            .call(
                "field_bake",
                &json!({"source":"particles","grid":7,"first":0,"last":1,
            "channels":["density"],"inject":false}),
            )?
            .0;
        assert_eq!(
            derived["channels"]["density"]["reads"],
            json!(["wall.distance", "wall.normal"])
        );
        let mut p: Project =
            serde_json::from_slice(&serde_json::to_vec(&h.view()?.p).unwrap()).unwrap();
        p.yaw = 180.;
        p.scene.faces = 8;
        p.scene.view = 4;
        p.scene.pitch = 20.;
        let mut stage = crate::bench::Stage::default();
        stage.light.azimuth = 115.;
        p.stage = Some(Arc::new(stage));
        assert_eq!(bank::info(&p)["stale_channels"], json!([]));
        assert_eq!(bank::sample(&p, 0, "wall.material", pos).x, 32766.);
        Arc::make_mut(p.simulation.as_mut().unwrap()).colliders[0].radius = 0.5;
        assert_eq!(
            bank::info(&p)["stale_channels"].as_array().unwrap().len(),
            8
        );
        let old = p.channels.clone();
        for e in [
            json!({"source":"colliders","first":3,"last":4}),
            json!({"source":"colliders","layer":1}),
            json!({"source":"colliders","channels":["normal"],"inject":true}),
            json!({"source":"colliders","channels":["normal"],"gain":{"normal":2}}),
            json!({"source":"colliders","channels":["density"]}),
        ] {
            assert!(bake(&h, &mut p, &e).is_err());
        }
        Arc::make_mut(p.simulation.as_mut().unwrap()).colliders[0].material = u32::MAX;
        let q = probe(&h, &p, &json!({"source":"colliders","point":[0.,0.,0.]}), 0)?.0;
        assert_eq!(q["samples"][0]["values"]["material"], u32::MAX);
        assert!(bake(&h, &mut p, &bake_surface).is_err());
        assert_eq!(p.channels, old);
        Ok(())
    }
    #[test]
    fn v10_collider_mesh_animation_signedness_and_limits() -> Res<()> {
        let root = Temp::new();
        let h = Host::new(&root.0, false, None)?;
        let mut p = Project::default();
        let mut wall = crate::mesh::Mesh::load(std::path::Path::new("tests/wall.obj"), 30)?;
        wall.fill = true;
        wall.base.offset = [0., 0.36, 0.];
        wall.base.scale = 1.;
        wall.keys.insert(0, wall.base);
        wall.keys.insert(
            2,
            crate::mesh::Pose {
                offset: [0., 0.36, 0.25],
                ..wall.base
            },
        );
        p.insert_mesh(wall.clone(), false)?;
        p.simulation = Some(Arc::new(read(
            &json!({"backend":"cpu","attributes":{"d":0},
                "emitters":[{"update":[{"op":"sample","target":"d","channel":"distance"}]}],
                "colliders":[{"shape":"mesh","material":9}]}),
        )?));
        let req = json!({"source":"colliders","points":[0.,0.,0.,0.,0.,0.25]});
        let samples = probe(&h, &p, &req, 1)?.0;
        let rows = &samples["samples"];
        for i in 0..2 {
            let q = &rows[i]["values"];
            assert_eq!(q["distance"], 0.125);
            assert_eq!(q["velocity"][2], 0.125);
            assert_eq!(q["normal"][2], if i == 0 { -1. } else { 1. });
        }
        for mut budget in [
            ColliderBudget {
                tests: 0,
                ..Default::default()
            },
            ColliderBudget {
                faces: 0,
                ..Default::default()
            },
            ColliderBudget {
                units: 0,
                ..Default::default()
            },
        ] {
            assert!(budget.sample(&h, &p, 1, &[Vec3::ZERO], None).is_err());
        }
        bake(
            &h,
            &mut p,
            &json!({"source":"colliders","grid":9,"first":0,"last":2}),
        )?;
        assert!((bank::sample(&p, 1, "distance", Vec3::ZERO).x - 0.125).abs() < 1e-4);
        bake(
            &h,
            &mut p,
            &json!({"source":"particles","channels":["count"],"grid":7,
            "first":1,"last":1,"inject":false}),
        )?;
        p.insert_mesh(wall, true)?;
        p.scene.collider.as_mut().unwrap().base.scale = 0.33;
        assert_eq!(bank::info(&p)["stale_channels"], json!([]));
        p.select_mesh(1)?;
        assert_eq!(bank::info(&p)["stale_channels"], json!([]));
        let m = p.scene.collider.as_mut().unwrap();
        m.keys.clear();
        let g = crate::mesh::Geometry {
            vertices: vec![
                [-0.5, -0.5, -0.5],
                [0.5, -0.5, -0.5],
                [0., 0.5, -0.5],
                [0., 0., 0.5],
            ],
            faces: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]],
        };
        m.mesh = Arc::new(crate::mesh::Mesh {
            name: "tetrahedron".into(),
            fps: 30,
            clips: vec![crate::mesh::Clip {
                name: "static".into(),
                frames: vec![g],
            }],
        });
        assert_eq!(
            bank::info(&p)["stale_channels"].as_array().unwrap().len(),
            5
        );
        let distance = |p: &Project| -> Res<f64> {
            Ok(probe(&h, p, &req, 1)?.0["samples"][0]["values"]["distance"]
                .as_f64()
                .unwrap())
        };
        let inside = distance(&p)?;
        assert!(inside < 0.);
        p.scene.collider.as_mut().unwrap().fill = false;
        assert_eq!(inside, -distance(&p)?);
        Ok(())
    }
    #[test]
    fn v10_mcp_brush_roundtrip_and_validation() -> Res<()> {
        let root = Temp::new();
        let h = Host::new(&root.0, false, None)?;
        let before = h.call("project_get", &json!({"compact":true}))?.0;
        let mut brush = json!({"channel":"charge","shape":"uniform","grid":7,
            "keys":[{"frame":0,"value":[0.]},{"frame":4,"value":[3.]}],"dry_run":true});
        h.call("field_write", &brush)?;
        assert_eq!(h.call("field_info", &json!({}))?.0["count"], 0);
        brush["dry_run"] = json!(false);
        let created = h.call("field_write", &brush)?.0;
        assert_eq!(created["count"], 1);
        assert_ne!(created["revision"], before["revision"]);
        let probe = h
            .call(
                "field_probe",
                &json!({"source":"bank","channel":"charge","frame":2,"point":[0.,0.,0.]}),
            )?
            .0;
        assert_eq!(probe["samples"][0]["values"]["charge"], 1.5);
        let (_, img) = h.call(
            "field_slice",
            &json!({"source":"bank","channel":"charge","size":64,"frame":1}),
        )?;
        let png = image::load_from_memory(&img.unwrap()).map_err(err)?;
        assert_eq!((png.width(), png.height()), (64, 64));
        for input in [
            json!({"channel":"bad","grid":999}),
            json!({"channel":"bad","shape":"vortex","value":[2.]}),
            json!({"channel":"bad","injection":"velocity","value":[1.]}),
            json!({"channel":"bad","keys":[{"frame":2},{"frame":2}]}),
            json!({"channel":"bad","keys":[{"frame":1,"value":[1.]},{"frame":2,"value":[2.,3.]}]}),
            json!({"channel":"bad","shape":"invalid"}),
        ] {
            assert!(h.call("field_write", &input).is_err())
        }
        assert_eq!(
            h.call("project_get", &json!({"compact":true}))?.0["revision"],
            created["revision"]
        );
        assert!(
            h.call(
                "field_probe",
                &json!({"source":"bank","point":[1.01,0.,0.]})
            )
            .is_err()
        );
        let p = h.view()?.p;
        assert_eq!(bank::gas_signature(&p), None);
        assert_ne!(bank::signature(&p), 0);
        let roundtrip: Project = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert_eq!(bank::signature(&roundtrip), bank::signature(&p));
        h.call("field_write", &json!({"clear":true,"channel":"charge"}))?;
        assert_eq!(h.call("field_info", &json!({}))?.0["count"], 0);
        Ok(())
    }
    #[test]
    fn v10_particle_to_gas_and_liquid_to_bank() -> Res<()> {
        let root = Temp::new();
        let h = Host::new(&root.0, false, None)?;
        h.call("simulation_graph_set",&json!({"system":{"backend":"cpu","emitters":[
            {"name":"embers","position":[0.,-0.2,0.],"count":9,"life":14.,"velocity":[0.,0.01,0.]}
        ]}}))?;
        let args = json!({"source":"particles","emitter":"embers","grid":17,"first":0,"last":4,
            "gain":{"density":0.2,"temperature":0.6},"channels":["density","temperature","velocity"]});
        let q = h.call("field_bake", &args)?.0;
        assert!(q["channels"]["temperature"]["peak"].as_f64().unwrap() > 0.);
        assert_eq!(q["channels"]["temperature"]["injection"], "temperature");
        let p = h.view()?.p;
        assert!(bank::gas_signature(&p).is_some());
        assert!(bank::sample(&p, 2, "density", Vec3::new(0., -0.18, 0.)).x > 0.);
        assert!(bank::sample(&p, 2, "velocity", Vec3::new(0., -0.18, 0.)).y > 0.);
        assert_eq!(bank::sample(&p, 6, "temperature", Vec3::ZERO), Vec4::ZERO);
        let second = h.call("field_bake", &args)?.0;
        assert_eq!(q["channels"], second["channels"]);
        let direct = h
            .call(
                "field_probe",
                &json!({"source":"particles","emitter":"embers",
            "channels":["density","velocity"],"grid":17,"gain":{"density":0.2},
            "frame":2,"point":[0.,-0.18,0.]}),
            )?
            .0;
        let map = h
            .call(
                "field_probe",
                &json!({"source":"bank","channels":["density","velocity"],
            "frame":2,"point":[0.,-0.18,0.]}),
            )?
            .0;
        assert_eq!(direct["samples"], map["samples"]);
        assert_eq!(direct["grids"]["density"], 17);
        let (frame, img) = h.call(
            "field_slice",
            &json!({"source":"particles","channel":"velocity","emitter":"embers",
            "component":"y","frame":1,"grid":17,"size":96}),
        )?;
        assert!(frame["max"].as_f64().unwrap() > 0.0001 && img.is_some());
        assert_eq!(bank::signature(&p), bank::signature(&h.view()?.p));
        let vector = json!({"source":"particles","grid":17,"first":0,"last":0,
            "attributes":{"ink":"color","rise":"velocity.y","point":"position"},
            "channels":["ink","rise","point"],"average":["ink","rise","point"]});
        let third = h.call("field_bake", &vector)?.0;
        assert_eq!(third["channels"]["ink"]["components"], 4);
        assert_eq!(third["channels"]["point"]["components"], 3);
        assert_eq!(third["channels"]["rise"]["components"], 1);
        let mut invalid = vector.clone();
        invalid["attributes"]["rise"] = json!("velocity.w");
        assert!(h.call("field_bake", &invalid).is_err());
        assert_eq!(bank::gas_signature(&p), bank::gas_signature(&h.view()?.p));
        let mut water = crate::liquid::project("splash", 830)?;
        let (data, _) = bake(
            &h,
            &mut water,
            &json!({"source":"liquid","grid":12,"first":0,"last":3}),
        )?;
        assert_eq!(data["channels"]["wetness"]["peak"], 1.);
        assert!(bank::sample(&water, 1, "distance", Vec3::new(0., 0.65, 0.)).x > 0.);
        assert!(bank::sample(&water, 1, "distance", Vec3::new(0., -0.65, 0.)).x < 0.);
        assert!(bank::gas_signature(&water).is_none());
        Ok(())
    }
    #[test]
    fn v10_readonly_liquid_cross_section_matches_saved_samples() -> Res<()> {
        let root = Temp::new();
        let h = Host::new(&root.0, false, None)?;
        h.call(
            "effect_create",
            &json!({"family":"splash","grid":128,"size":256,"frames":18,"seed":5501}),
        )?;
        let args = json!({"source":"liquid","frame":2,"grid":18,"channels":["distance","height","wetness","velocity","foam","mist"],
            "points":[0.,-0.6,0.,0.,0.64,0.]});
        let before = h.call("project_get", &json!({"compact":true}))?.0;
        let read = h.call("field_probe", &args)?.0;
        assert!(read["samples"][0]["values"]["distance"].as_f64().unwrap() < 0.);
        assert!(read["samples"][1]["values"]["distance"].as_f64().unwrap() > 0.);
        let (sheet, image) = h.call(
            "field_slice",
            &json!({"source":"liquid","frame":2,"grid":18,"size":96}),
        )?;
        assert!(sheet["min"].as_f64().unwrap() < 0. && sheet["max"].as_f64().unwrap() > 0.);
        assert!(image.is_some() && h.view()?.p.channels.is_none());
        let after = h.call("project_get", &json!({"compact":true}))?.0;
        assert_eq!(before["revision"], after["revision"]);
        h.call(
            "field_bake",
            &json!({"source":"liquid","first":2,"last":2,"grid":18,"channels":args["channels"]}),
        )?;
        let baked = h
            .call(
                "field_probe",
                &json!({"source":"bank","frame":2,"points":args["points"]}),
            )?
            .0;
        assert_eq!(read["samples"], baked["samples"]);
        Ok(())
    }
    #[test]
    fn v10_procedural_precision_and_model_profiles() -> Res<()> {
        let root = Temp::new();
        let h = Host::new(&root.0, false, None)?;
        let recipe = json!({"script":{"version":1,"ops":[{"op":"field","density":"=max(0,1-r)","grid":17,"to":1}]}});
        let plan = h.call("procedural_check", &recipe)?.0;
        assert_eq!(plan["stats"]["field_cells"], 2 * 17u32.pow(3));
        h.call("procedural_apply", &recipe)?;
        let p = h.view()?.p;
        assert_eq!(crate::procedural::lattice(&p, 0).len(), 17usize.pow(3));
        let before = p.clone();
        for profile in ["cinematic", "burst", "oil", "wood", "fast", "mist"] {
            h.call("fluid_settings", &json!({"profile":profile}))?;
            let p = h.view()?.p;
            assert!(p.valid() && p.fluid.advanced);
            assert_eq!(p.stack, before.stack);
        }
        assert!(
            h.call("fluid_settings", &json!({"values":{"adaptive_steps":9}}))
                .is_err()
        );
        Ok(())
    }
    #[test]
    #[ignore = "GPU"]
    fn v10_documented_particle_gas_roundtrip() -> Res<()> {
        let root = Temp::new();
        let h = Host::new(&root.0, false, None)?;
        let src = include_str!("../../docs/FIELDS.md")
            .split("```json")
            .nth(1)
            .unwrap()
            .split("```")
            .next()
            .unwrap();
        let batch: Vec<Value> = serde_json::from_str(src).map_err(|e| e.to_string())?;
        let mut saved = None;
        let mut images = 0;
        for op in &batch {
            let name = op["name"].as_str().unwrap();
            let (out, image) = h.call(name, &op["arguments"])?;
            if let Some(png) = image {
                let frame = image::load_from_memory(&png)
                    .map_err(|e| e.to_string())?
                    .to_rgba8();
                assert!(frame.pixels().filter(|p| p[0].max(p[1]) > 96).count() > 128);
                images += 1;
            }
            match name {
                "field_probe" => assert!(
                    out["samples"][0]["values"]["jet.temperature"]
                        .as_f64()
                        .unwrap()
                        > 0.01
                ),
                "field_slice" => assert!(out["max"].as_f64().unwrap() > 0.1),
                "project_save" => saved = Some(bank::signature(&h.view()?.p)),
                "project_open" => assert_eq!(saved, Some(bank::signature(&h.view()?.p))),
                _ => {}
            }
        }
        assert_eq!(images, 2);
        let info = h.call("field_info", &json!({}))?.0;
        assert_eq!(info["count"], 7);
        assert_eq!(info["channels"]["gas.velocity"]["components"], 3);
        assert!(info["channels"]["gas.velocity"]["peak"].as_f64().unwrap() > 0.);
        assert_eq!(
            info["stale_channels"],
            json!([]),
            "Loading a bake must preserve its source stamp"
        );
        assert_eq!(info["channels"]["jet.velocity"]["reads"], json!(["swirl"]));
        // An unrelated brush cannot invalidate a particle system that only
        // samples swirl. An edited swirl must invalidate downstream gas too.
        let plain = h
            .call(
                "field_write",
                &json!({"channel":"unused","shape":"uniform","grid":5}),
            )?
            .0;
        assert_eq!(plain["stale_channels"], json!([]));
        let changed = h
            .call(
                "field_write",
                &json!({"channel":"swirl","shape":"vortex","value":[-0.05,-0.05,-0.05]}),
            )?
            .0;
        assert_eq!(changed["stale_channels"].as_array().unwrap().len(), 6);
        let mut partial = h.view()?.p;
        let (refreshed, _) = bake(
            &h,
            &mut partial,
            &json!({"source":"refresh","channels":["gas.velocity"]}),
        )?;
        assert_eq!(refreshed["stale_channels"], json!(["gas.temperature"]));
        assert_eq!(
            refreshed["refresh"]["upstream"],
            json!(["jet.density", "jet.fuel", "jet.temperature", "jet.velocity"])
        );
        assert_eq!(refreshed["refresh"]["groups"].as_array().unwrap().len(), 2);
        let bakes = batch
            .iter()
            .filter(|op| op["name"] == "field_bake")
            .collect::<Vec<_>>();
        let renewed = h.call("field_bake", &bakes[0]["arguments"])?.0;
        assert_eq!(renewed["channels"]["jet.velocity"]["stale"], false);
        assert_eq!(renewed["channels"]["gas.velocity"]["stale"], true);
        let final_info = h.call("field_bake", &bakes[1]["arguments"])?.0;
        assert_eq!(final_info["stale_channels"], json!([]));
        assert_eq!(
            partial.channels.as_ref().unwrap().map()["gas.velocity"].samples_digest(),
            h.view()?.p.channels.as_ref().unwrap().map()["gas.velocity"].samples_digest()
        );
        let mut changed_clock = h.view()?.p;
        changed_clock.fps += 1;
        assert_eq!(
            bank::info(&changed_clock)["channels"]["jet.velocity"]["stale"],
            true
        );
        let mut changed_graph = h.view()?.p;
        Arc::make_mut(changed_graph.simulation.as_mut().unwrap()).emitters[0].speed *= 0.5;
        assert_eq!(
            bank::info(&changed_graph)["channels"]["jet.velocity"]["stale"],
            true
        );
        changed_graph.simulation = None;
        assert_eq!(
            bank::info(&changed_graph)["channels"]["jet.velocity"]["stale"],
            true
        );
        Ok(())
    }
    #[test]
    #[ignore = "GPU"]
    fn v10_auto_exchange_only_after_driver_changes() -> Res<()> {
        let root = Temp::new();
        let h = Host::new(&root.0, false, None)?;
        h.call(
            "effect_create",
            &json!({"family":"splash","grid":128,"size":256,"frames":18,"seed":5501}),
        )?;
        let baked = h
            .call(
                "fluid_bake",
                &json!({"start_fire":true,"options":{"grid":24,"auto":true}}),
            )?
            .0;
        let link = || h.view().unwrap().p.exchange.unwrap();
        let initial = link();
        assert_eq!(baked["stale"], false);
        h.call(
            "fluid_settings",
            &json!({"values":{"grain":1.2,"phase":0.3}}),
        )?;
        assert_eq!(initial.driver, link().driver);
        h.call("field_write", &json!({"channel":"draft","value":[0.15]}))?;
        assert_eq!(initial.driver, link().driver);
        h.call("field_write",&json!({"channel":"heat","injection":"temperature","value":[0.17],"grid":12,"center":[0.,-0.35,0.]}))?;
        assert_ne!(initial.driver, link().driver);
        assert_eq!(h.call("fluid_info", &json!({}))?.0["stale"], false);
        assert!(link().options.auto);
        // A changed collider velocity propagates through an automatic
        // gas-water link before either captured field is rebuilt.
        h.call(
            "simulation_graph_set",
            &json!({"system":{"backend":"cpu","emitters":[{}],
            "colliders":[{"shape":"sphere","velocity":[0.01,0.,0.]}]}}),
        )?;
        h.call(
            "field_bake",
            &json!({"source":"colliders","inject":true,"channels":["velocity"],
            "first":0,"last":2,"grid":8,"prefix":"solid."}),
        )?;
        let water = h
            .call(
                "field_bake",
                &json!({"source":"liquid","layer":link().options.layer,
            "first":1,"last":2,"prefix":"water.","grid":8,"channels":["distance"]}),
            )?
            .0;
        assert_eq!(
            water["channels"]["water.distance"]["reads"],
            json!(["heat", "solid.velocity"])
        );
        assert_eq!(water["stale_channels"], json!([]));
        let mut p = h.view()?.p;
        Arc::make_mut(p.simulation.as_mut().unwrap()).colliders[0].velocity[0] = 0.02;
        assert_eq!(
            bank::info(&p)["stale_channels"],
            json!(["solid.velocity", "water.distance"])
        );
        h.call("fluid_bake", &json!({"clear":true}))?;
        assert!(h.view()?.p.exchange.is_none());
        Ok(())
    }
    #[test]
    #[ignore = "GPU"]
    fn v10_live_gas_probes_and_slices() -> Res<()> {
        let root = Temp::new();
        let h = Host::new(&root.0, false, None)?;
        h.call("simulation_set", &json!({"grid":128}))?;
        h.call("fluid_settings", &json!({"profile":"cinematic"}))?;
        let (v, img) = h.call(
            "field_slice",
            &json!({"channel":"temperature","frame":5,"size":96}),
        )?;
        assert!(v["max"].as_f64().unwrap() > 0.02);
        assert!(image::load_from_memory(&img.unwrap()).is_ok());
        let result = h
            .call(
                "field_bake",
                &json!({"source":"gas","first":2,"last":5,"grid":16,
           "channels":["density","temperature","velocity","vorticity","pressure"]}),
            )?
            .0;
        for name in [
            "density",
            "temperature",
            "velocity",
            "vorticity",
            "pressure",
        ] {
            assert!(
                result["channels"][name]["peak"].as_f64().unwrap() > 0.,
                "{name} never active"
            );
        }
        let point = [0.0625, -0.3125, 0.0625];
        let ask = |s| {
            h.call(
                "field_probe",
                &json!({"source":s,"point":point,"frame":3,"channel":"temperature"}),
            )
            .map(|v| v.0["samples"][0]["values"]["temperature"].as_f64().unwrap())
        };
        assert!((ask("gas")? - ask("bank")?).abs() < 0.0002);
        Ok(())
    }
}
