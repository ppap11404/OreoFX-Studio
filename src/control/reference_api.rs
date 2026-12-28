// SPDX-License-Identifier: GPL-3.0-only
use super::*;
pub(super) const TOOLS: &[(&str, bool, &str, &str)] = &[
    (
        "reference_analyze",
        true,
        "Measure an image, GIF, APNG, TS SHP with PAL, or PNG directory. Returns an alpha-weighted five-stop gradient and a page of metrics. Optional sequence=true on a numbered PNG loads its siblings. fps fallback 1..300. start is zero-based. count 1..512. Optional matte=[r,g,b] (0..255) removes a solid background. black_matte=true uses black.",
        "path:s! palette:s sequence:b fps:i black_matte:b matte:xyz threshold:i start:i count:i",
    ),
    (
        "reference_compare",
        true,
        "Compare a mapped reference frame and a project frame. mode=pair, overlay or difference. sync=stretch, index or time. offset is signed in reference frames. opacity=0..1. PNG, GIF, APNG, SHP+PAL and PNG folders accepted.",
        "path:s! palette:s sequence:b fps:i black_matte:b matte:xyz threshold:i frame:i sync:s offset:n looping:b mode:s opacity:n width:i draft:b",
    ),
    (
        "reference_export",
        false,
        "Write all measured frames and the gradient to a new workspace JSON or CSV file. For PNG sequences pass a directory or sequence=true on a numbered file.",
        "path:s! palette:s sequence:b fps:i black_matte:b matte:xyz threshold:i out:s!",
    ),
    (
        "reference_match",
        false,
        "Fit project framing or derive editable curves from reference motion. scope=frame or clip. sync=stretch, index or time. scale, center, colors, intensity toggles. signal=brightness, coverage or energy. target=auto, fire, smoke, orb, wave or electric. keys=2..128. strength=0..1. Affects selected channels in one undoable action.",
        "path:s! palette:s sequence:b fps:i black_matte:b matte:xyz threshold:i frame:i sync:s offset:n looping:b width:i draft:b scope:s scale:b center:b colors:b intensity:b signal:s target:s keys:i strength:n",
    ),
];

use crate::reference::{Clip, Fit, Input, LoadOptions, Mode, Stats, Sync, Timing};
use image::{Rgba, RgbaImage, imageops};
use std::path::Component;

impl Host {
    pub(super) fn reference_input(&self, a: &Value) -> Res<Input> {
        let rel = Path::new(a["path"].as_str().ok_or("Expected reference path")?);
        // A directory is only a list of candidates. Bound it to the workspace
        // first, then apply ordinary file checks to every expanded image.
        if !rel
            .components()
            .all(|p| matches!(p, Component::Normal(_) | Component::CurDir))
            || rel.to_string_lossy().contains(':')
        {
            return Err("Use a relative reference path inside the workspace".into());
        }
        let full = self.0.root.join(rel).canonicalize().map_err(err)?;
        if !full.starts_with(&self.0.root) {
            return Err("Outside workspace".into());
        }
        let path = if full.is_dir() {
            full
        } else {
            self.path(a, false, &["png", "apng", "gif", "shp"])?
        };
        let palette = if a["palette"].is_string() {
            Some(self.path(&json!({"path":a["palette"]}), false, &["pal"])?)
        } else {
            None
        };
        let mut input = Input::select(vec![path], palette, a["sequence"] == true)?;
        let check = |p: &Path, extensions: &[&str]| -> Res<PathBuf> {
            let relative = p
                .strip_prefix(&self.0.root)
                .map_err(|_| "Outside workspace")?;
            self.path(&json!({"path":relative}), false, extensions)
        };
        for file in &mut input.files {
            *file = check(file, &["png", "apng", "gif", "shp"])?
        }
        if let Some(pal) = &mut input.palette {
            *pal = check(pal, &["pal"]).map_err(
                |_| "Expected a PAL file in the workspace. Pass palette or supply a matching .pal.",
            )?
        }
        Ok(input)
    }

