// SPDX-License-Identifier: GPL-3.0-only
//! Render the actual composition, with the same dominant clocks as the editor.
//! Keep only verified improvements. Longer, multi-seed searches are passed to
//! optimize_parameters as explicit, workspace-independent numeric goals.
use super::*;
use image::RgbaImage;
use source::Row;
use std::collections::{BTreeMap, BTreeSet};

fn samples(p: &Project, b: &Analysis, n: usize) -> Vec<usize> {
    if b.src.len() == 1 {
        return vec![build::focus(p, b)];
    }
    let mut chosen = BTreeSet::from([p.first, p.last]);
    if build::solo_liquid(p) {
        let layer = &p.stack.layers[0];
        if let crate::layers::Content::Liquid(water) = &layer.content
            && water.kind == crate::liquid::Kind::Underwater
            && water.flash > 0.
        {
            // The early pressure flash reaches its largest radius at native
            // frames 3–4. A sparse reference may miss both, and interpolation
            // can push the flash past the lower edge. Use the actual strip
            // clock, including independent rate, trimming and reverse.
            let s = &layer.strip;
            let clock = s.source_times(p.frames, p.layer_source_length(s.id));
            for source in [3usize, 4] {
                let nearest = (p.first..=p.last)
                    .map(|f| (f, p.source_head(f)))
                    .filter(|&(_, t)| s.covers(t, p.frames))
                    .min_by_key(|&(_, t)| clock[t].abs_diff(source));
                if let Some((f, t)) = nearest
                    && clock[t].abs_diff(source) <= 1
                {
                    chosen.insert(f);
                }
            }
        }
    }
    if chosen.len() < n {
        chosen.insert(build::focus(p, b));
    }
    let gap = ((p.last - p.first) / (n * 2)).clamp(1, 8);
    // Several components often peak one frame apart. Reserve room for the
    // decay and end of the sequence instead of spending every slot on ignition.
    for at in [b.coverage.peak]
        .into_iter()
        .chain(b.bursts.iter().map(|v| v.peak))
        .chain(
            [&b.wave, &b.fire, &b.smoke, &b.particles, &b.branches]
                .into_iter()
                .filter(|v| v.present)
                .map(|v| v.peak),
        )
        .chain([b.onset, b.end])
    {
        if chosen.len() >= n {
            break;
        }
        let at = build::output(p, b, at);
        if chosen.iter().all(|v| v.abs_diff(at) >= gap) {
            chosen.insert(at);
        }
    }
    while chosen.len() < n {
        let Some((a, z)) = chosen
            .iter()
            .copied()
            .zip(chosen.iter().copied().skip(1))
            .max_by_key(|(a, z)| z - a)
        else {
            break;
        };
        if z - a < 2 {
            break;
        }
        chosen.insert((a + z) / 2);
    }
    chosen.into_iter().collect()
}

fn target_center(p: &Project, b: &Analysis, cfg: &Settings, row: &Row) -> Option<[f32; 2]> {
    let center = row.center?;
    Some(std::array::from_fn(|k| {
        0.5 + (center[k] - b.src.size[k] as f32 * 0.5) * cfg.scale / p.size as f32
    }))
}

// Coverage is normalized by the original canvas, which need not be square.
// Transfer alpha mass in output-pixel units before comparing it to our draft.
fn target_coverage(p: &Project, b: &Analysis, cfg: &Settings, row: &Row) -> f32 {
    let [w, h] = b.src.size;
    (row.coverage * w as f32 * h as f32 * (cfg.scale / p.size as f32).powi(2)).min(1.)
}

#[derive(Default)]
struct Score {
    errors: BTreeMap<&'static str, (f32, f32)>,
    weight: f32,
    total: f32,
    unexpected_edges: BTreeSet<usize>,
}
impl Score {
    fn add(&mut self, k: &'static str, error: f32, weight: f32) {
        let term = self.errors.entry(k).or_default();
        term.0 += error.abs() * weight;
        term.1 += weight;
        self.weight += weight;
        self.total += weight * error.abs();
    }
    fn mean(&self) -> f32 {
        self.total / self.weight.max(1e-6)
    }
    fn report(&self) -> Value {
        let components = self
            .errors
            .iter()
            .map(|(k, (s, w))| (*k, *s / w.max(1e-6)))
            .collect::<BTreeMap<_, _>>();
        json!({"weighted_error":self.mean(),"mean_absolute_errors":components,
            "unexpected_edge_frames":self.unexpected_edges})
    }
}

