// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use crate::reference::Temp;
use image::{Rgba, RgbaImage};

fn frames(root: &Temp, name: &str, n: usize, pixels: impl Fn(usize, i32, i32) -> [u8; 4]) {
    fs::create_dir(root.path(name)).unwrap();
    for i in 0..n {
        let im = RgbaImage::from_fn(96, 96, |x, y| Rgba(pixels(i, x as i32 - 48, y as i32 - 48)));
        im.save(root.path(&format!("{name}/f_{i}.png"))).unwrap();
    }
}
fn burst(root: &Temp, name: &str, switch: bool) {
    frames(root, name, 20, |i, x, y| {
        let radius = [
            0, 10, 21, 24, 20, 9, 0, 11, 21, 27, 31, 32, 32, 33, 34, 35, 37, 38, 39, 0,
        ][i];
        if radius == 0 || x * x + y * y > radius * radius {
            return [255, 0, 230, 0];
        }
        let alpha = if i > 13 {
            (255 - 37 * (i - 13)) as u8
        } else {
            255
        };
        if switch {
            [21, 166, 245, alpha]
        } else if i < 11 {
            [255, 116, 25, alpha]
        } else {
            let c = (118 - 2 * x - y) as u8;
            [c, c, c, alpha]
        }
    });
}
fn call(h: &Host, n: &str, a: Value) -> Value {
    h.call(n, &a).unwrap().0
}
fn setup() -> (Temp, Host) {
    let root = Temp::new();
    let host = Host::new(&root.0, false, None).unwrap();
    (root, host)
}

#[test]
fn spatial_decomposition_and_editable_stages() {
    let (root, h) = setup();
    burst(&root, "flame", false);
    let args = json!({"path":"flame"});
    let report = call(&h, "reference_decompose", args);
    assert_eq!(report["family"]["suggested"], "explosion");
    assert_eq!(report["components"]["fire"]["detected"], true);
    assert_eq!(report["components"]["smoke"]["detected"], true);
    assert_eq!(report["warm_to_neutral_frame"], 11);
    assert_eq!(report["timing"]["first_visible"], 1);
    assert!(report["bursts"].as_array().unwrap().len() >= 2);
    assert!(report["main_light"]["sun_degrees"].as_f64().unwrap() < -5.);
    let args = json!({"path":"flame","seed":585,"fit_iterations":0,"fps":24});
    let result = call(&h, "effect_match", args);
    assert_eq!(result["project"]["enabled_stages"][0], true);
    let q = h.view().unwrap().p;
    assert!(q.valid() && q.visible() && q.seed == 585 && q.frames == 20 && q.fps == 24);
    assert!(q.curves[0].sample(3.) > q.curves[0].sample(15.));
    assert!(q.curves[1].sample(14.) > q.curves[1].sample(2.));
    assert!(q.stack.base.keys.len() >= 3);
    let proposal = &result["next"]["arguments"];
    spec::validate("optimize_parameters", proposal, false).unwrap();
    let saved: Project = serde_json::from_slice(&serde_json::to_vec(&q).unwrap()).unwrap();
    assert!(saved == q);
}

#[test]
fn limited_features_are_invariant_to_color_and_shape_evidence_is_excluded() {
    let (root, h) = setup();
    burst(&root, "warm", false);
    burst(&root, "blue", true);
    let args = |name: &str| json!({"path":name,"features":["timing","bounds"]});
    let warm = call(&h, "reference_decompose", args("warm"));
    let blue = call(&h, "reference_decompose", args("blue"));
    assert_eq!(warm, blue);
    for key in [
        "components",
        "family",
        "main_light",
        "colors",
        "motion",
        "events",
    ] {
        assert!(warm.get(key).is_none());
    }
    let p = h.view().unwrap().p;
    let mut a = args("warm");
    a["fit_iterations"] = json!(0);
    let r = call(&h, "effect_match", a.clone());
    assert_eq!(r["mode"], "adapt");
    let q = h.view().unwrap().p;
    assert_eq!(q.flame, p.flame);
    assert_eq!(q.ash, p.ash);
    assert_eq!(q.shading.sun, p.shading.sun);
    assert_eq!(q.spikes, p.spikes);
    assert_eq!(q.variation, p.variation);
    assert_eq!(q.fx.enabled, p.fx.enabled);
    assert_eq!(q.frames, 20);
    assert!(q.stack.layers.is_empty());
    call(&h, "undo", json!({}));
    assert!(h.view().unwrap().p == p);
    a["path"] = json!("blue");
    call(&h, "effect_match", a);
    assert!(h.view().unwrap().p == q);
    let next = &r["next"]["arguments"];
    assert!(next.get("reference").is_none());
    assert!(next["bounds"].get("spikes").is_none());
    assert!(next["targets"]["samples"][0].get("red").is_none());
}

