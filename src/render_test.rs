// SPDX-License-Identifier: GPL-3.0-only

use crate::{
    gpu::Gpu,
    output::{self, Format},
    project::*,
};
pub fn run() -> Result<(), String> {
    let gpu = Gpu::new(DEFAULT_GRID)?;
    let dir = std::path::Path::new("test-output");
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut log = format!("{}\n", gpu.name);
    for k in 0..6 {
        let p = Project::preset(k);
        let start = std::time::Instant::now();
        for i in 0..p.frames {
            let draw = [0, 4, 9, 15, 22, 34, 45, 54, 59, 71, 84, 95].contains(&i);
            let bytes = gpu.frame(&p, i, if draw { 512 } else { 0 })?;
            if draw {
                let mut enc = png::Encoder::new(
                    std::fs::File::create(dir.join(format!("p{k}-{i}.png"))).unwrap(),
                    512,
                    512,
                );
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                enc.write_header()
                    .unwrap()
                    .write_image_data(&bytes)
                    .unwrap();
            }
        }
        let mut p = p.clone();
        let dest = dir.join(format!("FX_0{}.png", k + 1));
        let clip = output::render(&gpu, &p, &dest, Format::Animation, |_, _| true)?;
        assert!(!clip, "preset {} touches the frame", k);
        let conf = dir.join(format!("FX_0{}.json", k + 1));
        std::fs::write(&conf, serde_json::to_string_pretty(&p).unwrap()).unwrap();
        assert_eq!(crate::editor::load_project(&conf)?, p);
        log.push_str(&format!(
            "preset {k} full APNG and tests {:?} clipped={clip}\n",
            start.elapsed()
        ));
        if k == 0 {
            gpu.prepare(&p, 22);
            for i in 0..32 {
                gpu.frame(&p, i, 0)?;
            }
            let mut test = p.clone();
            let t = std::time::Instant::now();
            assert_eq!(gpu.cached_frames(&test), 32);
            let cached = gpu.frame(&test, 22, 512)?;
            let cached_time = t.elapsed();
            test.shading.sun = 70.;
            test.yaw = 45.;
            test.shading.billows = 1.4;
            assert_eq!(gpu.cached_frames(&test), 32);
            assert_ne!(gpu.frame(&test, 22, 512)?, cached);
            test = p.clone();
            test.wind = 0.3;
            assert_eq!(gpu.cached_frames(&test), 0);
            gpu.clear_cache();
            let cold = std::time::Instant::now();
            for i in 0..22 {
                gpu.frame(&p, i, 0)?;
            }
            let recalculated = gpu.frame(&p, 22, 512)?;
            assert_eq!(cached, recalculated, "cached and recomputed frames differ");
            log.push_str(&format!(
                "Frame 22: from reset {:?}, cached {:?}\n",
                cold.elapsed(),
                cached_time
            ));

            for layer in 0..5 {
                let mut trial = p.clone();
                trial.fx.wave = layer == 4;
                trial.shading.show_fire = layer == 0;
                trial.shading.show_smoke = layer == 1;
                trial.shading.show_sparks = layer == 2;
                let pixels = gpu.frame(&trial, 9, 512)?;
                let visible = pixels.chunks_exact(4).any(|x| x[3] > 0);
                assert_eq!(visible, layer != 3);
                assert_eq!(trial.visible(), visible);
                output::still(&dir.join(format!("layer-{layer}.png")), 512, 512, &pixels)?;
            }
            // Shader and particle passes must sample the same frame as the graph.
            let mut ring = p.clone();
            ring.shading.show_fire = false;
            ring.shading.show_smoke = false;
            ring.shading.show_sparks = false;
            ring.curves[5] = crate::animation::Track::shape(&[(6, 0), (9, 180)]);
            assert_eq!(gpu.cached_frames(&ring), 23);
            assert!(gpu.frame(&ring, 6, 512)?.iter().all(|x| *x == 0));
            assert!(gpu.frame(&ring, 9, 512)?.chunks_exact(4).any(|x| x[3] > 80));
            gpu.clear_cache();
            let mut single = p.clone();
            single.fx.enabled = [false; 2];
            single.shading.show_sparks = false;
            single.fx.wave = false;
            let mut multiple = single.clone();
            multiple.fx.enabled = [true, true];
            let mut two = multiple.clone();
            two.fx.enabled[1] = false;
            let mut samples = Vec::new();
            for q in [single, two, multiple.clone()] {
                assert_eq!(gpu.cached_frames(&q), 0);
                let mut keys = Vec::new();
                for i in 0..=29 {
                    let image = gpu.frame(&q, i, if matches!(i, 8 | 15 | 29) { 256 } else { 0 })?;
                    if !image.is_empty() {
                        keys.push(image);
                    }
                }
                samples.push(keys);
            }
            assert!(samples[0][0] == samples[1][0] && samples[0][1] != samples[1][1]);
            assert!(samples[1][1] == samples[2][1] && samples[1][2] != samples[2][2]);
            let mut gated = multiple.clone();
            gated.curves[14] = crate::animation::Track::shape(&[(0, 0), (10, 0), (12, 100)]);
            for i in 0..=15 {
                let image = gpu.frame(&gated, i, if matches!(i, 8 | 15) { 256 } else { 0 })?;
                if i == 8 {
                    assert!(image.iter().all(|x| *x == 0));
                }
                if i == 15 {
                    assert!(image.chunks_exact(4).any(|px| px[3] > 40));
                }
            }
            log.push_str("Stage timing, emission and ring animation passed.\n");
            p.first = 8;
            p.last = 13;
            let sequence = dir.join(format!("sequence-{}", std::process::id()));
            output::render(&gpu, &p, &sequence, Format::Sequence, |_, _| true)?;
            let files = (0..6)
                .rev()
                .map(|i| sequence.join(format!("FX_{i:03}.png")))
                .collect::<Vec<_>>();
            assert!(
                crate::sequence::Sequence::load(vec![files[0].clone(), files[2].clone()]).is_err()
            );
            let seq = crate::sequence::Sequence::load(files)?;
            seq.export(&dir.join("repacked.png"), 30)?;
            assert!(seq.export(&sequence.join("FX_000.png"), 30).is_err());
            output::render(
                &gpu,
                &p,
                &dir.join("still.png"),
                Format::Still(9),
                |_, _| true,
            )?;
            let cancelled = dir.join("canceled.png");
            assert!(output::render(&gpu, &p, &cancelled, Format::Animation, |i, _| i < 2).is_err());
            assert!(!cancelled.exists());
            let cancelled = dir.join("canceled-seq");
            assert!(output::render(&gpu, &p, &cancelled, Format::Sequence, |i, _| i < 2).is_err());
            assert!(!cancelled.exists());
            p.zoom = 3.0;
            assert!(output::render(
                &gpu,
                &p,
                &dir.join("cut.png"),
                Format::Still(16),
                |_, _| true
            )?);
            for w in SIZES {
                p.size = w;
                p.yaw = 64.;
                p.elevation = 40.;
                p.zoom = 1.;
                output::render(
                    &gpu,
                    &p,
                    &dir.join(format!("angle-{w}.png")),
                    Format::Still(11),
                    |_, _| true,
                )?;
            }
        }
    }
    // Cross the snapshot ring several times, including a burst beyond u8 frame indices.
    let mut long = Project::preset(4);
    long.resize(320);
    long.curves[1] = crate::animation::Track::shape(&[
        (0, 63),
        (12, 88),
        (53, 0),
        (71, 0),
        (82, 86),
        (125, 0),
        (260, 0),
        (275, 86),
        (310, 0),
    ]);
    long.size = 256;
    long.fx.delay = [72, 262];
    long.curves[0] = crate::animation::Track::shape(&[(0, 100), (240, 65), (268, 140), (300, 85)]);
    long.curves[16] = crate::animation::Track::shape(&[(0, 100), (160, 45), (268, 120)]);
    long.curves[5].set(270, 160, crate::animation::Ease::Hold);
    assert!(long.valid());
    let path = dir.join("long.json");
    std::fs::write(&path, serde_json::to_vec(&long).unwrap()).unwrap();
    assert_eq!(crate::editor::load_project(&path)?, long);
    output::render(
        &gpu,
        &long,
        &dir.join("long.png"),
        Format::Animation,
        |_, _| true,
    )?;
    gpu.prepare(&long, 270);
    for i in 0..270 {
        gpu.frame(&long, i, 0)?;
    }
    let late = gpu.frame(&long, 270, 256)?;
    assert!(late.chunks_exact(4).any(|px| px[3] > 190));
    output::still(&dir.join("late.png"), 256, 256, &late)?;
    long.first = 70;
    long.last = 80;
    output::render(
        &gpu,
        &long,
        &dir.join("rewind.png"),
        Format::Animation,
        |_, _| true,
    )?;
    log.push_str("320 frames, late keys, stage at 262 and rewind passed.\n");
    if std::env::args().any(|s| s == "--stress") {
        let gpu = Gpu::new(128)?;
        let mut extreme = Project::preset(1);
        extreme.grid = 128;
        extreme.resize(MAX_FRAMES);
        extreme.fx.enabled[1] = true;
        extreme.fx.delay[1] = MAX_FRAMES - 16;
        extreme.curves[0] = crate::animation::Track::shape(&[
            (0, 100),
            (MAX_FRAMES - 17, 90),
            (MAX_FRAMES - 10, 115),
        ]);
        let start = std::time::Instant::now();
        for i in 0..MAX_FRAMES {
            let bytes = gpu.frame(
                &extreme,
                i,
                if i == MAX_FRAMES - 9 || i == MAX_FRAMES - 1 {
                    256
                } else {
                    0
                },
            )?;
            if i == MAX_FRAMES - 9 {
                assert!(bytes.chunks_exact(4).any(|px| px[3] > 120));
                output::still(&dir.join("late-max.png"), 256, 256, &bytes)?;
            }
            if i == MAX_FRAMES - 1 {
                assert!(bytes.iter().all(|&x| x == 0));
            }
        }
        log.push_str(&format!(
            "{MAX_FRAMES} steps at 128^3 and late burst in {:?}\n",
            start.elapsed()
        ));
    }
    drop(gpu);
    for grid in GRIDS {
        let gpu = Gpu::new(grid)?;
        if std::env::args().any(|s| s == "--stress") && grid != DEFAULT_GRID {
            for j in 0..PRESETS.len() {
                let mut check = Project::preset(j);
                check.grid = grid;
                for i in 0..check.frames {
                    let pixels = gpu.frame(&check, i, 512)?;
                    assert!(
                        !output::border(&pixels, 512),
                        "grid {grid} preset {j} frame {i} touches border"
                    );
                }
            }
            log.push_str(&format!("All presets passed border check at {grid}^3\n"));
        }
        if grid == DEFAULT_GRID {
            // Changing only light controls must change smoke without moving its silhouette.
            let mut cloud = Project::preset(2);
            cloud.shading.glow = 0.;
            cloud.shading.show_sparks = false;
            for f in 0..35 {
                gpu.frame(&cloud, f, 0)?;
            }
            for (i, frame) in [(40, 16), (41, 34)] {
                let full = gpu.frame(&cloud, frame, 512)?;
                let mut flat = cloud.clone();
                flat.curves[i] = crate::animation::Track::shape(&[(frame, 0)]);
                assert_eq!(gpu.cached_frames(&flat), 35);
                let other = gpu.frame(&flat, frame, 512)?;
                assert!(
                    full.chunks_exact(4)
                        .zip(other.chunks_exact(4))
                        .all(|(a, b)| a[3] == b[3])
                );
                let affected = full
                    .chunks_exact(4)
                    .zip(other.chunks_exact(4))
                    .filter(|(a, b)| a[3] > 40 && a[0].abs_diff(b[0]) > 2)
                    .count();
                assert!(
                    affected > 200,
                    "lighting track {i} affected only {affected} pixels"
                );
                for (key, image) in [("on", full), ("off", other)] {
                    output::still(&dir.join(format!("light-{i}-{key}.png")), 512, 512, &image)?;
                }
                log.push_str(&format!(
                    "Light track {i} at {frame} changed {affected} pixels with identical alpha.\n"
                ));
            }
        }
        if grid == 128 {
            let mut samples = Vec::new();
            for seed in [614, 19, 201, 5721, 614] {
                let mut branches = Project::preset(1);
                branches.seed = seed;
                branches.grid = grid;
                branches.shading.show_sparks = false;
                branches.fx.wave = false;
                for i in 0..11 {
                    gpu.frame(&branches, i, 0)?;
                }
                let bytes = gpu.frame(&branches, 11, 384)?;
                output::still(&dir.join(format!("branch-{seed}.png")), 384, 384, &bytes)?;
                samples.push(bytes);
            }
            assert_eq!(samples[0], samples[4], "seed repeatability");
            for a in 0..4 {
                for b in 0..a {
                    let changed = samples[a]
                        .chunks_exact(4)
                        .zip(samples[b].chunks_exact(4))
                        .filter(|(x, y)| x[3].abs_diff(y[3]) > 40)
                        .count();
                    assert!(changed > 1200, "only {changed} silhouette changes");
                }
            }
            log.push_str("Four distinct seeded silhouettes and exact repeat passed.\n");
            let mut wide = Project::preset(1);
            wide.grid = grid;
            wide.fire = 8.;
            wide.smoke = 10.;
            wide.vortex = 10.;
            wide.curl = 10.;
            wide.spikes = 5.;
            wide.shading.breakup = 10.;
            wide.shading.billows = 10.;
            wide.detail = 9.;
            wide.fx.duration = 180;
            wide.fx.size = 15.;
            wide.fx.trail = 15.;
            wide.shading.sparks = 10.;
            wide.curves[0] = crate::animation::Track::shape(&[(0, 1000), (8, 0)]);
            wide.curves[3] = crate::animation::Track::shape(&[(0, 1000)]);
            assert!(wide.valid());
            for i in 0..8 {
                gpu.frame(&wide, i, 0)?;
            }
            let full = gpu.frame(&wide, 8, 256)?;
            assert!(full.chunks_exact(4).any(|p| p[3] > 128));
            wide.shading.show_sparks = false;
            wide.fx.wave = false;
            wide.shading.show_smoke = false;
            assert!(gpu.frame(&wide, 8, 256)?.iter().all(|&x| x == 0));
            assert!(
                gpu.frame(&wide, 1, 256)?
                    .chunks_exact(4)
                    .any(|p| p[3] > 128)
            );
            log.push_str("Expanded sliders and 1000% to zero on cached fire passed.\n");
        }
        let mut trial = Project::preset(1);
        trial.grid = grid;
        trial.resize(48);
        trial.size = 384;
        let start = std::time::Instant::now();
        let dest = dir.join(format!("grid-{grid}.png"));
        assert!(!output::render(
            &gpu,
            &trial,
            &dest,
            Format::Animation,
            |_, _| true
        )?);
        gpu.prepare(&trial, 9);
        for i in 0..9 {
            gpu.frame(&trial, i, 0)?;
        }
        let frame = gpu.frame(&trial, 9, 384)?;
        assert!(frame.chunks_exact(4).any(|x| x[3] > 220));
        output::still(&dir.join(format!("grid-{grid}-9.png")), 384, 384, &frame)?;
        log.push_str(&format!(
            "{grid}^3 48 frames and scrub {:?}\n",
            start.elapsed()
        ));
    }
    std::fs::write(dir.join("report.txt"), log).map_err(|e| e.to_string())
}
