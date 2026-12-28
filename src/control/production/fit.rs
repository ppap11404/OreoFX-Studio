// SPDX-License-Identifier: GPL-3.0-only
//! Closed-loop goal fitting. Score every trial with the same raster settings.
//! A rejected trial never changes the live project or the user's undo history.
use super::*;
use phase::Scan;
use serde::{Deserialize, Serialize};
#[derive(Default, Deserialize, Serialize, Clone, Debug)]
#[serde(default, deny_unknown_fields)]
struct Goals {
    width_cells: Option<f32>,
    height_cells: Option<f32>,
    width_px: Option<f32>,
    height_px: Option<f32>,
    center: Option<[f32; 2]>,
    mass_peak: Option<usize>,
    apex: Option<usize>,
    impact: Option<usize>,
    fade: Option<usize>,
    opacity: Option<f32>,
    brightness: Option<f32>,
    contrast: Option<f32>,
}
impl Goals {
    fn parse(a: &Value, p: &Project) -> Res<Self> {
        let v = &a["targets"];
        let g: Self = read(v)?;
        let in_range = |v: Option<f32>, l: f32, r: f32| v.is_none_or(|k| (l..=r).contains(&k));
        if v.as_object().is_none_or(|m| m.values().all(Value::is_null))
            || g.width_cells.is_some() && g.width_px.is_some()
            || g.height_cells.is_some() && g.height_px.is_some()
            || !in_range(g.width_cells, 0.01, 128.)
            || !in_range(g.height_cells, 0.01, 256.)
            || !in_range(g.width_px, 1., 8192.)
            || !in_range(g.height_px, 1., 8192.)
            || !in_range(g.opacity, 0.01, 1.)
            || !in_range(g.brightness, 0.01, 1.)
            || !in_range(g.contrast, 0.01, 0.5)
            || g.center
                .is_some_and(|k| k.iter().any(|x| !(0.0..=1.).contains(x)))
            || [g.mass_peak, g.apex, g.impact, g.fade]
                .into_iter()
                .flatten()
                .any(|i| i < p.first || i > p.last)
        {
            return Err("目标无效，请选用正的尺寸、有效帧号及 0..1 的亮度和透明度".into());
        }
        if let (Some(a), Some(b)) = (g.apex, g.impact)
            && a >= b
        {
            return Err("主回落时刻应在最高点之后".into());
        }
        Ok(g)
    }
    fn width(&self) -> Option<f32> {
        self.width_px.or(self.width_cells.map(|x| x * 60.))
    }
    fn height(&self) -> Option<f32> {
        self.height_px.or(self.height_cells.map(|x| x * 30.))
    }
    fn physics(&self) -> bool {
        self.impact.is_some() || self.apex.is_some()
    }
}
#[derive(Clone, Default, Debug, Serialize)]
struct Events {
    apex: Option<usize>,
    impact: Option<usize>,
    apex_source: Option<usize>,
    impact_source: Option<usize>,
}
fn physics(p: &Project, id: u32, h: &Host) -> Res<Events> {
    let l = p.stack.layer(id).ok_or("最高点和回落时间需要液体层")?;
    let crate::layers::Content::Liquid(e) = &l.content else {
        return Err("请选择液体层".into());
    };
    let s = &l.strip;
    if s.repeat || s.reverse {
        return Err("物理时机反求需要正向且不循环的液体层".into());
    }
    let n = p.layer_source_length(id).min(1024);
    let frames = (0..n).step_by(n.div_ceil(256).max(1)).collect::<Vec<_>>();
    let diag = crate::liquid::diagnose(e, p, s, &frames, || !h.0.closed.load(Relaxed))?;
    let rows = diag.as_array().unwrap();
    let mut max_y = 0.;
    let mut top = None;
    for r in rows {
        let y = r["height"].as_f64().unwrap_or(0.);
        if y > max_y {
            max_y = y;
            top = r["frame"].as_u64().map(|x| x as usize)
        }
    }
    let mut prev = 0;
    let mut peak = 0;
    let mut impact = None;
    for r in rows {
        let c = int(r, "water_contacts", 0);
        let gain = c.saturating_sub(prev);
        let i = int(r, "frame", 0);
        if gain > peak && i > top.unwrap_or(0) {
            impact = Some(i);
            peak = gain
        }
        prev = c;
    }
    let times = s.source_times(s.last(p.frames) + 1, p.layer_source_length(id));
    let clock =
        |f: Option<usize>| f.and_then(|i: usize| (s.start..times.len()).find(|&t| times[t] >= i));
    Ok(Events {
        apex: clock(top),
        impact: clock(impact),
        apex_source: top,
        impact_source: impact,
    })
}
fn retime(p: &mut Project, id: u32, g: &Goals, events: &Events, scan: &Scan) -> Res<()> {
    use crate::animation::{Ease, Track};
    let Some(l) = p.stack.layer_mut(id) else {
        return Ok(());
    };
    let s = &mut l.strip;
    if s.locked {
        return Ok(());
    }
    let mut anchors = vec![(0usize, 0usize)];
    for (dest, source) in [
        (g.apex, events.apex_source),
        (g.impact, events.impact_source),
    ] {
        if let Some(t) = dest {
            let k = source.ok_or("液体没有测到目标事件，尝试延长源帧数")?;
            if t <= s.start || t > s.last(p.frames) || k <= s.trim {
                return Err("目标时刻不在图层的活动区间".into());
            }
            anchors.push((t - s.start, k - s.trim))
        }
    }
    if anchors.len() == 1 {
        if let Some(t) = g.mass_peak
            && t > s.start
            && scan.alpha().frame > s.start
        {
            s.speed = (s.speed * (scan.alpha().frame - s.start) as f32 / (t - s.start) as f32)
                .clamp(0.05, 10.);
        }
        return Ok(());
    }
    if anchors.last().unwrap().0 < s.length(p.frames) - 1 {
        let next = s
            .source_frames
            .unwrap_or(s.length(p.frames))
            .saturating_sub(s.trim + 1);
        if next > anchors.last().unwrap().1 {
            anchors.push((s.length(p.frames) - 1, next))
        }
    }
    let mut track = Track::default();
    let mut accumulated = 0usize;
    for pair in anchors.windows(2) {
        let ((t, a), (u, b)) = (pair[0], pair[1]);
        if t >= u || b <= a {
            return Err("目标帧顺序冲突".into());
        }
        // source_time rounds to the nearest frame. Hit the first sample in that
        // cell, even for very slow sections. Distribute the remaining centiframes.
        let length = u - t;
        let goal = b * 100 - 49 + (((b - a) * 50 / length).min(49));
        let ticks = goal.saturating_sub(accumulated);
        let speed = ticks / length;
        let rem = ticks % length;
        if speed + usize::from(rem > 0) > 1000 {
            return Err("目标时间需要超过 10 倍速".into());
        }
        track.set(t, speed as u16, Ease::Hold);
        if rem > 0 {
            track.set(u - rem, (speed + 1) as u16, Ease::Hold)
        }
        accumulated = goal;
    }
    s.speed = 1.;
    s.rate = track;
    Ok(())
}
struct Score {
    scan: Scan,
    physics: Events,
    loss: f32,
    values: Value,
}
fn assess(h: &Host, p: &Project, a: &Value, g: &Goals, id: u32) -> Res<Score> {
    let scan = phase::scan(h, p, a, false)?;
    let phys = if g.physics() {
        physics(p, id, h)?
    } else {
        Events::default()
    };
    let f = scan.alpha();
    let w = scan.peak(|r| r.width).width * scan.side as f32;
    let y = scan.peak(|r| r.height).height * scan.side as f32;
    let mut loss = 0.;
    let ratio = |t: f32, x: f32| ((x + 0.005) / (t + 0.005)).ln().abs().min(3.);
    if let Some(v) = g.width() {
        loss += ratio(v, w)
    }
    if let Some(v) = g.height() {
        loss += ratio(v, y)
    }
    if let Some([x, y]) = g.center {
        loss += 2. * ((x - f.center[0]).abs() + (y - f.center[1]).abs())
    }
    if let Some(v) = g.opacity {
        loss += ratio(v, f.opacity)
    }
    if let Some(v) = g.brightness {
        loss += ratio(v, f.luma)
    }
    if let Some(v) = g.contrast {
        loss += ratio(v, f.contrast)
    }
    let fade = scan
        .rows
        .iter()
        .rev()
        .find(|m| m.mass > f.mass * 0.01)
        .and_then(|m| scan.rows.iter().find(|n| n.frame > m.frame))
        .map(|v| v.frame);
    let frame_loss = |t: Option<usize>, v: Option<usize>| {
        t.map_or(0., |k| {
            v.map_or(1., |x| {
                3. * k.abs_diff(x) as f32 / (p.last - p.first + 1) as f32
            })
        })
    };
    loss += frame_loss(g.mass_peak, Some(f.frame))
        + frame_loss(g.apex, phys.apex)
        + frame_loss(g.impact, phys.impact)
        + frame_loss(g.fade, fade);
    loss += scan.peak(|r| r.edge).edge * 2.;
    if f.mass < 1e-6 {
        loss += 10.
    }
    let values = json!({"width_px":w,"height_px":y,"width_cells":w/60.,"height_cells":y/30.,"center":f.center,
   "mass_peak":f.frame,"apex":phys.apex,"impact":phys.impact,"fade":fade,"opacity":f.opacity,"brightness":f.luma,"contrast":f.contrast});
    Ok(Score {
        scan,
        physics: phys,
        loss,
        values,
    })
}
fn proposal(p: &Project, s: &Score, g: &Goals, id: u32, iteration: usize) -> Res<Project> {
    let mut q = p.clone();
    let f = s.scan.alpha();
    let alpha = if iteration == 0 { 1. } else { 0.74 };
    let width = s.values["width_px"].as_f64().unwrap().max(1.) as f32;
    let height = s.values["height_px"].as_f64().unwrap().max(1.) as f32;
    let rx = g.width().map(|v| v / width);
    let ry = g.height().map(|v| v / height);
    let scale = match (rx, ry) {
        (Some(x), Some(y)) => (x * y).sqrt(),
        (Some(x), None) | (None, Some(x)) => x,
        _ => 1.,
    }
    .clamp(0.32, 2.8)
    .powf(alpha);
    q.zoom = (p.zoom * scale).clamp(0.1, 10.);
    if p.exchange.is_none() {
        if let (Some(x), Some(y)) = (rx, ry)
            && iteration > 0
        {
            if let Some(l) = q.stack.layer_mut(id)
                && !l.strip.locked
                && let crate::layers::Content::Liquid(e) = &mut l.content
            {
                e.spread = (e.spread * (x / y).clamp(0.5, 2.).powf(0.37)).clamp(0.03, 3.);
                e.speed = (e.speed * (y / x).clamp(0.5, 2.).powf(0.12)).clamp(0.05, 3.);
            } else if !q.stack.base.locked && q.solver() {
                q.lift = (q.lift * (y / x).clamp(0.4, 2.5).powf(0.4)).clamp(0.02, 4.);
            }
        }
        if iteration == 0 && id > 0 {
            retime(&mut q, id, g, &s.physics, &s.scan)?;
        }
        if let Some(t) = g.mass_peak
            && id == 0
            && t > p.first
            && f.frame > p.first
            && !q.stack.base.locked
        {
            let from = (f.frame - p.first) as f32;
            let dest = (t - p.first) as f32;
            q.stack.base.speed = (q.stack.base.speed * (from / dest).powf(alpha)).clamp(0.01, 10.);
        }
    }
    if let Some([x, y]) = g.center {
        q.pan = (p.pan + 2. * (x - f.center[0]) * alpha
            - (2. * f.center[0] - 1. - p.pan) * (scale - 1.))
            .clamp(-2.5, 2.5);
        q.offset = (p.offset + 2. * (y - f.center[1]) * alpha
            - (2. * f.center[1] - 1. - p.offset) * (scale - 1.))
            .clamp(-2.5, 2.5)
    }
    if let Some(v) = g.brightness {
        q.finish.exposure =
            (q.finish.exposure + alpha * (v / f.luma.max(0.01)).log2()).clamp(-3.5, 3.5)
    }
    if let Some(v) = g.opacity {
        q.finish.opacity =
            (q.finish.opacity * (v / f.opacity.max(0.01)).powf(alpha)).clamp(0.02, 3.)
    }
    if let Some(v) = g.contrast {
        q.finish.contrast =
            (q.finish.contrast * (v / f.contrast.max(0.015)).powf(alpha * 0.8)).clamp(0.05, 3.)
    }
    if let Some(t) = g.fade {
        q.finish.vanish = Some(t);
        q.finish.fade_out = if p.finish.vanish == Some(t)
            && s.values["fade"].as_u64().is_some_and(|f| f < t as u64)
        {
            (p.finish.fade_out / 2).max(1)
        } else if p.finish.vanish == Some(t) {
            p.finish.fade_out
        } else {
            ((t - p.first) / 6).max(2)
        };
    }
    Ok(q)
}
pub(super) fn target(h: &Host, a: &Value, p: &mut Project) -> Res<Response> {
    let goal = Goals::parse(a, p)?;
    let id = field(a, "liquid_layer", direction::liquid_layer(p).unwrap_or(0))?;
    let rounds = int(a, "iterations", 4);
    if !(1..=12).contains(&rounds) {
        return Err("iterations 1..12".into());
    }
    if goal.physics() && p.exchange.is_some() {
        return Err("先清除流体耦合烘焙，调整物理时机后再重新烘焙".into());
    }
    let mut settings = a.clone();
    if goal.fade.is_some() || goal.mass_peak.is_some() {
        if a["samples"].is_null() {
            settings["samples"] = json!((p.last - p.first + 1).min(128))
        }
    }
    let mut score = assess(h, p, &settings, &goal, id)?;
    if score.scan.alpha().mass < 1e-6 {
        return Err("当前工程没有可测量的内容".into());
    }
    let mut best = p.clone();
    let starting = score.loss;
    let initial = score.values.clone();
    let mut trials = vec![];
    for i in 0..rounds {
        if score.loss <= 0.009 {
            break;
        }
        let q = proposal(&best, &score, &goal, id, i)?;
        if q == best {
            break;
        }
        if let Err(why) = protect(p, &q, a) {
            trials.push(json!({"trial":i+1,"rejected":why}));
            break;
        }
        let next = assess(h, &q, &settings, &goal, id)?;
        let improve = next.loss + 0.0001 < score.loss;
        trials.push(json!({"trial":i+1,"accepted":improve,"loss":next.loss,"metrics":next.values}));
        if improve {
            score = next;
            best = q
        } else if i >= 1 {
            break;
        }
    }
    let diff = history::difference(p, &best, 0, 32)?;
    *p = best;
    reply(
        json!({"method":"measure / physical timing / render / accept if improved","goals":a["targets"],"initial":initial,"before_loss":starting,"after_loss":score.loss,
 "accepted":score.loss<starting,"dry_run":a["dry_run"]==true,"final":score.values,"trials":trials,"diff":diff,
 "grid":score.scan.grid,"samples":score.scan.rows.len(),"game_px":score.scan.side,"impact_definition":"largest water-contact increment after the highest sampled drop"}),
    )
}

