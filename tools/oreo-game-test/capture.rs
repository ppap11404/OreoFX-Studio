// SPDX-License-Identifier: GPL-3.0-only
//! Measure only pixels the renderer attributed to OFXWAVE. Keep the original
//! final screenshot and hash-checked layer manifests for inspection.
//! No editor render, compositing or synthetic fallback is used here.
use super::*;
use image::{ImageDecoder, RgbImage};

pub(super) fn verify(
    dir: &Path,
    clip: &Clip,
    opt: &Options,
    ticks: &[usize],
    end: usize,
) -> Res<(Value, Value)> {
    let spawn: Value = storage::load(&dir.join("spawn_result.json"), 1 << 20)?;
    let probe: Value = storage::load(&dir.join("studio-result.json"), 4 << 20)?;
    let raw = bounded(&dir.join("engine.log"), 16 << 20)?;
    let log = String::from_utf8_lossy(&raw);
    let [w, h] = clip.picture;
    let art = format!(
        "[OFXWAVE] ofxwave.png: {} frames of {w}x{h}",
        clip.frames.len()
    );
    if spawn["result"] != "quit"
        || spawn["exit_code"] != 0
        || spawn["mode"] != "single"
        || !spawn["match_id"].is_null()
        || !spawn["network_quality"].is_null()
        || spawn["frames"] != end
        || !log.contains("offline skirmish")
    {
        return Err("Missing successful offline match receipt".into());
    }
    if !log.contains(&art) {
        return Err(format!(
            "Engine did not confirm {art}. Check its APNG support and the run log."
        ));
    }
    if probe["protocol"] != 1
        || probe["disabled"] != 0
        || probe["faults"] != json!({})
        || probe["tick"] != end
        || probe["engineFrame"] != end
    {
        return Err("The Studio trial protocol did not complete cleanly".into());
    }
    let trace = probe["trace"].as_array().ok_or("Missing plugin trace")?;
    let lines = trace.iter().filter_map(Value::as_str).collect::<Vec<_>>();
    let triggers = lines
        .iter()
        .filter(|s| s.ends_with(" oreofx.probe spawn 0"))
        .count();
    if triggers < opt.repeats
        || lines
            .iter()
            .any(|s| s.contains(" oreofx.probe spawn ") && !s.ends_with(" spawn 0"))
    {
        return Err("Missing in-engine animation trigger confirmation".into());
    }
    if !ticks.is_empty() {
        let terrain = if opt.is_water() {
            "0 oreofx.probe terrain 2"
        } else {
            "0 oreofx.probe terrain 0"
        };
        if !lines.contains(&terrain) {
            return Err("Engine terrain differs from test request".into());
        }
        if opt.unit() && !lines.contains(&"0 oreofx.probe attached 1") {
            return Err("Missing attached target in simulation".into());
        }
        if opt.motion != "static" && !lines.contains(&"12 oreofx.probe order 0") {
            return Err("Missing movement or turret order confirmation".into());
        }
        for i in 0..opt.repeats {
            let t = BEFORE + i * opt.interval;
            let key = format!("{t} oreofx.probe spawn 0");
            let count = if opt.interval == 0 { opt.repeats } else { 1 };
            if lines.iter().filter(|s| **s == key).count() != count {
                return Err("Trigger count or timing differs from request".into());
            }
        }
        for tick in ticks {
            let key = &probe["captureHashes"][tick.to_string()];
            if !key
                .as_str()
                .is_some_and(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return Err(format!("Missing simulation hash at tick {tick}"));
            }
        }
    }
    Ok((spawn, probe))
}

