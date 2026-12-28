// SPDX-License-Identifier: GPL-3.0-only
//! Editable locks prevent changes at source. Pixel holds use an embedded
//! project, so they can be rendered at another resolution or direction.
use super::*;
use crate::preserve::Channel;

fn protects(kind: &str, key: &str) -> bool {
    let k = key.rsplit('.').next().unwrap_or(key);
    match kind {
        "seed" => k == "seed",
        "sun" => k == "sun",
        "lighting" => matches!(
            k,
            "light"
                | "sun"
                | "shadow"
                | "warmth"
                | "glow"
                | "glint"
                | "scattering"
                | "exposure"
                | "ambient"
                | "light_color"
        ),
        "colors" => {
            matches!(
                k,
                "flame"
                    | "ash"
                    | "ember"
                    | "core"
                    | "color"
                    | "crest"
                    | "tint"
                    | "palette"
                    | "gradient"
                    | "hue"
                    | "saturation"
                    | "start_color"
                    | "end_color"
            ) || k.ends_with("_color")
        }
        "camera" => matches!(
            k,
            "view"
                | "yaw"
                | "elevation"
                | "zoom"
                | "offset"
                | "pan"
                | "faces"
                | "focus"
                | "pitch"
                | "size"
        ),
        "motion" => matches!(
            k,
            "wind"
                | "spread"
                | "lift"
                | "curl"
                | "vortex"
                | "gravity"
                | "drag"
                | "velocity"
                | "force"
                | "speed"
                | "heading"
                | "pitch"
                | "buoyancy"
                | "pressure"
                | "viscosity"
                | "tension"
                | "turbulence"
                | "position"
                | "rotation"
                | "nozzle"
                | "keys"
                | "path"
                | "rate"
                | "fields"
                | "pulses"
        ),
        "timing" => matches!(
            k,
            "frames"
                | "fps"
                | "first"
                | "last"
                | "reverse"
                | "start"
                | "end"
                | "trim"
                | "source_frames"
                | "speed"
                | "rate"
                | "repeat"
                | "fade_in"
                | "fade_out"
                | "duration"
                | "life"
                | "backwards"
                | "loop_blend"
                | "delay"
                | "pulses"
        ),
        "curves" => matches!(k, "curves" | "rate" | "keys" | "tracks"),
        "mesh" => matches!(k, "collider" | "others" | "collision" | "mesh"),
        _ => false,
    }
}
fn protected(node: &Value, kind: &str, out: &mut Vec<Value>) {
    match node {
        Value::Object(map) => {
            for (k, v) in map {
                if k == "hold" {
                    continue;
                }
                if protects(kind, k) {
                    out.push(json!([k, v]));
                } else if k == "curves" && v.is_array() {
                    for (name, t) in spec::PARAMS.iter().zip(v.as_array().unwrap()) {
                        if protects(kind, name) {
                            out.push(json!([name, t]));
                        }
                    }
                } else {
                    protected(v, kind, out)
                }
            }
        }
        Value::Array(items) => {
            for v in items {
                if v.is_object() {
                    protected(v, kind, out)
                }
            }
        }
        _ => {}
    }
}
pub(in crate::control) fn lock(old: &Project, new: &Project, a: &Value) -> Res<()> {
    for id in field::<Vec<u32>>(a, "layers", vec![])? {
        let ok = if id == 0 {
            old.flat() == new.flat()
                && old.stack.base == new.stack.base
                && old.stack.injectors().eq(new.stack.injectors())
                && old.scene == new.scene
        } else {
            old.stack.layer(id).is_some() && old.stack.layer(id) == new.stack.layer(id)
        };
        if !ok {
            return Err(format!(
                "Protected layer {id} missing or edited. Rolled back."
            ));
        }
    }
    let locks = field::<Vec<String>>(a, "locks", vec![])?;
    if locks.is_empty() {
        return Ok(());
    }
    let (x, y) = (
        serde_json::to_value(old).map_err(err)?,
        serde_json::to_value(new).map_err(err)?,
    );
    for name in locks {
        if ![
            "seed", "sun", "lighting", "colors", "camera", "motion", "timing", "curves", "mesh",
        ]
        .contains(&name.as_str())
        {
            return Err(format!("Unknown lock {name}"));
        }
        let (mut left, mut right) = (vec![], vec![]);
        protected(&x, &name, &mut left);
        protected(&y, &name, &mut right);
        if left != right {
            return Err(format!("Protected {name} changed. Rolled back."));
        }
    }
    Ok(())
}
fn region(v: &Value, len: usize) -> Res<Region> {
    let mut r: Region = read(v)?;
    if v.get("last").is_none() {
        r.last = len.saturating_sub(1)
    }
    if !r.valid(len) {
        return Err("Check frame range, feather and normalized rect [x,y,width,height]".into());
    }
    Ok(r)
}
fn compare(h: &Host, x: &Project, y: &Project, values: Vec<Value>) -> Res<Vec<Value>> {
    if values.is_empty() {
        return Ok(vec![]);
    }
    if x.grid != y.grid {
        return Err("Rendered checks require the same grid for baseline and revision".into());
    }
    if values.len() > 32 {
        return Err("Expected at most 32 visual checks".into());
    }
    let mut total = 0u64;
    let mut slot = h.preview_gpu()?;
    let gpu = graphics::gpu(&h.0.gpu, &mut slot, x)?;
    let mut results = vec![];
    let active = || !h.0.closed.load(Relaxed);
    for mut item in values {
        let w: u32 = field(&item, "width", 192)?;
        let view: usize = field(&item, "view", y.scene.view)?;
        let max: f32 = field(
            &item,
            "max_error",
            if item.get("max_mae").is_some() {
                1.
            } else {
                0.
            },
        )?;
        let mae: f32 = field(&item, "max_mae", max)?;
        if !(64..=1024).contains(&w)
            || w % 8 != 0
            || view >= x.scene.faces.min(y.scene.faces)
            || !(0.0..=1.).contains(&max)
            || !(0.0..=1.).contains(&mae)
        {
            return Err("Expected width 64..1024 as a multiple of 8, matching view and error limits in 0..1".into());
        }
        for k in ["width", "view", "max_error", "max_mae"] {
            item.as_object_mut()
                .ok_or("Expected check object")?
                .remove(k);
        }
        let r = region(&item, x.frames.min(y.frames))?;
        let mut before = x.clone();
        before.scene.view = view;
        let mut after = y.clone();
        after.scene.view = view;
        total += (r.last - r.first + 1) as u64 * w as u64 * w as u64;
        if total > 128 * 1024 * 1024 {
            return Err(
                "Split visual checks into smaller frame ranges or use a lower width".into(),
            );
        }
        let mut worst = 0f32;
        let mut worst_mean = 0f32;
        for t in r.first..=r.last {
            let old = gpu.frame_checked(&before, t, w, active)?;
            let mut new = gpu.frame_checked(&after, t, w, active)?;
            let mut weighted = Vec::new();
            // Compare the requested component only. Warm and bright pixels
            // have a soft weight in the fire channel.
            if matches!(r.channel, Channel::Fire | Channel::Smoke) {
                let h = Hold {
                    baseline: Arc::new(before.clone()),
                    regions: vec![r.clone()],
                };
                weighted = new.clone();
                h.combine(t, w, &old, &mut weighted);
                std::mem::swap(&mut weighted, &mut new);
            }
            let (mut count, mut sum, mut peak) = (0usize, 0f64, 0f32);
            let left = if weighted.is_empty() { &old } else { &weighted };
            for (i, (a, b)) in left.chunks_exact(4).zip(new.chunks_exact(4)).enumerate() {
                let k = r.weight(
                    ((i % w as usize) as f32 + 0.5) / w as f32,
                    ((i / w as usize) as f32 + 0.5) / w as f32,
                );
                if k == 0. {
                    continue;
                }
                for c in 0..4 {
                    if (r.channel == Channel::Color && c == 3)
                        || (r.channel == Channel::Alpha && c != 3)
                    {
                        continue;
                    }
                    let delta = if c == 3 {
                        a[c].abs_diff(b[c]) as f32 / 255.
                    } else if r.channel == Channel::Color {
                        a[c].abs_diff(b[c]) as f32 * a[3].min(b[3]) as f32 / 65025.
                    } else {
                        ((a[c] as i32 * a[3] as i32) - (b[c] as i32 * b[3] as i32)).unsigned_abs()
                            as f32
                            / 65025.
                    };
                    sum += (k * delta) as f64;
                    peak = peak.max(k * delta);
                    count += 1;
                }
            }
            if count == 0 {
                return Err("Check rectangle does not cover a sampled pixel".into());
            }
            let mean = (sum / count as f64) as f32;
            if peak > max + 1e-7 || mean > mae + 1e-7 {
                return Err(format!(
                    "Visual check failed on frame {t}, view {view}: max {peak:.6} (limit {max}), MAE {mean:.6} (limit {mae}). Rolled back."
                ));
            }
            worst = worst.max(peak);
            worst_mean = worst_mean.max(mean)
        }
        results.push(json!({"region":r,"view":view,"width":w,"max_error":worst,"worst_frame_mae":worst_mean,"passed":true}))
    }
    Ok(results)
}