struct Pass {
    images: motion::Samples,
    rows: Vec<Row>,
    score: Score,
    peak: f32,
}

fn evaluate(
    h: &Host,
    g: &Gpu,
    p: &Project,
    b: &Analysis,
    cfg: &Settings,
    frames: &[usize],
) -> Res<Pass> {
    let images = motion::frames(g, p, frames, cfg.width, |_, _| !h.0.closed.load(Relaxed))?;
    let mut report = vision::assess_threshold(&images, false, b.src.threshold)?;
    let rows: Vec<Row> = serde_json::from_value(report["frames"].take()).map_err(err)?;
    let mut score = Score::default();
    let has = b.src.has;
    let peak = rows.iter().map(|r| r.coverage).fold(0., f32::max);
    let side = cfg.width as f32;
    let factor = cfg.scale / p.size as f32;
    for (&f, r) in frames.iter().zip(&rows) {
        let i = build::index(p, b, f);
        let target = &b.src.rows[i];
        let weight = if has.timing || has.bounds {
            0.16 + 0.84 * b.coverage.level[i].sqrt()
        } else {
            1.
        };
        if has.bounds {
            if r.clipped && !target.clipped {
                score.unexpected_edges.insert(f);
            }
            score.add(
                "width_canvas",
                r.extent()[0] / side - target.extent()[0] * factor,
                1.4 * weight,
            );
            score.add(
                "height_canvas",
                r.extent()[1] / side - target.extent()[1] * factor,
                1.4 * weight,
            );
            if let Some(goal) = target_center(p, b, cfg, target) {
                let center_error = r.center.map_or(0.60, |c| {
                    (goal[0] - c[0] / side).hypot(goal[1] - c[1] / side)
                });
                score.add("center_canvas", center_error, 1.55 * weight);
                score.add(
                    "unexpected_edge",
                    if r.clipped && !target.clipped { 1. } else { 0. },
                    0.25 * weight,
                );
            }
        }
        if has.timing {
            score.add(
                "normalized_coverage",
                r.coverage / peak.max(1e-8) - b.coverage.level[i],
                0.64,
            );
            if has.bounds {
                score.add(
                    "sqrt_coverage_canvas",
                    r.coverage.sqrt() - target_coverage(p, b, cfg, target).sqrt(),
                    0.78,
                );
            }
        }
        if (has.timing || has.bounds) && target.coverage < 1e-9 {
            continue;
        }
        if has.colors {
            let color = r
                .mean_rgb
                .iter()
                .zip(target.mean_rgb)
                .map(|(x, y)| x.abs_diff(y) as f32)
                .sum::<f32>()
                / 765.;
            score.add("mean_rgb", color, 0.9 * weight);
            score.add(
                "brightness",
                r.brightness - target.brightness,
                0.52 * weight,
            );
        }
        if has.material {
            score.add("fire", r.fire - target.fire, 0.45 * weight);
            score.add("smoke", r.smoke - target.smoke, 0.45 * weight);
        }
        if has.shape {
            score.add(
                "branch_count_div_8",
                r.branches.abs_diff(target.branches) as f32 / 8.,
                0.28 * weight,
            );
            score.add("rim", r.ring - target.ring, 0.25 * weight);
            score.add(
                "specks",
                r.specks.abs_diff(target.specks) as f32 / r.specks.max(target.specks).max(4) as f32,
                0.15 * weight,
            );
        }
        if has.motion {
            score.add("motion", r.motion - target.motion, 0.2 * weight);
        }
    }
    Ok(Pass {
        images,
        rows,
        score,
        peak,
    })
}

#[derive(Default)]
struct Mean {
    w: f32,
    total: f32,
}
impl Mean {
    fn add(&mut self, v: f32, w: f32) {
        self.total += v * w;
        self.w += w
    }
    fn value(&self) -> f32 {
        self.total / self.w.max(1e-8)
    }
}

