// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use image::{RgbaImage, imageops};
use std::collections::BTreeSet;

pub(super) struct Plan {
    base: Project,
    space: space::Space,
    objective: targets::Objective,
    group: Gallery,
    count: usize,
    rounds: usize,
    keep: usize,
    verify: usize,
    draft: bool,
    looping: bool,
    continuous: bool,
    isolate: Option<u32>,
    budget: f64,
}
fn samples(p: &Project, a: &Value) -> Res<Vec<usize>> {
    if a.get("frames").is_some() && a.get("samples").is_some() {
        return Err("Supply frames or samples, not both".into());
    }
    let count = int(a, "samples", 10);
    if !(3..=32).contains(&count) {
        return Err("samples must be 3..32".into());
    }
    let mut frames: Vec<usize> = if let Some(v) = a.get("frames") {
        read(v)?
    } else {
        // Preserve ignition, flame-to-smoke, peak coverage and tail. Leave
        // evenly spaced samples for short clips and intentional loops.
        let mut values = motion::even(p.first, p.last, count);
        if p.last - p.first >= count * 2 && count >= 6 && p.stack.loop_blend == 0 {
            let first = p.first;
            let early = ((p.last - p.first) / 8).clamp(6, 12);
            values = vec![first, first + 1, first + early / 2];
            values.extend(motion::even(first + early, p.last, count - 3));
        }
        values
    };
    if frames.iter().any(|&f| f < p.first || f > p.last) {
        return Err("Search samples outside the active export interval".into());
    }
    if let Some(f) = a["poster"].as_u64() {
        let f = f as usize;
        if !(p.first..=p.last).contains(&f) {
            return Err("Poster outside active interval".into());
        }
        frames.push(f);
    }
    frames.extend([p.first, p.last]);
    frames.sort_unstable();
    frames.dedup();
    Ok(frames)
}
impl Plan {
    pub(super) fn new(
        h: &Host,
        n: &str,
        a: &Value,
        p: Project,
        base_revision: String,
        ancestry: Value,
    ) -> Res<Self> {
        let fit = n == "optimize_parameters";
        let targeted = fit || a["targets"].is_object() || a["reference"].is_string();
        let count = int(a, "count", 6);
        let rounds = int(a, "rounds", if fit { 3 } else { 1 });
        let verify = int(a, "verify", usize::from(fit));
        let keep = int(a, "keep", count.min(4));
        let width = field(a, "width", 160u32)?;
        let draft = field(a, "draft", true)? && p.grid > 128;
        let looping = field(a, "looping", p.stack.loop_blend > 0)?;
        let budget = field(a, "budget_seconds", 0_f64)?;
        if !(2..=32).contains(&count)
            || !(1..=6).contains(&rounds)
            || count * rounds > 96
            || !(1..=12).contains(&keep)
            || verify > 4
            || !(64..=320).contains(&width)
            || width % 8 != 0
            || !(0.0..=86400.).contains(&budget)
        {
            return Err("Use count 2..32, rounds 1..6, total ≤96, keep 1..12, verify 0..4, width 64..320 by 8, budget_seconds 0..86400".into());
        }
        let mut frames = samples(&p, a)?;
        let objective = targets::Objective::new(h, &p, a, &mut frames, fit)?;
        let continuous = field(a, "continuous", false)?
            || objective.wants(&["loop_ratio", "flicker", "visible"]);
        if objective.wants(&["loop_ratio", "flicker"]) && p.last - p.first < 2 {
            return Err("Use at least three frames to check motion continuity".into());
        }
        let isolate = if a["measure_layer"] == true {
            let id = read::<u32>(&a["layer"]).map_err(|_| "measure_layer requires layer")?;
            p.solo_export(id)?;
            Some(id)
        } else {
            None
        };
        let space = space::Space::new(&p, a, &objective, targeted)?;
        let title = storage::text(
            a["title"].as_str().unwrap_or(match n {
                "refine_candidate" => "候选细调",
                "optimize_parameters" => "目标匹配",
                _ => "特效变体",
            }),
            100,
        )?;
        let verify = if draft { verify.min(keep) } else { 0 };
        let planned = count * rounds + verify;
        let group = Gallery {
            schema: review::SCHEMA.into(),
            version: env!("CARGO_PKG_VERSION").into(),
            run: storage::fresh_id("gallery"),
            title,
            task: if a.get("visual").is_some() {
                "effect_improve".into()
            } else {
                n.to_owned()
            },
            state: "running".into(),
            base_revision,
            fps: p.fps,
            first: p.first,
            last: p.last,
            frames,
            width,
            planned,
            cards: vec![],
            ranking: vec![],
            top: vec![],
            trend: vec![],
            brief: json!({
                "space":space.description(),"objective":objective.brief(),"origin":ancestry,"grid":p.grid,"size":p.size,
                "poster":a["poster"],"target":a["targets"],"constraints":a["constraints"],"looping":looping,"count":count,"rounds":rounds,
                "verify":verify,"continuous":continuous,"measure_layer":isolate,"keep":keep,"draft":draft,"budget_seconds":budget,"direction":p.scene.view,
                "visual":a["visual"],"note":"Review the sampled images and check full exports separately."
            }),
            message: "准备渲染".into(),
            elapsed_ms: 0,
        };
        Ok(Self {
            base: p,
            space,
            objective,
            group,
            count,
            rounds,
            keep,
            verify,
            draft,
            looping,
            continuous,
            isolate,
            budget,
        })
    }
    pub(super) fn status(&self) -> Value {
        json!({"run":self.group.run,"planned":self.group.planned,"completed":0,"samples":self.group.frames,"top":[],"gallery":review::FILE})
    }
    pub(super) fn run(mut self, h: &Host, dir: &Path) -> Res<Value> {
        fs::create_dir(dir).map_err(err)?;
        let start = Instant::now();
        self.group.publish(dir)?;
        let result = self.explore(h, dir, start).and_then(|_| {
            if !queue::active(h) {
                return Err("已取消，已完成的候选仍可打开".into());
            }
            if !self.group.ranking.is_empty() {
                let sheet = compare::sheet(
                    dir,
                    &self.group,
                    &self.group.ranking[..self.group.ranking.len().min(16)],
                    [33, 39, 49],
                )?;
                storage::write_file(&dir.join("sheet.png"), |f| f.write_all(&sheet).map_err(err))?;
            }
            Ok(())
        });
        self.group.elapsed_ms = start.elapsed().as_millis() as u64;
        match result {
            Ok(()) => {
                self.group.state = "completed".into();
                if self.group.message != "已达到时间预算" {
                    self.group.message = if self.group.cards.iter().all(|c| !c.passed) {
                        "所有候选都触发了限制，请查看诊断"
                    } else {
                        "候选已生成，可继续对比或细调"
                    }
                    .into();
                }
            }
            Err(e) => {
                self.group.state = if queue::active(h) {
                    "failed"
                } else {
                    "cancelled"
                }
                .into();
                self.group.message = e.clone();
                self.group.publish(dir)?;
                return Err(e);
            }
        }
        self.group.publish(dir)?;
        let g = &self.group;
        let best = g.top.first().and_then(|id| g.find(id).ok());
        Ok(
            json!({"completed":g.cards.len(),"elapsed_ms":g.elapsed_ms,"message":g.message,"top":g.top,
            "best":best.map(|c|json!({"id":c.id,"score":c.score,"passed":c.passed,"all_met":c.stats["all_met"],"verified":c.verified,"project":format!("{}.json",c.id)})),
            "trend":g.trend,"budget_reached":g.message=="已达到时间预算","sheet":"sheet.png"}),
        )
    }

