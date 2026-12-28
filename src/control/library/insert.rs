// SPDX-License-Identifier: GPL-3.0-only
use super::*;

fn transform(p: &mut Pose, a: &Value) -> Res<()> {
    let position = field(a, "position", [0_f32; 3])?;
    let rotation = field(a, "rotation", [0_f32; 3])?;
    let tint = field(a, "tint", [255_u8; 3])?;
    for i in 0..3 {
        p.position[i] += position[i];
        p.rotation[i] += rotation[i];
        p.tint[i] = ((p.tint[i] as u16 * tint[i] as u16 + 127) / 255) as u8;
    }
    p.scale *= field(a, "scale", 1_f32)?;
    p.opacity *= field(a, "opacity", 1_f32)?;
    p.gain *= field(a, "gain", 1_f32)?;
    if !p.valid() {
        return Err("Transform takes a pose or key out of range".into());
    }
    Ok(())
}

pub(super) fn apply(pack: Pack, a: &Value, v: &mut View) -> Res<Response> {
    let Pack { card, scene } = pack;
    let mode = a["mode"].as_str().unwrap_or("append");
    if mode != card.mode {
        return Err(format!("This module requires mode={}", card.mode));
    }
    if mode == "replace" {
        if v.p.stack.iter().any(|s| s.locked) {
            return Err("Unlock all layers before replacing a scene".into());
        }
        if [
            "start", "duration", "position", "rotation", "scale", "tint", "opacity", "gain",
            "extend",
        ]
        .iter()
        .any(|k| a.get(*k).is_some())
        {
            return Err(
                "Apply scene templates without transforms. Then use timeline_set / layer_pose."
                    .into(),
            );
        }
        let ids: Vec<u32> = scene.stack.iter().map(|s| s.id).collect();
        if a["dry_run"] != true {
            v.p = scene;
            v.frame = card.focus
        }
        return reply(
            json!({"id":0,"ids":ids,"mode":mode,"focus":card.focus,"module":card.id,"dry_run":a["dry_run"]==true}),
        );
    }
    let mut p = v.p.clone();
    let start = int(a, "start", 0);
    let duration = int(a, "duration", card.frames);
    if duration == 0 || start >= project::MAX_FRAMES || duration > project::MAX_FRAMES - start {
        return Err("Expected start and duration inside the 20480 frame timeline".into());
    }
    if start + duration > p.frames && a["extend"] == true {
        p.resize(start + duration);
    }
    if start >= p.frames {
        return Err("Module starts after the timeline. Use extend=true.".into());
    }
    let end = (start + duration - 1).min(p.frames - 1);
    let from = card.frames - 1;
    let to = duration - 1;
    let time = |i: usize| ((i * to + from / 2) / from).min(project::MAX_FRAMES - 1);
    let mut ids = vec![];
    let mut remap = json!({});
    let mut warnings = vec![];
    if card.dependencies.iter().any(|k| k == "base_solver") {
        p.stack.unlocked(0)?;
        if !p.solver() || !p.stack.base_active() {
            return Err("Jet modules require an active base fluid solver".into());
        }
    }
    if card.dependencies.iter().any(|k| k == "flow") && !p.solver() {
        warnings.push("No base solver for particle advection")
    }
    if start + duration > p.frames {
        warnings.push("Clipped to project duration. Set extend=true to preserve the tail.")
    }
    if p.stack.solo() {
        warnings.push("Solo mode may hide inserted tracks")
    }
    if p.stack.graph.enabled {
        warnings.push("Check the active composition graph for routing")
    }
    for old_id in card.layers {
        let mut layer = if old_id == 0 {
            let mut source = scene.flat();
            source.grid = p.grid;
            Layer {
                strip: scene.stack.base.clone(),
                content: Content::Effect(Box::new(source)),
            }
        } else {
            scene
                .stack
                .layer(old_id)
                .ok_or("Missing module layer")?
                .clone()
        };
        let strip = &mut layer.strip;
        if old_id == 0 {
            strip.seed = scene.seed;
        }
        let begin = strip.start.max(card.first);
        let last = strip.last(scene.frames).min(card.last);
        if begin > last {
            return Err("Module has a track outside its source range".into());
        }
        strip.start = start + time(begin - card.first);
        if strip.start > end {
            return Err("A selected layer starts beyond the timeline. Use extend=true or a shorter duration.".into());
        }
        strip.end = Some((start + time(last - card.first)).min(end));
        strip.locked = false;
        strip.solo = false;
        strip.enabled = true;
        if strip.source_frames.is_none()
            && matches!(
                &layer.content,
                Content::Jet(_) | Content::Particles(_) | Content::Liquid(_)
            )
        {
            strip.source_frames = Some(scene.layer_source_length(old_id))
        }
        if duration != card.frames {
            if to > 0 {
                strip.speed *= from as f32 / to as f32;
                if strip.speed > 10. {
                    return Err(
                        "Retiming needs more than 10x playback speed. Use a longer duration."
                            .into(),
                    );
                }
                strip.rate = strip.rate.stretched(from, to);
                strip.keys = std::mem::take(&mut strip.keys)
                    .into_iter()
                    .map(|(k, p)| (time(k), p))
                    .collect();
            }
            strip.fade_in = time(strip.fade_in);
            strip.fade_out = time(strip.fade_out);
        }
        transform(&mut strip.pose, a)?;
        for key in strip.keys.values_mut() {
            transform(key, a)?
        }
        if old_id == 0 || card.builtin && strip.name.ends_with(" 1") {
            strip.name = card.title.clone()
        }
        let id = p.stack.insert(layer)?;
        ids.push(id);
        remap[old_id.to_string()] = json!(id);
    }
    if !p.valid() {
        return Err("Module exceeds this scene's layer, field or timing limits".into());
    }
    let focus = (start + time(card.focus - card.first)).min(end);
    if a["dry_run"] != true {
        v.p = p;
        v.frame = focus
    }
    reply(
        json!({"module":card.id,"id":ids[0],"ids":ids,"remap":remap,"start":start,"last":end,"focus":focus,"warnings":warnings,"dry_run":a["dry_run"]==true}),
    )
}
