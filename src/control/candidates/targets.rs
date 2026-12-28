// SPDX-License-Identifier: GPL-3.0-only
//! Explicit constraints and multi-objective fitness. Pixel goals are measured
//! in project output pixels, never draft pixels. Causes are reported separately
//! from the aesthetic ordering so an impossible goal can't look successful.
use super::*;
use std::collections::BTreeMap;

const METRICS: &[&str] = &[
    "width_px",
    "height_px",
    "width_tiles",
    "center_x_px",
    "center_y_px",
    "coverage",
    "normalized_coverage",
    "brightness",
    "contrast",
    "overexposed",
    "fire",
    "smoke",
    "red",
    "green",
    "blue",
    "motion",
    "complexity",
    "branches",
];
const GLOBAL: &[&str] = &[
    "peak_frame",
    "tail_ratio",
    "first_visible",
    "last_visible",
    "flicker",
    "drift",
    "loop_ratio",
    "peak_light_frame",
    "fire_peak_frame",
    "smoke_peak_frame",
    "visible",
];
fn tolerance(k: &str, value: f64) -> f64 {
    match k {
        "width_px" | "height_px" => (value * 0.06).max(4.),
        "width_tiles" => 0.15,
        "center_x_px" | "center_y_px" => 6.,
        "coverage" => (value * 0.15).max(0.004),
        "motion" | "drift" => 0.006,
        "red" | "green" | "blue" => 16.,
        "branches" | "visible" => 1.,
        "complexity" => 0.2,
        "first_visible" | "last_visible" => 1.5,
        "loop_ratio" => 0.25,
        _ if k.ends_with("_frame") => 1.5,
        _ => 0.07,
    }
}
fn allowed(k: &str, frame: Option<usize>) -> bool {
    METRICS.contains(&k) || frame.is_none() && GLOBAL.contains(&k)
}
fn number(v: &Value, k: &str) -> f64 {
    v[k].as_f64().unwrap_or(0.)
}
fn measurement(r: &Value, frame: Option<usize>, k: &str, scale: f64) -> Option<f64> {
    let row = if let Some(f) = frame {
        r["frames"]
            .as_array()?
            .iter()
            .find(|row| row["frame"] == f)?
    } else {
        r
    };
    let overall = frame.is_none();
    let bound = |j: usize| {
        if overall {
            number(
                row,
                if j == 2 {
                    "max_width_px"
                } else {
                    "max_height_px"
                },
            )
        } else {
            row["bounds"][j].as_f64().unwrap_or(0.)
        }
    };
    match k {
        "width_px" => Some(scale * bound(2)),
        "height_px" => Some(scale * bound(3)),
        "width_tiles" => Some(scale * bound(2) / 120.),
        "center_x_px" | "center_y_px" => {
            let i = usize::from(k == "center_y_px");
            row[if overall { "peak_center" } else { "center" }][i]
                .as_f64()
                .map(|c| scale * c)
        }
        "red" | "green" | "blue" => row["mean_rgb"][match k {
            "red" => 0,
            "green" => 1,
            _ => 2,
        }]
        .as_f64(),
        "coverage" => row[if overall { "peak_coverage" } else { "coverage" }].as_f64(),
        "normalized_coverage" => Some(if overall {
            1.
        } else {
            number(row, "coverage") / number(r, "peak_coverage").max(1e-10)
        }),
        "peak_light_frame" if r[k].is_number() => r[k].as_f64(),
        "peak_light_frame" => r["frames"].as_array()?.iter().max_by(|a, b| {
            let value = |m: &Value| number(m, "coverage") * number(m, "brightness");
            value(a).total_cmp(&value(b))
        })?["frame"]
            .as_f64(),
        _ => row[k].as_f64(),
    }
}

