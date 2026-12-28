// SPDX-License-Identifier: GPL-3.0-only
//! Production tasks measure their results and submit one transactional edit.
use super::*;
mod budget;
mod fit;
mod phase;
mod style;
pub(super) const TOOLS: &[(&str, bool, &str, &str)] = &[
    (
        "render_budget",
        false,
        "Choose simulation grid and/or output size for a VRAM, uncompressed output and estimated seconds budget. Keeps duration, number of views, light, poses and seed. Both dimensions stay at or below current unless max_grid or max_size is supplied. Set dry_run=true to inspect. Preference balanced/simulation/sprite. Estimates are advisory, not deadlines.",
        "vram_mib:i seconds:n output_mib:i max_grid:grid min_grid:grid max_size:size min_size:size preference:s dry_run:b",
    ),
    (
        "scene_light",
        false,
        "Fit directional, hemispheric and reflected lighting from local equirectangular HDR, PNG, JPG or preset studio/grass/snow/water/night/desert. values supports light {azimuth,elevation,exposure,ambient,key,sky,bounce,spill}, rotation, reflection, contact, softness, anchor. Same key for all facings. clear removes the probe.",
        "path:s preset:s values:obj shadow:b clear:b dry_run:b",
    ),
    (
        "light_info",
        true,
        "Inspect the fixed light, fitted environment, spherical samples and shadow settings.",
        "",
    ),
    (
        "effect_phases",
        true,
        "Analyze separate peaks of opacity, visible area, faint edges, colored light and footprint in 60x30 RA2 cells. Contact sheet defaults on. Default game_px=half export width. Samples 2..512, explicit frames optional. Use full scan for acceptance.",
        "width:i samples:i first:i last:i frames:indices layer:i draft:b game_px:i detail:b sheet:b",
    ),
    (
        "target_fit",
        false,
        "Fit targets with trial renders, keep only lower error. Targets may include width_cells, height_cells (60x30), width_px, height_px, center [0..1,0..1], mass_peak, liquid apex/impact, fade (frame), brightness/opacity/contrast. impact=max contacts after highest point. Fits camera, layer speed/rate and grade, optional physics. Specify locks, protected layers, dry_run. Iterations 1..12.",
        "targets:obj! liquid_layer:i iterations:i samples:i width:i draft:b game_px:i locks:strings layers:indices dry_run:b",
    ),
    (
        "effect_repair",
        false,
        "Diagnose and test local repairs in isolation. Issues: crop, highlights, legibility, tail, dropout. Set preserve=[{first,last,rect:[x,y,w,h],channel,feather}] to keep protected pixels. Specify locks and protected layers. Only improvements without blanking or new crop commit.",
        "issues:strings iterations:i samples:i width:i draft:b expect_fade:b preserve:objects locks:strings layers:indices dry_run:b",
    ),
    (
        "sprite_finish",
        false,
        "Configure post-composite game-sized treatment. Presets game, pixel, spark, smoke, clean. values supports supersample (1..4 up to 1024), detail, temporal, opacity, lift, toe, shoulder, contrast, exposure EV, saturation, tint, palette, fade_in/out and vanish. Filter is part of the saved scene.",
        "preset:s values:obj dry_run:b",
    ),
    (
        "style_learn",
        false,
        "Save a new named style from an approved project or reference path. Local six-stage color, alpha and contrast statistics. Source frames are not copied. Accepts GIF/APNG/PNG/PNG folder and SHP with palette. id is ASCII, title may be Chinese.",
        "id:s! title:s tags:strings path:s palette:s sequence:b matte:rgb black_matte:b fps:i samples:i width:i draft:b",
    ),
    (
        "style_catalog",
        true,
        "Search the local style shelf by tag, title or id.",
        "query:s start:i count:i",
    ),
    (
        "style_distance",
        true,
        "Compare current work to 1..8 blends of style ids. Weights optional. Lower distance indicates closer statistics.",
        "styles:strings! weights:numbers width:i samples:i draft:b",
    ),
    (
        "style_apply",
        false,
        "Blend learned styles into an editable six-stage grade, render both options and retain only a measured improvement. Geometry and timeline are preserved.",
        "styles:strings! weights:numbers strength:n match_alpha:b width:i samples:i draft:b locks:strings layers:indices dry_run:b",
    ),
];
fn protect(p: &Project, q: &Project, a: &Value) -> Res<()> {
    if !q.valid() {
        return Err("超出工程参数范围，已放弃本次试调".into());
    }
    if p.stack.base.locked && p.stack.base != q.stack.base {
        return Err("主烟火已锁定".into());
    }
    for l in &p.stack.layers {
        if l.strip.locked && q.stack.layer(l.strip.id) != Some(l) {
            return Err(format!("图层 {} 已锁定", l.strip.id));
        }
    }
    direction::revision::lock(p, q, a)
}
pub(super) fn dispatch(h: &Host, n: &str, a: &Value, v: &mut View) -> Res<Response> {
    let p = &mut v.p;
    match n {
        "render_budget" => budget::select(h, a, p),
        "scene_light" | "light_info" => lighting(h, n, a, p),
        "effect_phases" => phase::inspect(h, p, a),
        "target_fit" => fit::target(h, a, p),
        "effect_repair" => fit::repair(h, a, p),
        "sprite_finish" => {
            if let Some(key) = a["preset"].as_str() {
                p.finish = crate::finish::Finish::preset(key)?
            }
            if let Some(values) = a.get("values") {
                crate::bench::patch(&mut p.finish, values)?
            }
            if !p.finish.valid() {
                return Err("无效游戏缩放或调色参数".into());
            }
            reply(
                json!({"finish":p.finish,"supersample_limit":1024,"game_px":crate::ground::game_side(p.size),"dry_run":a["dry_run"]==true}),
            )
        }
        "style_learn" => style::learn(h, a, p),
        "style_catalog" => style::catalog(h, a),
        "style_distance" | "style_apply" => style::apply(h, a, p, n == "style_distance"),
        _ => Err("Unsupported creative task".into()),
    }
}