#[test]
fn profile_confidence_dry_run_locks_and_read_only_are_enforced() {
    let (root, h) = setup();
    burst(&root, "ref", false);
    call(
        &h,
        "reference_profile",
        json!({"path":"ref","out":"ref.json"}),
    );
    let a = json!({"path":"ref.json","dry_run":true,"fit_iterations":0});
    let before = h.view().unwrap();
    let r = call(&h, "effect_match", a.clone());
    assert_eq!(r["analysis"]["main_light"]["status"], "unknown");
    assert_eq!(r["analysis"]["main_light"]["observations"], 0);
    assert_eq!(r["dry_run"], true);
    assert!(r["diff"].is_object());
    assert!(before == h.view().unwrap());
    let ro = Host::new(&root.0, true, None).unwrap();
    assert!(ro.call("effect_match", &a).is_err());
    let report = call(
        &ro,
        "reference_decompose",
        json!({"path":"ref.json","features":["bounds"]}),
    );
    assert!(report.get("timing").is_none() && report.get("events").is_none());
    assert!(
        h.call("reference_decompose", &json!({"path":"../ref.json"}))
            .is_err()
    );
    assert!(
        h.call("effect_match", &json!({"path":"ref","if_revision":"stale"}))
            .is_err()
    );
    call(&h, "layer_update", json!({"id":0,"strip":{"locked":true}}));
    assert!(h.call("effect_match", &a).is_err());
}

#[test]
fn short_elliptical_wave_preserves_seven_frame_export() {
    let (root, h) = setup();
    frames(&root, "mist", 7, |i, x, y| {
        let r = 11 + 5 * i as i32;
        if ((r - 6).pow(2)..=r * r).contains(&(x * x + (2 * y).pow(2))) {
            [210, 216, 220, 225]
        } else {
            [0; 4]
        }
    });
    let out = call(
        &h,
        "effect_match",
        json!({"path":"mist","fit_iterations":0}),
    );
    assert_eq!(out["family"], "wave");
    assert_eq!(out["analysis"]["components"]["shockwave"]["detected"], true);
    let q = h.view().unwrap().p;
    assert_eq!((q.frames, q.first, q.last), (8, 0, 6));
    assert!(q.fx.vapor && q.fx.wave && !q.shading.show_fire && q.valid());
}

#[test]
fn long_sequences_pose_timing_and_irregular_apng() {
    let (root, h) = setup();
    let im = |v| RgbaImage::from_pixel(32, 32, Rgba([255, 140, 50, v]));
    let data = motion::animation(
        &[(0, im(90)), (3, im(255)), (4, im(120)), (11, im(0))],
        11,
        30,
        false,
        None,
    )
    .unwrap();
    fs::write(root.path("ref.apng"), data).unwrap();
    let p = h.view().unwrap().p;
    let a = json!({"path":"ref.apng","mode":"generate","frames":249,"fit_iterations":0});
    let b = Analysis::scan(Source::load(&h, &a, &p).unwrap());
    assert_eq!(b.src.len(), 4);
    assert!((b.src.relative(2) - 4. / 11.).abs() < 0.001);
    let r = call(&h, "effect_match", a);
    let q = h.view().unwrap().p;
    assert!(q.valid() && q.last == 248 && q.stack.base.speed < 1.);
    assert_eq!(r["focus_frame"], 68);
    assert!(q.curves[0].keys().len() <= 14);
}