fn perf(dir: &Path, clip: &Clip, opt: &Options, end: usize) -> Res<Value> {
    let (spawn, _) = verify(dir, clip, opt, &[], end)?;
    let cost = &spawn["frame_cost"];
    let mean = cost["present_mean_ms"]
        .as_f64()
        .filter(|v| *v > 0.)
        .ok_or("No measured presentation cadence")?;
    if cost["last_frame"] != end
        || int(cost, "pictures", 0) < 2
        || int(cost, "ticks", 0) < 2
        || cost["present_p95_ms"].as_f64().is_none_or(|v| v <= 0.)
    {
        return Err("Incomplete engine frame timings".into());
    }
    Ok(
        json!({"source":"spawn_result.json / frame_cost","capture_enabled":false,
      "first_tick":cost["first_frame"],"last_tick":cost["last_frame"],"pictures":cost["pictures"],
      "present_fps":1000./mean,"mean_ms":mean,"p50_ms":cost["present_p50_ms"],
      "p95_ms":cost["present_p95_ms"],"p99_ms":cost["present_p99_ms"],
      "simulation_ticks":cost["ticks"],"simulation_ms":cost["tick_ms"],
      "peak_gpu_local_mib":cost["resources"]["peak_gpu_local_mib"],
      "peak_working_set_mib":cost["resources"]["peak_working_set_mib"]}),
    )
}

struct Readback<'a> {
    source: &'a Path,
    out: &'a Path,
    tick: usize,
    size: [u32; 2],
    visual: Value,
    state: &'a str,
    trace: &'a Value,
}
impl<'a> Readback<'a> {
    fn open(source: &'a Path, out: &'a Path, tick: usize, probe: &'a Value) -> Res<Self> {
        let file = format!("frame-{tick:04}-visual.json");
        let bytes = bounded(&source.join(&file), 4 << 20)?;
        let visual: Value = serde_json::from_slice(&bytes).map_err(err)?;
        let state = probe["captureHashes"][tick.to_string()]
            .as_str()
            .ok_or("Missing state hash")?;
        if visual["version"] != 1
            || visual["frame"] != tick
            || visual["layers"]["objects"]["source"] != "GPU sprite replay"
        {
            return Err(format!("Unrecognized GPU ownership manifest at {tick}"));
        }
        let clock = &visual["clock"];
        if !clock.is_null() && (clock["simulationTick"] != tick || clock["stateHash"] != state) {
            return Err("Capture clock disagrees with the committed simulation tick".into());
        }
        let geometry = &visual["geometry"];
        let size: [u32; 2] = read(&geometry["size"])?;
        if size[0] > 4096
            || size[1] > 4096
            || size[0] < 320
            || size[1] < 200
            || geometry["origin"] != json!([0, 0])
        {
            return Err("Unsupported capture size or crop".into());
        }
        new_bytes(&out.join(file), &bytes)?;
        Ok(Self {
            source,
            out,
            tick,
            size,
            visual,
            state,
            trace: &probe["trace"],
        })
    }
    fn image(&self, name: &str) -> Res<(RgbImage, String)> {
        let suffix = if name.is_empty() {
            String::new()
        } else {
            format!("-{name}")
        };
        let file = format!("frame-{:04}{suffix}.png", self.tick);
        let bytes = bounded(&self.source.join(&file), 20 << 20)?;
        let hash = digest(&bytes);
        let [w, h] = self.size;
        if !name.is_empty() {
            let layer = &self.visual["layers"][name];
            if layer["sha256"] != hash || layer["width"] != w || layer["height"] != h {
                return Err(format!("Unverified {name} layer at {}", self.tick));
            }
        }
        let decoder =
            image::codecs::png::PngDecoder::new(std::io::Cursor::new(&bytes)).map_err(err)?;
        if decoder.dimensions() != (w, h)
            || !matches!(
                decoder.color_type(),
                image::ColorType::Rgb8 | image::ColorType::Rgba8
            )
        {
            return Err("Invalid GPU readback dimensions or channels".into());
        }
        let pixels = image::DynamicImage::from_decoder(decoder)
            .map_err(err)?
            .into_rgb8();
        new_bytes(&self.out.join(&file), &bytes)?;
        Ok((pixels, hash))
    }
}

