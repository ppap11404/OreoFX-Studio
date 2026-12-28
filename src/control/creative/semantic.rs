// SPDX-License-Identifier: GPL-3.0-only
//! A calibrated set of independent, inspectable art controls. The ranges below
//! are useful creative spans, not the much wider editor safety bounds.
use super::*;

struct Dial {
    key: &'static str,
    label: &'static str,
    paths: &'static [(&'static str, f64, f64)],
}
const DIALS: &[Dial] = &[
    Dial {
        key: "power",
        label: "爆发规模",
        paths: &[
            ("spread", 0.50, 1.20),
            ("emission", 0.52, 1.40),
            ("fluid.expansion", 0.46, 1.78),
            ("fx.radius", 0.30, 0.93),
        ],
    },
    Dial {
        key: "fragmentation",
        label: "碎裂与放射",
        paths: &[
            ("variation", 0.28, 1.55),
            ("detail", 0.52, 1.43),
            ("shading.breakup", 0.34, 1.85),
            ("fluid.micro", 0.40, 1.80),
            ("spikes", 0., 1.24),
            ("fx.fan", 0.42, 1.58),
        ],
    },
    Dial {
        key: "smoke_weight",
        label: "浓烟厚重感",
        paths: &[
            ("smoke", 0.09, 1.72),
            ("decay", 4.0, 1.42),
            ("depth", 0.54, 1.74),
            ("fluid.oxygen", 1.34, 0.76),
        ],
    },
    Dial {
        key: "roll",
        label: "烟团翻滚",
        paths: &[
            ("curl", 0.30, 1.61),
            ("vortex", 0.15, 1.80),
            ("shading.billows", 0.38, 1.68),
            ("fluid.eddy", 0., 0.40),
            ("lift", 0.30, 1.32),
        ],
    },
    Dial {
        key: "impact",
        label: "亮闪与冲击波",
        paths: &[
            ("fire", 0.18, 1.53),
            ("shading.glow", 0.14, 2.42),
            ("shading.sparks", 0., 0.95),
            ("fx.trail", 0.68, 3.06),
            ("fx.intensity", 0.03, 1.31),
            ("fx.duration", 9., 20.),
            ("fx.width", 1.24, 4.12),
        ],
    },
    Dial {
        key: "burn_duration",
        label: "火转烟时长",
        paths: &[
            ("fluid.fuel", 0.24, 1.63),
            ("fluid.cool", 1.82, 0.63),
            ("fluid.burn", 1.25, 0.78),
            ("fluid.heat", 0.55, 1.32),
        ],
    },
    Dial {
        key: "realism",
        label: "体积明暗与散射",
        paths: &[
            ("light", 1.18, 0.94),
            ("shading.shadow", 0.45, 1.93),
            ("scatter", 0.39, 1.35),
            ("shading.warmth", 1.32, 0.91),
            ("fluid.bounce", 0.25, 1.18),
            ("fluid.penumbra", 0.25, 1.29),
        ],
    },
];
// Profiles are complete sets of absolute controls in DIALS order.
const PROFILES: &[(&str, [f64; DIALS.len()])] = &[
    ("fuel", [0.72, 0.57, 0.83, 0.74, 0.69, 0.86, 0.88]),
    ("he", [0.84, 0.88, 0.54, 0.68, 0.90, 0.37, 0.76]),
    ("smoke", [0.38, 0.44, 0.88, 0.83, 0.07, 0.15, 0.90]),
    ("muzzle", [0.45, 0.64, 0.23, 0.32, 0.86, 0.18, 0.79]),
];

pub(super) fn info() -> Value {
    let mut profiles = json!({});
    for &(name, values) in PROFILES {
        for (dial, value) in DIALS.iter().zip(values) {
            profiles[name][dial.key] = json!(value);
        }
    }
    let mut dials = json!({});
    for d in DIALS {
        let mut spans = json!({});
        for &(name, lo, hi) in d.paths {
            spans[name] = json!([lo, hi]);
        }
        dials[d.key] = json!({"label":d.label,"ranges":spans});
    }
    json!({"profiles":profiles,"controls":dials,
        "mode":{"absolute":"0..1 maps to endpoints. Explicit values override profile.","relative":"-1..1 adds a signed fraction of each span, no profile."},
        "strength":"0..1 interpolates from the current values. Existing tracks and component visibility are preserved.",
        "example":{"values":{"smoke_weight":0.15,"impact":-0.1},"mode":"relative","dry_run":true}})
}