#[test]
fn explicit_liquid_families_and_invalid_arguments() {
    let (root, h) = setup();
    burst(&root, "ref", true);
    for family in ["splash", "underwater", "jet"] {
        let r = call(
            &h,
            "effect_match",
            json!({"path":"ref","family":family,"fit_iterations":0}),
        );
        assert_eq!(r["family"], family);
        let q = h.view().unwrap().p;
        assert!(q.valid() && q.visible() && !q.stack.base.enabled);
        assert!(q.stack.layers[0].strip.keys.len() > 1);
        let crate::layers::Content::Liquid(water) = &q.stack.layers[0].content else {
            panic!("missing liquid layer")
        };
        assert_ne!(water.color, crate::liquid::Liquid::new(water.kind).color);
        assert_eq!(water.pulses.len(), 1);
        let layer = &q.stack.layers[0].strip;
        let src = q.layer_source_length(layer.id);
        let onset = r["analysis"]["bursts"][1]["onset"].as_u64().unwrap() as usize;
        assert_eq!(water.pulses[0].frame, layer.source_time(onset, src));
    }
    let before = h.view().unwrap();
    for mut opts in [
        json!({"fit_iterations":5}),
        json!({"features":["cat"]}),
        json!({"mode":"adapt","family":"wave"}),
        json!({"frames":1}),
        json!({"seed":1_000_000}),
        json!({"keys":2}),
        json!({"reference_scale":-1}),
    ] {
        opts["path"] = json!("ref");
        assert!(h.call("effect_match", &opts).is_err());
    }
    assert!(h.view().unwrap() == before);
}

#[test]
fn colors_only_does_not_retime_and_flat_light_is_unknown() {
    let (root, h) = setup();
    frames(&root, "flat", 2, |_, x, y| {
        if x * x + y * y < 900 {
            [100, 105, 110, 255]
        } else {
            [255, 0, 0, 0]
        }
    });
    let p = h.view().unwrap().p;
    let r = call(
        &h,
        "effect_match",
        json!({"path":"flat","features":["colors"],"fit_iterations":0}),
    );
    let q = h.view().unwrap().p;
    assert_eq!(q.frames, p.frames);
    assert_eq!(q.curves, p.curves);
    assert_eq!(q.stack, p.stack);
    assert_ne!(q.ash, p.ash);
    assert_eq!(r["analysis"]["main_light"]["status"], "unknown");
    assert_eq!(r["analysis"]["colors"]["mean_rgb"], json!([100, 105, 110]));
    assert!(r["analysis"].get("components").is_none());
    frames(&root, "empty", 1, |_, _, _| [19, 100, 240, 0]);
    assert!(
        h.call("effect_match", &json!({"path":"empty","fit_iterations":0}))
            .is_err()
    );
    assert!(
        h.call(
            "effect_match",
            &json!({"path":"empty","features":["colors"],"fit_iterations":0})
        )
        .is_err()
    );
}

#[test]
fn matte_and_threshold_are_explicit_and_cached_profiles_are_validated() {
    let (root, h) = setup();
    frames(&root, "border", 4, |_, x, y| {
        if x.abs().max(y.abs()) <= 8 {
            [241, 166, 29, 255]
        } else {
            [122, 37, 7, 16]
        }
    });
    let wide = call(
        &h,
        "reference_decompose",
        json!({"path":"border","features":["bounds"]}),
    );
    assert_eq!(wide["bounds"]["max_size_px"][0], 96.);
    call(
        &h,
        "reference_profile",
        json!({"path":"border","threshold":75,"out":"cut.json"}),
    );
    let narrow = call(
        &h,
        "reference_decompose",
        json!({"path":"cut.json","features":["bounds"]}),
    );
    assert_eq!(narrow["bounds"]["max_size_px"][0], 17.);
    assert_eq!(narrow["threshold"], 75);
    assert!(
        h.call(
            "reference_decompose",
            &json!({"path":"cut.json","threshold":4})
        )
        .is_err()
    );
    let mut forged: Value =
        serde_json::from_slice(&fs::read(root.path("cut.json")).unwrap()).unwrap();
    forged["frames"][0]["coverage"] = json!(0.);
    fs::write(root.path("bad.json"), serde_json::to_vec(&forged).unwrap()).unwrap();
    assert!(
        h.call(
            "effect_match",
            &json!({"path":"bad.json","fit_iterations":0})
        )
        .is_err()
    );
    frames(&root, "opaque", 1, |_, x, y| {
        if x * x + y * y < 256 {
            [187, 192, 195, 255]
        } else {
            [0, 0, 0, 255]
        }
    });
    let matte = call(
        &h,
        "reference_decompose",
        json!({"path":"opaque","black_matte":true}),
    );
    assert_eq!(matte["bounds"]["max_size_px"][0], 31.);
    assert!(
        h.call(
            "reference_decompose",
            &json!({"path":"opaque","black_matte":true,"matte":[0,0,0]})
        )
        .is_err()
    );
}