#[derive(Clone)]
struct Term {
    name: String,
    frame: Option<usize>,
    goal: f64,
    weight: f64,
    tolerance: f64,
    source: &'static str,
}
impl Term {
    fn new(
        name: &str,
        frame: Option<usize>,
        value: &Value,
        weight: f64,
        source: &'static str,
    ) -> Res<Self> {
        if !allowed(name, frame) {
            return Err(format!(
                "Unknown target or unsupported per-frame metric: {name}"
            ));
        }
        if let Some(obj) = value.as_object()
            && obj
                .keys()
                .any(|k| !matches!(k.as_str(), "value" | "weight" | "tolerance"))
        {
            return Err("Target objects use value, weight and tolerance".into());
        }
        let goal = value
            .get("value")
            .unwrap_or(value)
            .as_f64()
            .ok_or_else(|| format!("Expected numeric target {name}"))?;
        let weight = field(value, "weight", weight)?;
        let tolerance = field(value, "tolerance", tolerance(name, goal))?;
        if !(0.0..=1e7).contains(&goal)
            || !(0.0000001..=1000.).contains(&weight)
            || !(0.0000001..=1e7).contains(&tolerance)
        {
            return Err(format!("Invalid target, weight or tolerance: {name}"));
        }
        if matches!(
            name,
            "coverage"
                | "normalized_coverage"
                | "brightness"
                | "fire"
                | "smoke"
                | "overexposed"
                | "tail_ratio"
        ) && goal > 1.
        {
            return Err(format!("{name} is normalized to 0..1"));
        }
        if matches!(name, "red" | "green" | "blue") && goal > 255. {
            return Err("Use RGB components 0..255".into());
        }
        Ok(Self {
            name: name.into(),
            frame,
            goal,
            weight,
            tolerance,
            source,
        })
    }
}
struct Limit {
    metric: String,
    low: bool,
    value: f64,
}