fn owner(rgb: &image::Rgb<u8>) -> usize {
    usize::from(rgb[0]) + (usize::from(rgb[1]) << 8) + (usize::from(rgb[2]) << 16)
}
fn luma(rgb: &image::Rgb<u8>) -> f64 {
    (2126. * f64::from(rgb[0]) + 7152. * f64::from(rgb[1]) + 722. * f64::from(rgb[2])) / 10000.
}
fn changed(a: &image::Rgb<u8>, b: &image::Rgb<u8>) -> bool {
    (0..3).any(|n| a[n].abs_diff(b[n]) >= 3)
}
fn center([x, y, w, h]: [u32; 4]) -> [f64; 2] {
    [x as f64 + w as f64 / 2., y as f64 + h as f64 / 2.]
}

struct Baseline {
    screen: RgbImage,
    geometry: Value,
    state: String,
}

fn projected(geometry: &Value) -> Res<([f64; 2], f64)> {
    let zoom = geometry["zoom"]
        .as_f64()
        .filter(|v| *v > 0.)
        .ok_or("Missing camera zoom")?;
    let [x, y]: [f64; 2] = read(&geometry["worldCamera"])?;
    // A level tile projects to (30*(cell_x-cell_y),15*(cell_x+cell_y+2)).
    // This is the geometry of the known [48,48] anchor, independent of smoke.
    Ok(([-x * zoom, (1470. - y) * zoom], zoom))
}

/// Read at entry to the next on_frame(t) after t committed steps. Never use the effect's
/// visible bounds as its own ground truth. Lua reads world-space leptons.
fn pose(trace: &Value, tick: usize) -> Res<([f64; 2], [u32; 2])> {
    let get = |key: &str| -> Res<u32> {
        let prefix = format!("{tick} oreofx.probe {key} ");
        trace
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .find_map(|v| v.strip_prefix(&prefix).and_then(|x| x.parse::<u32>().ok()))
            .ok_or_else(|| format!("Missing {key} trace at tick {tick}"))
    };
    let xy = get("xy")?;
    let yaw = get("yaw")?;
    if yaw > 65535 {
        return Err("Invalid turn reading".into());
    }
    Ok((
        [(xy >> 16) as f64, (xy & 65535) as f64],
        [yaw >> 8, yaw & 255],
    ))
}

#[derive(Default)]
struct Measure {
    count: usize,
    on_water: usize,
    on_target: usize,
    changed_final: usize,
    changed_ground: usize,
    total_luma: f64,
    before_luma: f64,
    terrain_luma: f64,
    world_luma: f64,
    contrast: f64,
    bounds: Option<[u32; 4]>,
}
impl Measure {
    fn add(&mut self, x: u32, y: u32) {
        self.count += 1;
        let [x0, y0, w, h] = self.bounds.unwrap_or([x, y, 1, 1]);
        let left = x.min(x0);
        let top = y.min(y0);
        self.bounds = Some([
            left,
            top,
            (x + 1).max(x0 + w) - left,
            (y + 1).max(y0 + h) - top,
        ]);
    }
    fn brightness(&self) -> Value {
        if self.count == 0 {
            return Value::Null;
        }
        let n = self.count as f64;
        json!({"before":self.before_luma/n,"final":self.total_luma/n,
            "signed_delta":(self.total_luma-self.before_luma)/n,
            "absolute_delta":self.contrast/n,"ground":self.terrain_luma/n,"world":self.world_luma/n,
            "world_minus_ground":(self.world_luma-self.terrain_luma)/n})
    }
}