#[test]
fn single_liquid_adapts_in_place_and_honors_the_water_layer_lock() {
    let (root, h) = setup();
    burst(&root, "warm", false);
    burst(&root, "blue", true);
    call(
        &h,
        "effect_match",
        json!({"path":"blue","family":"jet","fit_iterations":0}),
    );
    let before = h.view().unwrap().p;
    let id = before.stack.layers[0].strip.id;
    let args = json!({"path":"warm","features":["colors","events"],"fit_iterations":0});
    call(&h, "effect_match", args.clone());
    let q = h.view().unwrap().p;
    let water = |p: &Project| match &p.stack.layers[0].content {
        crate::layers::Content::Liquid(l) => (l.color, l.pulses.len()),
        _ => panic!("liquid template changed"),
    };
    assert_ne!(water(&q).0, water(&before).0);
    assert_eq!(water(&q).1, water(&before).1);
    assert_eq!(q.stack.layers[0].strip, before.stack.layers[0].strip);
    call(&h, "layer_update", json!({"id":id,"strip":{"locked":true}}));
    let locked = h.view().unwrap();
    assert!(h.call("effect_match", &args).is_err());
    assert_eq!(h.view().unwrap().p.stack, locked.p.stack);
}

#[test]
fn underwater_flash_is_sampled_on_its_own_strip_clock() {
    let (root, h) = setup();
    burst(&root, "ref", true);
    let args =
        json!({"path":"ref","family":"underwater","frames":85,"samples":4,"fit_iterations":0});
    let result = call(&h, "effect_match", args.clone());
    assert_eq!(result["next"]["arguments"]["frames"], json!([0, 3, 4, 84]));
    let mut p = h.view().unwrap().p;
    let b = Analysis::scan(Source::load(&h, &args, &p).unwrap());
    let settings = Settings::parse(&args, &p, &b).unwrap();
    p.stack.backwards = true;
    let s = &mut p.stack.layers[0].strip;
    s.start = 2;
    s.trim = 1;
    s.speed = 0.5;
    s.source_frames = Some(85);
    let proposal = tune::proposal(&p, &b, &settings).unwrap();
    let frames: Vec<usize> = read(&proposal["arguments"]["frames"]).unwrap();
    let strip = &p.stack.layers[0].strip;
    assert_eq!(frames.len(), 4);
    for t in [3, 4] {
        assert!(
            frames
                .iter()
                .any(|&f| strip.source_time(p.source_head(f), 85) == t)
        );
    }
}

#[test]
fn maximum_length_and_very_short_sequences_remain_bounded() {
    let (root, h) = setup();
    burst(&root, "ref", false);
    let args = |frames: usize| json!({"path":"ref","frames":frames,"keys":4,"fit_iterations":0});
    for frames in [2, 7, 20480] {
        let r = call(&h, "effect_match", args(frames));
        let p = h.view().unwrap().p;
        assert_eq!(p.last + 1, frames);
        assert!(p.valid());
        assert!(p.curves.iter().all(|t| t.keys().len() <= 4));
        assert!(p.stack.base.keys.len() <= 4);
        assert!(p.stack.base.keys.values().any(|k| k.opacity > 0.1));
        if frames > 512 {
            assert_eq!(r["fit"]["verified"], false);
            assert!(r["next"]["arguments"]["bounds"].get("playback").is_none());
            assert!(
                h.call(
                    "effect_match",
                    &json!({"path":"ref","frames":frames,"preview":true})
                )
                .is_err()
            );
        }
    }
}

#[test]
#[ignore = "requires a GPU"]
fn measured_fit_keeps_only_improving_drafts() {
    let (root, h) = setup();
    burst(&root, "flame", false);
    let (r, png) = h
        .call(
            "effect_match",
            &json!({"path":"flame","fit_iterations":2,"samples":7,"width":128,"preview":true}),
        )
        .unwrap();
    assert!(png.unwrap().starts_with(b"\x89PNG"));
    assert_eq!(r["fit"]["verified"], true);
    assert!(
        r["fit"]["best"]["weighted_error"].as_f64().unwrap()
            <= r["fit"]["initial"]["weighted_error"].as_f64().unwrap()
    );
    assert!(h.view().unwrap().p.valid());
}

