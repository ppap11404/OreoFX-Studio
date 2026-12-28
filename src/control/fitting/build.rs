// SPDX-License-Identifier: GPL-3.0-only
//! Translate measurements into ordinary editable keys, strips and emitters.
use super::*;
use crate::animation::{Ease, Track};
use crate::layers::{Content, Pose, Strip};
use std::collections::BTreeMap;

pub(super) fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}
fn rgb(a: [u8; 3], b: [u8; 3], s: f32) -> [u8; 3] {
    std::array::from_fn(|j| mix(a[j] as f32, b[j] as f32, s).round() as u8)
}
pub(super) fn output(p: &Project, b: &Analysis, i: usize) -> usize {
    p.first + ((p.last - p.first) as f64 * b.src.relative(i)).round() as usize
}
pub(super) fn index(p: &Project, b: &Analysis, f: usize) -> usize {
    let span = p.last - p.first;
    let nearest = b.src.at((f - p.first) as f64 / span.max(1) as f64);
    // A two-frame render of a burst with transparent handles must not sample
    // only the two empty handles. Also save isolated one-frame flashes.
    if b.src.has.timing && span + 1 < b.src.len() && b.coverage.level[nearest] < 0.01 {
        let peak = b.coverage.peak;
        if output(p, b, peak) == f {
            return peak;
        }
        if let Some(burst) = b.bursts.iter().find(|v| output(p, b, v.peak) == f) {
            return burst.peak;
        }
    }
    nearest
}
pub(super) fn focus(p: &Project, b: &Analysis) -> usize {
    if b.src.len() == 1 {
        return p.first + (p.last - p.first) / 3;
    }
    if b.src.has.timing {
        let i = if b.fire.present {
            b.fire.peak
        } else if b.wave.present {
            b.wave.peak
        } else {
            b.coverage.peak
        };
        output(p, b, i)
    } else if let Some(i) = b.src.event("peak_coverage") {
        output(p, b, i)
    } else {
        p.first + (p.last - p.first) / 3
    }
}
pub(super) fn track(points: &[(usize, f32)], keys: usize, tolerance: f32) -> Track {
    let mut t = Track::default();
    for (f, v) in signals::reduce(points, keys, tolerance) {
        t.set(f, v.round().clamp(0., 1000.) as u16, Ease::Linear);
    }
    t
}

/// Mean conflicting observations of repeated/held frames. In adapt mode,
/// leave keys outside the material's current range in place.
fn envelope(
    p: &mut Project,
    b: &Analysis,
    cfg: &Settings,
    channel: usize,
    sample: impl Fn(usize) -> f32,
) {
    let mut values = BTreeMap::<usize, (f32, usize)>::new();
    let strip = &p.stack.base;
    for f in p.first..=p.last {
        let scene = p.source_head(f);
        if !strip.covers(scene, p.frames) {
            continue;
        }
        let t = strip.source_time(scene, p.frames);
        let pair = values.entry(t).or_default();
        pair.0 += sample(index(p, b, f));
        pair.1 += 1;
    }
    let original = &p.curves[channel];
    let points = values
        .iter()
        .map(|(&t, &(v, n))| {
            (
                t,
                mix(original.sample(t as f32), v / n as f32, cfg.strength),
            )
        })
        .collect::<Vec<_>>();
    let mut result = track(&points, cfg.keys, 2.);
    if !cfg.generate {
        for k in original
            .keys()
            .iter()
            .filter(|k| !values.contains_key(&k.frame))
        {
            result.insert_key(k.clone());
        }
    }
    p.curves[channel] = result;
}

