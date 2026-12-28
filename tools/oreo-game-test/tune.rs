// SPDX-License-Identifier: GPL-3.0-only
//! Compare only engine-confirmed pixels across the same tagged ticks.
//! No trial mutates the live project. Keep both the accepted snapshot and
//! original captures even when a later adjustment makes the image worse.
use super::*;

#[derive(Debug, Clone, Copy, serde::Serialize)]
struct Observation {
    delta: f64,
    background: f64,
    width_cells: f64,
    loss: f64,
    valid: bool,
    met: bool,
    clipped: bool,
}
fn observe(row: &Value, clipped: bool, threshold: f64, width: Option<f64>) -> Observation {
    let mut mass = 0f64;
    let mut diff = 0.;
    let mut ground = 0.;
    let mut extent = 0f64;
    for c in row["captures"].as_array().into_iter().flatten() {
        if c["phase"] != "sample" {
            continue;
        }
        let n = c["pixels"].as_f64().unwrap_or_default();
        if n <= 0. {
            continue;
        }
        mass += n;
        diff += n * c["luma"]["absolute_delta"].as_f64().unwrap_or_default();
        ground += n * c["luma"]["before"].as_f64().unwrap_or_default();
        extent = extent.max(
            c["visible_bounds"][2].as_f64().unwrap_or_default()
                / c["zoom"].as_f64().unwrap_or(1.).max(0.01)
                / 60.,
        );
    }
    let delta = diff / mass.max(1.);
    let background = ground / mass.max(1.);
    let valid = row["valid"] == true && mass > 0.;
    let width_err = width.map_or(0., |w| (extent - w).abs() / w);
    let contrast_err = (1. - delta / threshold).max(0.);
    let loss = if valid { 0. } else { 100. }
        + if clipped { 5. } else { 0. }
        + width_err.min(8.)
        + contrast_err;
    let met = valid && !clipped && width_err <= 0.06 && delta >= threshold;
    Observation {
        delta,
        background,
        width_cells: extent,
        valid,
        met,
        clipped,
        loss,
    }
}

