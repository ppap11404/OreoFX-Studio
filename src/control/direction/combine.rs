// SPDX-License-Identifier: GPL-3.0-only
use super::*;

pub(super) fn apply(h: &Host, a: &Value, v: &mut View) -> Res<Value> {
    if let Some(path) = a.get("base") {
        if v.p.stack.iter().any(|s| s.locked) {
            return Err("Unlock layers before replacing the base".into());
        }
        v.p = load(h, path.as_str().ok_or("Expected base project path")?)?;
    }
    let parts = a["parts"].as_array().ok_or("Expected editable parts")?;
    if !(1..=32).contains(&parts.len()) {
        return Err("Expected 1..32 parts".into());
    }
    let mut merged = vec![];
    for (i, part) in parts.iter().enumerate() {
        let allowed = [
            "path",
            "layers",
            "component",
            "start",
            "duration",
            "position",
            "rotation",
            "scale",
            "tint",
            "gain",
            "opacity",
            "extend",
            "blend",
            "title",
        ];
        if let Some(key) = part
            .as_object()
            .ok_or("Expected part object")?
            .keys()
            .find(|k| !allowed.contains(&k.as_str()))
        {
            return Err(format!("Unknown part {i} option {key}"));
        }
        let path = part["path"].as_str().ok_or("Expected part.path")?;
        let mut scene = load(h, path)?;
        let ids: Vec<u32> = field(
            part,
            "layers",
            if let Some(id) = liquid_layer(&scene).filter(|_| !scene.stack.base.enabled) {
                vec![id]
            } else {
                vec![0]
            },
        )?;
        if ids.is_empty() {
            return Err("Select at least one layer per part".into());
        }
        if let Some(c) = part.get("component") {
            let c = c.as_str().ok_or("Component name required")?;
            if !["fire", "smoke", "electric", "wave", "orb", "sparks"].contains(&c) {
                return Err("Unknown component".into());
            }
            for id in &ids {
                let effect = studio_api::effect_mut(&mut scene, *id)?;
                let active = match c {
                    "fire" => effect.shading.show_fire,
                    "smoke" => effect.shading.show_smoke,
                    "sparks" => effect.shading.show_sparks,
                    "wave" => effect.fx.wave,
                    "electric" => effect.electric.enabled,
                    _ => effect.orb.enabled,
                };
                if !active {
                    return Err(format!("Part {i} layer {id} has no active {c}"));
                }
                isolate_component(&mut scene, *id, c)?;
            }
        }
        let title: String = field(
            part,
            "title",
            format!(
                "{} · {}",
                i + 1,
                part["component"].as_str().unwrap_or_else(|| Path::new(path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("图层"))
            ),
        )?;
        if title.trim().is_empty() || title.chars().count() > 48 {
            return Err("Expected a 1..48 character title".into());
        }
        for key in ["start", "duration"] {
            if let Some(n) = part.get(key) {
                let _: usize = read(n)?;
            }
        }
        if let Some(n) = part.get("extend") {
            let _: bool = read(n)?;
        }
        let mut result = library::combine_part(scene, ids, title.clone(), part, v)?;
        for key in result["ids"].as_array().ok_or("No inserted layers")? {
            let s =
                v.p.stack
                    .get_mut(read(key)?)
                    .ok_or("Missing output layer")?;
            if part.get("title").is_some() {
                s.name = title.clone();
            }
            if let Some(blend) = part.get("blend") {
                s.blend = Blend::ALL
                    .into_iter()
                    .find(|b| {
                        blend
                            .as_str()
                            .is_some_and(|s| s.eq_ignore_ascii_case(&format!("{b:?}")))
                    })
                    .ok_or("Expected normal/add/screen/multiply/erase")?;
            }
        }
        result["path"] = json!(path);
        result["component"] = part["component"].clone();
        merged.push(result);
    }
    let patch = ops(h, a, v)?;
    Ok(json!({"inserted":merged,"patch":patch}))
}