pub(super) fn apply(h: &Host, a: &Value, v: &mut View) -> Res<Value> {
    let old = v.p.clone();
    let baseline = match a.get("baseline") {
        Some(path) => load(h, path.as_str().ok_or("Expected project path")?)?,
        None => old.clone(),
    };
    let policy = a["policy"].as_str().unwrap_or("hold");
    if !["verify", "hold"].contains(&policy) {
        return Err("Expected hold or verify".into());
    }
    let mut source = Value::Null;
    if let Some(folder) = a.get("from") {
        let mut args = json!({"path":folder});
        if let Some(id) = a.get("id") {
            args["id"] = id.clone();
        }
        source = candidates::dispatch(h, "candidate_apply", &args, v)?.0;
    } else if a.get("id").is_some() {
        return Err("Candidate id requires from".into());
    }
    if a["release"] == true {
        v.p.stack.hold = None;
    }
    let patch = ops(h, a, v)?;
    let synced = if a["sync_events"] == true {
        let mut plan =
            v.p.stack
                .events
                .as_deref()
                .cloned()
                .ok_or("No event plan. Use event_apply first.")?;
        plan.bake(&mut v.p, false, false, &mut || h.inspecting())?;
        Some(plan.generated)
    } else {
        None
    };
    lock(&old, &v.p, a)?;
    let regions = field::<Vec<Value>>(a, "regions", vec![])?;
    let mut checks = field::<Vec<Value>>(a, "checks", vec![])?;
    if policy == "verify" {
        checks.extend(regions);
    } else if !regions.is_empty() {
        let source = if let Some(current) = &baseline.stack.hold {
            if a["release"] == true {
                return Err(
                    "Choose an explicit clean baseline when releasing and replacing holds".into(),
                );
            }
            current.baseline.clone()
        } else {
            Arc::new(baseline.clone())
        };
        let hold = v.p.stack.hold.get_or_insert_with(|| Hold {
            baseline: source.clone(),
            regions: vec![],
        });
        if source != hold.baseline {
            return Err("Release existing holds before changing the baseline".into());
        }
        let len = v.p.frames.min(source.frames);
        for r in regions {
            hold.regions.push(region(&r, len)?);
        }
    }
    if !v.p.valid() {
        return Err("Invalid revision, nested hold or more than 32 regions".into());
    }
    let checks = compare(h, &baseline, &v.p, checks)?;
    let held =
        v.p.stack
            .hold
            .as_ref()
            .map(|s| s.regions.clone())
            .unwrap_or_default();
    Ok(
        json!({"held":held,"checks":checks,"policy":policy,"candidate":source,"patch":patch,"synced_events":synced}),
    )
}
