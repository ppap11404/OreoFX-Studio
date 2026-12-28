// SPDX-License-Identifier: GPL-3.0-only
//! Open an output as one clip or a direction set. A manifest never grants
//! arbitrary file access. Resolve every member relative to its checked root.
use super::*;
use serde::Deserialize;

#[derive(Deserialize, Serialize)]
pub(super) struct Header {
    pub first: usize,
    pub last: usize,
    pub fps: u16,
    pub size: u32,
    pub clockwise: bool,
    pub step: f32,
    pub sun_degrees: Option<f32>,
    pub directions: Vec<Direction>,
}
#[derive(Deserialize, Serialize)]
pub(super) struct Direction {
    pub file: String,
    pub index: usize,
    pub angle: f32,
    pub offset: f32,
}

pub(super) struct AssetSet {
    pub info: Option<Header>,
    pub inputs: Vec<Input>,
}
impl AssetSet {
    pub fn open(h: &Host, a: &Value) -> Res<Self> {
        if let Some(palette) = a.get("palette") {
            normal(palette)?;
        }
        let entry = normal(&a["path"])?;
        let root = h.0.root.join(entry).canonicalize().map_err(err)?;
        if !root.starts_with(&h.0.root) {
            return Err("Outside workspace".into());
        }
        let single = |args: &Value| -> Res<Self> {
            Ok(Self {
                info: None,
                inputs: vec![h.reference_input(args)?],
            })
        };
        let parent = if root.is_dir() {
            if !root.join("directions.json").try_exists().map_err(err)? {
                if root.join("FX.shp").try_exists().map_err(err)? {
                    let mut args = a.clone();
                    args["path"] = json!(entry.join("FX.shp"));
                    return single(&args);
                }
                return single(a);
            }
            entry
        } else if entry
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case("directions.json"))
        {
            entry.parent().ok_or("Missing directions directory")?
        } else {
            return single(a);
        };
        if a.get("palette").is_some() || a["sequence"] == true {
            return Err("Direction sets derive format from their own manifest".into());
        }
        let path = h.path(
            &json!({"path":parent.join("directions.json")}),
            false,
            &["json"],
        )?;
        if fs::metadata(&path).map_err(err)?.len() > 128 * 1024 {
            return Err("Direction manifest is too large".into());
        }
        let info: Header =
            serde_json::from_reader(std::io::BufReader::new(fs::File::open(path).map_err(err)?))
                .map_err(err)?;
        let n = info.directions.len();
        let step = 360. / n.max(1) as f32;
        if !matches!(n, 8 | 16 | 32)
            || info.first > info.last
            || info.last >= project::MAX_FRAMES
            || !(1..=300).contains(&info.fps)
            || !(1..=8192).contains(&info.size)
            || (info.step - step).abs() > 1e-3
            || !info.step.is_finite()
            || info.sun_degrees.is_some_and(|v| !v.is_finite())
            || n * (info.last + 1 - info.first) > 131072
            || (info.last + 1 - info.first) as u64 * n as u64 * u64::from(info.size).pow(2)
                > 4_294_967_296
        {
            return Err("Invalid or oversized directions manifest".into());
        }
        let mut inputs = Vec::new();
        let initial = info.directions[0].angle;
        let files = info.directions[0].file.ends_with(".png");
        for (i, item) in info.directions.iter().enumerate() {
            let name = if files {
                format!("D{i:02}.png")
            } else {
                format!("D{i:02}")
            };
            let offset = step * i as f32 * if info.clockwise { 1. } else { -1. };
            let angle_error = (item.angle - initial - offset + 180.).rem_euclid(360.) - 180.;
            if item.index != i
                || item.file != name
                || !item.angle.is_finite()
                || !item.offset.is_finite()
                || !(0.0..=360.).contains(&item.angle)
                || (item.offset - offset).abs() > 1e-3
                || angle_error.abs() > 1e-3
            {
                return Err(format!(
                    "Invalid direction file, angle, index or offset at D{i:02}"
                ));
            }
            let input = h.reference_input(&json!({"path":parent.join(name)}))?;
            if files && input.files.len() != 1
                || !files && input.files.len() != info.last + 1 - info.first
            {
                return Err(format!("Direction member count mismatch at D{i:02}"));
            }
            if !files
                && input.files.iter().enumerate().any(|(index, path)| {
                    path.file_name()
                        .is_none_or(|s| !s.eq_ignore_ascii_case(&format!("FX_{index:03}.png")))
                })
            {
                return Err(format!(
                    "Direction sequence at D{i:02} must start at FX_000.png"
                ));
            }
            inputs.push(input);
        }
        Ok(Self {
            info: Some(info),
            inputs,
        })
    }
}