/// After a first framing pass, compensate for a draft's measured brightness
/// and opacity. This adjusts only the generated strip, never existing poses.
fn exposure(p: &Project, q: &mut Project, b: &Analysis, cfg: &Settings, pass: &Pass) {
    let water = build::solo_liquid(p);
    let old = if water {
        &p.stack.layers[0].strip
    } else {
        &p.stack.base
    };
    let mut opacity = Vec::new();
    let mut gain = Vec::new();
    let mut priority = Vec::new();
    for ((f, _), r) in pass.images.iter().zip(&pass.rows) {
        let scene = p.source_head(*f);
        if !old.covers(scene, p.frames) || r.coverage <= 1e-8 {
            continue;
        }
        let at = old.local(scene);
        let i = build::index(p, b, *f);
        let target = &b.src.rows[i];
        if b.coverage.level[i] < 0.01 {
            continue;
        }
        let goal = if b.src.has.bounds {
            target_coverage(p, b, cfg, target)
        } else {
            b.coverage.level[i] * pass.peak
        };
        let zoom = |q: &Project| (q.zoom * q.curves[12].sample(scene as f32) * 0.01).max(0.1);
        let expected = r.coverage * (zoom(q) / zoom(p)).powi(2);
        let alpha = (goal / expected.max(1e-8))
            .clamp(0.28, 2.65)
            .powf(0.56 * cfg.strength);
        let intensity = if b.src.has.colors && target.brightness > 0.01 {
            (target.brightness / r.brightness.max(0.04))
                .clamp(0.64, 1.42)
                .powf(0.8 * cfg.strength)
        } else {
            1.
        };
        opacity.push((at, alpha * 100.));
        gain.push((at, intensity * 100.));
        priority.push((at, (alpha - 1.).abs() + (intensity - 1.).abs()));
    }
    if opacity.len() < 2 {
        return;
    }
    let compensator = build::track(&opacity, cfg.keys, 2.);
    let intensity = build::track(&gain, cfg.keys, 2.);
    let strip = if water {
        &mut q.stack.layers[0].strip
    } else {
        &mut q.stack.base
    };
    priority.sort_by(|a, b| b.1.total_cmp(&a.1));
    for (t, err) in priority {
        if strip.keys.len() >= cfg.keys || err < 0.05 {
            break;
        }
        strip.keys.entry(t).or_insert_with(|| old.pose_at(t));
    }
    for (t, key) in &mut strip.keys {
        key.opacity = (key.opacity * compensator.sample(*t as f32) * 0.01).clamp(0., 1.);
        key.gain = (key.gain * intensity.sample(*t as f32) * 0.01).clamp(0., 10.);
    }
}

