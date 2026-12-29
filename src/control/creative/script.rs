// SPDX-License-Identifier: GPL-3.0-only
//! Single-pass, bounded recipe expansion. All mutations target a private
//! Project. Operations have no generic dispatch, asset paths or callbacks.
use super::{
    expression::{Engine, Scope},
    *,
};
use std::collections::BTreeSet;

pub(super) const MAX_OPS: usize = 512;
pub(super) const MAX_DEPTH: usize = 8;
pub(super) const MAX_KEYS: usize = 8192;
pub(super) const MAX_VALUES: usize = 500_000;
pub(super) const MAX_EDITS: usize = 128;

pub(super) struct Program<'a> {
    h: &'a Host,
    engine: Engine,
    ops: usize,
    edits: usize,
    values: usize,
    keys: usize,
    pub(super) field_keys: usize,
    pub(super) field_cells: usize,
    pub(super) fields: Vec<Value>,
    pub(super) warnings: Vec<String>,
    created: Vec<u32>,
    touched: BTreeSet<u32>,
}

fn check_shape(raw: &Value, depth: usize) -> Res<()> {
    if depth > 32 {
        return Err("Recipe JSON exceeds 32 levels".into());
    }
    match raw {
        Value::Array(items) => {
            for v in items {
                check_shape(v, depth + 1)?;
            }
        }
        Value::Object(items) => {
            for (k, v) in items {
                if k.len() > 128 {
                    return Err("Property name exceeds 128 bytes".into());
                }
                check_shape(v, depth + 1)?;
            }
        }
        Value::String(s) if s.len() > 1024 => {
            return Err("Recipe literal exceeds 1024 bytes".into());
        }
        Value::String(src) if src.starts_with('=') => {
            expression::syntax(&src[1..])?;
        }
        Value::Number(n) => {
            expression::number(n.as_f64().ok_or("Expected a bounded number")?)?;
        }
        _ => {}
    }
    Ok(())
}

fn identifier(value: &str, scope: &Scope) -> Res<()> {
    if value.is_empty()
        || value.len() > 32
        || value.as_bytes()[0].is_ascii_digit()
        || !value
            .bytes()
            .all(|x| x.is_ascii_alphanumeric() || x == b'_')
        || matches!(
            value,
            "t" | "frame"
                | "seconds"
                | "x"
                | "y"
                | "z"
                | "r"
                | "pi"
                | "tau"
                | "frames"
                | "fps"
                | "seed"
        )
    {
        return Err(format!("Invalid or reserved variable {value:.40}"));
    }
    if scope.contains_key(value) {
        return Err(format!("Variable {value} already bound"));
    }
    Ok(())
}

fn bind(v: &Value, key: &str, n: f64, scope: &mut Scope) -> Res<()> {
    let name = v[key]
        .as_str()
        .ok_or_else(|| format!("Expected variable name in {key}"))?;
    identifier(name, scope)?;
    scope.insert(name.into(), n);
    Ok(())
}

fn vars(p: &Project, seed: u32, raw: &Value, a: &Value) -> Res<(Scope, Value)> {
    let mut scope = Scope::from([
        ("pi".into(), std::f64::consts::PI),
        ("tau".into(), std::f64::consts::TAU),
        ("frames".into(), p.frames as f64),
        ("fps".into(), p.fps as f64),
        ("seed".into(), f64::from(seed)),
    ]);
    let base = json!(p.flat());
    for &key in spec::PARAMS.iter().chain(spec::EXTRA.iter()) {
        if let Some(value) = base.pointer(&spec::ptr(key)) {
            let name = format!("base.{key}");
            if let Some(num) = value.as_f64() {
                scope.insert(name, num);
            } else if let Some(b) = value.as_bool() {
                scope.insert(name, if b { 1. } else { 0. });
            } else if let Some(color) = value.as_array() {
                for (i, c) in color.iter().enumerate() {
                    if let Some(num) = c.as_f64() {
                        scope.insert(format!("{name}.{i}"), num);
                    }
                }
            }
        }
    }
    let mut inputs = json!({});
    if let Some(defaults) = raw.get("inputs") {
        let entries = defaults
            .as_object()
            .ok_or("inputs must be a numeric object")?;
        if entries.len() > 64 {
            return Err("At most 64 inputs".into());
        }
        for (name, v) in entries {
            identifier(name, &scope)?;
            let n = expression::number(v.as_f64().ok_or("Inputs must be finite numbers")?)?;
            scope.insert(name.clone(), n);
            inputs[name] = v.clone();
        }
    }
    if let Some(overrides) = a.get("inputs") {
        for (name, v) in overrides.as_object().ok_or("Expected an inputs object")? {
            if inputs.get(name).is_none() {
                return Err(format!("Undeclared input {name:.40}"));
            }
            let n = expression::number(v.as_f64().ok_or("Inputs must be finite numbers")?)?;
            scope.insert(name.clone(), n);
            inputs[name] = v.clone();
        }
    }
    Ok((scope, inputs))
}