pub(super) fn apply(p: &mut Project, a: &Value) -> Res<Value> {
    keys(
        a,
        &[
            "values",
            "mode",
            "strength",
            "layer",
            "profile",
            "dry_run",
            "if_revision",
        ],
    )?;
    let id = field::<u32>(a, "layer", 0)?;
    p.stack.unlocked(id)?;
    let relative = match a.get("mode").map(Value::as_str) {
        None | Some(Some("absolute")) => false,
        Some(Some("relative")) => true,
        _ => return Err("mode must be absolute or relative".into()),
    };
    let strength = field::<f64>(a, "strength", 1.)?;
    if !(0.0..=1.0).contains(&strength) {
        return Err("strength must be 0..1".into());
    }
    let mut targets = json!({});
    if let Some(profile) = a.get("profile") {
        if relative {
            return Err("profile requires absolute mode".into());
        }
        let (_, values) = PROFILES
            .iter()
            .find(|(key, _)| *key == profile)
            .ok_or("Expected profile he, fuel, smoke or muzzle")?;
        for (d, v) in DIALS.iter().zip(values) {
            targets[d.key] = json!(v);
        }
    }
    if let Some(values) = a.get("values") {
        for (key, value) in values.as_object().ok_or("Expected a values object")? {
            if !DIALS.iter().any(|d| d.key == key) {
                return Err(format!(
                    "Unknown semantic control {key}. Use creative_info."
                ));
            }
            targets[key] = value.clone();
        }
    }
    if targets.as_object().unwrap().is_empty() {
        return Err("Provide a profile or one or more semantic values".into());
    }
    let mut changes = json!({});
    let mut clipped = Vec::new();
    let mut patch = json!({});
    // Work on a detached flat effect; the caller's scene, stack, seed and locks
    // must not change during dry runs or on malformed input.
    let mut q = match id {
        0 => p.flat(),
        _ => match &p.stack.layer(id).ok_or("Unknown layer")?.content {
            crate::layers::Content::Effect(e) => e.flat(),
            _ => return Err("Semantic controls require an effect layer".into()),
        },
    };
    let table = spec::parameters(&q);
    for dial in DIALS {
        let Some(value) = targets.get(dial.key) else {
            continue;
        };
        let range = if relative { -1.0..=1.0 } else { 0.0..=1.0 };
        let v = value
            .as_f64()
            .filter(|v| range.contains(v))
            .ok_or_else(|| format!("{} must be in {range:?}", dial.key))?;
        for &(name, lo, hi) in dial.paths {
            let meta = &table[name];
            let current = meta["value"]
                .as_f64()
                .ok_or_else(|| format!("Missing numeric parameter {name}"))?;
            let dest = if relative { current } else { lo } + (hi - lo) * v;
            let raw = current + (dest - current) * strength;
            let bounded = raw.clamp(
                meta["range"][0].as_f64().unwrap(),
                meta["range"][1].as_f64().unwrap(),
            );
            if raw != bounded {
                clipped.push(name);
            }
            let next = if meta["type"] == "integer" {
                json!(bounded.round() as u32)
            } else {
                json!(bounded as f32)
            };
            if next != meta["value"] {
                changes[name] = json!({"from":meta["value"],"to":next,"control":dial.key});
                patch[name] = next;
            }
        }
    }
    let dry = field(a, "dry_run", false)?;
    let count = patch.as_object().unwrap().len();
    if count != 0 {
        studio_api::patch_effect(&mut q, &patch)?;
        if !q.valid() {
            return Err("Semantic mapping produced an invalid effect".into());
        }
        if !dry {
            let effect = studio_api::effect_mut(p, id)?;
            q.seed = effect.seed;
            q.scene = std::mem::take(&mut effect.scene);
            q.stack = std::mem::take(&mut effect.stack);
            *effect = q;
        }
    }
    Ok(
        json!({"ok":true,"layer":id,"dry_run":dry,"mode":if relative{"relative"}else{"absolute"},"strength":strength,"values":targets,"changed":count,"changes":changes,"clipped":clipped}),
    )
}
