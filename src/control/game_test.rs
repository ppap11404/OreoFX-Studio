// SPDX-License-Identifier: GPL-3.0-only
//! Offline, fixed-fixture integration with the real Oreo.exe Studio protocol.
//! This is a background tool, not an alternate renderer. Unavailable or
//! incompatible engines must never turn a Studio preview into a pass.
use super::*;
use std::io::{Read as _, Write as _};

#[path = "../../tools/oreo-game-test/capture.rs"]
mod capture;
#[path = "../../tools/oreo-game-test/engine.rs"]
mod engine;
#[path = "../../tools/oreo-game-test/fixture.rs"]
mod fixture;
#[path = "../../tools/oreo-game-test/footprint.rs"]
mod footprint;
#[path = "../../tools/oreo-game-test/input.rs"]
mod input;
#[path = "../../tools/oreo-game-test/tune.rs"]
mod tune;
use engine::Game;
use input::Clip;
pub(super) use tune::tune;

pub(super) const TOOLS: &[(&str, bool, &str, &str)] = &[
    (
        "game_test_info",
        true,
        "Check the trusted offline Solo installation without starting it. With path (a report folder), read measured results. preview=true returns a real game screenshot for view/frame (defaults to the strongest captured frame), or phase=before/after.",
        "path:s view:i frame:i preview:b phase:s",
    ),
    (
        "effect_game_tune",
        false,
        "Measure and improve an active single-view snapshot in the approved local muted Oreo.exe. Re-render, compare game-only pixel contrast against the pre-trigger screen and optionally target width_cells. Retain best verified JSON/APNG. Does not alter the source. 1..4 attempts. Poll render_status. Verify met, valid, winner and report.",
        "out:s! terrain:s motion:s mount:s frames:indices divisor:i attempts:i min_delta:n width_cells:n size:size",
    ),
    (
        "effect_game_test",
        false,
        "Launch the approved, muted local Oreo.exe in a private offline test match. path is a workspace APNG or directions folder. out must be new. terrain=water/grass/snow/night, mount=cell/unit. Unit motion=static/move/wake (ship, water)/turret (land). Optional unit_glb workspace GLB with body node and companion mask. The engine tests two ModelSize values and compares measured geometry. model_size in leptons. Trajectory verified against the simulation. Up to 10 zero-based frames and 8 views. divisor=1..8 sets PictureSize. Cell stress tests allow repeats=1..3 and interval ticks. performance defaults true. Poll render_status, check valid and issues, then game_test_info.",
        "path:s! out:s! terrain:s frames:indices views:indices divisor:i performance:b repeats:i interval:i mount:s motion:s unit_glb:s model_size:i",
    ),
];

const SCHEMA: &str = "OreoFX.game-test.1";
const BEFORE: usize = 12;
const FIRST: usize = BEFORE + 1;