/// The envelope acts on the strip, not its material, so timing-only matches
/// preserve flame and smoke colors and keep a user-designed shape intact.
fn opacity(p: &Project, s: &mut Strip, b: &Analysis, cfg: &Settings) {
    if !b.src.has.timing || b.src.len() < 2 {
        return;
    }
    let mut by_frame = BTreeMap::<usize, (f32, usize)>::new();
    for f in p.first..=p.last {
        let scene = p.source_head(f);
        if !s.covers(scene, p.frames) {
            continue;
        }
        let level = b.coverage.level[index(p, b, f)];
        let pair = by_frame.entry(s.local(scene)).or_default();
        let power = if cfg.generate { 0.23 } else { 0.46 };
        pair.0 += if level < 0.003 { 0. } else { level.powf(power) };
        pair.1 += 1;
    }
    let points = by_frame
        .iter()
        .map(|(&t, &(v, n))| (t, mix(1., v / n as f32, cfg.strength)))
        .collect::<Vec<_>>();
    let mut keys = s.keys.clone();
    for (t, k) in &mut keys {
        if let Some(&(v, n)) = by_frame.get(t) {
            k.opacity *= mix(1., v / n as f32, cfg.strength);
        }
    }
    for (at, level) in signals::reduce(&points, cfg.keys, 0.024) {
        let mut key = s.pose_at(at);
        key.opacity = (key.opacity * level).clamp(0., 1.);
        keys.insert(at, key);
    }
    s.keys = keys;
}

fn palette(p: &mut Project, b: &Analysis, cfg: &Settings) {
    let c = &b.palette;
    let s = cfg.strength;
    let shade = &mut p.shading;
    if let Some(sun) = b.light.sun(p.elevation) {
        let dif = (sun - shade.sun + 180.).rem_euclid(360.) - 180.;
        shade.sun = (shade.sun + s * dif).clamp(-900., 900.);
    }
    if p.orb.enabled {
        p.orb.rim = rgb(p.orb.rim, c.dark, s * 0.8);
        p.orb.tint = rgb(p.orb.tint, c.mean, s * 0.85);
        p.orb.hot = rgb(p.orb.hot, c.top, s * 0.85);
    }
    if p.electric.enabled {
        p.electric.color = rgb(p.electric.color, c.mean, s);
    }
    if shade.show_fire {
        // Bright pixels include the lit smoke around them. Estimate a richer
        // middle stop so the renderer does not add this light a second time.
        let mut flame = c.flame;
        if b.fire.present {
            let floor = flame[2].min(flame[1]);
            flame[2] = flame[2].saturating_sub((floor as f32 * 0.69) as u8);
            flame[1] = flame[1].saturating_sub((floor as f32 * 0.36) as u8);
            flame[0] = flame[0].saturating_add((floor as f32 * 0.47) as u8);
        }
        p.flame = rgb(p.flame, flame, s * 0.88);
        shade.ember = rgb(shade.ember, c.dark, s * 0.26);
        shade.core = rgb(shade.core, c.top, s * 0.95);
    }
    if shade.show_smoke {
        p.ash = rgb(p.ash, c.smoke, s * 0.95);
    }
}

fn pulses(p: &mut Project, b: &Analysis, cfg: &Settings) {
    if !cfg.generate && !b.src.has.events {
        return;
    }
    if cfg.generate {
        p.fx.enabled = [false; 2];
    }
    if b.bursts.len() < 2 || !p.solver() {
        return;
    }
    let mut peaks = vec![];
    for burst in b.bursts.iter().skip(1) {
        let scene = p.source_head(output(p, b, burst.onset));
        if !p.stack.base.covers(scene, p.frames) {
            continue;
        }
        let at = p.stack.base.source_time(scene, p.frames);
        if at >= 3 && at < p.frames - 1 {
            peaks.push((at, burst.strength));
        }
    }
    peaks.sort_by_key(|v| v.0);
    peaks.dedup_by_key(|v| v.0);
    for (k, (at, gain)) in peaks.into_iter().take(2).enumerate() {
        let delay = at.clamp(if k == 0 { 3 } else { p.fx.delay[0] + 1 }, p.frames - 3 + k);
        p.fx.enabled[k] = true;
        p.fx.delay[k] = delay;
        p.fx.gain[k] = mix(
            p.fx.gain[k],
            (0.26 + gain * 0.91).clamp(0.15, 1.3),
            cfg.strength,
        );
        p.fx.scale[k] = mix(p.fx.scale[k], 0.46 + 0.39 * gain, cfg.strength);
    }
    p.fx.delay[1] = p.fx.delay[1].max(p.fx.delay[0] + 1);
}