    fn explore(&mut self, h: &Host, dir: &Path, start: Instant) -> Res<()> {
        let mut seen = BTreeSet::new();
        let mut best: f64 = 0.;
        let mut seed_index = 0usize;
        for round in 0..self.rounds {
            let previous = self.group.top.clone();
            for slot in 0..self.count {
                if !queue::active(h) {
                    return Err("已取消，已完成的候选仍可打开".into());
                }
                if self.over_budget(start) {
                    self.group.message = "已达到时间预算".into();
                    return Ok(());
                }
                let original = round == 0 && slot == 0;
                let (p, values, parent) = if original {
                    (self.base.clone(), self.space.baseline(), None)
                } else {
                    let options = if round == 0 {
                        &self.group.top
                    } else {
                        &previous
                    };
                    let parent = self.group.find(
                        &options[if slot < 2 {
                            0
                        } else {
                            slot % options.len().min(3)
                        }],
                    )?;
                    let mut picked = None;
                    for attempt in 0..16 {
                        seed_index += 1;
                        let index = if attempt == 0 {
                            slot
                        } else {
                            self.count + slot + attempt
                        };
                        let Ok((mut q, values)) = self
                            .space
                            .propose(&self.base, parent, round, index, seed_index)
                        else {
                            continue;
                        };
                        // If a variation changes a trigger source, re-evaluate its
                        // dependents. Never overwrite tracks the artist adjusted.
                        if let Some(mut events) = q.stack.events.as_deref().cloned() {
                            let id =
                                self.group.brief["visual"]["layer"].as_u64().unwrap_or(0) as u32;
                            if events.generated.iter().any(|g| g.source == Some(id))
                                && events.modified(&q).is_empty()
                                && events
                                    .bake(&mut q, false, false, &mut || queue::active(h))
                                    .is_err()
                            {
                                continue;
                            }
                        }
                        let mark = storage::fingerprint(&q)?;
                        if !seen.contains(&mark) {
                            picked = Some((q, values));
                            break;
                        }
                    }
                    let Some((q, values)) = picked else { continue };
                    (q, values, Some(parent.id.clone()))
                };
                let revision = storage::fingerprint(&p)?;
                seen.insert(revision.clone());
                let label = if original {
                    "原始对照".into()
                } else if round == 0 {
                    format!("初选 {slot:02}")
                } else {
                    format!("细调 {round} · {:02}", slot + 1)
                };
                let candidate = Attempt {
                    p,
                    revision,
                    label,
                    parent,
                    round,
                    values,
                    verified: !self.draft,
                };
                self.evaluate(h, dir, start, candidate)?;
            }
            best = self
                .group
                .cards
                .iter()
                .filter(|c| c.passed)
                .map(|c| c.score)
                .fold(best, f64::max);
            self.group.trend.push(best);
            self.group.publish(dir)?;
            if self.group.brief["visual"]["stop_score"]
                .as_f64()
                .is_some_and(|s| best >= s)
                && self
                    .group
                    .cards
                    .iter()
                    .any(|c| c.passed && c.stats["all_met"] == true)
            {
                break;
            }
        }
        if self.group.cards.len() == 1 && self.count > 1 {
            return Err("No distinct valid variants. Check the selected parameters, their bounds and any locks.".into());
        }
        for id in self.group.top.clone().iter().take(self.verify) {
            if self.over_budget(start) {
                self.group.message = "已达到时间预算".into();
                break;
            }
            let c = self.group.find(id)?;
            let attempt = Attempt {
                p: c.project(dir)?,
                revision: c.revision.clone(),
                label: format!("正式精度 · {}", c.id),
                parent: Some(c.id.clone()),
                round: self.rounds,
                values: c.changes.clone(),
                verified: true,
            };
            self.evaluate(h, dir, start, attempt)?;
        }
        Ok(())
    }
    fn over_budget(&self, start: Instant) -> bool {
        self.budget > 0.
            && !self.group.cards.is_empty()
            && start.elapsed().as_secs_f64() >= self.budget
    }

