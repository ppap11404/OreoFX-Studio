// SPDX-License-Identifier: GPL-3.0-only
//! Render, measure, compare and ask the MCP client for a visual decision.
//! Never fabricate a human or a model's aesthetic verdict.
use super::*;
use image::{RgbaImage, imageops};

fn terrains(a: &Value, key: &str, defaults: Vec<String>) -> Res<Vec<String>> {
    let v = field(a, key, defaults)?;
    if !(1..=4).contains(&v.len())
        || v.iter().enumerate().any(|(i, k)| {
            !["grass", "night", "water", "snow", "city", "sand"].contains(&k.as_str())
                || v[..i].contains(k)
        })
    {
        return Err(
            "Pick 1..4 distinct terrains from grass, night, water, snow, city, sand".into(),
        );
    }
    Ok(v)
}
pub(super) fn setup(h: &Host, v: &View, a: &Value) -> Res<Value> {
    let mut b = a.clone();
    let mut parent = None;
    let p = if a.get("from").is_some() {
        let (dir, g) = gallery(h, a, "from")?;
        let c = pick(&g, &dir, a)?;
        let p = c.project(&dir)?;
        parent = Some(g.brief);
        p
    } else {
        if a.get("id").is_some() || a.get("tags").is_some() {
            return Err("Use from to supply a prior candidate".into());
        }
        v.p.clone()
    };
    let water = direction::liquid_layer(&p);
    if a.get("layer").is_none()
        && let Some(id) = water.filter(|_| !p.stack.base.enabled)
    {
        b["layer"] = json!(id);
    }
    let default = if water.is_some() {
        vec!["water".into(), "night".into(), "snow".into()]
    } else {
        vec!["grass".into(), "night".into(), "snow".into()]
    };
    let scene = terrains(
        a,
        "terrains",
        parent
            .as_ref()
            .and_then(|x| read(&x["visual"]["terrains"]).ok())
            .unwrap_or(default),
    )?;
    let threshold: f64 = field(a, "min_visibility", 0.)?;
    let aim: f64 = field(a, "stop_score", 100.)?;
    if !(0.0..=1.).contains(&threshold) || !(0.0..=100.).contains(&aim) {
        return Err("min_visibility is 0..1, stop_score is 0..100".into());
    }
    let sample_all = (p.last - p.first) < 320;
    for (k, v) in [
        ("count", json!(4)),
        ("rounds", json!(2)),
        ("width", json!(160)),
        ("samples", json!(12)),
        ("verify", json!(2)),
        ("continuous", json!(sample_all)),
        ("budget_seconds", json!(300.)),
    ] {
        if b.get(k).is_none() && !(k == "samples" && a.get("frames").is_some()) {
            b[k] = v;
        }
    }
    b["visual"] = json!({"terrains":scene,"min_visibility":threshold,"stop_score":aim,"layer":b["layer"],"reference_clock":b["reference_clock"]});
    Ok(b)
}
pub(super) fn liquid_adjust(p: &mut Project, id: u32, tag: &str) -> Res<bool> {
    let liquid = if let Some(crate::layers::Layer {
        content: crate::layers::Content::Liquid(q),
        ..
    }) = p.stack.layer_mut(id)
    {
        q
    } else {
        if [
            "more_foam",
            "less_foam",
            "more_spray",
            "less_spray",
            "more_ripples",
            "less_ripples",
        ]
        .contains(&tag)
        {
            return Err("Select a liquid layer to adjust water".into());
        }
        return Ok(false);
    };
    let (slot, high, more) = match tag {
        "more_foam" | "less_foam" => (&mut liquid.foam, 4., tag == "more_foam"),
        "more_spray" | "less_spray" => (&mut liquid.spray, 3., tag == "more_spray"),
        "more_ripples" | "less_ripples" => (&mut liquid.waves, 4., tag == "more_ripples"),
        "more_smoke" | "less_smoke" => (&mut liquid.mist, 3., tag == "more_smoke"),
        "stronger" | "softer" => (&mut liquid.speed, 3., tag == "stronger"),
        _ => return Ok(false),
    };
    *slot = if more {
        (*slot * 1.19 + 0.04).min(high)
    } else {
        (*slot * 0.79 - 0.015).max(0.)
    };
    Ok(true)
}
fn ground(name: &str, w: u32) -> Res<RgbaImage> {
    vision::terrain::ground(name, w, w, [w as f32 * 0.5; 2], None, false)
}
/// Measure premultiplied display contrast, weighted by energy so that
/// transparent head/tail frames do not dominate. Also test at half size.
pub(super) fn inspect(
    settings: &Value,
    frames: &motion::Samples,
    grade: &mut targets::Grade,
    report: &mut Value,
) -> Res<()> {
    if settings.is_null() {
        return Ok(());
    }
    let names: Vec<String> = read(&settings["terrains"])?;
    let w = frames[0].1.width();
    let mut worst = 1f64;
    let mut data = vec![];
    for t in &names {
        let mut scores = vec![];
        for side in [w, w / 2] {
            let bg = ground(t, side)?;
            let mut sum = 0f64;
            let mut area = 0f64;
            let mut weak = 0f64;
            for (_, f) in frames {
                let scaled;
                let img = if side == w {
                    f
                } else {
                    scaled = crate::reference::resize(f.clone(), side);
                    &scaled
                };
                for (a, b) in img.pixels().zip(bg.pixels()) {
                    if a[3] < 4 {
                        continue;
                    }
                    let alpha = a[3] as f64 / 255.;
                    let dr = a[0] as f64 - b[0] as f64;
                    let dg = a[1] as f64 - b[1] as f64;
                    let db = a[2] as f64 - b[2] as f64;
                    let delta =
                        (0.24 * dr * dr + 0.64 * dg * dg + 0.12 * db * db).sqrt() / 255. * alpha;
                    sum += delta * alpha;
                    area += alpha;
                    if delta < 0.07 {
                        weak += alpha
                    }
                }
            }
            let score = sum / area.max(0.001);
            scores.push(json!({"size":side,"contrast":score,"weak_fraction":weak/area.max(0.001)}));
            worst = worst.min(score);
        }
        data.push(json!({"terrain":t,"levels":scores}));
    }
    let threshold = settings["min_visibility"].as_f64().unwrap_or(0.);
    let mut hints = vec![];
    if grade.stats["clipped"] == true {
        hints.push("smaller")
    }
    if worst < 0.095 {
        hints.push("increase_local_contrast")
    }
    if grade.stats["overexposed"].as_f64().unwrap_or(0.) > 0.11 {
        hints.push("darker")
    }
    if grade.stats["tail_ratio"].as_f64().unwrap_or(0.) > 0.08 && report["looping"] != true {
        hints.push("longer_fade")
    }
    if worst < threshold {
        grade
            .notes
            .insert(0, format!("地形可见度 {:.3} 低于 {:.3}", worst, threshold));
        grade.passed = false;
        grade.stats["all_met"] = json!(false)
    }
    let exposure = (grade.stats["overexposed"].as_f64().unwrap_or(0.) * 2.).min(1.);
    let display = 100. * (worst / 0.30).clamp(0., 1.) * (1. - exposure * 0.35);
    let base = grade.score;
    grade.score = (base * 0.86 + display * 0.14).clamp(0., 100.);
    grade.stats["visual"] = json!({"score":display,"prior_score":base,"min_visibility":worst,"simulated":true,"levels":data,"hints":hints,"frames":frames.len()});
    report["visual"] = grade.stats["visual"].clone();
    Ok(())
}