pub(super) struct Objective {
    terms: Vec<Term>,
    limits: Vec<Limit>,
    allow_clip: bool,
    reference: Value,
    canvas: f64,
    first: usize,
}
pub(super) struct Grade {
    pub score: f64,
    pub passed: bool,
    pub notes: Vec<String>,
    pub stats: Value,
    pub errors: Vec<Value>,
}
impl Objective {
    pub(super) fn wants(&self, names: &[&str]) -> bool {
        self.terms.iter().any(|t| names.contains(&t.name.as_str()))
            || self
                .limits
                .iter()
                .any(|l| names.contains(&l.metric.as_str()))
    }
    pub(super) fn brief(&self) -> Value {
        json!({"terms":self.terms.len(),"reference":self.reference,"output_pixels":self.canvas,"allow_clip":self.allow_clip,"width_tiles":"120 output pixels per cell (60 after half scaling)"})
    }
    pub(super) fn new(
        h: &Host,
        p: &Project,
        a: &Value,
        frames: &mut Vec<usize>,
        fit: bool,
    ) -> Res<Self> {
        let mut this = Self {
            terms: vec![],
            limits: vec![],
            allow_clip: field(&a["constraints"], "allow_clip", false)?,
            reference: Value::Null,
            canvas: p.size as f64,
            first: p.first,
        };
        if let Some(values) = a["constraints"].as_object() {
            for (key, v) in values {
                if key == "allow_clip" {
                    continue;
                }
                let low = key.starts_with("min_");
                let metric = key
                    .strip_prefix(if low { "min_" } else { "max_" })
                    .ok_or("Constraints use min_METRIC or max_METRIC")?;
                let value = v.as_f64().ok_or("Expected a numeric constraint")?;
                if !allowed(metric, None) || !(0.0..=1e7).contains(&value) {
                    return Err(format!("Invalid constraint {key}"));
                }
                this.limits.push(Limit {
                    metric: metric.into(),
                    low,
                    value,
                });
            }
        }
        if let Some(targets) = a["targets"].as_object() {
            for (k, v) in targets {
                if k == "samples" {
                    let rows = v
                        .as_array()
                        .ok_or("targets.samples expects an array of {frame, metric: value}")?;
                    if rows.is_empty() || rows.len() > 32 {
                        return Err("Expected 1..32 sample targets".into());
                    }
                    for row in rows {
                        let f = read::<usize>(&row["frame"])?;
                        if f < p.first || f > p.last {
                            return Err("Target frame outside active range".into());
                        }
                        frames.push(f);
                        let obj = row.as_object().ok_or("Invalid target row")?;
                        if obj.len() < 2 {
                            return Err("Each sample target requires a metric".into());
                        }
                        for (key, v) in obj {
                            if key != "frame" {
                                this.terms.push(Term::new(key, Some(f), v, 1., "target")?)
                            }
                        }
                    }
                } else {
                    let term = Term::new(k, None, v, 1., "target")?;
                    if k.ends_with("_frame")
                        || matches!(k.as_str(), "first_visible" | "last_visible")
                    {
                        let f = term.goal.round() as usize;
                        if !(p.first..=p.last).contains(&f) {
                            return Err("Timing target outside active range".into());
                        }
                        frames.push(f);
                    }
                    this.terms.push(term)
                }
            }
        }
        frames.sort_unstable();
        frames.dedup();
        if frames.len() > 48 || this.terms.len() > 128 {
            return Err("Limit the fit to 48 sample frames and 128 explicit terms".into());
        }
        if let Some(path) = a.get("reference") {
            let mut input = json!({"path":path});
            for k in ["features", "palette", "sequence"] {
                if let Some(v) = a.get(k) {
                    input[k] = v.clone()
                }
            }
            let profile = vision::profile(h, &input, p)?;
            this.add_reference(&profile, p, frames, a)?;
        } else if [
            "features",
            "palette",
            "sequence",
            "reference_scale",
            "reference_clock",
        ]
        .iter()
        .any(|k| a.get(*k).is_some())
        {
            return Err("Provide a reference path for reference options".into());
        }
        for term in &this.terms {
            if term.name.ends_with("_frame")
                || matches!(term.name.as_str(), "first_visible" | "last_visible")
            {
                frames.push((term.goal.round() as usize).clamp(p.first, p.last));
            }
        }
        frames.sort_unstable();
        frames.dedup();
        if frames.len() > 48 {
            return Err(
                "Reference event frames exceed the 48-preview limit. Reduce samples.".into(),
            );
        }
        if fit && this.terms.is_empty() && this.limits.is_empty() {
            return Err("Supply targets, a reference, or measurable constraints".into());
        }
        Ok(this)
    }

