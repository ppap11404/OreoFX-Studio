// SPDX-License-Identifier: GPL-3.0-only
//! Portable feature descriptions. These contain measurements only. Analysis
//! never imports effect parameters, emitter programs or nested resource paths.
use super::metrics::Measurement;
use super::*;
use std::collections::BTreeSet;

const SCHEMA: &str = "oreofx.reference/1";
const FEATURES: [&str; 7] = [
    "timing", "bounds", "colors", "shape", "motion", "material", "events",
];

fn selection(a: &Value, defaults: &[&str]) -> Res<Vec<String>> {
    let mut features = field(
        a,
        "features",
        defaults.iter().map(|s| s.to_string()).collect::<Vec<_>>(),
    )?;
    if features.is_empty() || features.iter().any(|s| !FEATURES.contains(&s.as_str())) {
        return Err(format!(
            "Choose one or more reference features from {FEATURES:?}"
        ));
    }
    features.sort();
    features.dedup();
    Ok(features)
}

fn keep(record: &mut Value, fields: &BTreeSet<&str>) {
    if let Some(obj) = record.as_object_mut() {
        obj.retain(|k, _| fields.contains(k.as_str()));
    }
}

// A request for timing and bounds must not accidentally disclose or match
// colors, radial silhouettes, source names, event or movement estimates.
fn filter(mut value: Value, features: Vec<String>) -> Value {
    let has = |name: &str| features.iter().any(|s| s == name);
    let mut root = BTreeSet::from([
        "schema",
        "size",
        "frame_count",
        "profile",
        "summary",
        "frames",
    ]);
    let mut info = BTreeSet::from(["format", "size", "frame_count", "threshold"]);
    let mut summary = BTreeSet::from(["size", "frame_count", "samples", "threshold"]);
    let mut row = BTreeSet::from(["frame", "source_number"]);
    if has("timing") {
        info.extend(["duration_ms", "first_visible", "last_visible", "peak_frame"]);
        summary.extend([
            "visible",
            "first_visible",
            "last_visible",
            "peak_frame",
            "peak_coverage",
            "tail_ratio",
            "max_alpha",
            "mean_alpha",
            "opaque_fraction",
        ]);
        row.extend([
            "time_ms",
            "duration_ms",
            "coverage",
            "peak_alpha",
            "visible_pixels",
            "mean_alpha",
            "opaque_fraction",
        ]);
    }
    if has("bounds") {
        info.insert("max_radius");
        summary.extend([
            "max_width_px",
            "max_height_px",
            "peak_center",
            "clipped",
            "clipped_count",
            "clipped_frames",
        ]);
        row.extend(["bounds", "center", "radius", "clipped", "coverage"]);
    }
    if has("colors") {
        info.extend(["gradient", "matte", "corner_matte", "black_matte"]);
        summary.extend([
            "brightness",
            "mean_rgb",
            "overexposed",
            "mean_overexposed",
            "contrast",
            "local_contrast",
        ]);
        row.extend([
            "brightness",
            "mean_rgb",
            "highlight_rgb",
            "shadow_rgb",
            "overexposed",
            "contrast",
            "local_contrast",
        ]);
    }
    if has("shape") {
        summary.extend(["complexity", "branches", "branch_frame"]);
        row.extend(["branches", "tips", "complexity", "specks", "ring"]);
    }
    if has("motion") {
        summary.extend([
            "motion",
            "tracked_intervals",
            "drift",
            "flicker",
            "loop_ratio",
            "seam_delta",
            "mean_change",
        ]);
        row.extend([
            "motion",
            "tracked",
            "flow_px",
            "drift",
            "change",
            "flicker",
            "expansion_px_s",
            "rise_px_s",
            "duration_ms",
            "time_ms",
        ]);
    }
    if has("material") {
        summary.extend(["fire", "smoke", "fire_peak_frame", "smoke_peak_frame"]);
        row.extend(["fire", "smoke"]);
    }
    if has("events") {
        root.insert("events");
    }
    keep(&mut value, &root);
    keep(&mut value["profile"], &info);
    keep(&mut value["summary"], &summary);
    for m in value["frames"].as_array_mut().unwrap() {
        keep(m, &row);
    }
    value["features"] = json!(features);
    value
}