fn analyze(
    readback: Readback<'_>,
    clip: &Clip,
    opt: &Options,
    base: &mut Option<Baseline>,
    issues: &mut Vec<String>,
) -> Res<Value> {
    let tick = readback.tick;
    let frame = tick.checked_sub(FIRST).filter(|f| *f < clip.frames.len());
    let phase = if tick == BEFORE {
        "before"
    } else if frame.is_none() {
        "after"
    } else {
        "sample"
    };
    let sample = frame.map(|f| &clip.frames[f]);
    let geometry = &readback.visual["geometry"];
    let (mut anchor, zoom) = projected(geometry)?;
    let mut telemetry = Value::Null;
    if opt.unit() {
        let ([x, y], [body, turret]) = pose(readback.trace, tick)?;
        let dx = x / 256. - 48.5;
        let dy = y / 256. - 48.5;
        anchor[0] += 30. * (dx - dy) * zoom;
        anchor[1] += 15. * (dx + dy) * zoom;
        telemetry =
            json!({"leptons":[x,y],"facing":body,"turret":turret,"offset_cells":dx.hypot(dy)});
    }
    let [left, top, tw, th]: [u32; 4] = read(&geometry["tactical"])?;
    if tw == 0
        || th == 0
        || left.saturating_add(tw) > readback.size[0]
        || top.saturating_add(th) > readback.size[1]
        || anchor[0] < left as f64
        || anchor[1] < top as f64
        || anchor[0] >= (left + tw) as f64
        || anchor[1] >= (top + th) as f64
    {
        return Err("Known cell is outside the probed tactical screen".into());
    }
    let (screen, hash) = readback.image("")?;
    let (ids, _) = readback.image("objects")?;
    let (bodies, _) = readback.image("bodies")?;
    let (world, _) = readback.image("world")?;
    let (ground, _) = readback.image("ground")?;
    let (water, _) = readback.image("water")?;
    if tick == BEFORE {
        *base = Some(Baseline {
            screen: screen.clone(),
            geometry: geometry.clone(),
            state: readback.state.to_owned(),
        });
    }
    let prior = base.as_ref().ok_or("Missing pre-trigger screenshot")?;
    if &prior.geometry != geometry {
        return Err("Camera changed between the pre-trigger and sampled tick".into());
    }
    let center_water = water.get_pixel(anchor[0] as u32, anchor[1] as u32)[0] >= 240;
    if center_water != opt.is_water() {
        return Err(format!("GPU terrain mismatch at tick {tick}"));
    }
    let owners = readback.visual["owners"]
        .as_array()
        .ok_or("Missing GPU ownership table")?;
    let actors = owners
        .iter()
        .filter(|a| a["type"] == "OFXWAVE" && a["kind"] == "animation")
        .collect::<Vec<_>>();
    let target = owners.iter().find(|a| {
        a["type"] == opt.target()
            && a["kind"] == "Unit"
            && (opt.motion != "static" || a["cell"] == json!([48, 48]))
            && a["owner"] == "Pilot"
    });
    let target_id = target.map(|a| int(a, "index", 0)).unwrap_or(0);
    if opt.unit()
        && (target_id == 0 || target.is_none_or(|t| int(&t["bodyCoverage"], "pixels", 0) == 0))
    {
        return Err(format!(
            "Missing GPU body of {} on tick {tick}",
            opt.target()
        ));
    }
    let mut indices = vec![None; owners.len() + 1];
    for (i, a) in actors.iter().enumerate() {
        let id = int(a, "index", 0);
        if id == 0 || id >= indices.len() || indices[id].is_some() {
            return Err("Invalid owner index".into());
        }
        indices[id] = Some(i);
    }
    let mut coverage = vec![0; actors.len()];
    let mut measure = Measure::default();
    let mut support = footprint::Footprint::new(clip, opt, frame, anchor, zoom, readback.size);
    for (x, y, id) in ids.enumerate_pixels() {
        let Some(&Some(i)) = indices.get(owner(id)) else {
            continue;
        };
        coverage[i] += 1;
        measure.add(x, y);
        let final_pixel = screen.get_pixel(x, y);
        let before = prior.screen.get_pixel(x, y);
        let scene = world.get_pixel(x, y);
        let terrain = ground.get_pixel(x, y);
        measure.on_water += usize::from(water.get_pixel(x, y)[0] >= 240);
        measure.on_target +=
            usize::from(target_id != 0 && owner(bodies.get_pixel(x, y)) == target_id);
        let visible_delta = changed(final_pixel, before);
        support.observe(x, y, luma(final_pixel) - luma(before), visible_delta);
        measure.changed_final += usize::from(visible_delta);
        measure.changed_ground += usize::from(changed(scene, terrain));
        measure.contrast += (luma(final_pixel) - luma(before)).abs();
        measure.total_luma += luma(final_pixel);
        measure.before_luma += luma(before);
        measure.world_luma += luma(scene);
        measure.terrain_luma += luma(terrain);
    }
    if actors
        .iter()
        .zip(&coverage)
        .any(|(a, &n)| int(&a["coverage"], "pixels", 0) != n)
    {
        return Err(format!(
            "Ownership PNG disagrees with coverage table on tick {tick}"
        ));
    }
    let visible = coverage.iter().filter(|&&n| n > 0).count();
    if frame.is_none() && (measure.count > 0 || !actors.is_empty()) {
        issues.push(format!(
            "{phase} tick {tick}: unexpected animation instance"
        ))
    }
    if visible > opt.repeats {
        issues.push(format!("tick {tick}: more instances than requested"))
    }
    if let Some(f) = frame {
        let expected = (0..opt.repeats)
            .filter_map(|i| f.checked_sub(i * opt.interval))
            .map(|j| &clip.frames[j])
            .any(|s| s.peak >= 8 && s.alpha * 100 >= clip.frames[clip.peak].alpha);
        if expected && measure.count == 0 {
            issues.push(format!(
                "frame {f}: expected visible source but GPU ownership was empty"
            ))
        }
        if expected
            && support.projected >= 128
            && measure.count > 0
            && support.iou(measure.count).is_some_and(|v| v < 0.40)
        {
            issues.push(format!(
                "frame {f}: source outline and GPU owner mask disagree (IoU below 0.40)"
            ))
        }
        if expected
            && measure.count > 0
            && (measure.changed_final == 0 || measure.changed_ground == 0)
        {
            issues.push(format!(
                "frame {f}: no visible color change corroborated by the render layers"
            ))
        }
    }
    let edge = measure.bounds.is_some_and(|[x, y, w, h]| {
        x <= left || y <= top || x + w >= left + tw || y + h >= top + th
    });
    if edge {
        issues.push(format!(
            "tick {tick}: effect touches the tactical viewport edge"
        ))
    }
    let mut offset = None;
    let mut radius = None;
    if opt.repeats == 1
        && let (Some(bounds), Some(sample)) = (measure.bounds, sample)
        && let Some(src) = sample.bounds
    {
        let p = center(bounds);
        let q = center(src);
        let delta: [f64; 2] = std::array::from_fn(|i| {
            p[i] - anchor[i]
                - (q[i] - clip.size[i] as f64 / 2.) * zoom * clip.picture[i] as f64
                    / clip.size[i] as f64
        });
        let distance = delta[0].hypot(delta[1]);
        offset = Some(delta);
        radius = Some(distance);
        if sample.alpha * 10 >= clip.frames[clip.peak].alpha && distance > 12. {
            issues.push(format!(
                "tick {tick}: visible bounds imply {:.1}px displacement from anchor",
                distance
            ));
        }
    }
    let objects = actors
        .iter()
        .zip(coverage)
        .map(|(a, count)| {
            json!({
        "index":a["index"],"display":a["display"],"layer":a["layer"],
        "pixels":count,"bounds":a["coverage"]["rect"]})
        })
        .collect::<Vec<_>>();
    let target = target.map(|a| {
        json!({"type":opt.target(),"index":a["index"],"cell":a["cell"],
        "body_pixels":a["bodyCoverage"]["pixels"],"body_bounds":a["bodyCoverage"]["rect"],"visible_pixels":int(&a["coverage"],"pixels",0)})
    });
    Ok(json!({
        "phase":phase,"tick":tick,"frame":frame,"state_hash":readback.state,
        "file":format!("D{:02}/frame-{tick:04}.png",clip.view),"sha256":hash,
        "manifest":format!("D{:02}/frame-{tick:04}-visual.json",clip.view),
        "cell":target.as_ref().map(|t|t["cell"].clone()).unwrap_or(json!([48,48])),"tracking":telemetry,"projected_px":anchor,"zoom":zoom,"center_water":center_water,
        "source_bounds":sample.and_then(|s|s.bounds),"source_alpha_sum":sample.map(|s|s.alpha),
        "source_peak_alpha":sample.map(|s|s.peak),"offset_px_estimate":offset,"distance_px_estimate":radius,
        "visible_bounds":measure.bounds,"touches_edge":edge,"pixels":measure.count,
        "footprint":support.report(measure.count),
        "on_water":measure.on_water,"over_target":measure.on_target,"target":target,
        "changed_vs_before":measure.changed_final,"changed_world_vs_ground":measure.changed_ground,
        "luma":measure.brightness(),"simultaneous":visible,"objects":objects
    }))
}