fn body(p: &mut Project, b: &Analysis, cfg: &Settings) {
    let has = b.src.has;
    let s = cfg.strength;
    let orb = p.orb.enabled;
    if has.colors {
        palette(p, b, cfg);
    }
    if has.shape && orb {
        p.orb.density = mix(p.orb.density, (0.84 + b.branches.max * 0.055).min(1.6), s);
        p.orb.breakup = mix(p.orb.breakup, (0.73 + b.particles.max * 0.02).min(1.55), s);
    }
    if has.material && p.solver() && !p.electric.enabled {
        if p.shading.show_fire && b.fire.present {
            p.fire = mix(p.fire, (0.71 + 0.76 * b.fire.max).min(1.6), s);
            if cfg.generate {
                p.shading.glow = mix(p.shading.glow, 0.86 + 0.52 * b.fire.max, s);
                p.shading.breakup = mix(p.shading.breakup, 1.1 + 0.34 * b.fire.max, s);
            }
        }
        if p.shading.show_smoke && b.smoke.present {
            p.smoke = mix(p.smoke, (0.56 + 0.93 * b.smoke.max).min(1.8), s);
        }
    }
    if has.motion && p.solver() {
        let dx = b.flow[0] * 2. / b.src.side();
        let dy = b.flow[1] * 2. / b.src.side();
        if dx.abs() > 0.0002 {
            p.wind = mix(p.wind, (dx * 27.).clamp(-1.3, 1.3), s);
        }
        if dy.abs() > 0.0002 {
            p.lift = mix(p.lift, (0.79 - dy * 35.).clamp(0.22, 2.1), s);
        }
    }
    if has.shape && p.solver() {
        // A late lobe in thick smoke should not stretch a thin flame all
        // the way to its silhouette. Explicit jets carry the longer tips.
        let branched = b.smoke.present && b.fire.present;
        let spike = if branched {
            0.12 + 0.052 * b.branches.max
        } else {
            0.18 + 0.095 * b.branches.max
        };
        p.spikes = mix(p.spikes, spike.min(1.35), s);
        p.variation = mix(p.variation, (0.78 + 0.069 * b.branches.max).min(1.7), s);
        p.fx.fan = mix(p.fx.fan, (0.7 + 0.045 * b.branches.max).min(1.32), s);
        if branched && cfg.generate {
            p.curl = mix(p.curl, 1.32, s);
            p.fluid.eddy = mix(p.fluid.eddy, 0.47, s);
            p.shading.billows = mix(p.shading.billows, 1.22, s);
            p.fluid.micro = mix(p.fluid.micro, 1.24, s);
        }
    }
    pulses(p, b, cfg);
    if has.timing && b.src.len() > 1 {
        if p.shading.show_fire && b.fire.present {
            envelope(p, b, cfg, 0, |i| 130. * b.fire.level[i].powf(0.64));
            envelope(p, b, cfg, 2, |i| 32. + 97. * b.fire.level[i]);
        }
        if p.shading.show_smoke && b.smoke.present && !p.electric.enabled {
            envelope(p, b, cfg, 1, |i| 112. * b.smoke.level[i].sqrt());
        }
        if orb {
            envelope(p, b, cfg, 69, |i| 111. * b.coverage.level[i].powf(0.35));
        }
        if p.electric.enabled && cfg.generate {
            envelope(p, b, cfg, 42, |i| 110. * b.coverage.level[i].powf(0.42));
            envelope(p, b, cfg, 46, |i| 38. + 65. * b.coverage.level[i].sqrt());
            envelope(p, b, cfg, 48, |i| 51. + 52. * b.coverage.level[i].sqrt());
        }
        if b.branches.present && p.solver() {
            envelope(p, b, cfg, 18, |i| 52. + 76. * b.branches.level[i]);
        }
    }
}