pub(super) fn review(h: &Host, a: &Value) -> Res<Response> {
    let (dir, g) = gallery(h, a, "path")?;
    let mut ids: Vec<String> = field(a, "ids", vec![])?;
    if ids.is_empty() {
        if let Some(c) = g.cards.first() {
            ids.push(c.id.clone());
        }
        if let Ok(c) = g.pick(&dir)
            && !ids.contains(&c.id)
        {
            ids.push(c.id.clone())
        }
        for id in &g.top {
            if ids.len() >= 3 {
                break;
            }
            if !ids.contains(id) {
                ids.push(id.clone());
            }
        }
    }
    if !(1..=4).contains(&ids.len()) {
        return Err("Select 1..4 completed candidates".into());
    }
    let cards = ids.iter().map(|id| g.find(id)).collect::<Res<Vec<_>>>()?;
    let mut defaults: Vec<String> = read(&g.brief["visual"]["terrains"])
        .unwrap_or_else(|_| vec!["grass".into(), "night".into()]);
    defaults.truncate(2);
    let ts = terrains(a, "terrains", defaults)?;
    let count = int(a, "samples", 5);
    if !(2..=8).contains(&count) {
        return Err("Choose 2..8 temporal samples".into());
    }
    let movie = a["animation"] == true;
    let format = a["format"]
        .as_str()
        .unwrap_or(if movie { "gif" } else { "png" });
    if !matches!((movie, format), (true, "gif" | "apng") | (false, "png")) {
        return Err("Use animation=true with format gif or apng, or png for a still sheet".into());
    }
    let index = if movie {
        (0..g.frames.len()).collect()
    } else {
        let mut picks = motion::even(0, g.frames.len() - 1, count.min(g.frames.len()));
        if picks.len() >= 4 && g.frames.len() > count {
            let poster = cards.last().unwrap().poster;
            let k = g.frames.iter().position(|t| *t == poster).unwrap_or(1);
            if !picks.contains(&k) {
                let mid = (1..picks.len() - 1)
                    .min_by_key(|&j| g.frames[picks[j]].abs_diff(poster))
                    .unwrap();
                picks[mid] = k;
            }
            picks.sort_unstable();
        }
        picks
    };
    let samples = index.iter().map(|&k| g.frames[k]).collect::<Vec<_>>();
    let mut info = json!({"run":g.run,"state":g.state,"origin":g.brief["origin"],"top":g.top,"trend":g.trend,
        "ids":ids,"terrains":ts,"frames":samples,"animated":movie,"simulated_terrain":true,
        "layout":if movie{"rows: terrains, columns: candidates"}else{"rows: terrain then candidate, columns: sample time"},
        "observations":cards.iter().map(|c|json!({"id":c.id,"score":c.score,"notes":c.notes,"measurements":c.stats,"verified":c.verified,"passed":c.passed,"parameters":c.changes})).collect::<Vec<_>>(),
        "prior_reviews":g.feedback(&dir)?.into_iter().take(10).collect::<Vec<_>>(),
        "review":["Check start, apex and decay against the brief.","Compare silhouette, overbright areas and motion on each terrain.","Inspect actual-size playback and any directional outliers before final acceptance."],
        "next":{"name":"effect_decide","path":a["path"],"decision":["accept","revise","reject","keep"],"reason_required":true}});
    if a["image"] == false {
        return reply(info);
    }
    let w = if movie {
        g.width.min(144)
    } else {
        g.width.min(192)
    };
    let (cols, rows) = if movie {
        (ids.len(), ts.len())
    } else {
        (index.len(), ts.len() * ids.len())
    };
    let mut views: Vec<(usize, RgbaImage)> = if movie {
        samples.clone()
    } else {
        vec![samples[0]]
    }
    .into_iter()
    .map(|i| (i, RgbaImage::new(w * cols as u32, w * rows as u32)))
    .collect();
    let bases = ts.iter().map(|t| ground(t, w)).collect::<Res<Vec<_>>>()?;
    for (j, c) in cards.iter().enumerate() {
        let imgs = c.movie(&dir, &g)?;
        for (col, &frame) in index.iter().enumerate() {
            let tile = crate::reference::resize(imgs[frame].1.clone(), w);
            for (row, bg) in bases.iter().enumerate() {
                let (x, y, frame) = if movie {
                    (j, row, col)
                } else {
                    (col, row * ids.len() + j, 0)
                };
                let img = &mut views[frame].1;
                imageops::replace(img, bg, (x as u32 * w) as i64, (y as u32 * w) as i64);
                imageops::overlay(img, &tile, (x as u32 * w) as i64, (y as u32 * w) as i64);
            }
        }
    }
    info["tile_px"] = json!(w);
    info["format"] = json!(format);
    let bytes = if movie {
        motion::animation(
            &views,
            g.last,
            g.fps,
            true,
            (format == "gif").then_some([30, 38, 44]),
        )?
    } else {
        graphics::png(views.pop().unwrap().1)?.unwrap()
    };
    if bytes.len() > 6 * 1024 * 1024 {
        return Err("Review exceeds 6 MiB. Use fewer candidates or terrains.".into());
    }
    Ok((info, Some(bytes)))
}

