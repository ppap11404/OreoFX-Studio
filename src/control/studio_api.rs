// SPDX-License-Identifier: GPL-3.0-only
//! Commands for the notebook, the live editor and the standalone renderer.
//! A change is validated on a temporary Project then committed once.
use super::*;
use crate::{
    batch, graph,
    layers::{Content, Pose},
    particles, vdb,
};
use image::{RgbaImage, imageops};
pub(super) const TOOLS: &[(&str, bool, &str, &str)] = &[
    (
        "layer_list",
        true,
        "List ordered layer IDs (base=0), visibility, timing, types and capacity. All frame numbers are zero-based. The base provides the camera and primary velocity field.",
        "",
    ),
    (
        "layer_get",
        true,
        "Get one strip, pose keys, timing and type-specific controls. Assets return dimensions, never pixel/voxel payloads. Effect parameters and curves are named.",
        "id:i!",
    ),
    (
        "layer_add",
        false,
        "Append a layer. Volume accepts preset index 0..6. Optional strip object holds name, timing and pose. Optional values are emitter properties, jet controls, liquid controls (splash, underwater, water_jet), or named effect parameters. Returns its stable ID.",
        "kind:kind! preset:i strip:obj values:obj",
    ),
    (
        "layer_update",
        false,
        "Patch strip or source values atomically. Strip fields include name, enabled, solo, locked, start, end (null follows timeline), trim, speed, rate (percent keys), reverse, repeat, fade_in/out, blend, pose, seed. For particles, values supports life keys and channel curves. Use layer_get first.",
        "id:i! strip:obj values:obj frames:i",
    ),
    (
        "layer_pose",
        false,
        "Update a layer's default pose, or pass a global frame to key the sampled pose. Position XYZ with Y up, rotation in degrees, scale, opacity, tint RGB 0..255, gain and ease. remove deletes a key.",
        "id:i! frame:i position:xyz rotation:xyz scale:n opacity:n tint:xyz gain:n ease:ease remove:b",
    ),
    (
        "layer_duplicate",
        false,
        "Duplicate a layer. Duplicating base creates an independent effect with its own seed and transform.",
        "id:i!",
    ),
    (
        "layer_reorder",
        false,
        "Move a non-base layer to a zero-based position among additional layers, bottom to top.",
        "id:i! index:i!",
    ),
    (
        "layer_remove",
        false,
        "Remove a non-base layer. Graph sources are detached and IDs remain unambiguous.",
        "id:i!",
    ),
    (
        "particle_texture",
        false,
        "Embed a workspace PNG, GIF, APNG or numbered PNG directory for a particle layer. clear removes the texture. Use layer_update for playback, rate, tint, rotation and spin.",
        "id:i! path:s clear:b",
    ),
    (
        "vdb_import",
        false,
        "Import a .vdb or a naturally sorted workspace directory as one self-contained volume layer. Optional grid controls stored resolution. Set y_up for Y-up external volumes. Studio caches detected automatically.",
        "path:s! start:i grid:grid y_up:b strip:obj",
    ),
    (
        "post_set",
        false,
        "Patch post settings. exposure -6..6 EV, bloom 0..6, threshold 0..1, radius .001.. .25, aberration ±.05, distortion 0.. .08, frequency .01..20, shutter 0..8 frames and samples 2..9. reset restores neutral.",
        "values:obj reset:b",
    ),
    (
        "graph_set",
        false,
        "Use template Stack, Energy, Flash, Dissolve, Stencil or replace the full graph object. enabled=false bypasses non-destructively. arrange lays out nodes. Cycles/missing sources rejected.",
        "template:template graph:obj enabled:b arrange:b",
    ),
    (
        "preview_variants",
        true,
        "Preview a deterministic 3×3 grid of seeds. Use draft=false to recheck at final simulation precision. First tile is the reference. Returns PNG and ordered seeds. Width is tile edge 64..512 multiple of 8.",
        "frame:i width:i round:i draft:b",
    ),
    (
        "variant_apply",
        false,
        "Apply one preview_variants seed to unlocked procedural layers, keeping relative seed offsets.",
        "seed:i!",
    ),
    (
        "curve_transform",
        false,
        "Move, copy or scale a group of existing keys. Supply source-frame selection, target frame for first key, positive factor, optional signed integer delta in percent and copy flag. Atomic on collisions.",
        "layer:i parameter:curve! selection:indices! target:i! factor:n delta:n copy:b",
    ),
    (
        "render_tracks",
        false,
        "Export isolated selected tracks to a new directory by layer ID. Defaults to enabled contributing tracks, excluding shared jets. Specify IDs to isolate a jet. Poll render_status.",
        "path:s! ids:indices format:fmt first:i last:i size:size",
    ),
    (
        "render_vdb",
        false,
        "Bake a layer's local-space density, temperature, fuel and history fields into a new directory as OpenVDB. Use a fluid effect or VDB layer. Poll render_status.",
        "path:s! layer:i first:i last:i",
    ),
    (
        "render_queue",
        false,
        "Render up to 64 workspace project JSONs sequentially into a new directory. The project sets grid, size, FPS, directions and frame interval. Poll render_status. Frame checkpoints support render_resume after cancellation or restart. Set checkpoint=false for item-level recovery with less disk space. optimize=true groups matching simulation prefixes for cache reuse in the order shown by queue_plan.",
        "path:s! projects:projects! format:fmt checkpoint:b optimize:b",
    ),
];
pub(super) fn summary(p: &Project) -> Value {
    let st = &p.stack;
    let layers=st.iter().enumerate().map(|(pos,s)|{
        let (kind,desc)=st.layer(s.id).map_or(("base","主效果"),|l|{
            let k=match &l.content{Content::Liquid(_)=>"liquid",Content::Particles(_)=>"particles",Content::Jet(_)=>"jet",Content::Effect(_)=>"effect",Content::Vdb(_)=>"vdb"};
            (k,l.kind())
        });
        json!({"index":pos,"id":s.id,"name":s.name,"kind":kind,"description":desc,
          "active":st.active(s),"enabled":s.enabled,"solo":s.solo,"locked":s.locked,
          "start":s.start,"end":s.end,"length":s.length(p.frames),"source_frames":p.layer_source_length(s.id),
          "blend":s.blend,"speed":s.speed,"reverse":s.reverse,"repeat":s.repeat,"key_count":s.keys.len(),"seed":if s.id==0{p.seed}else{s.seed}})
    }).collect::<Vec<_>>();
    json!({"layers":layers,"limit":crate::layers::MAX_LAYERS,"draft_grid":st.draft,"backwards":st.backwards,
      "loop_blend":st.loop_blend,"apng_loop":st.apng_loop,"post":st.post,"graph":st.graph,"events":st.events.as_ref().map(|r|&r.generated),"held":st.hold.as_ref().map(|s|&s.regions),
      "add_kinds":crate::layers::KINDS.map(|(k,_)|k)})
}
fn patch<T: serde::Serialize + serde::de::DeserializeOwned>(
    dst: &mut T,
    values: &Value,
) -> Res<()> {
    let mut q = json!(dst);
    for (k, v) in values.as_object().ok_or("Expected fields")? {
        if k == "pose"
            && let Some(pose) = v.as_object()
        {
            for (field, value) in pose {
                q[k][field] = value.clone();
            }
        } else {
            q[k] = v.clone();
        }
    }
    *dst = read(&q)?;
    Ok(())
}
pub(super) fn detail(p: &Project, id: u32) -> Res<Value> {
    let mut s = p.stack.get(id).ok_or("Unknown layer")?.clone();
    if id == 0 {
        s.seed = p.seed;
    }
    let mut info = json!({"id":id,"strip":s});
    let mut e = Some(p);
    if let Some(l) = p.stack.layer(id) {
        match &l.content {
            Content::Jet(jet) => {
                info["kind"] = json!("jet");
                let mut jet = jet.clone();
                if let Some(field) = jet.field.take() {
                    info["field"] = field.summary();
                }
                info["values"] = json!(jet);
                e = None;
            }
            Content::Vdb(v) => {
                info["kind"] = json!("vdb");
                info["volume"] = json!({"name":v.name,"grid":v.grid,"frames":v.len(),"bytes":v.encoded_size(),"studio":v.native()});
                e = None;
            }
            Content::Liquid(l) => {
                info["kind"] = json!("liquid");
                info["values"] = json!(l);
                info["controls"]=json!(crate::liquid::CONTROLS.iter().map(|(key,title,lo,hi,physics)|json!({"name":key,"label":title,"min":lo,"max":hi,"physics":physics})).collect::<Vec<_>>());
                e = None;
            }
            Content::Particles(em) => {
                info["kind"] = json!("particles");
                let mut emitter = em.clone();
                if let Some(t) = emitter.texture.take() {
                    info["texture"] =
                        json!({"name":t.name,"width":t.width,"height":t.height,"frames":t.len()});
                }
                info["values"] = json!(emitter);
                e = None;
            }
            Content::Effect(project) => e = Some(project),
        }
    }
    if let Some(effect) = e {
        let mut q = effect.flat();
        q.seed = s.seed;
        let mut plain = json!(q);
        plain["curves"] = Value::Object(
            spec::PARAMS
                .iter()
                .zip(&q.curves)
                .filter(|(_, t)| t.frames().next().is_some())
                .map(|(k, t)| (k.to_string(), json!(t)))
                .collect(),
        );
        info["kind"] = json!(if id == 0 { "base" } else { "effect" });
        info["effect"] = plain;
    }
    Ok(info)
}
pub(super) fn effect_mut(p: &mut Project, id: u32) -> Res<&mut Project> {
    if id == 0 {
        return Ok(p);
    }
    let layer = p.stack.layer_mut(id).ok_or("Unknown layer")?;
    match &mut layer.content {
        Content::Effect(e) => {
            e.seed = layer.strip.seed;
            Ok(e)
        }
        _ => Err("Use layer_get and layer_update for this layer type".into()),
    }
}
pub(super) fn patch_effect(p: &mut Project, values: &Value) -> Res<()> {
    if let Some(v) = values.get("shading.mist_tail") {
        let extra: usize = read(v)?;
        if extra > project::MAX_FRAMES - p.frames + p.shading.mist_tail {
            return Err("Smoke tail exceeds timeline limit".into());
        }
        p.set_mist_tail(extra);
    }
    let scene = std::mem::take(&mut p.scene);
    let stack = std::mem::take(&mut p.stack);
    let mut q = json!(p);
    for (k, x) in values.as_object().ok_or("Expected a parameter map")? {
        if !spec::PARAMS
            .iter()
            .chain(spec::EXTRA.iter())
            .any(|s| *s == k)
        {
            return Err(format!("Unknown parameter {k}"));
        }
        *q.pointer_mut(&spec::ptr(k))
            .ok_or("Parameter unavailable")? = x.clone();
    }
    *p = read(&q)?;
    p.scene = scene;
    p.stack = stack;
    Ok(())
}
fn update(p: &mut Project, id: u32, a: &Value) -> Res<()> {
    let has_values = a["values"].is_object();
    let changes = &a["strip"];
    let existing = p.stack.get(id).ok_or("Unknown layer")?;
    if existing.locked
        && (has_values
            || a.get("frames").is_some()
            || !changes.as_object().is_some_and(|m| {
                m.keys()
                    .all(|k| matches!(k.as_str(), "locked" | "enabled" | "solo"))
            }))
    {
        return Err("Unlock the layer before editing its contents".into());
    }
    if changes.is_object() {
        if changes.get("id").is_some() {
            return Err("Cannot change layer id".into());
        }
        let s = p.stack.get_mut(id).unwrap();
        patch(s, changes)?;
        if id == 0 && changes.get("seed").is_some() {
            p.seed = s.seed;
            s.seed = 0;
        }
    }
    let frames = a.get("frames").map(read::<usize>).transpose()?;
    if frames.is_some_and(|n| !(8..=project::MAX_FRAMES).contains(&n)) {
        return Err("Expected 8..20480 source frames".into());
    }
    if !has_values && frames.is_none() {
        return Ok(());
    }
    if id == 0 {
        if let Some(n) = frames {
            p.resize(n);
        }
        if has_values {
            patch_effect(p, &a["values"])?;
        }
        return Ok(());
    }
    let l = p.stack.layer_mut(id).ok_or("Unknown layer")?;
    let v = &a["values"];
    match &mut l.content {
        Content::Effect(e) => {
            e.seed = l.strip.seed;
            if let Some(n) = frames {
                e.resize(n);
            }
            if has_values {
                patch_effect(e, v)?;
                l.strip.seed = e.seed;
            }
        }
        Content::Liquid(e) => {
            if let Some(n) = frames {
                l.strip.source_frames = Some(n);
            }
            if has_values {
                patch(e.as_mut(), v)?;
            }
        }
        Content::Particles(e) => {
            if let Some(n) = frames {
                l.strip.source_frames = Some(n);
            }
            if has_values {
                if v.get("texture").is_some() {
                    return Err("Use particle_texture to embed or clear sprites".into());
                }
                let texture = e.texture.take();
                patch(e.as_mut(), v)?;
                e.texture = texture;
            }
        }
        Content::Jet(jet) if frames.is_none() => {
            if v.get("field").is_some() {
                return Err("Use procedural_apply to bake a density and velocity field".into());
            }
            let field = jet.field.take();
            let result = patch(jet, v);
            jet.field = field;
            result?;
        }
        _ => return Err("Only the strip can be changed for this source".into()),
    }
    Ok(())
}