fn lighting(h: &Host, n: &str, a: &Value, p: &mut Project) -> Res<Response> {
    use crate::environment::Environment;
    if n == "scene_light" {
        if a["clear"] == true {
            p.environment = None;
            for layer in &mut p.stack.layers {
                if !layer.strip.locked
                    && let crate::layers::Content::Effect(q) = &mut layer.content
                {
                    q.environment = None
                }
            }
            return reply(json!({"environment":null,"sun":p.shading.sun}));
        }
        if a.get("path").is_some() && a.get("preset").is_some() {
            return Err("请指定环境图或预设之一".into());
        }
        let mut env = if a.get("path").is_some() {
            Environment::load(&h.path(a, false, &["jpg", "jpeg", "png", "hdr"])?)?
        } else if let Some(id) = a["preset"].as_str() {
            Environment::preset(id)?
        } else {
            p.environment.as_deref().cloned().unwrap_or_default()
        };
        let old = env.rotation;
        if let Some(changes) = a.get("values") {
            let mut values = changes.clone();
            if let Some(light) = values.as_object_mut().and_then(|obj| obj.remove("light")) {
                crate::bench::patch(&mut env.light, &light)?;
            }
            crate::bench::patch(&mut env, &values)?;
        }
        env.light.azimuth = (env.light.azimuth + env.rotation - old + 180.).rem_euclid(360.) - 180.;
        if !env.valid() {
            return Err("环境光参数超出限制".into());
        }
        p.shading.sun = env.light.azimuth;
        if let Some(s) = &mut p.stage {
            let stage = Arc::make_mut(s);
            stage.light = env.light.clone();
            stage.shadow = field(a, "shadow", stage.shadow)?;
        }
        for layer in &mut p.stack.layers {
            if layer.strip.locked {
                continue;
            }
            if let crate::layers::Content::Effect(q) = &mut layer.content {
                q.shading.sun = p.shading.sun;
                q.environment = Some(Arc::new(env.clone()));
            }
        }
        p.environment = Some(Arc::new(env));
    }
    let probe = p.environment.as_ref().map(|e| {
        [glam::Vec3::Y, glam::Vec3::X, glam::Vec3::Z, -glam::Vec3::Y]
            .map(|v| e.radiance(v).to_array())
    });
    reply(
        json!({"sun":p.shading.sun,"fixed_world":true,"environment":p.environment.as_ref().map(|q|q.info()),
    "samples_sky_right_front_floor":probe,"stage":p.stage.as_ref().map(|s|&s.light),"dry_run":a["dry_run"]==true}),
    )
}