pub(super) fn run(
    h: &Host,
    game: &Game,
    clip: &Clip,
    opt: &Options,
    out: &Path,
    progress: impl Fn(usize, usize, &str),
) -> Res<Value> {
    let ticks = opt.ticks(clip);
    let last = *ticks.last().ok_or("Missing capture times")?;
    let mut issues = vec![];
    let mut baseline = None;
    let mut captures = vec![];
    let chunks = ticks[1..].chunks(3);
    let runs = chunks.len();
    let total = runs + usize::from(opt.performance);
    for (i, group) in chunks.enumerate() {
        active(h)?;
        progress(i, total, "capturing");
        let archive = out.join(format!("run-{i:02}"));
        fs::create_dir(&archive).map_err(err)?;
        // Studio permits up to four visual captures per process. Repeat the
        // baseline tick in each match and require the same simulation state.
        let group: Vec<_> = std::iter::once(BEFORE)
            .chain(group.iter().copied())
            .collect();
        let end = (group.last().copied().unwrap_or(BEFORE) + 6)
            .max(FIRST + opt.delay() + 3)
            .max(26);
        let trial = game.trial(h, clip, opt, &group, end, &archive)?;
        let (_, probe) = verify(&archive, clip, opt, &group, end)?;
        for tick in group {
            active(h)?;
            if tick == BEFORE && i != 0 {
                let previous: &Baseline = baseline.as_ref().ok_or("Missing pre-trigger state")?;
                if probe["captureHashes"][tick.to_string()] != previous.state {
                    return Err("Pre-trigger simulation hash differs across capture groups".into());
                }
                let repeat: Value =
                    storage::load(&trial.0.join("frame-0012-visual.json"), 4 << 20)?;
                if repeat["geometry"] != previous.geometry {
                    return Err("Camera changed across trials".into());
                }
                // Use the baseline from this exact launch for color deltas.
                let readback = Readback::open(&trial.0, &archive, tick, &probe)?;
                analyze(readback, clip, opt, &mut baseline, &mut issues)?;
                continue;
            }
            let readback = Readback::open(&trial.0, out, tick, &probe)?;
            let mut measured = analyze(readback, clip, opt, &mut baseline, &mut issues)?;
            measured["run"] = json!(i);
            captures.push(measured);
        }
    }
    // A successful launch alone does not prove the renderer used the GLB.
    // Rescale the same model in a second offline control and compare coverage
    // before the first effect tick. A missing model or fallback cannot pass.
    let mut model_proof = Value::Null;
    if let Some(unit) = &opt.unit_glb {
        active(h)?;
        let mut small = opt.clone();
        let half = unit.size / 2;
        small.unit_glb.as_mut().unwrap().size = half;
        let archive = out.join("check-model");
        fs::create_dir(&archive).map_err(err)?;
        let trial = game.trial(h, clip, &small, &[BEFORE], 26, &archive)?;
        let (_, probe) = verify(&archive, clip, &small, &[BEFORE], 26)?;
        let readback = Readback::open(&trial.0, &archive, BEFORE, &probe)?;
        let control = analyze(readback, clip, &small, &mut None, &mut issues)?;
        let n = int(&captures[0]["target"], "body_pixels", 0);
        let k = int(&control["target"], "body_pixels", 0);
        let passed = k > 0 && n > k * 2;
        if !passed {
            issues.push(
                "GPU body coverage did not respond to GLB size. Model loading unconfirmed.".into(),
            )
        }
        model_proof = json!({"file":unit.source,"sha256":unit.sha256,"mask":unit.mask_sha256,"sizes":[unit.size,half],
            "body_pixels":[n,k],"body_bounds":[captures[0]["target"]["body_bounds"],control["target"]["body_bounds"]],"passed":passed});
    }
    let performance = if opt.performance {
        active(h)?;
        progress(runs, total, "measuring");
        let archive = out.join("performance");
        fs::create_dir(&archive).map_err(err)?;
        let end = (last + 14).max(108);
        let _trial = game.trial(h, clip, opt, &[], end, &archive)?;
        perf(&archive, clip, opt, end)?
    } else {
        Value::Null
    };
    let samples = captures.iter().filter(|v| v["phase"] == "sample");
    let peak = samples
        .clone()
        .max_by_key(|v| int(v, "changed_vs_before", 0))
        .ok_or("Missing animation samples")?;
    let max_simultaneous = samples
        .clone()
        .map(|v| int(v, "simultaneous", 0))
        .max()
        .unwrap_or(0);
    let peak_pixels = samples
        .clone()
        .map(|v| int(v, "pixels", 0))
        .max()
        .unwrap_or(0);
    if int(peak, "changed_vs_before", 0) == 0 || int(peak, "changed_world_vs_ground", 0) == 0 {
        issues.push("No sampled frame demonstrated visible effect pixels".into());
    }
    if max_simultaneous < opt.repeats {
        issues.push(format!(
            "Observed {max_simultaneous} simultaneous visible instances, expected {}",
            opt.repeats
        ))
    }
    if opt.unit() && !samples.clone().any(|v| int(v, "over_target", 0) > 0) {
        issues.push(
            "Unit attachment confirmed in simulation but no measured overlap with its body".into(),
        )
    }
    let mut motion = Value::Null;
    if opt.unit() {
        let initial = int(&captures[0]["tracking"], "turret", 0);
        let mut turn = 0;
        let mut distance = 0f64;
        let mut drift = Vec::<f64>::new();
        for c in &captures {
            let u = &c["tracking"];
            let angle = int(u, "turret", 0).abs_diff(initial);
            turn = turn.max(angle.min(256 - angle));
            distance = distance.max(u["offset_cells"].as_f64().unwrap_or(0.));
            if let Some(d) = c["distance_px_estimate"].as_f64() {
                drift.push(d)
            }
        }
        if matches!(opt.motion.as_str(), "move" | "wake") && distance < 0.15 {
            issues.push(
                "Mission accepted but no significant motion measured. Try a longer clip.".into(),
            );
        }
        if opt.motion == "turret" && turn < 4 {
            issues.push("No significant turret rotation measured".into());
        }
        drift.sort_by(f64::total_cmp);
        motion = json!({"mode":opt.motion,"travel_cells":distance,"turn_degrees":turn as f64*360./256.,
            "median_drift_px":drift.get(drift.len()/2),"samples":drift.len()});
    }
    Ok(json!({
        "view":clip.view,"input":clip.filename,"sha256":clip.sha256,"canvas":clip.size,"picture_size":clip.picture,
        "frames":clip.frames.len(),"source_peak_frame":clip.peak,"duration_ms":clip.duration_ms,
        "map_sha256":digest(fixture::map(opt).as_bytes()),"runs":total+usize::from(opt.unit_glb.is_some()),"model_proof":model_proof,"motion":motion,"valid":issues.is_empty(),"issues":issues,
        "strongest":peak["frame"],"screenshot":peak["file"],"peak_pixels":peak_pixels,
        "max_simultaneous":max_simultaneous,"performance":performance,"captures":captures
    }))
}
