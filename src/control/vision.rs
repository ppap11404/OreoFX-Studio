// SPDX-License-Identifier: GPL-3.0-only
//! Diagnostics shared by AI search, reference descriptions and post-export QA.
//! No tool in this module mutates a project. A user-requested output is always
//! a new file inside a writable workspace.
use super::*;
use crate::reference::{Clip, Input, LoadOptions, Stats};
use image::{Rgba, RgbaImage};
use serde::Serialize;
use std::io::{BufWriter, Write};

mod compare;
mod film;
mod manifest;
mod metrics;
mod profile;
pub(super) use profile::describe_with;
mod quality;
mod report;
mod scene;
pub(super) mod terrain;
#[cfg(test)]
mod tests;
mod validate;

pub(super) const TOOLS: &[(&str, bool, &str, &str)] = &[
    (
        "analyze_quality",
        true,
        "Diagnose a project clip or samples. Reports contrast, clipping, highlights, radial branches, flow, flicker, drift, fire/smoke color proxies, fade, loop and direction issues. width 64..1024 multiple of 8, default 256. Frame indices inclusive, zero-based. Use full grid for acceptance. start/count page results, out saves full JSON in writable sessions.",
        "first:i last:i frames:indices stride:i width:i draft:b layer:i directions:faces looping:b expect_fade:b threshold:i start:i count:i out:s",
    ),
    (
        "reference_profile",
        true,
        "Describe a reference animation (PNG, APNG, GIF, PNG directory or SHP+PAL) or reopen a saved profile JSON. Optional features subset: timing,bounds,colors,shape,motion,material,events. Center and bounds use original pixels. Fire/smoke and event classes are estimates. start/count page frame measurements. out writes a complete reusable JSON in writable sessions.",
        "path:s! palette:s sequence:b fps:i black_matte:b matte:xyz threshold:i features:strings start:i count:i out:s",
    ),
    (
        "export_validate",
        true,
        "Decode exported pixels from APNG, numbered PNGs, SHP+PAL or a directions directory. Optional source is a matching RGBA animation for dither and palette errors; or compare_project=true (use source_first for subranges). expected accepts frames,width,height,fps,directions,format,looping,fade,max_alpha_mae,max_premultiplied_rgb_mae,max_block_coverage_mae,max_palette_rgb_mae. preview returns the actual frame, with comparison when requested. Optional out saves JSON.",
        "path:s! palette:s sequence:b fps:i threshold:i source:s source_first:i compare_project:b expected:obj preview:b index:i looping:b expect_fade:b start:i count:i out:s",
    ),
    (
        "scene_preview",
        true,
        "Inspect a project or decoded path at game scale. backgrounds: grass,snow,sand,city,water,night,custom (background_path). width/height are pixels per tile. Optional 60x30 grid, [x,y] anchor, tank/bunker or unit_path, mount=muzzle, views and placements ({offset:[x,y],delay,scale,opacity}). Specify frames or inclusive first/last, stride. out saves a new animated .png/.apng in writable sessions. poster selects the frame to return with out. Returns PNG and scene metrics.",
        "path:s palette:s sequence:b fps:i layer:i draft:b frames:indices first:i last:i stride:i index:i poster:i width:i height:i columns:i backgrounds:strings background_path:s background_origin:numbers grid:b marker:b scale:n anchor:numbers pivot:numbers brightness:n placements:objects unit:s unit_path:s unit_palette:s unit_scale:n unit_frame:i unit_frames:indices unit_pivot:numbers mount:s mount_offsets:numbers yaw:n view:i views:indices directions:faces looping:b out:s",
    ),
];

