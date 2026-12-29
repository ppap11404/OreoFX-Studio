// SPDX-License-Identifier: GPL-3.0-only
//! One vocabulary both for discovery and for structural checks of *all*
//! branches, including branches skipped by a test or a zero-count repeat.
use super::*;

// Name, required keys, optional keys, at least one required from this group.
const OPS: &[(&str, &str, &str, &str)] = &[
    ("let", "name value", "", ""),
    ("repeat", "as count do", "", ""),
    ("if", "test then", "else", ""),
    ("semantic", "", "layer mode strength", "profile values"),
    ("set", "", "layer", "values strip"),
    ("layer", "kind", "as preset values strip", ""),
    (
        "emit",
        "",
        "as name angle pitch distance height speed start duration values",
        "",
    ),
    (
        "field",
        "",
        "layer as from to step strip values grid",
        "density velocity",
    ),
    (
        "motion",
        "",
        "layer from to step ease",
        "position rotation scale gain opacity tint",
    ),
    ("curve", "parameter percent", "layer from to step ease", ""),
    ("wind", "", "layer", "wind center axis radius swirl eddy"),
    ("stage", "index frame", "layer gain scale enabled", ""),
];

fn names(s: &str) -> Vec<&str> {
    s.split_whitespace().collect()
}

pub(super) fn info() -> Value {
    let mut ops = json!({});
    for &(op, required, optional, one) in OPS {
        ops[op] = json!({"required":names(required),"optional":names(optional),"at_least_one_of":names(one)});
    }
    ops
}

pub(super) fn check(list: &Value, depth: usize) -> Res<()> {
    if depth > script::MAX_DEPTH {
        return Err("Recipe exceeds 8 nested blocks".into());
    }
    let items = list.as_array().ok_or("Expected an array of operations")?;
    if items.is_empty() {
        return Err("Expected a nonempty operation block".into());
    }
    for (index, v) in items.iter().enumerate() {
        let op = v["op"]
            .as_str()
            .ok_or_else(|| format!("ops[{index}]: expected op name"))?;
        statement(v, op, depth).map_err(|e| format!("ops[{index}] {op:.40}: {e}"))?;
    }
    Ok(())
}

fn statement(v: &Value, op: &str, depth: usize) -> Res<()> {
    let &(_, required, optional, one) = OPS
        .iter()
        .find(|s| s.0 == op)
        .ok_or("Unknown operation; see creative_info")?;
    let mut allowed = vec!["op"];
    for name in required.split_whitespace() {
        if v.get(name).is_none() {
            return Err(format!("Missing {name}"));
        }
        allowed.push(name);
    }
    if !one.is_empty() && !one.split_whitespace().any(|k| v.get(k).is_some()) {
        return Err(format!("Expected at least one of {one}"));
    }
    allowed.extend(optional.split_whitespace());
    allowed.extend(one.split_whitespace());
    keys(v, &allowed)?;
    for name in ["then", "else", "do"] {
        if let Some(inner) = v.get(name) {
            check(inner, depth + 1)?;
        }
    }
    if v.as_object().unwrap().values().any(Value::is_null) {
        return Err("Top-level operation properties may not be null".into());
    }
    Ok(())
}