    pub(super) fn reference_call(
        &self,
        n: &str,
        a: &Value,
        p: &mut Project,
        f: usize,
    ) -> Res<Response> {
        let input = self.reference_input(a)?;
        let compare = n == "reference_compare";
        let width: u32 = field(a, "width", if compare { 384 } else { 192 })?;
        if !(64..=1024).contains(&width) || width % 8 != 0 {
            return Err("Width must be 64..1024, multiple of 8".into());
        }
        if !a["matte"].is_null() && a["black_matte"] == true {
            return Err("Specify matte or black_matte, not both".into());
        }
        let opts = LoadOptions {
            fps: field(a, "fps", p.fps)?,
            threshold: field(a, "threshold", 4)?,
            matte: if a["black_matte"] == true {
                Some([0; 3])
            } else {
                field(a, "matte", None)?
            },
            preview: if compare { width } else { 0 },
        };
        let clip = Clip::load(input, opts, |_, _| !self.0.closed.load(Relaxed))?;
        match n {
            "reference_analyze" => {
                return reply(clip.page(int(a, "start", 0), int(a, "count", 128))?);
            }
            "reference_export" => {
                let dest = self.path(&json!({"path":a["out"]}), true, &["csv", "json"])?;
                clip.export(&dest)?;
                return reply(json!({"saved":a["out"],"profile":clip.profile}));
            }
            _ => {}
        }
        let timing = Timing {
            sync: field(a, "sync", Sync::Stretch)?,
            offset: field(a, "offset", 0_i32)?,
            looping: a["looping"] == true,
        };
        let mode = field(a, "scope", Mode::Clip)?;
        let fit = Fit {
            scale: field(a, "scale", true)?,
            center: field(a, "center", true)?,
            colors: field(a, "colors", false)?,
            intensity: field(a, "intensity", false)?,
            signal: field(a, "signal", Default::default())?,
            target: field(a, "target", Default::default())?,
            keys: int(a, "keys", 14),
            strength: field(a, "strength", 1.)?,
        };
        let mut observations = Vec::new();
        if compare || fit.scale || fit.center {
            let mut q = p.clone();
            if a["draft"] == true {
                q.grid = 128
            }
            let mut lock = self.preview_gpu()?;
            let gpu = super::graphics::gpu(&self.0.gpu, &mut lock, &q)?;
            let (first, last) = if compare || mode == Mode::Frame {
                (f, f)
            } else {
                (q.first, q.last)
            };
            gpu.prepare(&q, first);
            // Sample at least four rendered observations per key if possible.
            // Reference-driven intensity still uses every frame.
            let step = (last - first).div_ceil(fit.keys.clamp(2, 128) * 4).max(1);
            for i in 0..=last {
                if self.0.closed.load(Relaxed) {
                    return Err("Session ended".into());
                }
                if i < first || i != last && (i - first) % step != 0 {
                    gpu.frame_checked(&q, i, 0, || !self.0.closed.load(Relaxed))?;
                    continue;
                }
                let rendered = RgbaImage::from_raw(
                    width,
                    width,
                    gpu.frame_checked(&q, i, width, || !self.0.closed.load(Relaxed))?,
                )
                .ok_or("Invalid framebuffer")?;
                let stats = Stats::rgba(&rendered, opts.threshold);
                if compare {
                    return comparison(a, &clip, timing.index(&clip, p, f), f, rendered, stats);
                }
                observations.push((i, stats.square([width; 2])));
            }
        }
        let report = fit.apply(p, &clip, timing, mode, &observations)?;
        reply(
            json!({"profile":clip.profile,"fit":report,"zoom":p.zoom,"pan":p.pan,"offset":p.offset}),
        )
    }
}

