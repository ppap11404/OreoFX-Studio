// SPDX-License-Identifier: GPL-3.0-only
use super::{
    expr::Writer,
    vm::{self, BASE, Code, Inst},
    *,
};
use crate::project::MAX_FRAMES;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Ty {
    Bool,
    Int,
    Scalar,
    V2,
    V3,
    V4,
}
impl Ty {
    pub fn width(self) -> u32 {
        match self {
            Self::V2 => 2,
            Self::V3 => 3,
            Self::V4 => 4,
            _ => 1,
        }
    }
    pub fn vector(n: u32) -> Self {
        match n {
            2 => Self::V2,
            3 => Self::V3,
            4 => Self::V4,
            _ => Self::Scalar,
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Bool => "bool",
            Self::Int => "int",
            Self::Scalar => "float",
            Self::V2 => "vec2",
            Self::V3 => "vec3",
            Self::V4 => "vec4",
        }
    }
    pub(super) fn decode(raw: &Value) -> Res<(Self, Vec4)> {
        let number = |v: &Value| {
            let n = v.as_f64().ok_or("Expected numeric default")? as f32;
            if !n.is_finite() || n.abs() > vm::MAX_VALUE {
                Err("Default out of bounds")
            } else {
                Ok(n)
            }
        };
        match raw {
            Value::Bool(b) => Ok((Self::Bool, Vec4::new(*b as u8 as f32, 0., 0., 0.))),
            Value::Number(_) => Ok((Self::Scalar, Vec4::new(number(raw)?, 0., 0., 0.))),
            Value::Array(v) if (2..=4).contains(&v.len()) => {
                let mut out = Vec4::ZERO;
                for (i, x) in v.iter().enumerate() {
                    out[i] = number(x)?;
                }
                Ok((Self::vector(v.len() as u32), out))
            }
            Value::Object(o) if o.keys().all(|k| matches!(k.as_str(), "type" | "default")) => {
                let ty = match o.get("type").and_then(Value::as_str) {
                    Some("int") => Self::Int,
                    Some("float") => Self::Scalar,
                    Some("bool") => Self::Bool,
                    Some("vec2") => Self::V2,
                    Some("vec3") => Self::V3,
                    Some("vec4" | "color") => Self::V4,
                    _ => return Err("Expected type bool, int, float, vec2, vec3 or vec4".into()),
                };
                if let Some(init) = o.get("default") {
                    if init.is_object() {
                        return Err("No nested declarations".into());
                    }
                    let (given, v) = Self::decode(init)?;
                    if ty != given
                        && !(ty == Self::Int && given == Self::Scalar && v.x.fract() == 0.)
                    {
                        return Err(format!("Expected {} default", ty.name()));
                    }
                    Ok((ty, v))
                } else {
                    Ok((ty, Vec4::ZERO))
                }
            }
            _ => Err("Expected literal bool, float, numeric vector, or {type, default}".into()),
        }
    }
    pub fn json(self, v: Vec4) -> Value {
        match self {
            Self::Bool => json!(v.x != 0.),
            Self::Int => json!(v.x as i32),
            Self::Scalar => json!(v.x),
            _ => json!(&v.to_array()[..self.width() as usize]),
        }
    }
}

fn ident(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 48
        && !s.as_bytes()[0].is_ascii_digit()
        && s.bytes().all(|x| x.is_ascii_alphanumeric() || x == b'_')
}
fn label(s: &str) -> bool {
    !s.is_empty() && s.len() <= 96 && s.trim() == s && !s.chars().any(char::is_control)
}