pub(super) fn decide(h: &Host, a: &Value) -> Res<Response> {
    let (dir, g) = gallery(h, a, "path")?;
    let id = a["id"].as_str().ok_or("Expected id")?;
    let c = g.find(id)?;
    let action = match a["decision"].as_str() {
        Some("accept") => "select",
        Some("reject") => "reject",
        Some("revise") => "adjust",
        Some("keep") => "keep",
        _ => return Err("Choose accept, revise, reject or keep".into()),
    };
    if action == "select" && (!c.verified || !c.passed) {
        return Err("Candidate has failed checks or needs final-grid verification. Re-evaluate before accepting.".into());
    }
    let reason = storage::text(a["reason"].as_str().ok_or("Supply a review reason")?, 800)?;
    let tags: Vec<String> = field(a, "tags", vec![])?;
    let proposed = match action {
        "select" => {
            json!({"name":"effect_revision","arguments":{"from":a["path"],"id":id,"dry_run":true}})
        }
        "adjust" => {
            let mut args = json!({"from":a["path"],"id":id,"path":a["next"].as_str().map(str::to_owned).unwrap_or_else(||format!("{}-refined",a["path"].as_str().unwrap()))});
            for (key, value) in [
                ("layer", &g.brief["visual"]["layer"]),
                ("targets", &g.brief["target"]),
                ("constraints", &g.brief["constraints"]),
                ("terrains", &g.brief["visual"]["terrains"]),
            ] {
                if !value.is_null() {
                    args[key] = value.clone()
                }
            }
            if !tags.is_empty() {
                args["tags"] = json!(tags);
            }
            json!({"name":"effect_improve","arguments":args})
        }
        _ => json!({"name":"effect_review","arguments":{"path":a["path"]}}),
    };
    let event = g.submit(
        &dir,
        id,
        action,
        &reason,
        tags,
        a["against"].as_str().map(str::to_owned),
    )?;
    reply(json!({"feedback":event,"next":proposed,"project_unchanged":true}))
}