pub(super) fn dispatch(h: &Host, n: &str, a: &Value, p: &Project, f: usize) -> Res<Response> {
    // A read-only session may use reports and previews, never persist them.
    let dest = if a.get("out").is_some() {
        let ext: &[&str] = if n == "scene_preview" {
            &["png", "apng"]
        } else {
            &["json"]
        };
        normal(&a["out"])?;
        Some(h.path(&json!({"path":a["out"]}), true, ext)?)
    } else {
        None
    };
    if n == "scene_preview" {
        return scene::preview(h, a, p, f, dest.as_deref());
    }
    let start = int(a, "start", 0);
    let count = int(a, "count", 32);
    if !(1..=256).contains(&count) {
        return Err("count must be 1..256".into());
    }
    let (mut result, png) = match n {
        "analyze_quality" => (quality::analyze(h, a, p)?, None),
        "reference_profile" => (profile(h, a, p)?, None),
        "export_validate" => validate::validate(h, a, p)?,
        _ => return Err("Unknown diagnostic tool".into()),
    };
    if let Some(frames) = result["frames"].as_array() {
        if start >= frames.len() {
            return Err("start exceeds the frame report".into());
        }
    } else if start != 0 {
        return Err("No frame page for this report".into());
    }
    if let Some(path) = dest {
        write_new(&path, |w| serde_json::to_writer(w, &result).map_err(err))?;
        result["saved"] = a["out"].clone();
    }
    if let Some(frames) = result["frames"].as_array_mut() {
        let n = frames.len();
        let end = (start + count).min(n);
        frames.truncate(end);
        frames.drain(..start);
        result["next_start"] = json!((end < n).then_some(end));
    }
    Ok((result, png))
}

/// Caller supplies ascending samples, not necessarily a complete clip.
pub(super) fn assess(frames: &[(usize, RgbaImage)], looping: bool) -> Res<Value> {
    assess_threshold(frames, looping, 4)
}

/// Fit a draft against the same opacity cutoff used on the reference.
pub(super) fn assess_threshold(
    frames: &[(usize, RgbaImage)],
    looping: bool,
    threshold: u8,
) -> Res<Value> {
    let mut scan = report::Scan::new(threshold);
    for (n, frame) in frames {
        scan.push(*n, frame, None)?;
    }
    scan.finish(looping, !looping, true)
}

/// The full in-memory profile for matching. The MCP surface pages the same data.
pub(super) fn profile(h: &Host, a: &Value, p: &Project) -> Res<Value> {
    profile::describe(h, a, p)
}

fn write_new(path: &Path, f: impl FnOnce(&mut BufWriter<fs::File>) -> Res<()>) -> Res<()> {
    let mut w = BufWriter::new(fs::File::create_new(path).map_err(err)?);
    let result = f(&mut w).and_then(|_| w.flush().map_err(err));
    drop(w);
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}

fn normal(v: &Value) -> Res<&Path> {
    let path = Path::new(v.as_str().ok_or("Expected workspace-relative path")?);
    if path.as_os_str().is_empty()
        || path.to_string_lossy().contains([':', '\0'])
        || path.components().any(|s| {
            !matches!(
                s,
                std::path::Component::Normal(_) | std::path::Component::CurDir
            )
        })
    {
        return Err("Expected workspace-relative path".into());
    }
    Ok(path)
}

fn options(a: &Value, p: &Project) -> Res<LoadOptions> {
    if !a["matte"].is_null() && a["black_matte"] == true {
        return Err("Specify matte or black_matte, not both".into());
    }
    if a.get("palette").is_some() {
        normal(&a["palette"])?;
    }
    let opts = LoadOptions {
        fps: field(a, "fps", p.fps)?,
        threshold: field(a, "threshold", 4)?,
        matte: if a["black_matte"] == true {
            Some([0; 3])
        } else {
            field(a, "matte", None)?
        },
        preview: 0,
    };
    if !(1..=300).contains(&opts.fps) || opts.threshold == 0 {
        return Err("fps must be 1..300, threshold 1..255".into());
    }
    Ok(opts)
}

fn select_frames(a: &Value, first: usize, last: usize, total: usize) -> Res<Vec<usize>> {
    let mut selected = if let Some(frames) = a.get("frames") {
        if ["first", "last", "stride"]
            .iter()
            .any(|s| a.get(*s).is_some())
        {
            return Err("Specify frames or first/last/stride, not both".into());
        }
        read::<Vec<usize>>(frames)?
    } else {
        let lo = int(a, "first", first);
        let hi = int(a, "last", last);
        let step = int(a, "stride", 1);
        if lo > hi || hi >= total || step == 0 || step > project::MAX_FRAMES {
            return Err("Invalid inclusive frame range or stride".into());
        }
        let mut frames = (lo..=hi).step_by(step).collect::<Vec<_>>();
        if frames.last() != Some(&hi) {
            frames.push(hi);
        }
        frames
    };
    selected.sort_unstable();
    selected.dedup();
    if selected.is_empty() || selected.last().is_some_and(|&n| n >= total) {
        return Err("Frame selection out of range".into());
    }
    Ok(selected)
}