#[derive(Default, Debug)]
pub(super) struct Schema {
    pub by_name: BTreeMap<String, (usize, Ty)>,
    pub defaults: Vec<Vec4>,
    curves: BTreeMap<String, Clock>,
}
impl Schema {
    fn new(items: &BTreeMap<String, Value>, limit: usize) -> Res<Self> {
        if items.len() > limit {
            return Err(format!("Exceeded {limit} named variables"));
        }
        let mut obj = Self::default();
        for (name, raw) in items {
            if !ident(name) {
                return Err(format!("Invalid variable {name:.48}"));
            }
            let (ty, v) = Ty::decode(raw).map_err(|e| format!("{name}: {e}"))?;
            obj.add(name, ty, v)?;
        }
        Ok(obj)
    }
    fn add(&mut self, name: &str, ty: Ty, v: Vec4) -> Res<()> {
        if self
            .by_name
            .insert(name.into(), (self.defaults.len(), ty))
            .is_some()
        {
            return Err(format!("Reserved variable name {name}"));
        }
        self.defaults.push(v);
        Ok(())
    }
    pub fn to_json(&self, values: &[Vec4]) -> Value {
        Value::Object(
            self.by_name
                .iter()
                .map(|(key, &(i, t))| (key.clone(), t.json(values[i])))
                .collect(),
        )
    }
    fn names(&self) -> Value {
        Value::Object(
            self.by_name
                .iter()
                .map(|(k, (_, t))| (k.clone(), json!(t.name())))
                .collect(),
        )
    }
    fn overrides(&self, attrs: &BTreeMap<String, Value>) -> Res<Vec<Vec4>> {
        let mut data = self.defaults.clone();
        for (name, v) in attrs {
            let &(index, want) = self
                .by_name
                .get(name)
                .ok_or_else(|| format!("Unknown signal attribute {name:.48}"))?;
            let (ty, value) = Ty::decode(v)?;
            if ty != want && !(want == Ty::Int && ty == Ty::Scalar && value.x.fract() == 0.) {
                return Err(format!(
                    "Expected {} for signal attribute {name}",
                    want.name()
                ));
            }
            data[index] = value;
        }
        Ok(data)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stage {
    System,
    Emitter,
    Particle,
}
#[derive(Clone, Copy)]
pub(super) struct Slot {
    pub slot: usize,
    pub ty: Ty,
    pub lanes: u32,
    writable: bool,
}
pub(super) struct Env {
    stage: Stage,
    slots: BTreeMap<String, Slot>,
    signals: BTreeMap<String, usize>,
    fields: BTreeMap<String, usize>,
}
impl Env {
    fn insert(&mut self, name: &str, slot: usize, ty: Ty, offset: u32, writable: bool) -> Res<()> {
        let lanes = if ty.width() == 1 { offset } else { 0xe4 };
        if self
            .slots
            .insert(
                name.into(),
                Slot {
                    slot,
                    ty,
                    lanes,
                    writable,
                },
            )
            .is_some()
        {
            return Err(format!("Duplicate or reserved variable name {name}"));
        }
        Ok(())
    }
    fn new(
        stage: Stage,
        schema: &Schema,
        globals: &Schema,
        vars: &Schema,
        fields: &[String],
        signals: &[String],
    ) -> Res<Self> {
        use Ty::*;
        let mut env = Self {
            stage,
            slots: BTreeMap::new(),
            signals: signals
                .iter()
                .enumerate()
                .map(|(i, s)| (s.clone(), i))
                .collect(),
            fields: BTreeMap::new(),
        };
        env.insert("frame", 9, Int, 0, false)?;
        env.insert("seed", 9, Int, 1, false)?;
        env.insert("fps", 10, Int, 0, false)?;
        env.insert("seconds", 10, Scalar, 1, false)?;
        if stage != Stage::System {
            env.insert("index", 7, Int, 1, false)?;
        }
        if stage == Stage::Particle {
            for (name, slot, ty, offset, writable) in [
                ("position", 0, V3, 0, true),
                ("pos", 0, V3, 0, true),
                ("age", 0, Scalar, 3, false),
                ("velocity", 1, V3, 0, true),
                ("vel", 1, V3, 0, true),
                ("life", 1, Scalar, 3, true),
                ("color", 2, V4, 0, true),
                ("angle", 3, V3, 0, true),
                ("size", 3, Scalar, 3, true),
                ("spin", 4, V3, 0, true),
                ("distance", 4, Scalar, 3, false),
                ("normal", 5, V3, 0, false),
                ("hits", 5, Int, 3, false),
                ("event_velocity", 6, V3, 0, false),
                ("energy", 6, Scalar, 3, true),
                ("id", 7, Int, 0, false),
                ("parent", 7, Int, 2, false),
                ("t", 7, Scalar, 3, false),
                ("hit_speed", 8, Scalar, 0, false),
                ("material", 8, Int, 1, false),
                ("water", 8, Bool, 2, false),
                ("depth", 8, Int, 3, false),
            ] {
                env.insert(name, slot, ty, offset, writable)?;
            }
            for (k, &(i, t)) in &schema.by_name {
                if matches!(
                    k.as_str(),
                    "true" | "false" | "pi" | "tau" | "speed" | "system" | "emitter" | "curve"
                ) {
                    return Err(format!("Reserved variable {k}"));
                }
                env.insert(k, BASE + i, t, 0, true)?;
            }
        }
        let g = BASE + schema.defaults.len();
        for (k, &(i, t)) in &globals.by_name {
            if let Some(&clock) = globals.curves.get(k) {
                if clock == Clock::Frame
                    || (clock == Clock::Local && stage != Stage::System)
                    || stage == Stage::Particle
                {
                    env.insert(k, g + i, t, 0, false)?;
                }
            } else {
                env.insert(&format!("system.{k}"), g + i, t, 0, stage == Stage::System)?;
            }
        }
        if stage != Stage::System {
            let l = g + globals.defaults.len();
            for (k, &(i, t)) in &vars.by_name {
                env.insert(
                    &format!("emitter.{k}"),
                    l + i,
                    t,
                    0,
                    stage == Stage::Emitter,
                )?;
            }
            for (i, k) in fields.iter().enumerate() {
                env.fields.insert(k.clone(), l + vars.defaults.len() + i);
            }
        }
        Ok(env)
    }
    pub fn resolve(&self, name: &str, write: bool) -> Res<Slot> {
        let slot = if let Some(v) = self.slots.get(name) {
            *v
        } else {
            let (root, swizzle) = name
                .rsplit_once('.')
                .ok_or_else(|| format!("Unknown variable {name:.64}"))?;
            let Some(v) = self.slots.get(root) else {
                return Err(format!("Unknown variable {name:.64}"));
            };
            if !(1..=4).contains(&swizzle.len()) || v.ty.width() < 2 {
                return Err(format!("Invalid swizzle {name:.64}"));
            }
            let mut lanes = 0;
            for (i, x) in swizzle.bytes().enumerate() {
                let component = match x {
                    b'x' | b'r' => 0,
                    b'y' | b'g' => 1,
                    b'z' | b'b' => 2,
                    b'w' | b'a' => 3,
                    _ => 4,
                };
                if component >= v.ty.width() {
                    return Err(format!("Swizzle outside {root}"));
                }
                if write && i > 0 && (lanes & 3) + i as u32 != component {
                    return Err("Write swizzles must be contiguous, e.g. color.rgb".into());
                }
                lanes |= component << (2 * i);
            }
            Slot {
                ty: Ty::vector(swizzle.len() as u32),
                lanes,
                ..*v
            }
        };
        if write && !slot.writable {
            return Err(format!("Read-only variable {name}"));
        }
        Ok(slot)
    }
}

pub(super) struct Compiled {
    pub vars: Schema,
    pub fields: Vec<String>,
    pub emitter_spawn: Vec<Inst>,
    pub emitter_update: Vec<Inst>,
    pub spawn: Vec<Inst>,
    pub update: Vec<Inst>,
    pub event: Vec<Inst>,
    pub collision: Vec<Inst>,
    pub death: Vec<Inst>,
    pub after: Vec<Inst>,
}
pub(super) struct Program {
    pub attrs: Arc<Schema>,
    pub globals: Schema,
    pub system_spawn: Vec<Inst>,
    pub system_update: Vec<Inst>,
    pub names: Vec<String>,
    pub emitters: Vec<Compiled>,
    pub signals: BTreeMap<usize, Vec<Event>>,
    pub sinks: BTreeMap<String, Vec<usize>>,
    pub uses_colliders: bool,
    pub uses_mesh: bool,
    pub uses_stage: bool,
    pub uses_fields: bool,
    pub cost: usize,
}

struct Expand<'a> {
    modules: &'a BTreeMap<String, Vec<Op>>,
    used: BTreeSet<String>,
    path: Vec<String>,
    ops: usize,
    total: usize,
}
impl Expand<'_> {
    fn block(&mut self, env: &Env, ops: &[Op], salt: u32) -> Res<Vec<Inst>> {
        self.ops = 0;
        let mut w = Writer::new(env, salt);
        self.walk(&mut w, ops)?;
        self.total += w.code.len();
        if self.total > 65_536 {
            return Err("System exceeds 65,536 expanded instructions".into());
        }
        Ok(w.code)
    }
    fn walk(&mut self, w: &mut Writer<'_>, ops: &[Op]) -> Res<()> {
        for (i, op) in ops.iter().enumerate() {
            self.ops += 1;
            if self.ops > 256 {
                return Err("A stage may expand at most 256 operations".into());
            }
            self.one(w, op)
                .map_err(|e| format!("[{i}].{:.32}: {e}", op.op))?;
        }
        Ok(())
    }
    fn one(&mut self, w: &mut Writer<'_>, op: &Op) -> Res<()> {
        let cond = op.when.as_ref().map(|v| w.condition(v)).transpose()?;
        let name = op.op.as_str();
        let assigns = matches!(name, "set" | "add" | "mul" | "min" | "max");
        if (!op.target.is_empty()) != (assigns || name == "sample")
            || (!op.module.is_empty()) != (name == "call")
            || (!op.channel.is_empty()) != (name == "sample")
            || (!op.event.is_empty()) != (name == "emit")
            || op.value.is_some() != (assigns || name == "force")
        {
            return Err("Missing or unexpected operands, see vocabulary".into());
        }
        match name {
            "call" => {
                if self.path.len() >= 8 || self.path.contains(&op.module) {
                    return Err(format!("Recursive or too deep module {:.48}", op.module));
                }
                let body = self
                    .modules
                    .get(&op.module)
                    .ok_or_else(|| format!("Unknown module {:.48}", op.module))?;
                self.used.insert(op.module.clone());
                self.path.push(op.module.clone());
                self.walk(w, body)?;
                self.path.pop();
            }
            "emit" | "kill" | "sample" if w.env.stage != Stage::Particle => {
                return Err("This operation requires a particle stage".into());
            }
            "emit" => {
                let id = *w.env.signals.get(&op.event).ok_or("Invalid event name")?;
                w.stmt(Code::Signal, 0, id as u32, 0, 0)?;
            }
            "kill" => w.stmt(Code::Kill, 0, 0, 0, 0)?,
            "sample" => {
                let slot = *w.env.fields.get(&op.channel).ok_or("Unknown field")?;
                let ty = w.env.resolve(&op.target, true)?.ty;
                if ty == Ty::Bool {
                    return Err("Sample a numeric field then test its value".into());
                }
                w.field(slot, ty)?;
                w.store(&op.target, ty)?;
            }
            "set" | "add" | "mul" | "min" | "max" | "force" => {
                let dest = if name == "force" {
                    "velocity"
                } else {
                    &op.target
                };
                let t = if name == "set" {
                    None
                } else {
                    Some(w.load(dest)?)
                };
                let value = w.value(op.value.as_ref().unwrap())?;
                let kind = if let Some(l) = t {
                    let op = match name {
                        "mul" => Code::Mul,
                        "min" => Code::Min,
                        "max" => Code::Max,
                        _ => Code::Add,
                    };
                    w.apply(op, l, value)?
                } else {
                    value
                };
                w.store(dest, kind)?;
            }
            _ => return Err("Unknown operation".into()),
        }
        if let Some(k) = cond {
            w.code[k][1] = w.code.len() as u32;
        }
        Ok(())
    }
}