fn wave_shape(project: &mut Project, b: &Analysis, cfg: &Settings, span: usize, trim: usize) {
    let standalone = cfg.family == "wave";
    project.shading.show_smoke = false;
    project.shading.show_fire = false;
    project.shading.show_sparks = false;
    project.fx.enabled = [false; 2];
    project.fx.wave = true;
    project.fx.vapor = standalone;
    project.fx.duration = (span + trim + usize::from(standalone)).clamp(2, 180) as u16;
    project.fx.intensity = if standalone { 0.78 } else { 0.67 };
    project.fx.radius = 0.76;
    project.fx.width = if b.wave.present {
        let thickness = b.src.rows[b.wave.peak].spatial.thickness;
        if thickness > 0. {
            (0.14 + thickness * 0.75).clamp(0.31, 1.4)
        } else {
            0.7
        }
    } else {
        1.1
    };
    if !standalone {
        project.fx.width = 1.67;
    }
    project.fx.vapor_lift = if b.src.has.bounds {
        (b.aspect * 0.83).clamp(0.3, 1.15)
    } else {
        0.68
    };
    if let Some(sun) = b.light.sun(project.elevation) {
        project.shading.sun = sun;
    }
    project.curves = crate::animation::tracks();
    let last = span.clamp(2, 180) - 1;
    let points = (0..=last)
        .map(|i| {
            let value = if standalone && b.src.has.timing {
                let at = b.src.at(i as f64 / last as f64);
                25. + 82. * b.coverage.level[at].sqrt()
            } else if b.wave.present && b.src.has.timing {
                let at = b.wave.first + i * (b.wave.last - b.wave.first) / last;
                78. + 45. * b.wave.level[at]
            } else {
                100.
            };
            (i + trim, value)
        })
        .collect::<Vec<_>>();
    project.curves[5] = track(&points, cfg.keys, 3.);
    if standalone && b.src.has.timing && b.src.has.bounds && b.bounds[0] > 0. {
        let mut radius = Vec::new();
        let mut lift = Vec::new();
        for i in 0..=last {
            let u = i as f64 / last as f64;
            let row = &b.src.rows[b.src.at(u)];
            let phase = ((i + trim) as f32 / project.fx.duration as f32).min(1.);
            let expansion = 0.13 + 0.87 * (1. - (1. - phase).powf(3.35));
            if row.bounds.is_some() {
                let scale = (row.extent()[0] / b.bounds[0] / expansion).clamp(0.18, 1.45);
                radius.push((i + trim, scale * 100.));
            }
            lift.push((i + trim, 18. + 92. * (u as f32).sqrt()));
        }
        project.curves[6] = track(&radius, cfg.keys, 2.);
        project.curves[61] = track(&lift, cfg.keys, 2.);
    }
}
fn timed_range(p: &Project, b: &Analysis, signal: &signals::Signal) -> (usize, usize) {
    if b.src.has.timing && signal.present && b.src.len() > 1 {
        let first = output(p, b, signal.first).saturating_sub(1);
        let last = (output(p, b, signal.last) + 1).min(p.last);
        (first, last)
    } else {
        (p.first, p.last)
    }
}

fn add_wave(p: &mut Project, b: &Analysis, cfg: &Settings) -> Res<()> {
    let (measured, last) = timed_range(p, b, &b.wave);
    // A moving dust front first becomes measurable outside the fireball.
    // Start its expansion a few frames earlier under the hot core.
    let first = measured.saturating_sub(3).max(p.first);
    let last = last.saturating_add(2).min(p.last);
    let id = p.add_layer("wave", 0)?;
    let layer = p.stack.layer_mut(id).unwrap();
    let strip = &mut layer.strip;
    strip.name = "冲击波 · 地面波环".into();
    strip.start = first;
    strip.end = Some(last);
    let n = last + 1 - first;
    strip.speed = (180. / n as f32).min(1.);
    if let Content::Effect(e) = &mut layer.content {
        wave_shape(e, b, cfg, n, 0);
        if b.src.has.colors {
            e.ash = b.palette.smoke;
            e.flame = b.palette.flame;
        }
    }
    Ok(())
}