fn events(rows: &[Measurement], times: &[f64]) -> Vec<Value> {
    let mut events = Vec::new();
    let mut add = |kind: &str, r: &Measurement, strength: f32| {
        events
            .push(json!({"kind":kind,"frame":r.frame,"time_ms":times[r.frame],"signal":strength}));
    };
    let at = |get: fn(&Measurement) -> f32| {
        rows.iter()
            .max_by(|a, b| {
                get(a)
                    .total_cmp(&get(b))
                    .then_with(|| b.frame.cmp(&a.frame))
            })
            .unwrap()
    };
    let peak = at(|m| m.stats.coverage);
    let max = peak.stats.coverage;
    if max <= 0. {
        return events;
    }
    let first = rows
        .iter()
        .find(|m| m.stats.coverage > max * 0.005)
        .unwrap();
    let last = rows
        .iter()
        .rev()
        .find(|m| m.stats.coverage > max * 0.005)
        .unwrap();
    add("onset", first, first.stats.coverage);
    add("peak_coverage", peak, max);
    let light = at(|m| m.stats.brightness * m.stats.coverage);
    add(
        "peak_light",
        light,
        light.stats.brightness * light.stats.coverage,
    );
    let fire = at(|m| m.fire * m.stats.coverage);
    if fire.fire * fire.stats.coverage > max * 0.02 {
        add("warm_peak", fire, fire.fire);
        if let Some(cross) = rows
            .iter()
            .skip(fire.frame + 1)
            .find(|m| m.smoke > 0.2 && m.smoke > 1.1 * m.fire && m.stats.coverage > max * 0.05)
        {
            add("warm_to_neutral", cross, cross.smoke);
        }
    }
    let smoke = at(|m| m.smoke * m.stats.coverage);
    if smoke.smoke * smoke.stats.coverage > max * 0.02 {
        add("neutral_peak", smoke, smoke.smoke);
    }
    if let Some(r) = rows
        .iter()
        .find(|r| r.ring > 0.48 && r.stats.coverage > max * 0.015)
    {
        add("ring_onset", r, r.ring);
    }
    if let Some(r) = rows
        .iter()
        .find(|r| r.specks >= 3 && r.stats.coverage > max * 0.015)
    {
        add("speck_onset", r, r.specks as f32);
    }
    let mut flashes = 0;
    for (i, r) in rows.iter().enumerate() {
        if r.stats.coverage < max * 0.015 {
            continue;
        }
        let left = if i == 0 {
            0.
        } else {
            rows[i - 1].stats.brightness
        };
        let right = rows.get(i + 1).map_or(0., |m| m.stats.brightness);
        let prominence = r.stats.brightness - (left + right) * 0.5;
        if r.stats.brightness > 0.62
            && prominence > 0.17
            && r.stats.brightness >= left.max(right)
            && flashes < 24
        {
            add("flash", r, prominence);
            flashes += 1;
        }
    }
    add("last_visible", last, last.stats.coverage);
    events.sort_by_key(|e| e["frame"].as_u64());
    events
}

pub(super) fn describe(h: &Host, a: &Value, p: &Project) -> Res<Value> {
    describe_with(h, a, p, |_, _, _, _| {})
}