fn corrected(p: &Project, b: &Analysis, cfg: &Settings, pass: &Pass, iteration: usize) -> Project {
    let mut q = p.clone();
    let has = b.src.has;
    let side = cfg.width as f32;
    let mut position = Vec::new();
    let mut color = Mean::default();
    let mut flame = Mean::default();
    let mut smoke = Mean::default();
    let mut rays = Mean::default();
    for ((f, _), r) in pass.images.iter().zip(&pass.rows) {
        let i = build::index(p, b, *f);
        let target = &b.src.rows[i];
        let Some(c) = r.center else { continue };
        let w = if has.timing || has.bounds {
            b.coverage.level[i].sqrt()
        } else {
            1.
        };
        if w < 0.13 {
            continue;
        }
        if has.bounds
            && let Some(goal) = target_center(p, b, cfg, target)
        {
            let [w0, h0] = target.extent();
            let [w1, h1] = r.extent();
            let ratio = (w0.hypot(h0) * cfg.scale / p.size as f32 * side / w1.hypot(h1).max(1.))
                .clamp(0.43, 2.1);
            let ratio = if r.clipped && !target.clipped {
                ratio.min(0.84)
            } else {
                ratio
            };
            let scene = p.source_head(*f);
            let cam = p.evaluated(scene);
            let delta = |k: usize, current: f32| {
                let now = c[k] / side;
                (2. * (goal[k] - now) - (2. * now - 1. - current) * (ratio - 1.)).clamp(-1.25, 1.25)
            };
            position.push((scene, [ratio, delta(0, cam.pan), delta(1, cam.offset)], w));
        }
        if has.colors && target.brightness > 0.01 {
            color.add(
                (target.brightness / r.brightness.max(0.05)).clamp(0.55, 1.65),
                w,
            );
        }
        if has.material {
            flame.add(target.fire - r.fire, w);
            smoke.add(target.smoke - r.smoke, w);
        }
        if has.shape {
            rays.add(
                (target.branches as f32 - r.branches as f32).clamp(-4., 4.),
                w,
            );
        }
    }
    let amount = cfg.strength * if iteration == 0 { 0.86 } else { 0.64 };
    if !position.is_empty() {
        if iteration > 0 && cfg.generate && has.timing && position.len() >= 3 {
            // Keep source animation independent of world camera channels.
            for (j, ch) in [12, 73, 24].into_iter().enumerate() {
                let mut samples = BTreeMap::<usize, Mean>::new();
                for &(at, row, w) in &position {
                    let current = q.curves[ch].sample(at as f32);
                    let v = if j == 0 {
                        current * build::mix(1., row[0], amount)
                    } else {
                        current + 200. * row[j] * amount
                    };
                    samples.entry(at).or_default().add(v, w);
                }
                let points = samples
                    .into_iter()
                    .map(|(k, v)| (k, v.value()))
                    .collect::<Vec<_>>();
                q.curves[ch] = build::track(&points, cfg.keys, 2.);
            }
        } else {
            let mut means: [Mean; 3] = Default::default();
            for (_, d, w) in position {
                for (m, val) in means.iter_mut().zip(d) {
                    m.add(val, w);
                }
            }
            q.zoom = (p.zoom * build::mix(1., means[0].value(), amount)).clamp(0.1, 10.);
            q.pan = (p.pan + means[1].value() * amount).clamp(-2.5, 2.5);
            q.offset = (p.offset + means[2].value() * amount).clamp(-2.5, 2.5);
        }
    }
    let local = iteration > 0 && cfg.generate && has.timing && b.src.len() > 1;
    if local {
        exposure(p, &mut q, b, cfg, pass);
    }
    if !local && color.w > 0. && p.stack.base_active() {
        let scale = build::mix(1., color.value(), amount);
        if p.orb.enabled {
            q.orb.power = (p.orb.power * scale).clamp(0.01, 4.);
        }
        if p.electric.enabled {
            q.electric.power = (p.electric.power * scale).clamp(0.01, 8.);
        }
        if p.shading.show_smoke {
            q.light = (p.light * scale).clamp(0.04, 10.);
        }
        if p.shading.show_fire {
            q.shading.glow = (p.shading.glow * scale).clamp(0., 10.);
        }
    }
    if !local && p.stack.base_active() {
        if p.shading.show_fire && flame.w > 0. {
            q.fire = (p.fire * (1. + flame.value() * amount)).clamp(0., 8.);
        }
        if p.shading.show_smoke && smoke.w > 0. {
            q.smoke = (p.smoke * (1. + smoke.value() * amount)).clamp(0., 10.);
        }
        if p.solver() && rays.w > 0. {
            q.spikes = (p.spikes + rays.value() * 0.09 * amount).clamp(0., 5.);
        }
    }
    q
}
fn sheet(samples: &motion::Samples) -> Res<Option<Vec<u8>>> {
    let cols = (samples.len() as f32).sqrt().ceil() as u32;
    let n = samples.len() as u32;
    let w = samples[0].1.width();
    let mut im = RgbaImage::from_pixel(
        cols * w,
        n.div_ceil(cols) * w,
        image::Rgba([24, 27, 33, 255]),
    );
    for (k, (_, rgba)) in samples.iter().enumerate() {
        let i = k as u32;
        image::imageops::overlay(
            &mut im,
            rgba,
            i64::from((i % cols) * w),
            i64::from((i / cols) * w),
        );
    }
    graphics::png(im)
}

/// A tiny numerical change, especially on a low-resolution mask, is not a
/// reason to move a camera or touch an artist's curves.
fn improves(old: &Pass, new: &Pass) -> bool {
    new.peak > 0.
        && new.score.weight > 0.
        && new
            .score
            .unexpected_edges
            .is_subset(&old.score.unexpected_edges)
        && (old.peak <= 0.
            || new.score.mean() + (0.015 * old.score.mean()).max(0.0015) < old.score.mean())
}