fn add_particles(p: &mut Project, b: &Analysis, cfg: &Settings) -> Res<()> {
    let (first, last) = timed_range(p, b, &b.particles);
    let span = last - first + 1;
    let electric = p.electric.enabled;
    let id = p.add_layer(if electric { "swirl" } else { "particles" }, 0)?;
    let layer = p.stack.layer_mut(id).unwrap();
    layer.strip.name = "粒子 · 分离亮点".into();
    layer.strip.start = first;
    layer.strip.end = Some(last);
    layer.strip.fade_out = (span / 5).clamp(1, 9);
    let Content::Particles(e) = &mut layer.content else {
        unreachable!()
    };
    e.count = (b.particles.max * if electric { 34. } else { 16. })
        .round()
        .clamp(12., 2800.) as u32;
    e.duration = (span / 5).clamp(1, 15) as u32;
    e.life = (span as f32 * 0.89).clamp(3., 130.);
    e.size = (1.25 + b.particles.max.sqrt() * 0.105).clamp(1., 2.8);
    e.branches = (b.branches.max.round() as u32).clamp(4, 22);
    e.opacity = 0.78;
    e.trail = if cfg.family == "energy" { 1.2 } else { 2.45 };
    if electric {
        e.duration = (span * 3 / 4).max(1) as u32;
        e.opacity = 0.88;
        e.radius = 0.35;
        e.glow = 1.39;
    } else {
        e.speed = (0.83 / e.life + 0.013).clamp(0.019, 0.09);
    }
    if b.src.has.colors {
        for k in &mut e.keys {
            let tone = if k.t < 0.3 {
                b.palette.top
            } else if k.t < 0.76 {
                b.palette.flame
            } else {
                b.palette.dark
            };
            k.color = rgb(
                k.color,
                tone,
                if cfg.family == "energy" { 1. } else { 0.82 },
            );
        }
    }
    Ok(())
}

/// A bright, hollow reference needs room for arcs in front of and behind the
/// vapor. Bake a toroidal source into one editable field shared by the solver.
fn add_energy_veil(p: &mut Project, b: &Analysis, cfg: &Settings) -> Res<()> {
    let field = crate::procedural::Field::bake(&[0], |_, [x, y, z]| {
        let hollow = (x.hypot(z) - 0.67).powi(2);
        let mask = (-31. * hollow - 50. * y * y).exp() as f32;
        Ok([0., 0., 0., mask])
    })?;
    p.fluid.jets_only = true;
    p.smoke = 0.52;
    let id = p.add_layer("jet", 0)?;
    let mut poses = BTreeMap::new();
    let timed = b.src.has.timing && b.src.len() > 1;
    let points = if timed {
        b.coverage
            .level
            .iter()
            .copied()
            .enumerate()
            .collect::<Vec<_>>()
    } else {
        vec![(0, 1.)]
    };
    for (i, level) in signals::reduce(&points, cfg.keys, 0.032) {
        let scale = if timed {
            (b.src.rows[i].extent()[0] / b.bounds[0].max(1.)).clamp(0.29, 1.12)
        } else {
            1.
        };
        let power = if level < 0.004 {
            0.
        } else {
            0.92 * level.sqrt()
        };
        poses.insert(
            output(p, b, i),
            Pose {
                position: [0., 0.32, 0.],
                scale,
                opacity: power,
                ..Default::default()
            },
        );
    }
    let layer = p.stack.layer_mut(id).unwrap();
    layer.strip.name = "能量环 · 环形雾源".into();
    layer.strip.keys = poses;
    if let Content::Jet(jet) = &mut layer.content {
        jet.field = Some(std::sync::Arc::new(field));
        jet.velocity = [0., 0.0018, 0.];
        jet.radius = 0.75;
        jet.density = 0.82;
        jet.fuel = 0.;
        jet.heat = 0.04;
        jet.turbulence = 0.72;
        jet.swirl = 0.45;
    }
    Ok(())
}