pub(super) fn active(h: &Host) -> Res<()> {
    if h.0.closed.load(Relaxed) {
        Err("Recipe cancelled: session closed".into())
    } else {
        Ok(())
    }
}

pub(super) fn compile(h: &Host, p: &mut Project, raw: &Value, a: &Value) -> Res<Value> {
    active(h)?;
    keys(raw, &["version", "ops", "inputs", "seed"])?;
    if raw["version"] != 1 {
        return Err("Expected recipe version 1".into());
    }
    check_shape(&raw["ops"], 0)?;
    syntax::check(&raw["ops"], 0)?;
    let seed = field::<u32>(a, "seed", field::<u32>(raw, "seed", p.seed)?)?;
    if raw.get("seed").is_some_and(|s| s.as_u64().is_none()) {
        return Err("Expected a nonnegative integer seed".into());
    }
    let (mut scope, inputs) = vars(p, seed, raw, a)?;
    let mut plan = Program {
        h,
        engine: Engine::new(seed),
        ops: 0,
        edits: 0,
        values: 0,
        keys: 0,
        field_keys: 0,
        field_cells: 0,
        fields: vec![],
        warnings: vec![],
        created: vec![],
        touched: BTreeSet::new(),
    };
    plan.block(p, &raw["ops"], &mut scope, 0)?;
    if plan.ops == 0 {
        return Err("Recipe contains no operations".into());
    }
    if plan.edits == 0 {
        plan.warnings.push("No edit was triggered".into());
    }
    let mut layers = vec![];
    for id in &plan.touched {
        let s = p.stack.get(*id).ok_or("Missing generated layer")?;
        if !p.stack.active(s) || s.length(p.frames) == 0 {
            plan.warnings.push(format!(
                "Layer {id} is muted, excluded by solo, or outside the timeline"
            ));
        }
        layers.push(json!({"id":id,"name":s.name,"start":s.start,"end":s.last(p.frames),"pose_keys":s.keys.len()}));
    }
    if p.fluid.jets_only
        && p.stack.injectors().next().is_none()
        && crate::field::gas_signature(p).is_none()
    {
        plan.warnings
            .push("The main solver has jets_only enabled and no jet layers".into());
    }
    Ok(json!({
        "ok":true,"version":1,"seed":seed,"inputs":inputs,"created":plan.created,
        "layers":layers,"fields":plan.fields,"warnings":plan.warnings,
        "stats":{"ops":plan.ops,"edits":plan.edits,"keys":plan.keys,
           "field_keys":plan.field_keys,"field_cells":plan.field_cells,"expression_steps":plan.engine.used()}
    }))
}