#[test]
fn lower_error_cannot_hide_newly_cropped_frames() {
    let draft = |error: f32, edges: &[usize]| Pass {
        images: vec![],
        rows: vec![],
        peak: 0.12,
        score: Score {
            weight: 1.,
            total: error,
            unexpected_edges: edges.iter().copied().collect(),
            ..Default::default()
        },
    };
    let current = draft(0.11, &[3]);
    assert!(!improves(&current, &draft(0.06, &[4])));
    assert!(!improves(&current, &draft(0.07, &[3, 4])));
    assert!(improves(&current, &draft(0.10, &[])));
    assert!(!close_enough(&draft(0.009, &[3])));
}
fn close_enough(pass: &Pass) -> bool {
    pass.peak > 0.
        && pass.score.weight > 0.
        && pass.score.mean() <= 0.024
        && pass.score.unexpected_edges.is_empty()
}
pub(super) fn refine(
    h: &Host,
    p: &mut Project,
    previous: &Project,
    b: &Analysis,
    cfg: &Settings,
) -> Res<Response> {
    let frames = samples(p, b, cfg.samples);
    let mut draft = p.clone();
    draft.grid = 128;
    let mut slot = h.preview_gpu()?;
    let g = graphics::gpu(&h.0.gpu, &mut slot, &draft)?;
    let mut best = evaluate(h, g, &draft, b, cfg, &frames)?;
    let proposed = best.score.report();
    let mut trials = Vec::new();
    // Only compare to the current design when all explicit output settings
    // match. "Generate" must always build the requested family.
    let mut current = Value::Null;
    if cfg.iterations > 0
        && !cfg.generate
        && previous != p
        && previous.visible()
        && (p.frames, p.first, p.last, p.fps, p.size, p.seed)
            == (
                previous.frames,
                previous.first,
                previous.last,
                previous.fps,
                previous.size,
                previous.seed,
            )
    {
        let mut original = previous.clone();
        original.grid = 128;
        let baseline = evaluate(h, g, &original, b, cfg, &frames)?;
        current = baseline.score.report();
        if baseline.score.weight > 0.
            && baseline.peak > 0.
            && (close_enough(&baseline) || !improves(&baseline, &best))
        {
            draft = original;
            best = baseline;
        }
    }
    let initial = best.score.report();
    for iteration in 0..cfg.iterations {
        if close_enough(&best) {
            break;
        }
        let candidate = corrected(&draft, b, cfg, &best, iteration);
        if candidate == draft || !candidate.valid() || !candidate.visible() {
            break;
        }
        let test = evaluate(h, g, &candidate, b, cfg, &frames)?;
        let accepted = improves(&best, &test);
        trials.push(
            json!({"weighted_error":test.score.mean(),"accepted":accepted,
            "unexpected_edge_frames":test.score.unexpected_edges}),
        );
        if accepted {
            draft = candidate;
            best = test;
        }
    }
    drop(slot);
    let image = if cfg.preview {
        sheet(&best.images)?
    } else {
        None
    };
    let measured = best.peak > 0. && best.score.weight > 0.;
    let status = if best.peak <= 0. {
        "samples_empty"
    } else if measured {
        "draft_measured"
    } else {
        "preview_only"
    };
    draft.grid = p.grid;
    let report = json!({"status":status,"verified":measured,"grid":128,"width":cfg.width,"sample_frames":frames,"threshold":b.src.threshold,
        "initial":initial,"current":current,"proposed":proposed,"trials":trials,"best":best.score.report(),
        "close_enough":close_enough(&best),"kept_current":!cfg.generate && &draft==previous,
        "scope":"Sampled draft against selected features. Lower error is better. Check full-grid motion and final exports separately."});
    *p = draft;
    Ok((report, image))
}