fn bounded(v: [f32; 3], max: f32) -> bool {
    v.iter().all(|a| a.abs() <= max)
}
fn in_unit(x: f32) -> bool {
    (0.0..=1.).contains(&x)
}
fn check_emitter(e: &Emitter) -> Res<()> {
    if !label(&e.name) {
        return Err("Invalid emitter name".into());
    }
    if e.start >= MAX_FRAMES
        || e.end.is_some_and(|end| end < e.start || end >= MAX_FRAMES)
        || !(1..=MAX_FRAMES).contains(&e.duration)
        || e.period > MAX_FRAMES
        || e.period != 0 && e.period < e.duration
        || e.delay >= MAX_FRAMES
        || e.count > 262_144
        || !(1.0..=MAX_FRAMES as f32).contains(&e.life)
    {
        return Err("Invalid count, start/end, duration, life, delay or period".into());
    }
    if !e.on.is_empty() && (!label(&e.on) || e.period != 0 || e.duration != 1)
        || e.on.is_empty() && (!e.source.is_empty() || e.delay != 0)
    {
        return Err("Event emitters use one-frame bursts. source/delay require on".into());
    }
    if e.marker.len() > 192
        || e.marker.chars().any(char::is_control)
        || e.marker.is_empty() && (e.follow || e.inherit_marker != 0.)
        || e.mesh >= 8
        || !bounded(e.position, 256.)
        || !bounded(e.velocity, 32.)
        || !bounded(e.angle, 1e5)
        || !bounded(e.spin, 1000.)
        || !bounded(e.direction, 1e3)
        || Vec3::from(e.direction).length_squared() < 1e-12
        || !bounded(e.gravity, 16.)
        || !e.color.iter().all(|c| (0.0..=64.).contains(c))
        || e.color[3] > 1.
        || !(0.0..=180.).contains(&e.spread)
        || !(0.0..=32.).contains(&e.size)
        || !(0.0..=32.).contains(&e.radius)
        || !(0.0..=32.).contains(&e.jitter)
        || !(-32.0..=32.).contains(&e.speed)
        || !(0.0..=16.).contains(&e.turbulence)
        || !(0.0..=1024.).contains(&e.frequency)
        || !(-8.0..=8.).contains(&e.inherit_velocity)
        || !(-8.0..=8.).contains(&e.inherit_marker)
        || !(0.0..=32.).contains(&e.collision_radius)
        || !(0.0..=2.).contains(&e.bounce)
        || e.trail > 128
        || ![
            e.life_spread,
            e.size_spread,
            e.speed_spread,
            e.drag,
            e.stick,
            e.friction,
            e.penetration,
        ]
        .into_iter()
        .all(in_unit)
    {
        return Err(
            "Invalid initial state, marker, force, trail, collision or distribution".into(),
        );
    }
    if e.points.len() > 65_536
        || e.velocities.len() > 65_536
        || e.sizes.len() > 65_536
        || !e.points.iter().all(|&p| bounded(p, 256.))
        || !e.velocities.iter().all(|&v| bounded(v, 32.))
        || !e.sizes.iter().all(|n| (0.0..=32.).contains(n))
    {
        return Err("Invalid indexed point set".into());
    }
    if e.renderers.len() > 16 || !e.renderers.iter().all(Renderer::valid) {
        return Err("Invalid renderer or exceeded 16 renderers".into());
    }
    Ok(())
}

