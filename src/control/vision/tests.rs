// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use crate::reference::Temp;

fn disk(cx: i32, color: [u8; 4]) -> RgbaImage {
    RgbaImage::from_fn(96, 96, |x, y| {
        let r = (x as i32 - cx).pow(2) + (y as i32 - 48).pow(2);
        if r <= 18 * 18 {
            Rgba(color)
        } else {
            Rgba([0; 4])
        }
    })
}

fn sample(root: &Temp) -> Vec<(usize, RgbaImage)> {
    fs::create_dir(root.path("src")).unwrap();
    [
        [255, 100, 50, 255],
        [255, 100, 50, 255],
        [110, 110, 101, 220],
        [110, 110, 101, 100],
        [0; 4],
    ]
    .into_iter()
    .enumerate()
    .map(|(i, color)| {
        let img = disk(38 + i as i32 * 3, color);
        img.save(root.path(&format!("src/FX_{:04}.png", i + 1)))
            .unwrap();
        (i, img)
    })
    .collect()
}
fn has(v: &Value, code: &str) -> bool {
    v["issues"]
        .as_array()
        .unwrap()
        .iter()
        .any(|q| q["code"] == code)
}

#[test]
fn moving_warm_disk_matches_reusable_profile() {
    let dir = Temp::new();
    let frames = sample(&dir);
    let assessed = assess(&frames, false).unwrap();
    let h = Host::new(&dir.0, false, None).unwrap();
    let v = h
        .call(
            "reference_profile",
            &json!({"path":"src","out":"profile.json","fps":25,"count":2}),
        )
        .unwrap()
        .0;
    assert_eq!(v["size"], json!([96, 96]));
    assert_eq!(v["frame_count"], 5);
    assert_eq!(v["next_start"], 2);
    assert_eq!(v["frames"][1]["time_ms"], 40.);
    assert_eq!(v["frames"][0]["center"], json!([38.5, 48.5]));
    assert_eq!(v["frames"][0]["bounds"], json!([20, 30, 37, 37]));
    assert_eq!(v["frames"][1]["mean_rgb"], json!([255, 100, 50]));
    assert!(v["frames"][0]["fire"].as_f64().unwrap() > 0.5);
    assert!(v["frames"][1]["motion"].as_f64().unwrap() > 0.01);
    assert!(
        v["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "warm_to_neutral")
    );
    for k in [
        "bounds",
        "center",
        "brightness",
        "coverage",
        "mean_rgb",
        "fire",
        "smoke",
        "branches",
        "motion",
    ] {
        assert_eq!(v["frames"][1][k], assessed["frames"][1][k]);
    }
    let reduced=h.call("reference_profile",&json!({"path":"profile.json","features":["timing","bounds"],"start":2,"out":"timing.json"})).unwrap().0;
    assert_eq!(reduced["frames"][0]["frame"], 2);
    assert_eq!(reduced["frames"][2]["bounds"], Value::Null);
    assert!(reduced["frames"][0].get("brightness").is_none());
    assert!(reduced["profile"].get("gradient").is_none());
    assert!(reduced.get("events").is_none());
    for bad in [
        json!({"path":"timing.json","features":["colors"]}),
        json!({"path":"src","out":"timing.json"}),
        json!({"path":"src","out":"../x.json"}),
        json!({"path":"src","features":["unknown"]}),
    ] {
        assert!(h.call("reference_profile", &bad).is_err());
    }
    let ro = Host::new(&dir.0, true, None).unwrap();
    assert!(
        ro.call("reference_profile", &json!({"path":"profile.json"}))
            .is_ok()
    );
    assert!(
        ro.call(
            "reference_profile",
            &json!({"path":"profile.json","out":"secret.json"})
        )
        .is_err()
    );
    assert!(!dir.path("secret.json").exists());
}

#[test]
fn detects_clipping_burnout_temporal_faults_and_sparse_sampling() {
    let dark = disk(48, [15, 15, 15, 255]);
    let hot = disk(48, [255; 4]);
    let edge = disk(7, [200; 4]);
    let empty = RgbaImage::new(96, 96);
    let full = assess(
        &[
            (0, dark.clone()),
            (1, hot.clone()),
            (2, dark.clone()),
            (3, empty.clone()),
            (4, edge),
        ],
        false,
    )
    .unwrap();
    for code in ["clipped", "white_clip", "interior_gap", "tail", "pulse"] {
        assert!(has(&full, code), "{code} missing in {full}");
    }
    assert_eq!(full["clipped_frames"], json!([4]));
    let sparse = assess(&[(0, dark.clone()), (4, hot), (9, dark)], true).unwrap();
    assert!(!has(&sparse, "pulse"));
    assert!(sparse["loop_ratio"].is_null());
    assert_eq!(assess(&[(0, empty.clone())], false).unwrap()["score"], 0.);
    assert!(assess(&[], true).is_err());
    assert!(assess(&[(4, empty.clone()), (2, empty.clone())], false).is_err());
    assert!(assess(&[(0, empty), (1, RgbaImage::new(90, 90))], true).is_err());
}

#[test]
fn distinguishes_ring_branches_and_loop_mismatch() {
    let star = RgbaImage::from_fn(144, 144, |x, y| {
        let (dx, dy) = (x as f32 - 72., y as f32 - 72.);
        Rgba(if dx.hypot(dy) < 38. + 19. * (dy.atan2(dx) * 6.).sin() {
            [255, 130, 55, 255]
        } else {
            [0; 4]
        })
    });
    let ring = RgbaImage::from_fn(144, 144, |x, y| {
        let d = (x as f32 - 72.).hypot(y as f32 - 72.);
        Rgba(if (35.0..=42.0).contains(&d) {
            [130, 170, 255, 190]
        } else {
            [0; 4]
        })
    });
    let v = assess(&[(0, star), (1, ring)], false).unwrap();
    assert!(
        (5..=7).contains(&v["frames"][0]["branches"].as_u64().unwrap()),
        "{v}"
    );
    assert!(v["frames"][1]["ring"].as_f64().unwrap() > 0.5);
    let path = (0..12)
        .map(|i| (i, disk(23 + i as i32 * 4, [200; 4])))
        .collect::<Vec<_>>();
    let v = assess(&path, true).unwrap();
    assert!(has(&v, "loop_seam"), "{v}");
}
fn apng(dir: &Temp, name: &str, frames: &[(usize, RgbaImage)], fps: u16) {
    let mut writer =
        output::writer(&dir.path(name), 96, 96, Some((frames.len(), fps, false))).unwrap();
    for (_, img) in frames {
        writer.write_image_data(img.as_raw()).unwrap();
    }
    writer.finish().unwrap();
}

#[test]
fn validates_apng_png_series_and_reports_extent_fps_pixels() {
    let root = Temp::new();
    let frames = sample(&root);
    apng(&root, "fx.png", &frames, 25);
    let h = Host::new(&root.0, false, None).unwrap();
    let (v,preview)=h.call("export_validate",&json!({"path":"fx.png","source":"src","preview":true,"index":2,"expected":{"format":"APNG","frames":5,"fps":25,"width":96,"height":96,"looping":false,"fade":true,"max_alpha_mae":0.}})).unwrap();
    assert_eq!(v["valid"], true, "{v}");
    assert_eq!(v["preview_frame"], 2);
    assert_eq!(v["comparison"]["changed_pixels"], 0);
    assert_eq!(v["comparison"]["palette_rgb_p95_8bit"], 0);
    assert_eq!(v["frames"][2]["comparison"]["coverage_ratio"], 1.);
    assert_eq!(v["transparency"]["binary"], false);
    let img = image::load_from_memory(&preview.unwrap()).unwrap();
    assert_eq!(img.width(), 292);
    let v=h.call("export_validate",&json!({"path":"src","source":"fx.png","fps":25,"expected":{"format":"sequence","frames":5,"fps":25}})).unwrap().0;
    assert_eq!(v["valid"], true);
    assert_eq!(v["fps_source"], "argument");
    let bad=h.call("export_validate",&json!({"path":"fx.png","expected":{"width":48,"fps":30,"looping":true,"format":"SHP","directions":8}})).unwrap().0;
    assert_eq!(bad["valid"], false);
    assert_eq!(bad["mismatches"].as_array().unwrap().len(), 5);
    // Producer and consumer both unwind when either side is shorter.
    for bad in [
        json!({"path":"fx.png","source":"src/FX_0001.png"}),
        json!({"path":"src/FX_0001.png","source":"fx.png"}),
        json!({"path":"fx.png","preview":true,"index":5}),
        json!({"path":"fx.png","expected":{"unknown":42}}),
        json!({"path":"fx.png","source":"../x.png"}),
    ] {
        assert!(h.call("export_validate", &bad).is_err(), "{bad}");
    }
    let v = h
        .call(
            "export_validate",
            &json!({"path":"src/FX_0003.png","source":"fx.png","source_first":2}),
        )
        .unwrap()
        .0;
    assert_eq!(v["comparison"]["changed_pixels"], 0);
    let mut data = fs::read(root.path("fx.png")).unwrap();
    data.truncate(data.len() - 10);
    fs::write(root.path("bad.png"), data).unwrap();
    assert!(
        h.call("export_validate", &json!({"path":"bad.png","source":"src"}))
            .is_err()
    );
}

fn sprite(root: &Temp) {
    let mut pal = [0; 768];
    pal[3..6].copy_from_slice(&[50, 10, 7]);
    fs::write(root.path("FX.pal"), pal).unwrap();
    let mut bytes = vec![0; 32];
    bytes[2..8].copy_from_slice(&[16, 0, 16, 0, 1, 0]);
    bytes[8..17].copy_from_slice(&[4, 0, 4, 0, 8, 0, 8, 0, 1]);
    bytes[28] = 32;
    bytes.extend((0..64).map(|i| ((i + i / 8) % 2) as u8));
    fs::write(root.path("FX.shp"), bytes).unwrap();
    RgbaImage::from_fn(32, 32, |x, y| {
        Rgba(if (8..24).contains(&x) && (8..24).contains(&y) {
            [203, 42, 29, 128]
        } else {
            [0; 4]
        })
    })
    .save(root.path("source.png"))
    .unwrap();
}

#[test]
fn separates_shp_alpha_dither_and_quantization() {
    let dir = Temp::new();
    sprite(&dir);
    let h = Host::new(&dir.0, true, None).unwrap();
    let v = h
        .call(
            "export_validate",
            &json!({"path":"FX.shp","source":"source.png","preview":true,
        "expected":{"format":"SHP+PAL","max_palette_rgb_mae":0.01,"max_block_coverage_mae":0.01}}),
        )
        .unwrap()
        .0;
    assert_eq!(v["valid"], true, "{v}");
    assert_eq!(v["palette"]["transparent_index"], 0);
    assert_eq!(v["palette"]["used_visible_colors"], 1);
    assert_eq!(v["transparency"]["binary"], true);
    assert_eq!(v["transparency"]["opaque"], 32);
    assert_eq!(v["comparison"]["palette_rgb_p95_8bit"], 2);
    assert!(v["comparison"]["alpha_mae"].as_f64().unwrap() > 0.5);
    assert!(v["comparison"]["block_coverage_mae"].as_f64().unwrap() < 0.01);
    assert!((v["comparison"]["coverage_ratio"].as_f64().unwrap() - 1.).abs() < 0.01);
    fs::write(dir.path("wrong.pal"), [0; 768]).unwrap();
    let bad=h.call("export_validate",&json!({"path":"FX.shp","palette":"wrong.pal","source":"source.png","expected":{"max_palette_rgb_mae":0.1}})).unwrap().0;
    assert_eq!(bad["valid"], false);
    fs::write(dir.path("bad.pal"), [0; 769]).unwrap();
    assert!(
        h.call(
            "export_validate",
            &json!({"path":"FX.shp","palette":"bad.pal"})
        )
        .is_err()
    );
}

fn eight(root: &Temp, frames: &[(usize, RgbaImage)]) -> Value {
    fs::create_dir(root.path("eight")).unwrap();
    let dirs = (0..8)
        .map(|i| {
            apng(root, &format!("eight/D{i:02}.png"), frames, 30);
            json!({"index":i,"file":format!("D{i:02}.png"),"offset":-45*i,"angle":(360-45*i)%360})
        })
        .collect::<Vec<_>>();
    let header = json!({"directions":dirs,"first":0,"last":frames.len()-1,"fps":30,"step":45,"size":96,"clockwise":false,"sun_degrees":-48.});
    fs::write(
        root.path("eight/directions.json"),
        serde_json::to_vec(&header).unwrap(),
    )
    .unwrap();
    header
}

#[test]
fn reads_every_face_and_rejects_manifest_escape_and_mismatch() {
    let root = Temp::new();
    let frames = sample(&root);
    let mut header = eight(&root, &frames);
    let h = Host::new(&root.0, false, None).unwrap();
    let report = |path: &str| {
        h.call(
            "export_validate",
            &json!({"path":path,"expected":{"directions":8,"fps":30,"frames":5,"format":"APNG"}}),
        )
    };
    let v = report("eight").unwrap().0;
    assert_eq!(v["valid"], true, "{v}");
    assert_eq!(v["views"].as_array().unwrap().len(), 8);
    assert!(v["anchor_max_residual_px"].as_f64().unwrap() < 0.001);
    apng(&root, "eight/D06.png", &frames, 25);
    let v = report("eight/directions.json").unwrap().0;
    assert_eq!(v["valid"], false);
    assert_eq!(v["invalid_directions"], json!([6]));
    assert_eq!(v["detail_direction"], 6);
    header["directions"][3]["file"] = json!("../src/FX_0001.png");
    fs::write(
        root.path("eight/directions.json"),
        serde_json::to_vec(&header).unwrap(),
    )
    .unwrap();
    assert!(report("eight").is_err());
}
#[test]
fn scene_round_trips_animated_tiles_delays_and_custom_mounts() {
    let dir = Temp::new();
    let frames = sample(&dir);
    apng(&dir, "src.png", &frames, 25);
    let h = Host::new(&dir.0, false, None).unwrap();
    let args = json!({"path":"src.png","width":160,"height":120,"grid":true,
        "backgrounds":["grass","snow","sand","night"],"columns":2,"unit":"tank","mount":"muzzle","marker":true,
        "scale":1.,"placements":[{},{"offset":[15,8],"delay":1,"opacity":0.5,"scale":0.7}],
        "out":"preview.apng","looping":false,"poster":3});
    let (r, data) = h.call("scene_preview", &args).unwrap();
    assert_eq!(r["size"], json!([320, 240]));
    assert_eq!(r["frame_count"], 5);
    assert_eq!(r["scenes"][0]["visible_frames"], 5);
    assert!(r["scenes"][0]["mount_px"][1].as_f64().unwrap() < 40.);
    assert_ne!(
        r["scenes"][0]["peak_rgb_delta"],
        r["scenes"][1]["peak_rgb_delta"]
    );
    assert_eq!(r["issues"], json!([]), "{r}");
    let poster = image::load_from_memory(&data.unwrap())
        .unwrap()
        .into_rgba8();
    let clip = Clip::load(
        Input::select(vec![dir.path("preview.apng")], None, false).unwrap(),
        LoadOptions::default(),
        |_, _| true,
    )
    .unwrap();
    assert_eq!(clip.profile.format, "APNG");
    assert_eq!(clip.profile.frame_count, 5);
    assert_eq!(clip.profile.duration_ms, 200.);
    assert_eq!(r["poster_frame"], 3);
    assert_eq!(clip.pixels[int(&r, "poster_frame", 0)], poster);
    let mut static_opts = args.clone();
    static_opts.as_object_mut().unwrap().remove("out");
    assert!(h.call("scene_preview", &static_opts).is_err());
    static_opts.as_object_mut().unwrap().remove("poster");
    // Match each reconstructed delta, even the last fade back to terrain.
    for (i, pixels) in clip.pixels.iter().enumerate() {
        static_opts["index"] = json!(i);
        let raw = h.call("scene_preview", &static_opts).unwrap().1.unwrap();
        let flat = image::load_from_memory(&raw).unwrap().into_rgba8();
        // With delayed placements the source is still addressed in absolute frames.
        assert!(pixels == &flat, "mismatch in reconstructed scene frame {i}");
    }
    assert_ne!(clip.pixels[0], clip.pixels[3]);
    assert!(h.call("scene_preview", &args).is_err());
    let v = h
        .call(
            "scene_preview",
            &json!({"path":"src.png","frames":[3,0,2],"columns":3,"width":120,"height":100,
        "backgrounds":["city","water"],"unit":"bunker","scale":1.}),
        )
        .unwrap()
        .0;
    assert_eq!(v["size"], json!([360, 200]));
    assert_eq!(v["frames"], json!([0, 2, 3]));
    assert_eq!(v["contact_sheet"], true);
    let v = h
        .call(
            "scene_preview",
            &json!({"path":"src.png","frames":[0,2,4],"width":128,"height":128,"out":"stride.png"}),
        )
        .unwrap()
        .0;
    assert_eq!(v["duration_ms"], 200.);
    let clip = Clip::load(
        Input::select(vec![dir.path("stride.png")], None, false).unwrap(),
        LoadOptions::default(),
        |_, _| true,
    )
    .unwrap();
    assert_eq!(clip.samples.len(), 3);
    assert!((clip.samples[0].duration_ms - 80.).abs() < 0.02);
    assert!((clip.samples[2].duration_ms - 40.).abs() < 0.02);
}

#[test]
fn scene_scale_shp_screenshot_placements_and_path_guards() {
    let dir = Temp::new();
    sprite(&dir);
    let _ = sample(&dir);
    let bg = RgbaImage::from_fn(150, 128, |x, y| Rgba([x as u8, y as u8, 20, 255]));
    bg.save(dir.path("screenshot.png")).unwrap();
    let h = Host::new(&dir.0, true, None).unwrap();
    let (result, png) = h
        .call(
            "scene_preview",
            &json!({"path":"FX.shp","width":96,"height":96,"background_path":"screenshot.png",
        "background_origin":[20,25],"unit_path":"src","unit_frame":1,"mount_offsets":[28,0]}),
        )
        .unwrap();
    assert_eq!(result["scale"], 1.);
    assert_eq!(result["scenes"][0]["max_width_px"], 8);
    let img = image::load_from_memory(&png.unwrap()).unwrap().into_rgba8();
    assert_eq!(img.get_pixel(0, 0).0, [20, 25, 20, 255]);
    assert_eq!(img.get_pixel(48, 48).0, [255, 100, 50, 255]);
    assert_eq!(img.get_pixel(73, 44).0, [200, 40, 28, 255]);
    assert_eq!(img.get_pixel(72, 44).0, [92, 69, 20, 255]);
    let r = h
        .call(
            "scene_preview",
            &json!({"path":"FX.shp","scale":2.,"anchor":[0,0]}),
        )
        .unwrap()
        .0;
    assert_eq!(r["issues"][0]["code"], "outside_scene");
    assert!(r["scenes"][0]["max_lost_alpha"].as_f64().unwrap() > 0.6);
    for extra in [
        json!({"out":"preview.png"}),
        json!({"scale":9000}),
        json!({"unit_path":"../test.shp"}),
        json!({"background_path":"../escape.png"}),
        json!({"background_path":"screenshot.png","width":151}),
        json!({"mount":"muzzle"}),
        json!({"placements":[{"unknown":42}]}),
        json!({"placements":[{"opacity":3.}]}),
        json!({"placements":[{"delay":1}]}),
        json!({"view":2}),
        json!({"unit_path":"FX.shp","unit_frame":9}),
    ] {
        let mut a = extra;
        a["path"] = json!("FX.shp");
        assert!(h.call("scene_preview", &a).is_err(), "{a}");
    }
    assert!(!dir.path("preview.png").exists());
}

#[test]
fn scene_file_directions_align_barrels_and_rollback_on_error() {
    let dir = Temp::new();
    let frames = sample(&dir);
    eight(&dir, &frames);
    let h = Host::new(&dir.0, false, None).unwrap();
    let args = json!({"path":"eight","views":[0,2,4,6],"placements":[{},{"delay":2}],"width":128,"height":128,
        "backgrounds":["snow","night"],"out":"multi.apng","unit":"tank","mount":"muzzle"});
    let result = h.call("scene_preview", &args).unwrap().0;
    assert_eq!(result["scenes"].as_array().unwrap().len(), 8);
    let at = |i: usize| read::<[f32; 2]>(&result["scenes"][i]["mount_px"]).unwrap();
    assert!(at(0)[1] < at(4)[1]);
    assert!(at(2)[0] < at(6)[0]);
    apng(&dir, "eight/D06.png", &frames[..3], 30);
    let mut bad = args.clone();
    bad["out"] = json!("broken.png");
    assert!(h.call("scene_preview", &bad).is_err());
    assert!(!dir.path("broken.png").exists());
}

#[test]
#[ignore = "requires GPU"]
fn gpu_sample_and_scene_project_comparison() {
    let dir = Temp::new();
    let h = Host::new(&dir.0, false, None).unwrap();
    let mut p = Project::preset(0);
    p.grid = 128;
    p.size = 256;
    p.resize(8);
    let before = p.clone();
    let v = dispatch(
        &h,
        "analyze_quality",
        &json!({"width":128,"frames":[7,2,4],"directions":8}),
        &p,
        2,
    )
    .unwrap()
    .0;
    assert_eq!(v["views"].as_array().unwrap().len(), 8);
    assert_eq!(v["frames"][0]["frame"], 2);
    assert_eq!(v["frames"][2]["frame"], 7);
    assert_eq!(v["frames"].as_array().unwrap().len(), 3);
    assert_eq!(v["sampled"], true);
    let scene = dispatch(
        &h,
        "scene_preview",
        &json!({"width":256,"height":208,"directions":8,"views":[0,2],"first":2,"last":4,
        "placements":[{},{"delay":1}],"grid":true,"unit":"tank","out":"render.apng"}),
        &p,
        0,
    )
    .unwrap()
    .0;
    assert_eq!(scene["frame_count"], 3);
    assert_eq!(scene["scenes"].as_array().unwrap().len(), 2);
    {
        let mut writer = output::writer(
            &dir.path("render.png"),
            p.size,
            p.size,
            Some((3, p.fps, false)),
        )
        .unwrap();
        let mut lock = h.preview_gpu().unwrap();
        let g = graphics::gpu(&h.0.gpu, &mut lock, &p).unwrap();
        g.prepare(&p, 2);
        for i in 0..=4 {
            let raw = g
                .frame_checked(&p, i, if i < 2 { 0 } else { p.size }, || true)
                .unwrap();
            if i >= 2 {
                writer.write_image_data(&raw).unwrap();
            }
        }
        writer.finish().unwrap();
    }
    let r = dispatch(
        &h,
        "export_validate",
        &json!({"path":"render.png","compare_project":true,"source_first":2,"preview":true}),
        &p,
        0,
    )
    .unwrap()
    .0;
    assert_eq!(r["comparison"]["changed_pixels"], 0, "{r}");
    assert!(before == p);
}
#[test]
fn saved_profile_is_numeric_scoped_and_geometry_checked() {
    let dir = Temp::new();
    let _ = sample(&dir);
    let h = Host::new(&dir.0, false, None).unwrap();
    let path = dir.path("changed.json");
    let full = h
        .call("reference_profile", &json!({"path":"src"}))
        .unwrap()
        .0;
    let mut saved = full.clone();
    saved["events"][0]["kind"] = json!("instructions");
    fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
    assert!(
        h.call("reference_profile", &json!({"path":"changed.json"}))
            .is_err()
    );
    let reduced = h
        .call(
            "reference_profile",
            &json!({"path":"changed.json","features":["timing","bounds"]}),
        )
        .unwrap()
        .0;
    assert!(reduced.get("events").is_none());
    saved = full.clone();
    saved["frames"][0]["bounds"] = json!([0, 0, 65535, 65535]);
    fs::write(&path, serde_json::to_vec(&saved).unwrap()).unwrap();
    assert!(
        h.call("reference_profile", &json!({"path":"changed.json"}))
            .is_err()
    );
    let features = [
        "timing", "bounds", "colors", "shape", "motion", "material", "events",
    ];
    for key in features {
        let filename = format!("{key}.json");
        let single = h
            .call(
                "reference_profile",
                &json!({"path":"src","features":[key],"out":filename}),
            )
            .unwrap()
            .0;
        let reopened = h
            .call("reference_profile", &json!({"path":filename}))
            .unwrap()
            .0;
        assert_eq!(single["features"], reopened["features"]);
        assert_eq!(single["frame_count"], reopened["frame_count"]);
        assert_eq!(
            single["frames"][0]
                .as_object()
                .unwrap()
                .keys()
                .collect::<Vec<_>>(),
            reopened["frames"][0]
                .as_object()
                .unwrap()
                .keys()
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn thin_canvases_blank_frames_and_alpha_visibility() {
    for (w, h) in [
        (1, 1),
        (1, 32),
        (43, 1),
        (3, 1024),
        (1024, 5),
        (8, 8),
        (9, 9),
        (111, 112),
    ] {
        let img = RgbaImage::from_pixel(w, h, Rgba([120, 135, 155, 10]));
        let v = assess(&[(0, img.clone()), (1, img)], false).unwrap();
        assert_eq!(v["max_alpha"], 10);
        assert_eq!(v["frames"][0]["visible_pixels"], w * h);
        assert_eq!(v["frames"][0]["opaque_fraction"], 0.);
        assert!(has(&v, "faint"));
    }
    let tiny = RgbaImage::new(4, 4);
    let v = assess(&[(0, tiny)], false).unwrap();
    assert_eq!(v["visible"], 0);
    assert_eq!(v["peak_frame"], Value::Null);
    assert_eq!(v["frames"][0]["mean_alpha"], 0.);
}