    fn add_reference(
        &mut self,
        profile: &Value,
        p: &Project,
        indices: &[usize],
        a: &Value,
    ) -> Res<()> {
        let features: Vec<String> = read(&profile["features"])?;
        let has = |k: &str| features.iter().any(|f| f == k);
        let scale: f64 = field(a, "reference_scale", 1.)?;
        let clock = a["reference_clock"].as_str().unwrap_or("stretch");
        if !(0.01..=100.).contains(&scale) || !matches!(clock, "seconds" | "stretch") {
            return Err("reference_scale = 0.01..100, reference_clock = stretch or seconds".into());
        }
        let rows = profile["frames"]
            .as_array()
            .ok_or("Reference contains no frames")?;
        if rows.is_empty() {
            return Err("Empty reference".into());
        }
        let summary = &profile["summary"];
        let ref_size: [u32; 2] = read(&profile["size"])?;
        let span = (p.last - p.first).max(1);
        let dest = |f: usize| -> usize {
            let t = if clock == "seconds" {
                rows.get(f)
                    .and_then(|row| row["time_ms"].as_f64())
                    .unwrap_or(f as f64 * 1000. / p.fps as f64)
                    * p.fps as f64
                    * 0.001
            } else {
                f as f64 * span as f64 / (rows.len() - 1).max(1) as f64
            };
            p.first + (t.round() as usize).min(span)
        };
        let mut add = |key: &str, f: Option<usize>, v: Option<f64>, weight: f64| -> Res<()> {
            if let Some(n) = v
                && !self
                    .terms
                    .iter()
                    .any(|t| t.frame == f && t.name == key && t.source == "target")
            {
                self.terms
                    .push(Term::new(key, f, &json!(n), weight, "reference")?);
            }
            Ok(())
        };
        if has("timing") {
            add(
                "peak_frame",
                None,
                summary["peak_frame"]
                    .as_u64()
                    .map(|f| dest(f as usize) as f64),
                1.,
            )?;
            add("tail_ratio", None, summary["tail_ratio"].as_f64(), 0.45)?;
        }
        if has("bounds") {
            for (k, src) in [("width_px", "max_width_px"), ("height_px", "max_height_px")] {
                add(k, None, summary[src].as_f64().map(|n| n * scale), 1.)?
            }
        }
        if has("events")
            && let Some(events) = profile["events"].as_array()
        {
            for event in events {
                let key = match event["kind"].as_str().unwrap_or_default() {
                    "onset" => "first_visible",
                    "last_visible" => "last_visible",
                    "peak_light" => "peak_light_frame",
                    "warm_peak" => "fire_peak_frame",
                    "neutral_peak" => "smoke_peak_frame",
                    _ => continue,
                };
                add(key, None, Some(dest(int(event, "frame", 0)) as f64), 0.5)?
            }
        }
        let weight = 1. / indices.len() as f64;
        for &at in indices {
            let t = (at - p.first) as f64;
            let index = if clock == "seconds" && rows[0]["time_ms"].is_number() {
                let ms = t * 1000. / p.fps as f64;
                rows.partition_point(|r| number(r, "time_ms") <= ms)
                    .saturating_sub(1)
            } else if clock == "seconds" {
                (at - p.first).min(rows.len() - 1)
            } else {
                (t * (rows.len() - 1) as f64 / span as f64).round() as usize
            };
            let r = &rows[index];
            let f = Some(at);
            if has("timing") {
                add(
                    "normalized_coverage",
                    f,
                    Some(number(r, "coverage") / number(summary, "peak_coverage").max(1e-10)),
                    weight * 2.,
                )?
            }
            if has("bounds") {
                for (i, k) in ["width_px", "height_px"].into_iter().enumerate() {
                    add(
                        k,
                        f,
                        Some(r["bounds"][2 + i].as_f64().unwrap_or(0.) * scale),
                        weight,
                    )?;
                    let center = r["center"][i].as_f64().map(|v| {
                        ((v - ref_size[i] as f64 * 0.5) * scale + self.canvas * 0.5).max(0.)
                    });
                    add(
                        if i == 0 { "center_x_px" } else { "center_y_px" },
                        f,
                        center,
                        weight * 0.5,
                    )?
                }
            }
            if has("colors") && r["mean_rgb"].is_array() && number(r, "brightness") > 0. {
                for (i, k) in ["red", "green", "blue"].into_iter().enumerate() {
                    add(k, f, r["mean_rgb"][i].as_f64(), weight)?
                }
                add("brightness", f, r["brightness"].as_f64(), weight)?;
                add("contrast", f, r["contrast"].as_f64(), weight * 0.4)?;
            }
            for (feature, keys) in [
                ("shape", &["complexity", "branches"][..]),
                ("motion", &["motion"][..]),
                ("material", &["fire", "smoke"][..]),
            ] {
                if has(feature) {
                    for k in keys {
                        add(k, f, r[k].as_f64(), weight)?
                    }
                }
            }
        }
        self.reference = json!({"features":features,"size":ref_size,"frame_count":rows.len(),"clock":clock,"scale":scale});
        Ok(())
    }