impl Program {
    pub fn new(s: &System) -> Res<Self> {
        if !(1..=262_144).contains(&s.max_particles)
            || !(1..=32_768).contains(&s.max_events)
            || s.max_depth > 12
            || !(0.0..=32.).contains(&s.merge_distance)
        {
            return Err("Expected max_particles 1..262144, max_events 1..32768, max_depth 0..12 and merge_distance 0..32".into());
        }
        if s.emitters.len() > 96
            || s.modules.len() > 128
            || s.signals.len() > 8192
            || s.colliders.len() > 256
            || !s.colliders.iter().all(Collider::valid)
        {
            return Err("Invalid colliders or exceeded 96 emitters, 128 modules, 8192 signals or 256 colliders".into());
        }
        let attrs = Arc::new(Schema::new(&s.attributes, 32)?);
        let mut globals = Schema::new(&s.parameters, 16)?;
        let mut key_count = 0;
        for (name, curve) in &s.curves {
            let (clock, track) = curve.source();
            if !ident(name) || track.frames().next().is_none() {
                return Err(format!("Invalid or empty curve {name:.48}"));
            }
            key_count += track.frames().count();
            let k = format!("curve.{name}");
            globals.add(&k, Ty::Scalar, Vec4::ZERO)?;
            globals.curves.insert(k, clock);
        }
        if s.curves.len() > 16 || key_count > 8192 {
            return Err("Exceeded 16 curves or 8192 keys".into());
        }
        let mut fields = BTreeSet::new();
        let mut names = BTreeSet::new();
        let mut words = 0usize;
        let mut scan = |ops: &[Op]| -> Res<()> {
            words += ops.len();
            if words > 16_384 {
                return Err("More than 16,384 input ops".into());
            }
            for op in ops {
                if op.op == "sample" {
                    if !crate::field::valid_name(&op.channel) {
                        return Err("Invalid channel".into());
                    }
                    fields.insert(op.channel.clone());
                }
                if op.op == "emit" {
                    if !label(&op.event)
                        || matches!(
                            op.event.as_str(),
                            "birth" | "death" | "collision" | "water" | "peer"
                        )
                    {
                        return Err("Custom events need a non-reserved name".into());
                    }
                    names.insert(op.event.clone());
                }
            }
            Ok(())
        };
        for (name, block) in &s.modules {
            if !label(name) || block.is_empty() {
                return Err("Module needs a name and a nonempty block".into());
            }
            scan(block)?;
        }
        let mut emitter_names = BTreeSet::new();
        let mut points = 0;
        for (i, e) in s.emitters.iter().enumerate() {
            check_emitter(e).map_err(|x| format!("emitters[{i}]({:.48}): {x}", e.name))?;
            if !emitter_names.insert(&e.name) {
                return Err(format!("Duplicate emitter {}", e.name));
            }
            for block in [
                &e.emitter_spawn,
                &e.emitter_update,
                &e.event,
                &e.spawn,
                &e.update,
                &e.after,
                &e.collision,
                &e.death,
            ] {
                scan(block)?;
            }
            points += e.points.len() + e.velocities.len() + e.sizes.len();
        }
        if names.len() > 24 || fields.len() > 12 || points > 524_288 {
            return Err(
                "Exceeded 24 custom events, 12 field channels or 524288 indexed values".into(),
            );
        }
        let fields: Vec<_> = fields.into_iter().collect();
        let names: Vec<_> = names.into_iter().collect();
        let mut expand = Expand {
            modules: &s.modules,
            used: BTreeSet::new(),
            path: vec![],
            ops: 0,
            total: 0,
        };
        let env = Env::new(
            Stage::System,
            &attrs,
            &globals,
            &Schema::default(),
            &[],
            &names,
        )?;
        let system_spawn = expand
            .block(&env, &s.system_spawn, 10)
            .map_err(|x| format!("system_spawn{x}"))?;
        let system_update = expand
            .block(&env, &s.system_update, 11)
            .map_err(|x| format!("system_update{x}"))?;
        let mut emitters = vec![];
        let mut sinks: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        let mut uses_fields = false;
        // A library can be imported before its call sites exist. Reuse the
        // scopes built for actual callers, once per distinct local layout.
        // Variable defaults do not affect typing. Ordered keys also make the
        // trial order independent of the order of the emitters.
        let mut templates = BTreeMap::new();
        for (i, e) in s.emitters.iter().enumerate() {
            let mut build = |expand: &mut Expand<'_>| -> Res<Compiled> {
                if !e.source.is_empty() && !emitter_names.contains(&e.source) {
                    return Err(format!("Unknown source {:.48}", e.source));
                }
                if !e.on.is_empty()
                    && !matches!(
                        e.on.as_str(),
                        "birth" | "death" | "collision" | "water" | "peer"
                    )
                    && !names.contains(&e.on)
                    && !s.signals.iter().any(|x| x.event == e.on)
                {
                    return Err(format!("No source for event {}", e.on));
                }
                let mut vars = Schema::new(&e.variables, 16)?;
                vars.add("position", Ty::V3, Vec3::from(e.position).extend(0.))?;
                vars.add("velocity", Ty::V3, Vec3::from(e.velocity).extend(0.))?;
                vars.add("rate", Ty::Scalar, Vec4::X)?;
                let local = Env::new(Stage::Emitter, &attrs, &globals, &vars, &fields, &names)?;
                let particle = Env::new(Stage::Particle, &attrs, &globals, &vars, &fields, &names)?;
                let begin_fields =
                    BASE + attrs.defaults.len() + globals.defaults.len() + vars.defaults.len();
                if begin_fields + fields.len() > vm::MAX_REGS {
                    return Err("Too many particle registers".into());
                }
                let mut out = Compiled {
                    vars,
                    fields: vec![],
                    emitter_spawn: expand
                        .block(&local, &e.emitter_spawn, 20)
                        .map_err(|x| format!("emitter_spawn{x}"))?,
                    emitter_update: expand
                        .block(&local, &e.emitter_update, 21)
                        .map_err(|x| format!("emitter_update{x}"))?,
                    spawn: expand
                        .block(&particle, &e.spawn, 30)
                        .map_err(|x| format!("spawn{x}"))?,
                    update: expand
                        .block(&particle, &e.update, 31)
                        .map_err(|x| format!("update{x}"))?,
                    event: expand
                        .block(&particle, &e.event, 32)
                        .map_err(|x| format!("event{x}"))?,
                    collision: expand
                        .block(&particle, &e.collision, 33)
                        .map_err(|x| format!("collision{x}"))?,
                    death: expand
                        .block(&particle, &e.death, 34)
                        .map_err(|x| format!("death{x}"))?,
                    after: expand
                        .block(&particle, &e.after, 35)
                        .map_err(|x| format!("after{x}"))?,
                };
                // Trim unused sample slots so one emitter's optional channel
                // cannot add a probe per particle to other emitters.
                for block in [
                    &out.spawn,
                    &out.update,
                    &out.event,
                    &out.collision,
                    &out.death,
                    &out.after,
                ] {
                    for inst in block {
                        if inst[0] == Code::Load as u32 && inst[1] as usize >= begin_fields {
                            let k = inst[1] as usize - begin_fields;
                            if k >= out.fields.len() {
                                out.fields.resize(k + 1, String::new());
                            }
                            out.fields[k] = fields[k].clone();
                        }
                    }
                }
                if expand.used.len() < s.modules.len() && !templates.contains_key(&out.vars.by_name)
                {
                    templates.insert(out.vars.by_name.clone(), (particle, local));
                }
                Ok(out)
            };
            let item = build(&mut expand).map_err(|x| format!("emitters[{i}]({}): {x}", e.name))?;
            if e.enabled {
                if !e.on.is_empty() {
                    sinks.entry(e.on.clone()).or_default().push(i);
                }
                uses_fields |= !item.fields.is_empty();
            }
            emitters.push(item);
        }
        // Compile otherwise unreachable library modules too. Inactive branches
        // and modules cannot hide recursion or arbitrary unknown input names.
        if emitters.is_empty() {
            let mut vars = Schema::default();
            vars.add("position", Ty::V3, Vec4::ZERO)?;
            vars.add("velocity", Ty::V3, Vec4::ZERO)?;
            vars.add("rate", Ty::Scalar, Vec4::X)?;
            let particle = Env::new(Stage::Particle, &attrs, &globals, &vars, &fields, &names)?;
            let local = Env::new(Stage::Emitter, &attrs, &globals, &vars, &fields, &names)?;
            templates.insert(vars.by_name, (particle, local));
        }
        for (name, block) in &s.modules {
            if !expand.used.contains(name) {
                // A newly imported library can include system or emitter
                // controllers before it has any users. Accept the module if
                // one legal scope checks out. Its actual callers, when added,
                // are all checked independently in their concrete scopes.
                let mut error = None;
                // Try the shared system scope once. Only a successful
                // expansion contributes to the instruction budget.
                for scope in templates.values().flat_map(|(p, e)| [p, e]).chain([&env]) {
                    let mut trial = Expand {
                        modules: &s.modules,
                        used: BTreeSet::new(),
                        path: vec![],
                        ops: 0,
                        total: expand.total,
                    };
                    match trial.block(scope, block, 0) {
                        Ok(_) => {
                            expand.total = trial.total;
                            expand.used.extend(trial.used);
                            error = None;
                            break;
                        }
                        Err(err) => {
                            error.get_or_insert(err);
                        }
                    }
                }
                if let Some(err) = error {
                    return Err(format!("modules[{name}]{err}"));
                }
            }
        }
        let mut signals: BTreeMap<usize, Vec<Event>> = BTreeMap::new();
        for (i, signal) in s.signals.iter().enumerate() {
            if !label(&signal.event)
                || signal.frame >= MAX_FRAMES
                || !bounded(signal.position, 256.)
                || !bounded(signal.velocity, 32.)
                || !bounded(signal.normal, 128.)
                || !(0.0..=vm::MAX_VALUE).contains(&signal.energy)
            {
                return Err(format!("Invalid signal {i}"));
            }
            let data = attrs.overrides(&signal.attributes)?;
            signals.entry(signal.frame).or_default().push(Event {
                frame: signal.frame,
                event: signal.event.clone(),
                emitter: String::new(),
                id: 0,
                parent: 0,
                depth: 0,
                position: signal.position,
                velocity: signal.velocity,
                normal: signal.normal,
                energy: signal.energy,
                material: signal.material,
                water: signal.event == "water",
                collider: None,
                attrs: Payload {
                    schema: attrs.clone(),
                    data,
                },
            });
        }
        Ok(Self {
            attrs,
            globals,
            system_spawn,
            system_update,
            names,
            emitters,
            signals,
            sinks,
            uses_colliders: s.emitters.iter().any(|e| e.enabled && e.collide),
            uses_mesh: s
                .emitters
                .iter()
                .any(|e| e.enabled && e.shape == Shape::Mesh),
            uses_stage: s.emitters.iter().any(|e| e.enabled && !e.marker.is_empty()),
            uses_fields,
            cost: expand.total,
        })
    }
}