    fn evaluate(&mut self, h: &Host, dir: &Path, start: Instant, c: Attempt) -> Res<()> {
        let g = &mut self.group;
        let i = g.cards.len();
        let id = format!("v{:03}", i + 1);
        g.message = format!("正在渲染  {id}  ·  {}", c.label);
        queue::update(h, |j| {
            j["round"] = json!(c.round);
            j["current"] = json!(id);
            j["label"] = json!(c.label)
        });
        let mut preview = if let Some(id) = self.isolate {
            c.p.solo_export(id)?
        } else {
            c.p.clone()
        };
        if !c.verified {
            preview.grid = 128
        }
        let mut slot = h.0.gpu.request()?;
        let gpu = graphics::gpu(&h.0.gpu, &mut slot, &preview)?;
        let mut last = None;
        let progress = |at: usize, len: usize| {
            if last != Some(at) {
                last = Some(at);
                queue::update(h, |j| {
                    j["progress"] = json!((i as f64 + at as f64 / len as f64) / g.planned as f64);
                    j["frame"] = json!(at)
                });
            }
            queue::active(h)
        };
        let (frames, mut report) =
            if self.continuous || c.verified && c.parent.is_some() && self.draft {
                vision::score_continuous(gpu, &preview, &g.frames, g.width, self.looping, progress)?
            } else {
                let frames = motion::frames(gpu, &preview, &g.frames, g.width, progress)?;
                let report = vision::assess(&frames, self.looping)?;
                (frames, report)
            };
        drop(slot);
        let mut grade = self
            .objective
            .grade(&report, &c.values, self.space.within(&c.values));
        visual::inspect(&g.brief["visual"], &frames, &mut grade, &mut report)?;
        let poster = int(&g.brief, "poster", poster_frame(&report, g.frames[0]));
        let hero = &frames
            .iter()
            .find(|s| s.0 == poster)
            .unwrap_or(&frames[0])
            .1;
        let mut stats = grade.stats;
        stats["diagnosed_frames"] = report["samples"].clone();
        stats["contiguous"] = report["contiguous"].clone();
        stats["signature"] = signature(hero);
        let card = Card {
            id: id.clone(),
            label: c.label,
            round: c.round,
            parent: c.parent,
            grid: preview.grid,
            revision: c.revision,
            poster,
            score: grade.score,
            passed: grade.passed,
            verified: c.verified,
            notes: grade.notes,
            stats,
            changes: c.values,
        };
        report["target_errors"] = json!(grade.errors);
        let anim = motion::animation(&frames, g.last, g.fps, true, None)?;
        let still = graphics::png(hero.clone())?.unwrap();
        storage::new_json(&dir.join(format!("{id}.json")), &c.p)?;
        storage::new_json(&dir.join(format!("{id}.report.json")), &report)?;
        for (name, data) in [("png", still), ("anim.png", anim)] {
            storage::write_file(&dir.join(format!("{id}.{name}")), |f| {
                f.write_all(&data).map_err(err)
            })?;
        }
        g.cards.push(card);
        order(g, self.keep);
        g.elapsed_ms = start.elapsed().as_millis() as u64;
        g.publish(dir)?;
        queue::update(h, |j| {
            j["completed"] = json!(g.cards.len());
            j["top"] = json!(g.top);
            j["elapsed_ms"] = json!(g.elapsed_ms)
        });
        Ok(())
    }
}