/// Shared emitters follow the volume's source clock. Direction lives in the
/// camera's initial plane. Rendering another facing rotates the 3D emitters.
fn add_lobes(p: &mut Project, b: &Analysis) -> Res<()> {
    let (right, up, _) = p.basis();
    let mean = b.lobes.iter().map(|l| l.radius_px).sum::<f32>() / b.lobes.len().max(1) as f32;
    for (j, lobe) in b.lobes.iter().take(4).enumerate() {
        let angle = lobe.angle_deg;
        let onset = if b.fire.present {
            lobe.peak.min(b.fire.peak)
        } else {
            lobe.peak
        };
        let scene = p.source_head(output(p, b, onset));
        let peak = p.stack.base.source_time(scene, p.frames);
        let start = if b.src.has.timing {
            peak.saturating_sub(5).min(18)
        } else {
            0
        };
        let (x, y) = angle.to_radians().sin_cos();
        let direction = right * x + up * y;
        let id = p.add_layer("jet", 0)?;
        let layer = p.stack.layer_mut(id).unwrap();
        let s = &mut layer.strip;
        s.name = format!("放射分支 {} · {:.0}°", j + 1, angle);
        s.start = start;
        s.end = Some((start + 8).min(p.frames - 1));
        let length = (lobe.radius_px / mean.max(1.)).sqrt().clamp(0.67, 1.25);
        for (t, dist, power) in [(0, 0.036, 0.36), (3, 0.124, 0.55), (8, 0.277, 0.)] {
            s.keys.insert(
                t,
                Pose {
                    position: (direction * (dist * length)).to_array(),
                    opacity: power,
                    ..Default::default()
                },
            );
        }
        if let Content::Jet(jet) = &mut layer.content {
            jet.velocity = (direction * (0.065 * length)).to_array();
            jet.radius = 0.054;
            jet.density = 0.42;
            jet.fuel = 0.54;
            jet.heat = 0.84;
            jet.turbulence = 0.74;
        }
    }
    Ok(())
}

fn framing(p: &mut Project, b: &Analysis, cfg: &Settings) {
    if !b.src.has.bounds {
        return;
    }
    let factor = cfg.scale / p.size as f32;
    let projected = b.bounds[0].max(b.bounds[1]) * factor;
    let (reference, x, y) = if solo_liquid(p) {
        // Estimated projected width and center relative to the layer pivot,
        // at unit zoom. The stream's nozzle starts left of the impact point.
        let Content::Liquid(l) = &p.stack.layers[0].content else {
            unreachable!()
        };
        match l.kind {
            crate::liquid::Kind::Splash => (0.98, 0., -0.17),
            crate::liquid::Kind::Underwater => (0.93, 0., -0.44),
            crate::liquid::Kind::Stream => (0.80, -0.19, -0.22),
        }
    } else if p.orb.enabled {
        (0.70, 0., -0.31)
    } else if cfg.family == "wave" || (p.fx.wave && !p.solver()) {
        (0.82, 0., -0.27)
    } else if cfg.family == "smoke" {
        (0.62, 0., -0.16)
    } else {
        (0.77, 0., -0.16)
    };
    let zoom = (projected / reference).clamp(0.13, 3.3);
    let dx = (2. * b.center[0] - b.src.size[0] as f32) * factor;
    let dy = (2. * b.center[1] - b.src.size[1] as f32) * factor;
    let s = if cfg.generate {
        cfg.strength
    } else {
        cfg.strength * 0.65
    };
    p.zoom = mix(p.zoom, zoom, s);
    p.pan = mix(p.pan, (x * zoom + dx).clamp(-2.5, 2.5), s);
    p.offset = mix(p.offset, (y * zoom + dy).clamp(-2.5, 2.5), s);
}