#[derive(Debug, Clone, serde::Serialize)]
struct UnitModel {
    source: String,
    size: u32,
    sha256: String,
    mask_sha256: Option<String>,
    #[serde(skip)]
    glb: Arc<Vec<u8>>,
    #[serde(skip)]
    mask: Option<Arc<Vec<u8>>>,
}
impl UnitModel {
    fn load(h: &Host, source: &str, size: u32) -> Res<Self> {
        if !(96..=1536).contains(&size) {
            return Err("model_size in leptons must be 96..1536".into());
        }
        workspace_path(source)?;
        let path = h.path(&json!({"path":source}), false, &["glb"])?;
        let glb = bounded(&path, crate::bench::MAX_FILE)?;
        let model = crate::bench::model::Model::new(
            crate::bench::motion::Source::embedded("unit.glb".into(), glb.clone()),
            None,
        )?;
        if !model.has("node:body") {
            return Err("Oreo unit GLB must have a unique body node".into());
        }
        let mut mask = None;
        let sibling = path.with_extension("mask.png");
        if sibling.exists() {
            let key = storage::relative(h, &sibling)?;
            let safe = h.path(&json!({"path":key}), false, &["png"])?;
            let tex = crate::bench::model::Mask::from_file(&safe)?;
            mask = Some(Arc::new(tex.data.0.to_vec()))
        }
        Ok(Self {
            source: source.into(),
            size,
            sha256: digest(&glb),
            mask_sha256: mask.as_ref().map(|v| digest(v)),
            glb: Arc::new(glb),
            mask,
        })
    }
}
#[derive(Debug, Clone, serde::Serialize)]
struct Options {
    terrain: String,
    mount: String,
    motion: String,
    unit_glb: Option<UnitModel>,
    frames: Vec<usize>,
    views: Vec<usize>,
    divisor: Option<u32>,
    repeats: usize,
    interval: usize,
    performance: bool,
}
impl Options {
    fn parse(a: &Value) -> Res<Self> {
        let list = |key: &str, max: usize, limit: usize| -> Res<Vec<usize>> {
            let mut values: Vec<usize> = field(a, key, vec![])?;
            let n = values.len();
            values.sort_unstable();
            values.dedup();
            if n > max || n != values.len() || values.iter().any(|&v| v >= limit) {
                return Err(format!(
                    "Choose at most {max} distinct {key} in 0..{}",
                    limit - 1
                ));
            }
            Ok(values)
        };
        let opt = Self {
            terrain: field(a, "terrain", "water".to_owned())?,
            mount: field(
                a,
                "mount",
                if a["unit_glb"].is_string() || a.get("motion").is_some_and(|s| s != "static") {
                    "unit"
                } else {
                    "cell"
                }
                .to_owned(),
            )?,
            motion: field(a, "motion", "static".to_owned())?,
            unit_glb: None,
            frames: list("frames", 10, 360)?,
            views: list("views", 8, 32)?,
            divisor: field(a, "divisor", None)?,
            repeats: field(a, "repeats", 1)?,
            interval: field(a, "interval", 0)?,
            performance: field(a, "performance", true)?,
        };
        if !matches!(opt.terrain.as_str(), "water" | "grass" | "night" | "snow")
            || !matches!(opt.mount.as_str(), "cell" | "unit")
        {
            return Err("Expected terrain=water/grass/snow/night, mount=cell/unit".into());
        }
        if a["unit_glb"].is_string() && !opt.unit()
            || a["model_size"].is_number() && !a["unit_glb"].is_string()
        {
            return Err("Specify unit_glb with mount=unit to use model_size".into());
        }
        if !matches!(opt.motion.as_str(), "static" | "move" | "wake" | "turret")
            || opt.motion != "static" && !opt.unit()
            || opt.motion == "wake" && !opt.is_water()
            || opt.motion == "turret" && opt.is_water()
        {
            return Err(
                "Use motion=static, move on a unit, wake on water, or turret on land".into(),
            );
        }
        if !(1..=3).contains(&opt.repeats)
            || opt.interval >= 360
            || opt.repeats == 1 && opt.interval != 0
            || opt.unit() && opt.repeats != 1
        {
            return Err(
                "Use repeats=1..3 on cell or 1 on unit. interval needs repeated cell triggers"
                    .into(),
            );
        }
        if opt.divisor.is_some_and(|v| !(1..=8).contains(&v)) {
            return Err("Expected divisor=1..8".into());
        }
        Ok(opt)
    }
    fn unit(&self) -> bool {
        self.mount == "unit"
    }
    fn is_water(&self) -> bool {
        self.terrain == "water"
    }
    fn target(&self) -> &'static str {
        if self.is_water() { "DEST" } else { "HTNK" }
    }
    fn delay(&self) -> usize {
        (self.repeats - 1) * self.interval
    }
    fn ticks(&self, c: &Clip) -> Vec<usize> {
        let mut ticks = vec![BEFORE];
        if self.frames.is_empty() {
            ticks.extend([FIRST, FIRST + c.peak, FIRST + c.frames.len() - 1]);
        } else {
            ticks.extend(self.frames.iter().map(|&f| FIRST + f));
        }
        // Sample the tick with the strongest weakest copy. This adds a
        // chance to corroborate every requested instance in one GPU frame.
        if self.repeats > 1
            && let Some(t) = (self.delay()..c.frames.len()).max_by_key(|&f| {
                (0..self.repeats)
                    .map(|i| c.frames[f - i * self.interval].alpha)
                    .min()
            })
        {
            ticks.push(FIRST + t);
        }
        ticks.push(FIRST + c.frames.len() + self.delay() + 2);
        ticks.sort_unstable();
        ticks.dedup();
        ticks
    }
}