fn comparison(
    a: &Value,
    clip: &Clip,
    index: usize,
    f: usize,
    render: RgbaImage,
    stats: Stats,
) -> Res<Response> {
    let mode = a["mode"].as_str().unwrap_or("pair");
    let opacity: f32 = field(a, "opacity", 0.5)?;
    if !(0.0..=1.).contains(&opacity) {
        return Err("Expected opacity=0..1".into());
    }
    let w = render.width();
    let source = clip.square(index, w)?;
    let mut combined = match mode {
        "pair" => {
            let mut img = RgbaImage::new(w * 2, w);
            imageops::replace(&mut img, &source, 0, 0);
            imageops::replace(&mut img, &render, i64::from(w), 0);
            img
        }
        "difference" | "overlay" => RgbaImage::new(w, w),
        _ => return Err("Expected pair, overlay or difference".into()),
    };
    let (mut alpha_error, mut color_error, mut common, mut union) = (0u64, 0u64, 0u64, 0u64);
    for (i, (u, v)) in source.pixels().zip(render.pixels()).enumerate() {
        let (left, right) = (u.0.map(u32::from), v.0.map(u32::from));
        let delta = left[3].abs_diff(right[3]);
        alpha_error += u64::from(delta);
        let mut rgb = 0_u32;
        for j in 0..3 {
            rgb += (left[j] * left[3]).abs_diff(right[j] * right[3])
        }
        color_error += u64::from(rgb);
        common += u64::from(left[3].min(right[3]));
        union += u64::from(left[3].max(right[3]));
        if mode == "difference" {
            // Cyan = missing from the project. Amber = project overshoots.
            // Gray marks color differences at equal opacity.
            let light = (0..3).map(|j| left[j].abs_diff(right[j])).sum::<u32>()
                * left[3].min(right[3])
                / 765;
            let x = if left[3] > right[3] {
                [
                    light as u8,
                    (light + delta) as u8,
                    (light + delta) as u8,
                    255,
                ]
            } else {
                [
                    (light + delta) as u8,
                    (light + delta * 3 / 5) as u8,
                    light as u8,
                    255,
                ]
            };
            combined.put_pixel(i as u32 % w, i as u32 / w, Rgba(x));
        } else if mode == "overlay" {
            let mut src = u.0;
            src[3] = (src[3] as f32 * opacity).round() as u8;
            combined.put_pixel(
                i as u32 % w,
                i as u32 / w,
                Rgba(crate::reference::source_over(v.0, src)),
            )
        }
    }
    let mut bytes = std::io::Cursor::new(Vec::new());
    combined
        .write_to(&mut bytes, image::ImageFormat::Png)
        .map_err(err)?;
    let base = f64::from(w * w) * 255.;
    let reference = Stats::rgba(&source, clip.profile.threshold);
    Ok((
        json!({"frame":f,"reference_frame":clip.samples[index],"reference":reference,"render":stats,
            "mode":mode,"width":w,"alpha_mae":alpha_error as f64/base,
            "premultiplied_rgb_mae":color_error as f64/(base*765.),
            "alpha_iou":if union==0{1.}else{common as f64/union as f64}
        }),
        Some(bytes.into_inner()),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reference::Temp;

    #[test]
    fn reference_tools_measure_match_export_and_undo_with_workspace_checks() {
        let dir = Temp::new();
        let workspace = dir.path("工作区");
        let frames = workspace.join("序列");
        fs::create_dir_all(&frames).unwrap();
        for i in 9..=11 {
            let mut img = RgbaImage::from_pixel(7, 7, Rgba([10, 18, 30, 255]));
            if i == 10 {
                img.put_pixel(2, 3, Rgba([178, 150, 48, 255]))
            }
            img.save(frames.join(format!("焰{i}.png"))).unwrap();
        }
        fs::copy(frames.join("焰9.png"), dir.path("outside.png")).unwrap();
        let host = Host::new(&workspace, false, None).unwrap();
        let source = json!({"path":"序列","matte":[10,18,30],"start":1,"count":1});
        let (analysis, _) = host.call("reference_analyze", &source).unwrap();
        assert_eq!(analysis["profile"]["frame_count"], 3);
        assert_eq!(analysis["profile"]["corner_matte"], json!([10, 18, 30]));
        assert_eq!(analysis["profile"]["first_visible"], 1);
        assert_eq!(analysis["profile"]["last_visible"], 1);
        assert_eq!(analysis["frames"][0]["source_number"], 10);
        assert_eq!(analysis["frames"][0]["bounds"], json!([2, 3, 1, 1]));
        assert_eq!(analysis["next_start"], 2);
        let export = json!({"path":"序列/焰9.png","sequence":true,"out":"参考.csv"});
        host.call("reference_export", &export).unwrap();
        assert_eq!(
            fs::read_to_string(workspace.join("参考.csv"))
                .unwrap()
                .lines()
                .count(),
            4
        );
        assert!(host.call("reference_export", &export).is_err());
        let original = host.view().unwrap().p;
        let apply = json!({"path":"序列","target":"fire","matte":[10,18,30],"scale":false,"center":false,"colors":true,"intensity":true,"keys":8});
        let (fit, _) = host.call("reference_match", &apply).unwrap();
        assert!(fit["fit"]["keys"].as_u64().unwrap() >= 3);
        let edited = host.view().unwrap().p;
        assert_ne!(edited.flame, original.flame);
        assert_eq!(edited.curves[0].percent(edited.first), 0);
        assert_eq!(edited.curves[0].percent(edited.last), 0);
        assert_eq!(
            edited.curves[0].sample((edited.first + edited.last) as f32 * 0.5),
            100.
        );
        host.call("undo", &json!({})).unwrap();
        assert!(host.view().unwrap().p == original);
        for path in [
            json!("../outside.png"),
            json!("../"),
            json!(dir.path("outside.png")),
            json!("序列/../../outside.png"),
        ] {
            assert!(
                host.call("reference_analyze", &json!({"path":path}))
                    .is_err()
            );
        }
        assert!(
            host.call(
                "reference_analyze",
                &json!({"path":"序列","matte":[256,0,0]})
            )
            .is_err()
        );
        assert!(
            host.call(
                "reference_analyze",
                &json!({"path":"序列","matte":[1,2,3],"black_matte":true})
            )
            .is_err()
        );
        assert!(
            host.call(
                "reference_export",
                &json!({"path":"序列","out":"../export.json"})
            )
            .is_err()
        );
        assert!(!dir.path("export.json").exists());
        let ro = Host::new(&workspace, true, None).unwrap();
        assert!(ro.call("reference_analyze", &source).is_ok());
        assert!(ro.call("reference_match", &apply).is_err());
        assert!(
            ro.call("reference_export", &json!({"path":"序列","out":"new.csv"}))
                .is_err()
        );
        assert!(!workspace.join("new.csv").exists());
    }

    #[test]
    fn difference_and_overlay_use_straight_alpha_and_distinguish_silhouettes() {
        let dir = Temp::new();
        let path = dir.path("ref.png");
        let mut img = RgbaImage::new(2, 2);
        img.put_pixel(0, 0, Rgba([255; 4]));
        img.put_pixel(1, 1, Rgba([255, 0, 0, 255]));
        img.save(&path).unwrap();
        let clip = Clip::load(
            Input::select(vec![path], None, false).unwrap(),
            LoadOptions::default(),
            |_, _| true,
        )
        .unwrap();
        let mut other = RgbaImage::new(2, 2);
        other.put_pixel(1, 0, Rgba([255; 4]));
        other.put_pixel(1, 1, Rgba([0, 255, 0, 255]));
        let draw = |mode: &str| {
            let (report, bytes) = comparison(
                &json!({"mode":mode,"opacity":0.5}),
                &clip,
                0,
                0,
                other.clone(),
                Stats::rgba(&other, 4),
            )
            .unwrap();
            assert_eq!(report["alpha_mae"], 0.5);
            assert!((report["alpha_iou"].as_f64().unwrap() - 1. / 3.).abs() < 1e-6);
            image::load_from_memory(&bytes.unwrap()).unwrap().to_rgba8()
        };
        let diff = draw("difference");
        assert_eq!(diff.get_pixel(0, 0).0, [0, 255, 255, 255]);
        assert_eq!(diff.get_pixel(1, 0).0, [255, 153, 0, 255]);
        assert_eq!(diff.get_pixel(1, 1).0, [170, 170, 170, 255]);
        assert_eq!(draw("pair").dimensions(), (4, 2));
        assert_eq!(draw("overlay").get_pixel(1, 1).0, [128, 127, 0, 255]);
    }

    #[test]
    #[ignore = "requires a GPU"]
    fn reference_frame_fit_reduces_measured_error() {
        let dir = Temp::new();
        let host = Host::new(&dir.0, false, None).unwrap();
        host.call("project_create", &json!({"preset":6})).unwrap();
        let (_, png) = host
            .call(
                "preview_frame",
                &json!({"frame":24,"width":192,"draft":true}),
            )
            .unwrap();
        fs::write(dir.path("参考.png"), png.unwrap()).unwrap();
        let args =
            json!({"path":"参考.png","frame":24,"width":192,"draft":true,"mode":"difference"});
        let error = || {
            host.call("reference_compare", &args).unwrap().0["alpha_mae"]
                .as_f64()
                .unwrap()
        };
        assert_eq!(error(), 0.);
        let p = host.view().unwrap().p;
        host.call(
            "parameter_set",
            &json!({"values":{"zoom":p.zoom*0.75,"pan":p.pan+0.22,"offset":p.offset-0.11}}),
        )
        .unwrap();
        let before = error();
        let (report, _) = host
            .call(
                "reference_match",
                &json!({"path":"参考.png","frame":24,"width":192,"draft":true,"scope":"frame"}),
            )
            .unwrap();
        assert_eq!(report["fit"]["matched"], 1);
        let after = error();
        println!("Reference frame 24 alpha MAE {before:.6} -> {after:.6}");
        assert!(before > 0.001 && after < before * 0.3);
        host.call("undo", &json!({})).unwrap();
        assert_eq!(error(), before);
    }
}