/// Liquid pulses live in the solver's own clock, including the stretched
/// strip's playback speed. Never reinterpret a distant highlight as a contact.
fn liquid(p: &mut Project, b: &Analysis, cfg: &Settings) {
    let strip = &p.stack.layers[0].strip;
    let len = p.layer_source_length(strip.id);
    let mut pulses = Vec::new();
    if b.src.has.events {
        for burst in b.bursts.iter().skip(1) {
            let t = p.source_head(output(p, b, burst.onset));
            if !strip.covers(t, p.frames) {
                continue;
            }
            let frame = strip.source_time(t, len);
            if frame == 0
                || pulses
                    .last()
                    .is_some_and(|q: &crate::liquid::Pulse| q.frame == frame)
            {
                continue;
            }
            let gain = burst.strength * burst.confidence * cfg.strength;
            pulses.push(crate::liquid::Pulse {
                frame,
                energy: 1.45 * gain,
                froth: 1.2 * gain,
                ..Default::default()
            });
        }
    }
    if let Content::Liquid(l) = &mut p.stack.layers[0].content {
        if b.src.has.colors {
            l.color = rgb(l.color, b.palette.dark, 0.48 * cfg.strength);
            l.crest = rgb(l.crest, b.palette.top, 0.7 * cfg.strength);
            if let Some(sun) = b.light.sun(p.elevation) {
                let delta = (sun - p.shading.sun + 180.).rem_euclid(360.) - 180.;
                p.shading.sun = (p.shading.sun + cfg.strength * delta).clamp(-900., 900.);
            }
        }
        for mut pulse in pulses {
            if l.pulses.len() == 32 {
                break;
            }
            if l.pulses.iter().any(|q| q.frame == pulse.frame) {
                continue;
            }
            if l.kind == crate::liquid::Kind::Splash {
                pulse.splash = 0.48 * pulse.energy / 1.45;
            }
            l.pulses.push(pulse);
        }
    }
}

pub(super) fn solo_liquid(p: &Project) -> bool {
    !p.stack.base_active()
        && p.stack.layers.len() == 1
        && p.stack.active(&p.stack.layers[0].strip)
        && matches!(p.stack.layers[0].content, Content::Liquid(_))
}

