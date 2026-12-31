// SPDX-License-Identifier: GPL-3.0-only
//! Resolve input files inside the session. Source suffixes are a shared clock,
//! never separate zero-based clocks per layer.
use super::*;
use image::{ImageDecoder, RgbaImage, codecs::png::PngDecoder};
use sha2::{Digest, Sha256};
use std::io::Cursor;

pub(super) struct Input {
    pub name: String,
    pub dir: PathBuf,
    pub files: Vec<String>,
    pub first: u32,
    pub len: usize,
    pub size: [u32; 2],
    pub anchor: [f64; 2],
    pub scale: f64,
    pub stage: String,
    pub pass: u8,
    pub sensitivity: String,
    pub weight: f64,
}
impl Input {
    pub fn last(&self) -> u32 {
        self.first + self.len as u32 - 1
    }
    pub fn image(&self, index: usize, known_hash: Option<&str>) -> Res<(RgbaImage, String)> {
        let name = &self.files[index];
        let path = storage::child(&self.dir, name)?;
        let bytes = png_bytes(&path)?;
        let hash = hash_bytes(&bytes);
        if known_hash.is_some_and(|s| s != hash) {
            return Err(format!("Source changed during bake: {name}"));
        }
        let img = decode(&bytes, self.size).map_err(|e| format!("{name}: {e}"))?;
        Ok((img, hash))
    }
}
pub(super) fn hash_bytes(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
pub(super) fn png_bytes(path: &Path) -> Res<Vec<u8>> {
    if path.metadata().map_err(err)?.len() > 96 << 20 {
        return Err("PNG file exceeds 96 MiB".into());
    }
    fs::read(path).map_err(err)
}
fn decoder(bytes: &[u8]) -> Res<PngDecoder<Cursor<&[u8]>>> {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(192 << 20);
    let d = PngDecoder::with_limits(Cursor::new(bytes), limits).map_err(err)?;
    let (w, h) = d.dimensions();
    if w * h > 16 << 20 || !d.color_type().has_alpha() || d.is_apng().map_err(err)? {
        return Err("Use individual transparent PNG frames, maximum 8192 per side and 16 Mi pixels per image".into());
    }
    Ok(d)
}
pub(super) fn decode(bytes: &[u8], expected: [u32; 2]) -> Res<RgbaImage> {
    let d = decoder(bytes)?;
    if d.dimensions() != expected.into() {
        return Err("Canvas changed. Use one fixed canvas per layer.".into());
    }
    Ok(image::DynamicImage::from_decoder(d)
        .map_err(err)?
        .into_rgba8())
}
fn sequence(dir: &Path, requested: Option<&str>) -> Res<(String, BTreeMap<u32, String>)> {
    let mut names = BTreeMap::new();
    let mut prefix = requested.map(String::from);
    for item in fs::read_dir(dir).map_err(err)? {
        let item = item.map_err(err)?;
        let path = item.path();
        if !path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("png"))
        {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or("Invalid source filename")?;
        let base = stem.trim_end_matches(|c: char| c.is_ascii_digit());
        if base == stem || requested.is_some_and(|s| s != base) {
            continue;
        }
        if !item.file_type().map_err(err)?.is_file() {
            return Err("Sequence must contain regular PNG files".into());
        }
        if prefix.as_deref().is_some_and(|s| s != base) {
            return Err(format!(
                "Multiple sequences in one directory. Specify prefix, e.g. {base:?}"
            ));
        }
        prefix.get_or_insert_with(|| base.to_owned());
        let id = stem[base.len()..].parse::<u32>().map_err(err)?;
        if id > 16_000_000 {
            return Err("Frame index exceeds 16000000".into());
        }
        if names
            .insert(id, item.file_name().to_string_lossy().into())
            .is_some()
        {
            return Err(format!("Duplicate frame number {id}"));
        }
        if names.len() > MAX_INPUT_FRAMES {
            return Err("Too many source PNGs".into());
        }
    }
    if names.is_empty() {
        return Err("No numbered PNG sequence found".into());
    }
    Ok((prefix.unwrap(), names))
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Motion {
    rate: Option<f64>,
    space: Option<String>,
    origin: Option<[f64; 2]>,
    impact: Option<u32>,
    #[serde(rename = "loop")]
    loop_range: Option<[u32; 2]>,
    columns: Vec<String>,
    rings: Vec<Vec<f64>>,
}
/// Compact companion channels for a WGSL effect, independently of the atlas
/// frame mapping. Expose the maximum residual when the game key cap is hit.
fn curve(points: &[[f64; 2]]) -> Value {
    let mut keep = BTreeSet::from([0, points.len() - 1]);
    let mut residual;
    loop {
        residual = 0.;
        let mut mid = 0;
        for (&i, &j) in keep.iter().zip(keep.iter().skip(1)) {
            let [a, y] = points[i];
            let [b, z] = points[j];
            for (idx, [t, v]) in points.iter().enumerate().take(j).skip(i + 1) {
                let d = (v - y - (z - y) * (t - a) / (b - a)).abs();
                if d > residual {
                    residual = d;
                    mid = idx;
                }
            }
        }
        if keep.len() >= 32 || residual < 1e-6 {
            break;
        }
        keep.insert(mid);
    }
    json!({"keys":keep.into_iter().map(|i|points[i]).collect::<Vec<_>>(),"max_error":residual})
}
impl Motion {
    fn companion(&self, c: &Clock) -> Res<Value> {
        let mut channels = BTreeMap::new();
        if !self.rings.is_empty() {
            if self.columns.first().map(String::as_str) != Some("frame")
                || self.columns.len() > 32
                || self.columns.iter().collect::<BTreeSet<_>>().len() != self.columns.len()
                || self.rings.len() > MAX_INPUT_FRAMES
                || self.rings.iter().any(|r| {
                    r.len() != self.columns.len()
                        || r[0].fract() != 0.
                        || !(0.0..=16_000_000.0).contains(&r[0])
                        || r.iter().any(|v| v.abs() > 1e9)
                })
                || self.rings.windows(2).any(|w| w[0][0] >= w[1][0])
            {
                return Err(
                    "Invalid motion columns/rings. Start with frame and strictly increasing rows."
                        .into(),
                );
            }
            for (i, label) in self.columns.iter().enumerate().skip(1) {
                let points: Vec<_> = self
                    .rings
                    .iter()
                    .filter_map(|r| {
                        let id = r[0] as u32;
                        (c.first..=c.last)
                            .contains(&id)
                            .then(|| [c.position(id), r[i]])
                    })
                    .collect();
                if !points.is_empty() {
                    channels.insert(label, curve(&points));
                }
            }
        }
        Ok(
            json!({"space":self.space,"origin":self.origin,"loop_hint":self.loop_range,"channels":channels}),
        )
    }
}

fn check_geometry(layer: &Input, radius: f64) -> Res<()> {
    if !(0.0001..=1024.).contains(&layer.scale)
        || !(0.05..=20.).contains(&layer.weight)
        || !matches!(layer.stage.as_str(), "world" | "body" | "ground")
        || !matches!(
            layer.sensitivity.as_str(),
            "none" | "shake" | "flash" | "distortion"
        )
        || layer.pass > 3
        || layer.anchor.iter().zip(layer.size).any(|(&a, d)| {
            !(-65536.0..=65536.0).contains(&a)
                || a.abs().max((a - d as f64).abs()) * layer.scale > 65536.
                || d as f64 * layer.scale / (60. * radius) > 32.
        })
    {
        return Err(format!(
            "Invalid anchor, stage, pass, sensitivity or scale for {}. Keep the rendered half extent under 32 radii.",
            layer.name
        ));
    }
    Ok(())
}
fn project_layer(mut p: Project, req: &Request) -> Res<(Box<Project>, Input)> {
    let first = req.first.map(|i| i as usize).unwrap_or(p.first);
    let last = req.last.map(|i| i as usize).unwrap_or(p.last);
    // Taking the current view does not rotate world lighting or mutate the editor.
    p.yaw = (p.yaw + p.scene.angle()).rem_euclid(360.);
    p.scene.faces = 1;
    p.scene.view = 0;
    if !p.valid() || !p.visible() || first > last || last >= p.frames {
        return Err("Check visible layers, project fields and frame interval".into());
    }
    let input = Input {
        name: "Studio".into(),
        dir: PathBuf::new(),
        files: vec![],
        first: first as u32,
        len: last - first + 1,
        size: [p.size; 2],
        anchor: req.anchor.unwrap_or([p.size as f64 / 2.; 2]),
        scale: req.scale.unwrap_or(1.),
        stage: "world".into(),
        pass: 0,
        sensitivity: "none".into(),
        weight: 1.,
    };
    Ok((Box::new(p), input))
}
pub(super) fn plan(h: &Host, mut req: Request, active: &Project) -> Res<Plan> {
    if req.project.is_some() && !req.layers.is_empty() {
        return Err("Choose project or layers, not both".into());
    }
    let motion: Motion = if let Some(file) = &req.motion {
        storage::load(&h.path(&json!({"path":file}), false, &["json"])?, 8 << 20)?
    } else {
        Motion::default()
    };
    let mut warnings = Vec::new();
    let mut layers = Vec::new();
    let mut project = None;
    if req.layers.is_empty() {
        let p = if let Some(path) = &req.project {
            crate::editor::load_project(&h.path(&json!({"path":path}), false, &["json"])?)?
        } else {
            active.clone()
        };
        if p.scene.faces > 1 {
            warnings.push("Baking the selected camera view only.".into());
        }
        let (p, layer) = project_layer(p, &req)?;
        project = Some(p);
        layers.push(layer);
    } else {
        let mut seen = BTreeSet::new();
        for (i, options) in req.layers.iter().enumerate() {
            let dir = storage::directory(h, &options.directory, false)?;
            let (prefix, files) = sequence(&dir, options.prefix.as_deref())?;
            let name = options
                .name
                .clone()
                .unwrap_or_else(|| format!("Layer{:02}", i + 1));
            if storage::key(&name)?.len() > 32 || !seen.insert(name.to_ascii_lowercase()) {
                return Err("Layer names must be distinct ASCII IDs, at most 32 characters".into());
            }
            let first = (*files.first_key_value().unwrap().0).max(req.first.unwrap_or(0));
            let last = (*files.last_key_value().unwrap().0).min(req.last.unwrap_or(u32::MAX));
            if first > last {
                return Err(format!("No frames of {name} inside the requested interval"));
            }
            let count = (last - first + 1) as usize;
            if count > MAX_INPUT_FRAMES {
                return Err("PNG interval too long".into());
            }
            let names: Vec<_> = (first..=last)
                .map(|id| {
                    files
                        .get(&id)
                        .cloned()
                        .ok_or_else(|| format!("Missing frame {id} in {name}"))
                })
                .collect::<Res<_>>()?;
            let bytes = png_bytes(&storage::child(&dir, &names[0])?)?;
            let (w, height) = decoder(&bytes)?.dimensions();
            let matches = motion.space.as_ref().is_none_or(|space| {
                space.eq_ignore_ascii_case(prefix.trim_end_matches(['-', '_', '.']))
                    || dir
                        .file_name()
                        .is_some_and(|s| s.eq_ignore_ascii_case(space))
            });
            let anchor=options.anchor.or(req.anchor).or(motion.origin.filter(|_|matches))
                .unwrap_or_else(||{
                    if motion.origin.is_some()&&!matches {warnings.push(format!("{name}: ignored origin from a different motion space. Using canvas center. Set anchor explicitly."));}
                    [w as f64/2.,height as f64/2.]
                });
            layers.push(Input {
                name,
                dir,
                files: names,
                first,
                len: count,
                size: [w, height],
                anchor,
                scale: options.scale.or(req.scale).unwrap_or(1.),
                stage: options.stage.clone().unwrap_or_else(|| "world".into()),
                pass: options.pass.unwrap_or(0),
                sensitivity: options.sensitivity.clone().unwrap_or_else(|| "none".into()),
                weight: options.weight.unwrap_or(1.),
            });
        }
    }
    let first = req
        .first
        .unwrap_or_else(|| layers.iter().map(|l| l.first).min().unwrap());
    let last = req
        .last
        .unwrap_or_else(|| layers.iter().map(Input::last).max().unwrap());
    if first > last
        || last > 16_000_000
        || (last - first + 1) as usize > MAX_INPUT_FRAMES
        || layers.iter().map(|l| l.len).sum::<usize>() > MAX_INPUT_FRAMES
        || layers
            .iter()
            .map(|l| l.len as u64 * l.size[0] as u64 * l.size[1] as u64)
            .sum::<u64>()
            > (32u64 << 30)
    {
        return Err(
            "Invalid or oversized bake. At most 20480 inputs and 32 Gi source pixels.".into(),
        );
    }
    let radius = req.radius.unwrap_or(7.);
    let fps = req
        .fps
        .or(motion.rate)
        .or_else(|| project.as_ref().map(|p| f64::from(p.fps)))
        .unwrap_or(30.);
    let ticks_per_second = req.ticks_per_second.unwrap_or(45.);
    if !(0.01..=64.).contains(&radius)
        || !(0.01..=1000.).contains(&fps)
        || !(0.01..=1000.).contains(&ticks_per_second)
    {
        return Err("Expected radius 0.01..64, fps and ticks_per_second 0.01..1000".into());
    }
    for l in &layers {
        check_geometry(l, radius)?;
    }
    let duration = (((last - first + 1) as f64 * ticks_per_second / fps).round() as u32).max(1);
    if duration > 54_000 {
        return Err("Clip exceeds 54000 logical ticks. Trim or split the input.".into());
    }
    req.keep.sort_unstable();
    req.keep.dedup();
    if req
        .keep
        .iter()
        .any(|i| !layers.iter().any(|l| (l.first..=l.last()).contains(i)))
    {
        return Err("A required frame falls outside all input layers".into());
    }
    let clock = Clock {
        first,
        last,
        fps,
        ticks_per_second,
        duration,
        impact: req.impact.or(motion.impact),
        keep: req.keep,
    };
    if clock.impact.is_some_and(|id| !(first..=last).contains(&id)) {
        warnings.push("Impact outside clip. No trigger was retimed.".into());
    }
    let extra = motion.companion(&clock)?;
    let mut tiers = Vec::new();
    for t in req
        .tiers
        .unwrap_or_else(|| TIERS.map(str::to_string).to_vec())
    {
        let budget = Budget::get(&t, req.budgets.remove(&t).unwrap_or_default())?;
        if tiers.iter().any(|(name, _)| *name == t) {
            return Err("Duplicate tier".into());
        }
        tiers.push((t, budget));
    }
    if !req.budgets.is_empty() {
        return Err("Unused budget. Include its tier in tiers.".into());
    }
    let detail = req
        .detail
        .map(|o| o.resolve(&layers, &tiers, &mut warnings))
        .transpose()?;
    let effect = req.effect.unwrap_or_else(|| "BakedFX".into());
    let binding = binding_for(
        &effect,
        req.binding,
        layers.iter().any(|l| l.stage != "ground"),
    )?;
    Ok(Plan {
        project,
        layers,
        clock,
        radius,
        tiers,
        effect,
        binding,
        warnings,
        motion: extra,
        detail,
    })
}