#[derive(Clone, Copy, Default, Serialize)]
struct Defect {
    crop: f32,
    highlights: f32,
    legibility: f32,
    tail: f32,
    dropout: f32,
    score: f32,
}
fn evaluate(s: &Scan, fade: bool) -> Defect {
    let peak = s.alpha();
    let mut d = Defect::default();
    let max = s.peak(|r| r.edge).edge;
    let cut = s.rows.iter().filter(|r| r.edge > 0.001).count();
    let mean = s.rows.iter().map(|r| r.edge).sum::<f32>() / s.rows.len() as f32;
    d.crop = (max * 15.).min(1.) + cut as f32 / s.rows.len() as f32 + max * 0.20 + mean * 2.5;
    d.highlights = (peak.white - 0.15).max(0.) + 0.3 * (peak.luma - 0.9).max(0.);
    d.legibility = (0.44 - peak.opacity).max(0.)
        + (0.18 - peak.luma).max(0.)
        + (0.064 - peak.contrast).max(0.);
    d.tail = if fade { (s.tail() - 0.016).max(0.) } else { 0. };
    d.dropout = (s.pop().0 - 0.11).max(0.);
    d.score = d.crop * 2.7 + d.highlights + d.legibility + d.tail + d.dropout * 0.74;
    d
}
pub(super) fn repair(h: &Host, a: &Value, p: &mut Project) -> Res<Response> {
    let allowed: Vec<String> = field(a, "issues", vec![])?;
    let limit = int(a, "iterations", 6);
    if !(1..=12).contains(&limit)
        || allowed.iter().any(|key| {
            !["crop", "highlights", "legibility", "tail", "dropout"].contains(&key.as_str())
        })
    {
        return Err("请选择 1..12 轮和有效的待修复项目".into());
    }
    let mut opts = a.clone();
    if a["samples"].is_null() {
        opts["samples"] = json!((p.last - p.first + 1).min(96))
    }
    let fade = field(
        a,
        "expect_fade",
        !p.stack.apng_loop && p.stage.as_ref().is_none_or(|s| !s.visual()),
    )?;
    let mut scan = phase::scan(h, p, &opts, false)?;
    let mut metric = evaluate(&scan, fade);
    if scan.alpha().mass < 1e-6 {
        return Err("无可见内容，无法自动修复".into());
    }
    let initial = metric;
    let mut best = p.clone();
    let mut trials = vec![];
    let mut blocked = std::collections::BTreeSet::new();
    let mut actions = vec![];
    for _ in 0..limit {
        let mut order = [
            ("crop", 2.7 * metric.crop),
            ("highlights", metric.highlights),
            ("legibility", metric.legibility),
            ("tail", metric.tail),
            ("dropout", metric.dropout),
        ];
        order.sort_by(|a, b| b.1.total_cmp(&a.1));
        let Some((key, _)) = order.into_iter().find(|(key, w)| {
            *w > 0.0001
                && !blocked.contains(key)
                && (allowed.is_empty() || allowed.iter().any(|s| s == key))
        }) else {
            break;
        };
        let mut q = best.clone();
        match key {
            "crop" => {
                q.zoom = (q.zoom * if metric.crop > 1.2 { 0.76 } else { 0.90 }).max(0.1);
            }
            "highlights" => {
                q.finish.shoulder = (q.finish.shoulder + 0.21).min(1.);
                q.finish.exposure = (q.finish.exposure - 0.09).max(-4.);
            }
            "legibility" => {
                let m = scan.alpha();
                if m.opacity < 0.44 {
                    q.finish.opacity = (q.finish.opacity * 1.24).min(3.);
                }
                if m.luma < 0.18 {
                    q.finish.exposure = (q.finish.exposure + 0.33).min(4.)
                }
                if m.contrast < 0.064 {
                    q.finish.contrast = (q.finish.contrast * 1.11).min(3.)
                }
            }
            "tail" => q.finish.fade_out = ((p.last - p.first + 1) / 6).clamp(2, 48),
            "dropout" => q.finish.temporal = (q.finish.temporal + 0.4).min(1.),
            _ => unreachable!(),
        }
        if a.get("preserve").is_some() {
            if p.stack.hold.is_some() {
                return Err("已有保护区，请先用 effect_revision 编辑保护范围".into());
            }
            let regions = read(&a["preserve"])?;
            q.stack.hold = Some(crate::preserve::Hold {
                baseline: Arc::new(p.clone()),
                regions,
            });
        }
        if let Err(e) = protect(p, &q, a) {
            trials.push(json!({"action":key,"blocked":e}));
            blocked.insert(key);
            continue;
        }
        let s = phase::scan(h, &q, &opts, false)?;
        let defect = evaluate(&s, fade);
        let mass_guard = s.alpha().mass > scan.alpha().mass * 0.44;
        let crop_guard = defect.crop <= metric.crop + 0.003;
        let improve = defect.score + 0.0001 < metric.score && mass_guard && crop_guard;
        trials.push(json!({"action":key,"accepted":improve,"score":defect.score,"mass_guard":mass_guard,"crop_guard":crop_guard}));
        if improve {
            best = q;
            metric = defect;
            scan = s;
            actions.push(key)
        } else {
            blocked.insert(key);
        }
    }
    let diff = history::difference(p, &best, 0, 24)?;
    *p = best;
    reply(
        json!({"before":initial,"after":metric,"accepted":!actions.is_empty(),"actions":actions,"dry_run":a["dry_run"]==true,
          "trials":trials,"diff":diff,"expect_fade":fade,"remaining":scan.report(false),"rollback":"undo"}),
    )
}