fn render_project(p: &Project, a: &Value) -> Res<Project> {
    let mut q = if let Some(id) = a.get("layer") {
        p.solo_export(read(id)?)?
    } else {
        p.clone()
    };
    if a["draft"] == true {
        q.grid = 128;
    }
    Ok(q)
}

// Resize straight RGBA with alpha-weighted RGB to avoid a dark fringe.
fn resample(src: &RgbaImage, w: u32, h: u32) -> RgbaImage {
    if src.dimensions() == (w, h) {
        return src.clone();
    }
    if src.dimensions() == (2 * w, 2 * h) {
        // Exact half-size area filter used by the SHP exporter.
        return RgbaImage::from_fn(w, h, |x, y| {
            let mut c = [0u32; 4];
            for (i, j) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let p = src.get_pixel(2 * x + i, 2 * y + j).0.map(u32::from);
                for k in 0..3 {
                    c[k] += p[k] * p[3];
                }
                c[3] += p[3];
            }
            let a = c[3];
            Rgba(std::array::from_fn(|k| {
                if k == 3 {
                    ((a + 2) / 4) as u8
                } else {
                    ((c[k] + a / 2) / a.max(1)) as u8
                }
            }))
        });
    }
    let mut temp = src.clone();
    for c in temp.pixels_mut() {
        let a = u16::from(c[3]);
        for v in &mut c.0[..3] {
            *v = ((u16::from(*v) * a + 127) / 255) as u8
        }
    }
    let mut out = image::imageops::resize(&temp, w, h, image::imageops::FilterType::Triangle);
    for c in out.pixels_mut() {
        let a = u16::from(c[3]).max(1);
        for v in &mut c.0[..3] {
            *v = ((u16::from(*v) * 255 + a / 2) / a).min(255) as u8;
        }
    }
    out
}

/// Score every frame without retaining every RGBA image. Only the display
/// samples go into the gallery; overall diagnostics use the whole interval.
pub(super) fn score_continuous(
    gpu: &Gpu,
    p: &Project,
    indices: &[usize],
    side: u32,
    looping: bool,
    mut progress: impl FnMut(usize, usize) -> bool,
) -> Res<(motion::Samples, Value)> {
    let mut scan = report::Scan::new(4);
    let mut kept = Vec::with_capacity(indices.len());
    gpu.prepare(p, p.first);
    for i in 0..=p.last {
        let mut active = || progress(i, p.last + 1);
        if !active() {
            return Err("Cancelled".into());
        }
        let bytes = gpu.frame_checked(p, i, if i < p.first { 0 } else { side }, &mut active)?;
        if i < p.first {
            continue;
        }
        let img = RgbaImage::from_raw(side, side, bytes).ok_or("Unexpected score buffer length")?;
        scan.push(i, &img, None)?;
        if indices.binary_search(&i).is_ok() {
            kept.push((i, img))
        }
    }
    let mut data = scan.finish(looping, !looping, true)?;
    if let Some(rows) = data["frames"].as_array_mut() {
        let light_peak = rows
            .iter()
            .max_by(|a, b| {
                let light = |row: &Value| {
                    row["brightness"].as_f64().unwrap_or(0.)
                        * row["coverage"].as_f64().unwrap_or(0.)
                };
                light(a).total_cmp(&light(b))
            })
            .map(|row| row["frame"].clone());
        rows.retain(|row| {
            indices
                .binary_search(&int(row, "frame", usize::MAX))
                .is_ok()
        });
        data["peak_light_frame"] = json!(light_peak);
        data["display_samples"] = json!(indices.len());
    }
    Ok((kept, data))
}