/// Explicit per-frame goals preserve the chosen matte, SHP palette, reference
/// scale and variable frame timing without leaking omitted signals or paths.
pub(super) fn proposal(p: &Project, b: &Analysis, cfg: &Settings) -> Res<Value> {
    let has = b.src.has;
    let mut targets = json!({});
    let frames = samples(p, b, cfg.samples.min(8));
    let mut rows = vec![];
    for &f in &frames {
        let i = build::index(p, b, f);
        let r = &b.src.rows[i];
        let mut row = json!({"frame":f});
        if has.bounds {
            row["width_px"] = json!(r.extent()[0] * cfg.scale);
            row["height_px"] = json!(r.extent()[1] * cfg.scale);
            if let Some(center) = target_center(p, b, cfg, r) {
                for (k, v) in ["center_x_px", "center_y_px"].into_iter().zip(center) {
                    row[k] = json!(v.clamp(0., 1.) * p.size as f32);
                }
            }
        }
        if has.timing {
            row["normalized_coverage"] = json!(b.coverage.level[i]);
            if has.bounds {
                row["coverage"] = json!(target_coverage(p, b, cfg, r));
            }
        }
        if !has.timing && !has.bounds || r.coverage > 0. {
            if has.colors {
                for (key, c) in ["red", "green", "blue"].into_iter().zip(r.mean_rgb) {
                    row[key] = json!(c);
                }
                row["brightness"] = json!(r.brightness.min(1.));
            }
            if has.material {
                row["fire"] = json!(r.fire.min(1.));
                row["smoke"] = json!(r.smoke.min(1.));
            }
            if has.shape {
                row["branches"] = json!(r.branches);
            }
            if has.motion {
                row["motion"] = json!(r.motion);
            }
        }
        if row.as_object().unwrap().len() > 1 {
            rows.push(row)
        }
    }
    if !rows.is_empty() {
        targets["samples"] = json!(rows);
    }
    if has.timing {
        targets["peak_frame"] = json!(build::output(p, b, b.coverage.peak));
    }
    if has.events {
        for (name, metric) in [
            ("onset", "first_visible"),
            ("last_visible", "last_visible"),
            ("peak_light", "peak_light_frame"),
            ("warm_peak", "fire_peak_frame"),
            ("neutral_peak", "smoke_peak_frame"),
        ] {
            if let Some(f) = b.src.event(name) {
                targets[metric] = json!(build::output(p, b, f));
            }
        }
    }
    if targets.as_object().unwrap().is_empty() {
        return Ok(Value::Null);
    }
    let mut ranges = json!({});
    let mut axis = |key: &str, v: f32, r: f32, lo: f32, hi: f32| {
        ranges[key] = json!([(v - r).max(lo), (v + r).min(hi)]);
    };
    if has.bounds {
        axis("zoom", p.zoom, p.zoom * 0.2, 0.1, 10.);
        axis("pan", p.pan, 0.14, -2.5, 2.5);
        axis("offset", p.offset, 0.14, -2.5, 2.5);
    }
    if (has.timing || has.events)
        && p.stack.base_active()
        && (0.01..=10.).contains(&p.stack.base.speed)
    {
        axis(
            "playback",
            p.stack.base.speed,
            0.16 * p.stack.base.speed,
            0.01,
            10.,
        );
    }
    if (has.colors || has.material) && p.stack.base_active() {
        if p.shading.show_fire {
            axis("fire", p.fire, 0.34, 0., 8.);
        }
        if p.shading.show_smoke {
            axis("smoke", p.smoke, 0.36, 0., 10.);
        }
        if p.orb.enabled {
            axis("orb.power", p.orb.power, 0.36, 0., 4.);
        }
        if p.fx.wave {
            axis("fx.intensity", p.fx.intensity, 0.31, 0., 10.);
        }
        if p.electric.enabled {
            axis("electric.power", p.electric.power, 0.25, 0., 8.);
        }
    }
    if has.shape && p.stack.base_active() && p.solver() {
        axis("spikes", p.spikes, 0.34, 0., 5.);
    }
    if has.motion && p.stack.base_active() && p.solver() {
        axis("wind", p.wind, 0.18, -5., 5.);
    }
    if ranges.as_object().unwrap().is_empty() {
        return Ok(Value::Null);
    }
    let id = storage::fingerprint(p)?;
    let args = json!({"path":format!("fit-{}",id.chars().take(12).collect::<String>()),
        "count":6,"rounds":2,"keep":2,"verify":1,"vary_seed":false,
        "width":cfg.width,"frames":frames,"bounds":ranges,"targets":targets});
    Ok(json!({"name":"optimize_parameters","arguments":args}))
}