fn active(h: &Host) -> Res<()> {
    if queue::active(h) {
        Ok(())
    } else {
        Err("Cancelled".into())
    }
}
fn workspace_path(name: &str) -> Res<&Path> {
    if name.is_empty()
        || name.len() > 1024
        || name.contains(['\0', ':', '\r', '\n', '*', '?', '<', '>', '"', '|'])
        || name
            .split(['\\', '/'])
            .any(|p| p.is_empty() || p.ends_with([' ', '.']))
    {
        return Err("Use a normal relative workspace path".into());
    }
    Ok(Path::new(name))
}
fn bounded(path: &Path, limit: u64) -> Res<Vec<u8>> {
    let f = fs::File::open(path).map_err(err)?;
    let meta = f.metadata().map_err(err)?;
    if !meta.is_file() || meta.len() > limit {
        return Err(format!("Expected a file up to {limit} bytes"));
    }
    let mut data = Vec::with_capacity(meta.len() as usize);
    f.take(limit + 1).read_to_end(&mut data).map_err(err)?;
    if data.len() as u64 > limit {
        return Err("File grew during read".into());
    }
    Ok(data)
}
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut s = String::with_capacity(2 * bytes.len());
    for byte in bytes {
        write!(&mut s, "{byte:02x}").unwrap();
    }
    s
}
fn digest(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    hex(&sha2::Sha256::digest(bytes))
}
fn new_bytes(path: &Path, bytes: &[u8]) -> Res<()> {
    storage::write_file(path, |f| f.write_all(bytes).map_err(err))?;
    Ok(())
}

fn info(h: &Host, a: &Value) -> Res<Response> {
    let Some(folder) = a["path"].as_str() else {
        let check = Game::open(&h.0.root).and_then(|g| {
            let busy = g.busy()?;
            Ok(
                json!({"available":!busy && !h.0.ro,"busy":busy,"read_only":h.0.ro,
              "sha256":g.hash,"source":g.source,"executable":"Oreo.exe","preflight_only":true,
              "offline":true,"muted":true,"protocol":1,"terrains":["water","grass","snow","night"],
              "mounts":["cell","unit"],"motions":["static","move","wake","turret"],"max_frames":10,"max_views":8,"max_repeats":3}),
            )
        });
        return reply(
            check.unwrap_or_else(|e| json!({"available":false,"reason":e,"preflight_only":true})),
        );
    };
    workspace_path(folder)?;
    let dir = storage::directory(h, folder, false)?;
    let report: Value = storage::load(&storage::child(&dir, "report.json")?, 2 << 20)?;
    if report["schema"] != SCHEMA {
        return Err("Not an Oreo FX game test directory".into());
    }
    if a["preview"] != true && a["frame"].is_null() && a["view"].is_null() && a["phase"].is_null() {
        return reply(report);
    }
    let view = int(a, "view", int(&report["results"][0], "view", 0));
    if view >= 32 {
        return Err("View out of range".into());
    }
    let row = report["results"]
        .as_array()
        .and_then(|r| r.iter().find(|r| r["view"] == view))
        .ok_or("View not recorded")?;
    if a["preview"] != true && a["frame"].is_null() && a["phase"].is_null() {
        return reply(row.clone());
    }
    let frame = int(a, "frame", int(row, "strongest", 0));
    if frame >= 360 {
        return Err("Frame out of range".into());
    }
    let phase = a["phase"].as_str().unwrap_or("sample");
    if !matches!(phase, "before" | "after" | "sample") || phase != "sample" && !a["frame"].is_null()
    {
        return Err("Use frame or phase=before/after separately".into());
    }
    let capture = row["captures"]
        .as_array()
        .and_then(|r| {
            r.iter()
                .find(|r| r["phase"] == phase && (phase != "sample" || r["frame"] == frame))
        })
        .ok_or("Frame not recorded. Choose a sampled APNG frame.")?;
    let tick = int(capture, "tick", 0);
    if tick == 0
        || tick > 1200
        || phase == "sample" && tick != FIRST + frame
        || phase == "before" && tick != BEFORE
    {
        return Err("Invalid screenshot timestamp".into());
    }
    let value = json!({"view":view,"valid":row["valid"],"issues":row["issues"],"capture":capture});
    if a["preview"] != true {
        return reply(value);
    }
    // Reconstruct the path. Never trust a path embedded in report JSON.
    let file = format!("D{view:02}/frame-{tick:04}.png");
    let bytes = bounded(&storage::child(&dir, &file)?, 16 << 20)?;
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") || digest(&bytes).as_str() != capture["sha256"] {
        return Err("Screenshot has changed since capture".into());
    }
    Ok((value, Some(bytes)))
}