    pub(super) fn grade(&self, r: &Value, changes: &Value, within: bool) -> Grade {
        let scale = self.canvas / r["size"][0].as_f64().unwrap_or(self.canvas).max(1.);
        let mut notes = vec![];
        let mut errors = vec![];
        // Diagnostic thresholds alone lead to many ties. Retain their
        // importance while using continuous sample detail and persistent
        // highlight clipping to separate otherwise similar probes.
        let clarity = (number(r, "contrast") / 0.14).clamp(0., 1.) * 0.5
            + (number(r, "local_contrast") / 0.045).clamp(0., 1.) * 0.5;
        let highlights = 1. - (number(r, "mean_overexposed") * 4.).clamp(0., 1.);
        let detail = 100. * (clarity * 0.65 + highlights * 0.35);
        let mut score = number(r, "score") * 0.86 + detail * 0.14;
        let mut passed = within;
        let mut worst = vec![];
        let mut penalty = 0.;
        if !within {
            notes.push("原工程在搜索范围外，仅作对照".to_owned())
        }
        if number(r, "visible") < 1. {
            passed = false;
            notes.push("采样帧全透明".into());
            penalty += 100.
        }
        if r["clipped"] == true && !self.allow_clip {
            passed = false;
            notes.push("画面边缘有截断".into());
            penalty += 12.
        }
        let mut suggested = BTreeMap::<String, (f64, f64)>::new();
        let mut direct = |name: &str, actual: f64, goal: f64, weight: f64, frame: Option<usize>| {
            let ratio = if actual > 1e-6 {
                (goal / actual).clamp(0.05, 6.)
            } else {
                1.
            };
            let mut put = |k: &str, factor: f64, delta: f64| {
                let key = frame
                    .map(|t| format!("{k}@{t}"))
                    .filter(|t| changes.get(t).is_some())
                    .unwrap_or_else(|| k.to_owned());
                if let Some(x) = changes[&key].as_f64() {
                    let mut y = x * factor + delta;
                    if k == "zoom" && r["clipped"] == true && !self.allow_clip {
                        y = y.min(0.88 * x)
                    }
                    let entry = suggested.entry(key).or_default();
                    entry.0 += weight * y;
                    entry.1 += weight;
                }
            };
            match name {
                "width_px" | "height_px" | "width_tiles" if actual > 0. => {
                    for k in ["zoom", "pose.scale", "fx.radius", "orb.radius", "radius"] {
                        put(k, ratio, 0.)
                    }
                }
                "coverage" if actual > 0. => {
                    put("zoom", ratio.sqrt(), 0.);
                    for k in ["pose.opacity", "opacity", "density", "smoke"] {
                        put(k, ratio, 0.)
                    }
                }
                "center_x_px" | "center_y_px" => {
                    let horizontal = name == "center_x_px";
                    for k in if horizontal {
                        ["pan", "pose.shift_x"]
                    } else {
                        ["offset", "pose.shift_y"]
                    } {
                        put(k, 1., 2. * (goal - actual) / self.canvas);
                    }
                }
                "peak_frame" | "peak_light_frame" | "fire_peak_frame" | "smoke_peak_frame"
                | "last_visible" | "first_visible" => {
                    let first = self.first as f64;
                    let factor =
                        ((actual - first).max(1.) / (goal - first).max(1.)).clamp(0.25, 4.);
                    put("playback", factor, 0.);
                    put("fx.duration", 1. / factor, 0.);
                }
                "tail_ratio" => {
                    put("playback", 1. + (actual - goal) * 0.5, 0.);
                    put("decay", 1. + (actual - goal) * 0.4, 0.)
                }
                "brightness" | "overexposed" => {
                    for k in [
                        "light",
                        "shading.glow",
                        "pose.gain",
                        "orb.power",
                        "electric.power",
                        "glow",
                    ] {
                        put(k, 1. + (goal - actual) * 0.8, 0.)
                    }
                }
                "fire" | "smoke" => put(name, 1. + (goal - actual), 0.),
                "branches" => {
                    put("spikes", ratio.sqrt(), 0.);
                    put("electric.branches", ratio, 0.)
                }
                "red" | "green" | "blue" => {
                    let c = &name[..1];
                    for k in ["flame", "ash", "electric.color", "orb.tint"] {
                        put(&format!("{k}.{c}"), 1., goal - actual)
                    }
                }
                _ => {}
            }
        };
        for limit in &self.limits {
            let actual = measurement(r, None, &limit.metric, scale);
            if actual.is_none_or(|n| {
                if limit.low {
                    n < limit.value
                } else {
                    n > limit.value
                }
            }) {
                passed = false;
                let label = if limit.low { "≥" } else { "≤" };
                notes.push(format!("{} 应{label} {:.3}", limit.metric, limit.value));
                if let Some(n) = actual {
                    let err = (n - limit.value).abs() / tolerance(&limit.metric, limit.value);
                    penalty += 5. + (err * 1.7).min(18.);
                    direct(&limit.metric, n, limit.value, 2., None);
                } else {
                    penalty += 25.
                }
            }
        }
        let mut weight = 0.;
        let mut fit = 0.;
        let mut matched = 0;
        for term in &self.terms {
            let actual = measurement(r, term.frame, &term.name, scale);
            let error = actual
                .map(|n| (n - term.goal).abs() / term.tolerance)
                .unwrap_or(100.);
            let hit = error <= 1.;
            if hit {
                matched += 1
            }
            weight += term.weight;
            fit += term.weight / (1. + 0.35 * error.powf(1.25));
            if let Some(n) = actual {
                direct(&term.name, n, term.goal, term.weight, term.frame)
            }
            if !hit {
                let prefix = term.frame.map(|f| format!("F{f} ")).unwrap_or_default();
                let display = actual.map(|n| format!("{n:.2}")).unwrap_or("无".into());
                worst.push((
                    error * term.weight,
                    format!("{prefix}{}  {display} / {:.2}", term.name, term.goal),
                ));
            }
            errors.push(json!({"metric":term.name,"frame":term.frame,"target":term.goal,"actual":actual,"error":actual.map(|n|n-term.goal),"tolerance":term.tolerance,"weight":term.weight,"source":term.source,"met":hit}))
        }
        let similarity = if weight > 0. {
            Some(100. * fit / weight)
        } else {
            None
        };
        if let Some(s) = similarity {
            score = score * 0.22 + s * 0.78
        }
        score = (score - penalty).clamp(0., 100.);
        if let Some(issues) = r["issues"].as_array() {
            for row in issues.iter().take(2) {
                if let Some(advice) = row["advice"].as_str() {
                    notes.push(advice.chars().take(100).collect())
                }
            }
        }
        worst.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (_, msg) in worst.into_iter().take(2) {
            notes.push(msg)
        }
        if matched == self.terms.len() && !self.terms.is_empty() && passed {
            notes.push("采样目标均在容差内".into())
        }
        if notes.is_empty() {
            notes.push("采样帧未见明显技术问题".into())
        }
        notes.truncate(6);
        let suggest = suggested
            .into_iter()
            .map(|(k, (sum, w))| (k, sum / w))
            .collect::<BTreeMap<_, _>>();
        let mut stats = json!({"quality":number(r,"score"),"detail":detail,"match":similarity,"met":matched,"terms":self.terms.len(),
            "all_met":passed&&matched==self.terms.len(),"clipped":r["clipped"],"visible":r["visible"],"rgb":r["mean_rgb"],
            "suggest":suggest,"within_bounds":within});
        for k in [
            "width_px",
            "height_px",
            "width_tiles",
            "coverage",
            "brightness",
            "branches",
            "contrast",
            "complexity",
            "motion",
            "tail_ratio",
            "overexposed",
            "fire",
            "smoke",
            "peak_frame",
            "loop_ratio",
            "flicker",
            "drift",
        ] {
            stats[k] = json!(measurement(r, None, k, scale))
        }
        Grade {
            score,
            passed,
            notes,
            stats,
            errors,
        }
    }
}