impl Host {
    fn assets(&self, a: &Value, ext: &[&str], sequence: &str, limit: usize) -> Res<Vec<PathBuf>> {
        let path = Path::new(a["path"].as_str().ok_or("Expected a workspace path")?);
        if !path.components().all(|c| {
            matches!(
                c,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        }) || path.to_string_lossy().contains(':')
        {
            return Err("Use a relative workspace path".into());
        }
        let dir = self.0.root.join(path).canonicalize().map_err(err)?;
        if !dir.starts_with(&self.0.root) {
            return Err("Outside workspace".into());
        }
        if !dir.is_dir() {
            return Ok(vec![self.path(a, false, ext)?]);
        }
        let mut files = Vec::new();
        for item in fs::read_dir(&dir).map_err(err)? {
            let entry = item.map_err(err)?;
            if entry
                .path()
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(sequence))
            {
                if files.len() >= limit {
                    return Err(format!("Expected at most {limit} frames"));
                }
                files.push(self.path(
                    &json!({"path":path.join(entry.file_name())}),
                    false,
                    &[sequence],
                )?);
            }
        }
        if files.is_empty() {
            return Err(format!("No {sequence} images in directory"));
        }
        files.sort_by_cached_key(|p| {
            crate::sequence::numbered(p).unwrap_or_else(|_| (p.to_string_lossy().into_owned(), 0))
        });
        Ok(files)
    }
    pub(super) fn studio(&self, n: &str, a: &Value, p: &mut Project, f: usize) -> Res<Response> {
        let id = field::<u32>(a, "id", 0)?;
        match n {
            "layer_list" => return reply(summary(p)),
            "layer_get" => return reply(detail(p, id)?),
            "layer_add" | "layer_update" | "vdb_import" => {
                let id = match n {
                    "layer_add" => p.add_layer(a["kind"].as_str().unwrap(), int(a, "preset", 0))?,
                    "vdb_import" => {
                        let files = self.assets(a, &["vdb"], "vdb", project::MAX_FRAMES)?;
                        let at = int(a, "start", 0);
                        if at >= project::MAX_FRAMES || files.len() > project::MAX_FRAMES - at {
                            return Err("Clip exceeds project limits".into());
                        }
                        let clip = vdb::load_clip_with(
                            &files,
                            field(a, "grid", p.grid)?,
                            a["y_up"] == true,
                            |_, _| !self.0.closed.load(Relaxed),
                        )?;
                        p.insert_vdb(clip, at)?
                    }
                    _ => id,
                };
                update(p, id, a)?;
                return reply(json!({"ok":true,"id":id,"frames":p.frames,"strip":p.stack.get(id)}));
            }
            "layer_duplicate" => return reply(json!({"id":p.copy_layer(id)?})),
            "layer_remove" => p.stack.remove(id)?,
            "layer_reorder" => p.stack.move_layer(id, int(a, "index", 0))?,
            "layer_pose" => {
                if a.get("frame").is_some()
                    && p.shared_source(id)
                    && !p.stack.base.covers(p.source_head(f), p.frames)
                {
                    return Err("Frame outside primary solver strip".into());
                }
                let f = p.pose_head(id, f);
                p.stack.unlocked(id)?;
                let s = p.stack.get_mut(id).unwrap();
                let local = if a.get("frame").is_some() {
                    if !s.covers(f, p.frames) {
                        return Err("Frame outside active strip".into());
                    }
                    Some(s.local(f))
                } else {
                    None
                };
                if a["remove"] == true {
                    let key = local.ok_or("Specify a keyed global frame")?;
                    if s.keys.remove(&key).is_none() {
                        return Err("No pose key at that frame".into());
                    }
                } else {
                    let mut pose: Pose = local.map_or(s.pose, |k| s.pose_at(k));
                    pose.position = field(a, "position", pose.position)?;
                    pose.rotation = field(a, "rotation", pose.rotation)?;
                    pose.scale = field(a, "scale", pose.scale)?;
                    pose.opacity = field(a, "opacity", pose.opacity)?;
                    pose.tint = field(a, "tint", pose.tint)?;
                    pose.gain = field(a, "gain", pose.gain)?;
                    pose.ease = field(a, "ease", pose.ease)?;
                    if let Some(k) = local {
                        s.keys.insert(k, pose);
                    } else {
                        s.pose = pose;
                    }
                }
                return reply(
                    json!({"id":id,"local":local,"pose":local.map_or(s.pose,|k|s.pose_at(k))}),
                );
            }
            "particle_texture" => {
                p.stack.unlocked(id)?;
                let Some(Content::Particles(e)) = p.stack.layer_mut(id).map(|l| &mut l.content)
                else {
                    return Err("Expected a particle layer".into());
                };
                if a["clear"] == true {
                    e.texture = None;
                } else {
                    let files = self.assets(a, &["png", "apng", "gif"], "png", 512)?;
                    let tex = particles::load_texture(&files)?;
                    let result = json!({"id":id,"width":tex.width,"height":tex.height,"name":tex.name,"frames":tex.len()});
                    e.texture = Some(tex);
                    return reply(result);
                }
            }
            "post_set" => {
                if a["reset"] == true {
                    p.stack.post = Default::default();
                }
                if a["values"].is_object() {
                    patch(&mut p.stack.post, &a["values"])?;
                }
                return reply(json!({"post":p.stack.post}));
            }
            "graph_set" => {
                if a.get("template").is_some() && a.get("graph").is_some() {
                    return Err("Choose a template or a graph".into());
                }
                let mut graph = if let Some(v) = a.get("template") {
                    graph::Graph::template(&p.stack, read(v)?, p.frames)
                } else {
                    field(a, "graph", p.stack.graph.clone())?
                };
                graph.enabled = field(a, "enabled", graph.enabled)?;
                graph.check()?;
                if a["arrange"] == true {
                    graph.arrange();
                }
                p.stack.graph = graph;
                return reply(json!({"graph":p.stack.graph}));
            }
            "preview_variants" => {
                let side = field(a, "width", 192_u32)?;
                if !(64..=512).contains(&side) || side % 8 != 0 {
                    return Err("Expected tile width 64..512 divisible by 8".into());
                }
                let mut q = p.clone();
                if !field(a, "draft", true)? {
                    q.stack.draft = 0;
                }
                let mut slot = self.preview_gpu()?;
                q.grid = q.preview_grid();
                let gpu = graphics::gpu(&self.0.gpu, &mut slot, &q)?;
                let result = batch::variants(gpu, &q, f, side, field(a, "round", 0)?, |_, _| {
                    !self.0.closed.load(Relaxed)
                })?;
                let mut tile = RgbaImage::new(side * 3, side * 3);
                let mut seeds = vec![];
                for (i, (seed, img)) in result.into_iter().enumerate() {
                    let raw = RgbaImage::from_raw(side, side, img).ok_or("Missing tile pixels")?;
                    imageops::replace(
                        &mut tile,
                        &raw,
                        ((i % 3) as u32 * side).into(),
                        ((i / 3) as u32 * side).into(),
                    );
                    seeds.push(seed);
                }
                return Ok((
                    json!({"frame":f,"seeds":seeds,"grid":gpu.grid,"cell_size":side}),
                    graphics::png(tile)?,
                ));
            }
            "variant_apply" => {
                if batch::anchor(p).is_none() {
                    return Err("Unlock a procedural layer first".into());
                }
                let seed = field(a, "seed", 0u32)?;
                if seed > 999999 {
                    return Err("Expected seed 0..999999".into());
                }
                *p = batch::seeded(p, seed);
                return reply(json!({"seed":seed}));
            }
            "curve_transform" => {
                let id = field(a, "layer", 0)?;
                p.stack.unlocked(id)?;
                let p = effect_mut(p, id)?;
                let selection = read::<Vec<usize>>(&a["selection"])?;
                let index = spec::PARAMS
                    .iter()
                    .position(|k| *k == a["parameter"])
                    .ok_or("Unknown channel")?;
                let (track, keys) = p.curves[index].retime(
                    &selection,
                    int(a, "target", 0),
                    field(a, "factor", 1.)?,
                    field(a, "delta", 0_i32)?,
                    p.frames,
                    a["copy"] == true,
                )?;
                p.curves[index] = track;
                return reply(json!({"selection":keys,"keys":p.curves[index]}));
            }
            _ => return Err("Unknown studio operation".into()),
        }
        reply(json!({"ok":true}))
    }
}