pub(super) fn make(previous: &Project, b: &Analysis, cfg: &Settings) -> Res<Project> {
    let mut p = if !cfg.generate {
        previous.clone()
    } else if cfg.liquid() {
        crate::liquid::project(&cfg.family, cfg.seed)?
    } else {
        let mut p = Project::preset(match cfg.family.as_str() {
            "energy" if !b.filamentary() => 6,
            "smoke" => 2,
            "explosion" if b.branches.max >= 4. && !b.smoke.present => 1,
            _ => 0,
        });
        p.curves = crate::animation::tracks();
        p.shading.show_sparks = false;
        p.fx.enabled = [false; 2];
        p.fx.wave = false;
        if cfg.family == "smoke" {
            p.shading.show_fire = false;
        }
        p.stack.base.name = match cfg.family.as_str() {
            "wave" => "白烟冲击波",
            "smoke" => "烟雾 · 翻卷消散",
            "energy" => "能量穹顶",
            _ => "主爆炸 · 火焰与烟雾",
        }
        .into();
        if cfg.family == "energy" && b.filamentary() {
            p.stack.base.name = "能量环 · 闪电与薄雾".into();
            p.electric.enabled = true;
            p.electric.power = 0.78;
            p.electric.ring = 1.15;
            p.electric.shell_radius = 0.42;
            p.electric.height = 0.52;
            p.electric.shell = 0.86;
            p.electric.radial = 0.24;
            p.electric.width = 0.82;
            p.electric.count = 8.;
            p.electric.glow = 1.15;
            p.electric.branches = 0.72;
            p.electric.scatter = 1.72;
            p.shading.show_fire = false;
            p.shading.show_smoke = true;
            p.smoke = 0.28;
        }
        p
    };
    let n = cfg.frames.max(8);
    if n != p.frames {
        if !cfg.generate || cfg.liquid() {
            p.stretch(n)?
        } else {
            p.resize(n)
        }
    }
    if cfg.generate || b.src.has.timing && b.src.len() > 1 || n != previous.frames || cfg.frames < 8
    {
        p.first = 0;
        p.last = cfg.frames - 1;
    }
    p.seed = cfg.seed;
    p.size = cfg.size;
    p.fps = cfg.fps;
    if cfg.generate && !cfg.liquid() && (b.src.has.timing || b.src.has.events) && b.src.len() > 1 {
        let start = output(&p, b, b.onset);
        let end = output(&p, b, b.end).max(start);
        if cfg.family != "energy" {
            p.stack.base.start = start.saturating_sub(1);
            p.stack.base.end = Some(end);
            let span = (end + 1 - p.stack.base.start) as f32;
            if p.solver() {
                p.stack.base.speed = (85. / span).min(1.);
            }
        }
    }
    let water = solo_liquid(&p);
    if cfg.family == "wave" {
        let span = p.stack.base.length(p.frames);
        let trim = usize::from(b.src.has.timing && b.onset == 0);
        p.stack.base.trim = trim;
        p.stack.base.speed = (180. / span.max(1) as f32).min(1.);
        wave_shape(&mut p, b, cfg, span, trim);
    } else if water {
        if b.src.has.timing || b.src.has.colors || b.src.has.events || p.seed != previous.seed {
            p.stack.unlocked(p.stack.layers[0].strip.id)?;
        }
        if p.seed != previous.seed {
            p.stack.layers[0].strip.seed = cfg.seed;
        }
        liquid(&mut p, b, cfg);
    } else if p.stack.base_active() {
        body(&mut p, b, cfg);
        if cfg.generate {
            if b.wave.present && cfg.family != "energy" {
                add_wave(&mut p, b, cfg)?;
            }
            if p.electric.enabled {
                add_energy_veil(&mut p, b, cfg)?;
            }
            if b.particles.present {
                add_particles(&mut p, b, cfg)?;
            }
            if cfg.family == "explosion" && b.branches.max >= 3. && b.lobes.len() >= 2 {
                add_lobes(&mut p, b)?;
            }
        }
    }
    if b.src.has.timing && b.src.len() > 1 {
        if water {
            if let Some(layer) = p.stack.layers.first() {
                let mut strip = layer.strip.clone();
                opacity(&p, &mut strip, b, cfg);
                p.stack.layers[0].strip = strip;
            }
        } else if p.stack.base.enabled {
            let mut strip = p.stack.base.clone();
            opacity(&p, &mut strip, b, cfg);
            p.stack.base = strip;
        }
    }
    framing(&mut p, b, cfg);
    if !p.valid() {
        return Err(
            "Generated parameters are outside project ranges. Check timing and source limits."
                .into(),
        );
    }
    Ok(p)
}
pub(super) fn summary(p: &Project) -> Value {
    let layers = p
        .stack
        .iter()
        .map(|s| {
            json!({"id":s.id,"name":s.name,"start":s.start,"last":s.last(p.frames),
        "pose_keys":s.keys.len(),"enabled":s.enabled,"speed":s.speed})
        })
        .collect::<Vec<_>>();
    let curves = p
        .curves
        .iter()
        .enumerate()
        .filter(|(_, t)| !t.keys().is_empty())
        .map(|(i, t)| (spec::PARAMS[i], t.keys().len()))
        .collect::<BTreeMap<_, _>>();
    json!({"frames":p.frames,"first":p.first,"last":p.last,"fps":p.fps,"size":p.size,"seed":p.seed,
        "camera":{"pan":p.pan,"offset":p.offset,"zoom":p.zoom},"sun_degrees":p.shading.sun,
        "enabled_stages":p.fx.enabled,"stage_delays":p.fx.delay,"curve_keys":curves,"layers":layers})
}