pub(super) fn dispatch(h: &Host, n: &str, a: &Value) -> Res<Response> {
    if n == "game_test_info" {
        return info(h, a);
    }
    if n != "effect_game_test" || h.0.ro {
        return Err("Game tests require a writable session".into());
    }
    let mut opt = Options::parse(a)?;
    if let Some(path) = a["unit_glb"].as_str() {
        opt.unit_glb = Some(UnitModel::load(h, path, field(a, "model_size", 448u32)?)?)
    }
    let source = a["path"].as_str().ok_or("Expected path")?;
    let out = a["out"].as_str().ok_or("Expected out")?;
    workspace_path(out)?;
    let dest = h.path(&json!({"path":out}), true, &[])?;
    let inputs = input::inputs(h, source, &opt.views)?;
    let game = Game::open(&h.0.root)?;
    let count = inputs.len();
    let initial =
        json!({"source":source,"views":count,"offline":true,"muted":true,"stage":"preparing"});
    queue::launch(h, n, &a["out"], initial, move |h| {
        active(h)?;
        let _lock = game.lock()?;
        let mut results = vec![];
        let mut issues = vec![];
        for (
            index,
            input::Selection {
                view,
                path,
                direction,
            },
        ) in inputs.iter().enumerate()
        {
            active(h)?;
            queue::update(h, |j| {
                j["view"] = json!(view);
                j["stage"] = json!("decoding");
            });
            let clip = Clip::open(h, path, *view, &opt)?;
            if let Some(d) = direction
                && (clip.frames.len() != d.frames || clip.size != [d.size, d.size])
            {
                return Err(format!(
                    "D{view:02} does not match the manifest frame count or size"
                ));
            }
            if index == 0 {
                fs::create_dir(&dest).map_err(err)?;
            }
            let dir = dest.join(format!("D{view:02}"));
            fs::create_dir(&dir).map_err(err)?;
            let mut result = capture::run(h, &game, &clip, &opt, &dir, |i, total, stage| {
                queue::update(h, |j| {
                    j["stage"] = json!(stage);
                    j["run"] = json!(i + 1);
                    j["runs"] = json!(total);
                    j["progress"] = json!((index as f64 + i as f64 / total as f64) / count as f64);
                });
            })?;
            result["direction"] = json!(direction);
            for issue in result["issues"].as_array().into_iter().flatten() {
                issues.push(format!(
                    "D{view:02}: {}",
                    issue.as_str().unwrap_or("Unconfirmed result")
                ));
            }
            results.push(result);
        }
        active(h)?;
        let valid = issues.is_empty();
        let report = json!({"schema":SCHEMA,"version":env!("CARGO_PKG_VERSION"),"engine_sha256":game.hash,
            "engine":"Oreo.exe","protocol":1,"offline":true,"muted":true,"seed":1592590337u32,
            "settings":opt,"first_tick":FIRST,"valid":valid,"issues":issues,"results":results});
        storage::new_json(&dest.join("report.json"), &report)?;
        let summaries=results.iter().map(|v|json!({"view":v["view"],"valid":v["valid"],"strongest":v["strongest"],
            "screenshot":v["screenshot"],"motion":v["motion"],"model_proof":v["model_proof"],"peak_pixels":v["peak_pixels"],"max_simultaneous":v["max_simultaneous"],
            "present_fps":v["performance"]["present_fps"]})).collect::<Vec<_>>();
        Ok(json!({"stage":"complete","valid":valid,"issues":issues,
            "report":storage::relative(h,&dest.join("report.json"))?,"results":summaries}))
    })
}

#[cfg(test)]
#[path = "../../tools/oreo-game-test/tests.rs"]
mod tests;