/// Consumers of additional spatial measurements can observe each already
/// validated, matte-corrected frame without decoding an animation twice.
/// Saved profiles are measurements only and never resolve any nested paths.
pub(in crate::control) fn describe_with(
    h: &Host,
    a: &Value,
    p: &Project,
    mut observe: impl FnMut(&[String], u8, Stats, &RgbaImage),
) -> Res<Value> {
    let path = normal(&a["path"])?;
    if path
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("json"))
    {
        let file = h.path(a, false, &["json"])?;
        if fs::metadata(&file).map_err(err)?.len() > 64 << 20 {
            return Err("Reference profile exceeds 64 MiB".into());
        }
        let data: Value =
            serde_json::from_reader(std::io::BufReader::new(fs::File::open(file).map_err(err)?))
                .map_err(err)?;
        if data["schema"] != SCHEMA || !data["summary"].is_object() || !data["profile"].is_object()
        {
            return Err("Expected an Oreo FX reference profile".into());
        }
        let available = selection(&data, &[])?;
        let features = if a.get("features").is_some() {
            selection(a, &FEATURES)?
        } else {
            available.clone()
        };
        if features.iter().any(|s| !available.contains(s)) {
            return Err("Requested features are missing from this saved profile".into());
        }
        let size: [u32; 2] = read(&data["size"])?;
        let n = int(&data, "frame_count", 0);
        let frames = data["frames"]
            .as_array()
            .ok_or("Missing profile frame table")?;
        if size.iter().any(|&v| !(1..=8192).contains(&v))
            || !(1..=project::MAX_FRAMES).contains(&n)
            || frames.len() != n
            || frames
                .iter()
                .enumerate()
                .any(|(i, m)| m["frame"].as_u64() != Some(i as u64))
        {
            return Err("Invalid profile frame table or canvas".into());
        }
        if features.iter().any(|s| s == "events")
            && data["events"].as_array().is_none_or(|v| v.len() > 64)
        {
            return Err("Missing or invalid profile events".into());
        }
        let clean = filter(data, features);
        check_saved(&clean, size, n)?;
        return Ok(clean);
    }
    let features = selection(a, &FEATURES)?;
    let opts = options(a, p)?;
    let input = h.reference_input(a)?;
    let mut scan = report::Scan::new(opts.threshold);
    let threshold = opts.threshold;
    let clip = Clip::inspect(
        input,
        opts,
        |_, _| !h.0.closed.load(Relaxed),
        |i, _, stats, img| {
            scan.push(i, img, Some(stats))?;
            observe(&features, threshold, stats, img);
            Ok(())
        },
    )?;
    let mut times = Vec::with_capacity(clip.samples.len());
    let mut elapsed = 0.;
    let mut value = scan.finish(false, false, true)?;
    let mut frames = value["frames"].take();
    value.as_object_mut().unwrap().remove("frames");
    for (i, (frame, sample)) in frames
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .zip(&clip.samples)
        .enumerate()
    {
        frame["time_ms"] = json!(elapsed);
        frame["duration_ms"] = json!(sample.duration_ms);
        frame["source_number"] = json!(sample.source_number);
        times.push(elapsed);
        elapsed += sample.duration_ms;
        if i > 0 {
            let prev = &clip.samples[i - 1];
            if let (Some([_, _, w, _]), Some([_, _, old, _])) =
                (sample.stats.bounds, prev.stats.bounds)
            {
                let rate = 1000. / prev.duration_ms.max(0.001);
                frame["expansion_px_s"] = json!((f64::from(w) - f64::from(old)) * 0.5 * rate);
                let up = f64::from(prev.stats.center.unwrap()[1] - sample.stats.center.unwrap()[1]);
                frame["rise_px_s"] = json!(up * rate);
            }
        }
    }
    let mut data = json!({"schema":SCHEMA,"size":clip.profile.size,"frame_count":clip.samples.len(),"profile":clip.profile,"events":events(&scan.rows,&times)});
    data["frames"] = frames;
    data["summary"] = value;
    Ok(filter(data, features))
}
// Profiles are data, including when handed to a later optimizer. Restrict
// nested keys/text and recheck geometry instead of forwarding arbitrary JSON
// strings or accepting a supposed canvas that disagrees with the frame table.
fn check_saved(data: &Value, size: [u32; 2], n: usize) -> Res<()> {
    fn scalar(v: &Value, depth: usize) -> bool {
        match v {
            Value::Null | Value::Bool(_) => true,
            Value::Number(x) => x.as_f64().is_some_and(|x| x.is_finite() && x.abs() < 2e12),
            Value::Array(a) => {
                depth < 2 && a.len() <= 128 && a.iter().all(|item| scalar(item, depth + 1))
            }
            _ => false,
        }
    }
    let info = &data["profile"];
    let summary = &data["summary"];
    if info["size"] != json!(size)
        || summary["size"] != json!(size)
        || info["frame_count"] != n
        || summary["frame_count"] != n
        || !matches!(
            info["format"].as_str(),
            Some("APNG" | "GIF" | "PNG" | "PNG sequence" | "SHP")
        )
    {
        return Err("Invalid saved profile metadata".into());
    }
    for (k, v) in info.as_object().unwrap() {
        if k != "format" && !scalar(v, 0) {
            return Err("Invalid profile metadata measurement".into());
        }
    }
    if summary.as_object().unwrap().values().any(|v| !scalar(v, 0)) {
        return Err("Invalid profile summary".into());
    }
    if let Some(events) = data["events"].as_array() {
        for e in events {
            let ok = matches!(
                e["kind"].as_str(),
                Some(
                    "onset"
                        | "peak_coverage"
                        | "peak_light"
                        | "warm_peak"
                        | "warm_to_neutral"
                        | "neutral_peak"
                        | "ring_onset"
                        | "speck_onset"
                        | "flash"
                        | "last_visible"
                )
            );
            if !ok
                || e.as_object().is_none_or(|o| o.len() != 4)
                || int(e, "frame", n) >= n
                || e["signal"]
                    .as_f64()
                    .is_none_or(|v| !(0.0..=20000.).contains(&v))
                || e["time_ms"]
                    .as_f64()
                    .is_none_or(|v| !(0.0..=2e12).contains(&v))
            {
                return Err("Invalid saved event".into());
            }
        }
    }
    let features = |name: &str| {
        data["features"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x == name)
    };
    let mut next_time = 0.;
    for row in data["frames"].as_array().unwrap() {
        let table = row.as_object().ok_or("Invalid frame record")?;
        for (key, v) in table {
            if key == "tips" {
                let tips = v.as_array().ok_or("Invalid branch tips")?;
                if tips.len() > 18
                    || tips.iter().any(|tip| {
                        tip.as_object().is_none_or(|o| o.len() != 3)
                            || ["angle_deg", "radius_px", "prominence_px"]
                                .iter()
                                .any(|k| tip[k].as_f64().is_none_or(|n| !(0.0..=2e4).contains(&n)))
                    })
                {
                    return Err("Invalid saved branch tip".into());
                }
            } else if !scalar(v, 0) {
                return Err("Invalid profile measurement".into());
            }
        }
        if features("timing") || features("motion") {
            let t = row["time_ms"].as_f64().ok_or("Missing profile time")?;
            let dt = row["duration_ms"]
                .as_f64()
                .ok_or("Missing profile frame duration")?;
            if (t - next_time).abs() > 0.02 || dt <= 0. || dt > 65_535_000. {
                return Err("Invalid saved timing".into());
            }
            next_time = t + dt;
        }
        if features("bounds") {
            if !table.contains_key("bounds")
                || !table.contains_key("center")
                || row["center"].is_null() != row["bounds"].is_null()
            {
                return Err("Missing or inconsistent saved frame bounds".into());
            }
            if !row["bounds"].is_null() {
                let [x, y, w, h]: [u32; 4] = read(&row["bounds"])?;
                let [cx, cy]: [f32; 2] = read(&row["center"])?;
                if w == 0
                    || h == 0
                    || w > size[0]
                    || h > size[1]
                    || x > size[0] - w
                    || y > size[1] - h
                    || !(x as f32..=(x + w) as f32).contains(&cx)
                    || !(y as f32..=(y + h) as f32).contains(&cy)
                {
                    return Err("Saved frame bounds outside profile canvas".into());
                }
            }
        }
        if features("colors") {
            for key in ["mean_rgb", "shadow_rgb", "highlight_rgb"] {
                read::<[u8; 3]>(&row[key])?;
            }
        }
        let unit = |key: &str| {
            row[key]
                .as_f64()
                .is_some_and(|v| (0.0..=1.000001).contains(&v))
        };
        if (features("timing") || features("bounds")) && !unit("coverage")
            || features("colors") && !unit("brightness")
            || features("material") && (!unit("fire") || !unit("smoke"))
            || features("shape") && int(row, "branches", 19) > 18
            || features("motion") && !unit("motion")
        {
            return Err("Missing or invalid profile signal".into());
        }
    }
    Ok(())
}