pub(in crate::control) fn tune(h: &Host, a: &Value, p: &Project) -> Res<Response> {
    if h.0.ro {
        return Err("Writable session required".into());
    }
    let mut opt = Options::parse(a)?;
    opt.performance = false;
    let attempts = int(a, "attempts", 3);
    let threshold = field(a, "min_delta", 22f64)?;
    let width: Option<f64> = field(a, "width_cells", None)?;
    if !(1..=4).contains(&attempts)
        || !(1.0..=200.).contains(&threshold)
        || width.is_some_and(|v| !(0.1..=16.).contains(&v))
    {
        return Err("Use 1..4 attempts, min_delta=1..200, width_cells=0.1..16".into());
    }
    let mut snapshot = p.clone();
    snapshot.yaw = (snapshot.yaw + snapshot.scene.angle()).rem_euclid(360.);
    snapshot.scene.view = 0;
    snapshot.scene.faces = 1;
    snapshot.size = field(a, "size", p.size)?;
    let len = snapshot.last + 1 - snapshot.first;
    if !(2..=360).contains(&len)
        || len * snapshot.size as usize * snapshot.size as usize > 200_000_000
        || !snapshot.valid()
        || !snapshot.visible()
        || opt.frames.iter().any(|k| *k >= len)
    {
        return Err("Use an active scene of 2..360 frames, 200M pixels or less, frames relative to the exported range".into());
    }
    if opt.divisor.is_some_and(|d| snapshot.size % d != 0) {
        return Err("divisor must evenly divide the image".into());
    }
    let out = a["out"].as_str().ok_or("Expected out")?;
    workspace_path(out)?;
    let dest = h.path(&json!({"path":out}), true, &[])?;
    let game = Game::open(&h.0.root)?;
    let initial = json!({"offline":true,"muted":true,"stage":"preparing","attempts":attempts});
    queue::launch(h, "effect_game_tune", &a["out"], initial, move |h| {
        let _guard = game.lock()?;
        active(h)?;
        fs::create_dir(&dest).map_err(err)?;
        let mut trial = snapshot;
        let mut rows = Vec::new();
        let mut best: Option<(Observation, usize, Project)> = None;
        for index in 0..attempts {
            active(h)?;
            let dir = dest.join(format!("pass-{index:02}"));
            fs::create_dir(&dir).map_err(err)?;
            let path = dir.join("animation.png");
            queue::update(h, |j| {
                j["attempt"] = json!(index + 1);
                j["stage"] = json!("rendering")
            });
            let clipped = {
                let mut slot = h.0.gpu.request()?;
                let g = graphics::gpu(&h.0.gpu, &mut slot, &trial)?;
                crate::output::render(g, &trial, &path, Format::Animation, |i, n| {
                    queue::update(h, |j| {
                        j["progress"] = json!(
                            (index as f64 + 0.25 * i as f64 / n.max(1) as f64) / attempts as f64
                        )
                    });
                    queue::active(h)
                })?
            };
            storage::new_json(&dir.join("scene.json"), &trial)?;
            let clip = Clip::open(h, &path, 0, &opt)?;
            let test = dir.join("D00");
            fs::create_dir(&test).map_err(err)?;
            let result = capture::run(h, &game, &clip, &opt, &test, |i, n, stage| {
                queue::update(h, |j| {
                    j["stage"] = json!(stage);
                    j["run"] = json!(i + 1);
                    j["runs"] = json!(n);
                    j["progress"] =
                        json!((index as f64 + 0.25 + 0.75 * i as f64 / n as f64) / attempts as f64)
                })
            })?;
            let measured = observe(&result, clipped, threshold, width);
            let report = json!({"schema":SCHEMA,"version":env!("CARGO_PKG_VERSION"),"engine_sha256":game.hash,
            "engine":"Oreo.exe","protocol":1,"offline":true,"muted":true,"seed":1592590337u32,
            "settings":opt,"first_tick":FIRST,"valid":result["valid"],"issues":result["issues"],"results":[result]});
            storage::new_json(&dir.join("report.json"), &report)?;
            let keep = best
                .as_ref()
                .is_none_or(|(old, _, _)| measured.met || measured.loss + 1e-5 < old.loss);
            rows.push(json!({"pass":index,"folder":storage::relative(h,&dir)?,"metrics":measured,"accepted":keep,
           "exposure":trial.finish.exposure,"opacity":trial.finish.opacity,"zoom":trial.zoom,
           "issues":report["issues"],"picture_size":clip.picture}));
            if keep {
                best = Some((measured, index, trial.clone()))
            }
            let (baseline, _, chosen) = best.as_ref().unwrap();
            if baseline.met || index + 1 >= attempts {
                break;
            }
            let mut q = chosen.clone();
            let scale = if baseline.clipped {
                0.79
            } else if let Some(w) = width {
                (w / baseline.width_cells.max(0.05)).clamp(0.5, 1.6)
            } else {
                1.
            };
            q.zoom = (q.zoom * scale as f32).clamp(0.08, 6.5);
            if baseline.delta < threshold {
                let strength = (threshold / baseline.delta.max(1.)).clamp(1.05, 2.2) as f32;
                let invert = if keep { 1. } else { -1. };
                let ev = if baseline.background >= 144. {
                    -0.47
                } else {
                    0.31
                };
                q.finish.exposure = (q.finish.exposure + invert * ev * strength).clamp(-3., 3.);
                q.finish.opacity = (q.finish.opacity * strength.sqrt()).clamp(0.15, 3.);
            }
            if !q.valid() || q == trial {
                break;
            }
            trial = q;
        }
        active(h)?;
        let (score, winner, _) = best.ok_or("Missing game sample")?;
        let folder = rows[winner]["folder"]
            .as_str()
            .ok_or("Missing trial folder")?;
        let receipt = json!({"stage":"complete","winner":winner,"valid":score.valid,"met":score.met,"target_delta":threshold,
       "target_width_cells":width,"report":folder,"project":format!("{folder}/scene.json"),"animation":format!("{folder}/animation.png"),
       "observations":rows,"metric":"mean absolute luma difference weighted by GPU ownership; frame width uses 60px cells at 1x"});
        storage::new_json(&dest.join("decision.json"), &receipt)?;
        Ok(receipt)
    })
}