struct Attempt {
    p: Project,
    revision: String,
    label: String,
    parent: Option<String>,
    round: usize,
    values: Value,
    verified: bool,
}

// Coarse premultiplied appearance reduces the chance that the shortlist
// consists of visually identical projects with different input parameters.
fn poster_frame(report: &Value, first: usize) -> usize {
    let Some(frames) = report["frames"].as_array() else {
        return first;
    };
    let value = |v: &Value| {
        let n = |k: &str| v[k].as_f64().unwrap_or(0.);
        let exposure = (1. - n("overexposed") * 0.75).max(0.25);
        let visibility =
            n("coverage").sqrt() * (0.16 + n("brightness") + 0.55 * n("fire") + n("contrast"));
        exposure * visibility * if v["clipped"] == true { 0.67 } else { 1. }
    };
    frames
        .iter()
        .max_by(|x, y| value(x).total_cmp(&value(y)))
        .map(|f| int(f, "frame", first))
        .unwrap_or(first)
}

fn signature(im: &RgbaImage) -> Value {
    let mut sample = im.clone();
    motion::matte(&mut sample, [0, 0, 0]);
    let small = imageops::resize(&sample, 6, 6, imageops::FilterType::Triangle);
    json!(
        small
            .pixels()
            .flat_map(|p| p.0.into_iter().take(3))
            .collect::<Vec<_>>()
    )
}
fn distance(a: &Card, b: &Card) -> f64 {
    let pixels = |c: &Card| c.stats["signature"].as_array().cloned().unwrap_or_default();
    let first = pixels(a);
    let second = pixels(b);
    let den = first.len().max(1) as f64;
    let rgb = first
        .iter()
        .zip(second.iter())
        .map(|(x, y)| (x.as_f64().unwrap_or(0.) - y.as_f64().unwrap_or(0.)).abs())
        .sum::<f64>()
        / den;
    let motion = [
        "coverage",
        "tail_ratio",
        "brightness",
        "motion",
        "contrast",
        "fire",
        "smoke",
    ]
    .into_iter()
    .map(|k| (a.stats[k].as_f64().unwrap_or(0.) - b.stats[k].as_f64().unwrap_or(0.)).abs())
    .sum::<f64>();
    (rgb / 14. + motion * 0.35).min(1.)
}
fn order(g: &mut Gallery, keep: usize) {
    let mut entries = g.cards.iter().collect::<Vec<_>>();
    // A final-grid check supersedes its own low-grid probe, even on failure.
    let verified = g
        .cards
        .iter()
        .filter(|c| c.verified)
        .map(|c| &c.revision)
        .collect::<BTreeSet<_>>();
    let live = |c: &Card| c.verified || !verified.contains(&c.revision);
    entries.sort_by(|a, b| {
        live(b)
            .cmp(&live(a))
            .then(b.passed.cmp(&a.passed))
            .then(b.verified.cmp(&a.verified))
            .then_with(|| b.score.total_cmp(&a.score))
    });
    g.ranking = entries.iter().map(|c| c.id.clone()).collect();
    let any = entries.iter().any(|c| c.passed && live(c));
    let mut selected = Vec::<&Card>::new();
    entries.retain(|c| live(c) && (c.passed || !any));
    while !entries.is_empty() && selected.len() < keep {
        let priority = |c: &Card| {
            let distinct = selected
                .iter()
                .map(|other| distance(c, other))
                .fold(1., f64::min);
            c.score + 7. * distinct + if c.verified { 120. } else { 0. }
        };
        let mut best = 0;
        for i in 1..entries.len() {
            if priority(entries[i]) > priority(entries[best]) {
                best = i
            }
        }
        selected.push(entries.remove(best));
    }
    g.top = selected.into_iter().map(|c| c.id.clone()).collect();
}