#[test]
fn rays_sparks_and_wave_are_independently_editable() {
    let (root, h) = setup();
    frames(&root, "rays", 10, |_, x, y| {
        let a = (y as f32).atan2(x as f32);
        let r = (x as f32).hypot(y as f32);
        if r < 12. + 15. * (a * 6.).cos().max(0.).powi(3) {
            return [255, 142, 40, 230];
        }
        if ((x as f32).hypot(2. * y as f32) - 40.).abs() < 2. {
            return [210, 203, 190, 117];
        }
        if [
            (-33, 30),
            (-17, -34),
            (12, 40),
            (-38, -29),
            (33, 32),
            (37, -28),
        ]
        .iter()
        .any(|&(u, v)| (x - u) * (x - u) + (y - v) * (y - v) <= 1)
        {
            return [255, 233, 165, 246];
        }
        [0; 4]
    });
    let r = call(
        &h,
        "effect_match",
        json!({"path":"rays","fit_iterations":0}),
    );
    let q = h.view().unwrap().p;
    let c = &r["analysis"]["components"];
    for kind in ["branches", "particles", "shockwave"] {
        assert_eq!(c[kind]["detected"], true, "{c}");
    }
    use crate::layers::Content;
    assert!(
        q.stack
            .layers
            .iter()
            .any(|l| matches!(l.content, Content::Particles(_)))
    );
    assert!(
        q.stack
            .layers
            .iter()
            .any(|l| matches!(&l.content,Content::Effect(e) if e.fx.wave))
    );
    assert!(
        q.stack
            .layers
            .iter()
            .any(|l| matches!(l.content, Content::Jet(_))),
        "{c}"
    );
}

#[test]
fn sparse_circular_filaments_build_a_native_vapor_source() {
    let (root, h) = setup();
    frames(&root, "arcs", 18, |_, x, y| {
        let a = (y as f32).atan2(x as f32);
        let r = (x as f32).hypot(y as f32);
        let radius = 23. + 11. * (a * 8.).cos().max(0.).powi(2);
        if (r - radius).abs() < 1.9 {
            return [24, 237, 218, 210];
        }
        if [(0, 0), (10, 1), (-9, 8), (0, -12), (1, 13)]
            .iter()
            .any(|&(u, v)| (x - u) * (x - u) + (y - v) * (y - v) <= 1)
        {
            return [162, 255, 250, 253];
        }
        [0; 4]
    });
    let r = call(
        &h,
        "effect_match",
        json!({"path":"arcs","fit_iterations":0}),
    );
    let p = h.view().unwrap().p;
    assert_eq!(r["family"], "energy");
    assert!(
        p.electric.enabled && p.fluid.jets_only,
        "{}",
        r["analysis"]["components"]
    );
    assert!(
        p.stack
            .injectors()
            .any(|l| matches!(&l.content,crate::layers::Content::Jet(j) if j.field.is_some()))
    );
    assert_eq!(
        p,
        serde_json::from_slice::<Project>(&serde_json::to_vec(&p).unwrap()).unwrap()
    );
}

#[test]
#[ignore = "requires a GPU"]
fn two_pass_adapt_preserves_an_already_matching_design() {
    let (root, h) = setup();
    call(&h, "project_create", json!({"preset":6}));
    call(&h, "simulation_set", json!({"grid":128,"seed":135}));
    call(
        &h,
        "timeline_set",
        json!({"frames":12,"size":256,"fps":30,"first":0,"last":11}),
    );
    let p = h.view().unwrap().p;
    let frames = (0..12).collect::<Vec<_>>();
    let images = {
        let mut slot = h.preview_gpu().unwrap();
        let g = graphics::gpu(&h.0.gpu, &mut slot, &p).unwrap();
        motion::frames(g, &p, &frames, 128, |_, _| true).unwrap()
    };
    let data = motion::animation(&images, 11, 30, false, None).unwrap();
    fs::write(root.path("self.apng"), data).unwrap();
    let r = call(
        &h,
        "effect_match",
        json!({"path":"self.apng","features":["timing","bounds"],"threshold":97,
        "fit_iterations":2,"samples":12,"width":128}),
    );
    let fit = &r["fit"];
    assert_eq!(fit["verified"], true, "{fit}");
    assert_eq!(fit["threshold"], 97);
    assert_eq!(fit["kept_current"], true, "{fit}");
    assert!(
        fit["best"]["weighted_error"].as_f64().unwrap() < 0.001,
        "{fit}"
    );
    assert!(h.view().unwrap().p == p);
}