/// Static validation for both standalone MCP calls and the editor's project
/// deserializer. Compilation never starts a device, opens files or emits particles.
pub fn compile(s: &System) -> Res<Value> {
    let p = Program::new(s)?;
    let stats: Vec<_> = p
        .emitters
        .iter()
        .zip(&s.emitters)
        .map(|(c, e)| {
            json!({
                "name":e.name, "enabled":e.enabled,"renderers":e.renderers.len(),"on":e.on,
                "peers":e.peers,"collide":e.collide,
                "instructions":{
                    "emitter_spawn":c.emitter_spawn.len(),"emitter_update":c.emitter_update.len(),
                    "event":c.event.len(),"spawn":c.spawn.len(),"update":c.update.len(),
                    "collision":c.collision.len(),"death":c.death.len(),"after":c.after.len()
                },
                "fields":c.fields.iter().filter(|x|!x.is_empty()).collect::<Vec<_>>(),
            })
        })
        .collect();
    let uses_peers = s
        .emitters
        .iter()
        .any(|e| e.enabled && e.peers && e.count > 0);
    let auto_update = s.backend == Backend::Auto
        && p.emitters.iter().zip(&s.emitters).any(|(c, e)| {
            e.enabled && e.count > 0 && kernel::worthwhile(s.max_particles, c.update.len())
        });
    let auto_peers =
        s.backend == Backend::Auto && uses_peers && s.max_particles >= kernel::AUTO_PEERS;
    Ok(json!({
        "valid":true, "instructions":p.cost,"gpu_requested":s.backend==Backend::Gpu,"backend":s.backend,
        "auto_gpu":{"live_per_emitter":kernel::AUTO_LIVE,"update_instructions":kernel::AUTO_CODE,
            "peer_live":kernel::AUTO_PEERS,"possible":auto_update || auto_peers,
            "update_possible":auto_update,"peer_possible":auto_peers,
            "scope":"graph budget only. Profile actual active particles per frame"},
        "attributes":p.attrs.names(),"parameters":p.globals.names(),
        "events":p.names,"emitters":stats,"uses_colliders":p.uses_colliders,"uses_peers":uses_peers,
        "uses_scene_mesh":p.uses_mesh,"uses_markers":p.uses_stage,
        "signals":s.signals.len(),"modules":s.modules.keys().collect::<Vec<_>>(),
        "limits":{"particles":s.max_particles,"events_per_frame":s.max_events,"depth":s.max_depth},
    }))
}