impl Program<'_> {
    pub(super) fn active(&self) -> Res<()> {
        active(self.h)
    }
    pub(super) fn scalar(&mut self, v: &Value, scope: &Scope) -> Res<f64> {
        if let Some(n) = v.as_f64() {
            return expression::number(n);
        }
        let src = v
            .as_str()
            .and_then(|s| s.strip_prefix('='))
            .ok_or("Expected a number or =expression")?;
        self.engine
            .eval(src, scope)
            .map_err(|e| format!("{e} in ={src:.120}"))
    }
    pub(super) fn eval(&mut self, v: &Value, scope: &Scope) -> Res<Value> {
        self.values += 1;
        if self.values > MAX_VALUES {
            return Err("Recipe expands beyond 500000 values".into());
        }
        Ok(match v {
            Value::String(s) if s.starts_with('=') => {
                let n = self.scalar(v, scope)?;
                if n.fract() == 0. {
                    json!(n as i64)
                } else {
                    json!(n)
                }
            }
            Value::Object(map) => {
                let mut obj = json!({});
                for (name, x) in map {
                    obj[name] = self.eval(x, scope)?;
                }
                obj
            }
            Value::Array(items) => Value::Array(
                items
                    .iter()
                    .map(|x| self.eval(x, scope))
                    .collect::<Res<Vec<_>>>()?,
            ),
            _ => v.clone(),
        })
    }
    pub(super) fn extract(&mut self, v: &Value, names: &[&str], scope: &Scope) -> Res<Value> {
        let mut obj = json!({});
        for &k in names {
            if let Some(x) = v.get(k) {
                obj[k] = self.eval(x, scope)?;
            }
        }
        Ok(obj)
    }
    pub(super) fn reserve_keys(&mut self, n: usize) -> Res<()> {
        self.keys += n;
        if self.keys > MAX_KEYS {
            return Err("Recipe exceeds 8192 generated animation keys".into());
        }
        Ok(())
    }
    pub(super) fn layer_id(&mut self, v: &Value, scope: &Scope) -> Res<u32> {
        match v.get("layer") {
            None => Ok(0),
            Some(x) => read(&self.eval(x, scope)?),
        }
    }
    fn block(&mut self, p: &mut Project, list: &Value, scope: &mut Scope, depth: usize) -> Res<()> {
        if depth > MAX_DEPTH {
            return Err("Recipe exceeds 8 nested blocks".into());
        }
        let items = list.as_array().ok_or("Expected an array of operations")?;
        if items.is_empty() {
            return Err("Expected a nonempty operation block".into());
        }
        for (index, v) in items.iter().enumerate() {
            self.active()?;
            self.ops += 1;
            if self.ops > MAX_OPS {
                return Err("Recipe exceeds 512 expanded operations".into());
            }
            let op = v["op"]
                .as_str()
                .ok_or_else(|| format!("ops[{index}]: expected op name"))?;
            self.op(p, v, op, scope, depth)
                .map_err(|e| format!("ops[{index}] {op:.40}: {e}"))?;
        }
        Ok(())
    }

    fn op(
        &mut self,
        p: &mut Project,
        v: &Value,
        op: &str,
        scope: &mut Scope,
        depth: usize,
    ) -> Res<()> {
        match op {
            "let" => {
                return bind(v, "name", self.scalar(&v["value"], scope)?, scope);
            }
            "repeat" => {
                let count = self.scalar(&v["count"], scope)?;
                if !(0.0..=128.0).contains(&count) || count.fract() != 0. {
                    return Err("repeat count must be an integer in 0..128".into());
                }
                for i in 0..count as usize {
                    let mut local = scope.clone();
                    bind(v, "as", i as f64, &mut local)?;
                    self.block(p, &v["do"], &mut local, depth + 1)
                        .map_err(|e| format!("iteration {i}: {e}"))?;
                }
                return Ok(());
            }
            "if" => {
                let key = if self.scalar(&v["test"], scope)? != 0. {
                    "then"
                } else {
                    "else"
                };
                if key == "then" || v.get(key).is_some() {
                    self.block(p, &v[key], &mut scope.clone(), depth + 1)?;
                }
                return Ok(());
            }
            _ => (),
        }
        self.edits += 1;
        if self.edits > MAX_EDITS {
            return Err("Recipe exceeds 128 edits".into());
        }
        let id = match op {
            "semantic" => {
                let args = self.extract(
                    v,
                    &["layer", "values", "mode", "strength", "profile"],
                    scope,
                )?;
                let r = semantic(p, &args)?;
                read::<u32>(&r["layer"])?
            }
            "set" => {
                let mut args = self.extract(v, &["values", "strip"], scope)?;
                if args.get("values").is_none() && args.get("strip").is_none() {
                    return Err("Expected values or strip".into());
                }
                args["id"] = json!(self.layer_id(v, scope)?);
                self.layer(p, args)?
            }
            "layer" => {
                let args = self.extract(v, &["kind", "preset", "values", "strip"], scope)?;
                self.layer(p, args)?
            }
            "emit" => self.emit(p, v, scope)?,
            "field" => self.bake(p, v, scope)?,
            "motion" => self.motion(p, v, scope)?,
            "curve" => self.curve(p, v, scope)?,
            "wind" | "stage" => self.environment(p, v, op, scope)?,
            _ => return Err("Unknown recipe operation. Use creative_info".into()),
        };
        if !p.valid() {
            return Err(format!("Invalid parameters or layer limits for layer {id}"));
        }
        if v.get("as").is_some() {
            bind(v, "as", f64::from(id), scope)?;
        }
        self.touched.insert(id);
        Ok(())
    }
    pub(super) fn layer(&mut self, p: &mut Project, args: Value) -> Res<u32> {
        let existing = args.get("id");
        let name = if existing.is_some() {
            "layer_update"
        } else {
            "layer_add"
        };
        // Match the normal editor checks, including type and enum validation,
        // and never allow the recipe to escape into a file-backed operation.
        spec::validate(name, &args, false)?;
        if let Some(id) = existing {
            p.stack.unlocked(read(id)?)?;
        }
        for (group, forbidden) in [
            ("strip", &["id", "locked", "keys", "rate"][..]),
            (
                "values",
                &["texture", "field", "curves", "shading.mist_tail"][..],
            ),
        ] {
            for key in forbidden {
                if args[group].get(key).is_some() {
                    return Err(format!("{group}.{key} cannot be set from a recipe"));
                }
            }
        }
        let (result, _) = self.h.studio(name, &args, p, 0)?;
        let id = read(&result["id"])?;
        if existing.is_none() {
            self.created.push(id);
        }
        Ok(id)
    }

    fn emit(&mut self, p: &mut Project, v: &Value, scope: &Scope) -> Res<u32> {
        let a = self.extract(
            v,
            &[
                "name", "angle", "pitch", "distance", "height", "speed", "start", "duration",
                "values",
            ],
            scope,
        )?;
        let start = field::<usize>(&a, "start", 0)?;
        if start >= p.frames {
            return Err("Jet start outside timeline".into());
        }
        let duration = field::<usize>(&a, "duration", 6.min(p.frames - start))?;
        if !(1..=p.frames - start).contains(&duration) {
            return Err("Jet duration exceeds remaining frames".into());
        }
        let angle = field::<f64>(&a, "angle", 0.)?.to_radians();
        let pitch = field::<f64>(&a, "pitch", 20.)?.to_radians();
        let speed = field::<f64>(&a, "speed", 0.052)?;
        let distance = field::<f64>(&a, "distance", 0.)?;
        let height = field::<f64>(&a, "height", 0.035)?;
        if !(0.0..=1.).contains(&speed) || distance < 0. {
            return Err("Expected speed 0..1 and nonnegative distance".into());
        }
        let mut values = a.get("values").cloned().unwrap_or_else(|| json!({}));
        keys(
            &values,
            &["density", "heat", "fuel", "radius", "swirl", "turbulence"],
        )?;
        values["velocity"] = json!([
            speed * pitch.cos() * angle.sin(),
            speed * pitch.sin(),
            -speed * pitch.cos() * angle.cos()
        ]);
        let mut strip = json!({"start":start,"end":start+duration-1,
            "pose":{"position":[distance*angle.sin(),height,-distance*angle.cos()]}});
        if let Some(name) = a.get("name") {
            strip["name"] = name.clone();
        }
        self.layer(p, json!({"kind":"jet","strip":strip,"values":values}))
    }

    fn environment(&mut self, p: &mut Project, v: &Value, op: &str, scope: &Scope) -> Res<u32> {
        let id = self.layer_id(v, scope)?;
        p.stack.unlocked(id)?;
        let q = studio_api::effect_mut(p, id)?;
        if op == "wind" {
            const NAMES: &[&str] = &[
                "op", "layer", "wind", "axis", "center", "swirl", "radius", "eddy",
            ];
            let args = self.extract(v, &NAMES[2..], scope)?;
            let mut fluid = json!(q.fluid);
            let map = args.as_object().unwrap();
            if map.is_empty() {
                return Err("Provide a wind or vortex setting".into());
            }
            for (name, value) in map {
                fluid[name] = value.clone();
            }
            q.fluid = read(&fluid)?;
            if !q.fluid.valid() {
                return Err("Wind settings exceed fluid bounds".into());
            }
        } else {
            const NAMES: &[&str] = &["op", "layer", "index", "frame", "gain", "scale", "enabled"];
            let args = self.extract(v, &NAMES[2..], scope)?;
            let index = read::<usize>(&args["index"])?;
            if !(2..=3).contains(&index) {
                return Err("Stage index must be 2 or 3".into());
            }
            let i = index - 2;
            q.fx.enabled[i] = field(&args, "enabled", true)?;
            q.fx.delay[i] = read(&args["frame"])?;
            q.fx.gain[i] = field(&args, "gain", q.fx.gain[i])?;
            q.fx.scale[i] = field(&args, "scale", q.fx.scale[i])?;
            if !q.fx.valid() || q.fx.delay[1] > q.frames - 2 {
                return Err(
                    "Expected 3 <= second < third <= frames-2; gain .01..8 and scale .06..6".into(),
                );
            }
        }
        Ok(id)
    }
}
