// SPDX-License-Identifier: GPL-3.0-only
use super::*;
fn sample(pool: &mut Pool, p: &Project, i: usize, w: u32) -> Vec<u8> {
    let s = p.stack.layer(1).unwrap();
    let Content::Liquid(e) = &s.content else {
        panic!()
    };
    let mut image = pool
        .render(
            e,
            &p.evaluated(i),
            &s.strip,
            i,
            s.strip.sample(i, p.frames),
            w,
            &Field::default(),
            &mut || true,
        )
        .unwrap();
    crate::post::tint(&mut image, s.strip.sample(i, p.frames));
    image
}
#[test]
fn checked_ranges_and_json() {
    for src in ["splash", "underwater", "stream"] {
        let p = project(src, 314159).unwrap();
        let text = serde_json::to_vec(&p).unwrap();
        assert_eq!(p, serde_json::from_slice::<Project>(&text).unwrap());
        assert!(p.valid());
        let Content::Liquid(mut q) = p.stack.layers[0].content.clone() else {
            panic!()
        };
        q.cells = 1024;
        assert!(!q.valid());
        q.cells = 96;
        q.curves.insert("bad".into(), Track::default());
        assert!(!q.valid());
        q.curves.clear();
        q.duration = 0;
        assert!(!q.valid());
    }
}
#[test]
fn water_contact_cache_rewind_angle_and_tail() {
    let dest = std::env::var_os("OREOFX_LIQUID_PROOF_DIR").map(std::path::PathBuf::from);
    for src in ["splash", "underwater", "stream"] {
        let mut p = project(src, 712693).unwrap();
        let w = if dest.is_some() { 384 } else { 128 };
        let mut pool = Pool::default();
        let mut first = None;
        let start = std::time::Instant::now();
        for i in [0, 3, 7, 13, 18, 23, 31, 38, 47, 56, 67, p.last] {
            let img = sample(&mut pool, &p, i, w);
            if i == 13 {
                first = Some(img.clone());
                assert!(img.chunks_exact(4).any(|c| c[3] > 100));
            }
            if i == p.last {
                assert!(img.chunks_exact(4).all(|c| c[3] == 0));
            }
            let world = &pool.entries[0].world;
            assert!(
                world
                    .drops
                    .iter()
                    .all(|v| v.p.is_finite() && v.v.is_finite())
            );
            if let Some(root) = &dest {
                let file = root.join(format!("{src}-{i:03}.png"));
                ::image::save_buffer(file, &img, w, w, ::image::ColorType::Rgba8).unwrap();
                println!(
                    "{src} F{i} particles {} contacts {} secondary {} breakout {:?} max alpha {}",
                    world.drops.len(),
                    world.contacts,
                    world.secondary,
                    world.breakout,
                    img.chunks_exact(4).map(|v| v[3]).max().unwrap()
                );
            }
        }
        let world = &pool.entries[0].world;
        eprintln!(
            "{src}: {} frames simulated, contacts {}, total {:?}.",
            p.frames,
            world.contacts,
            start.elapsed()
        );
        assert!(world.contacts > 0 && world.secondary > 0);
        if src == "underwater" {
            assert!(world.breakout.is_some());
        }
        let reference = first.unwrap();
        assert_eq!(sample(&mut pool, &p, 13, w), reference);
        p.yaw = 90.;
        assert_ne!(sample(&mut pool, &p, 13, w), reference);
        p.yaw = 0.;
        assert_eq!(sample(&mut pool, &p, 13, w), reference);
        assert_eq!(pool.entries.len(), 1);
    }
}
#[test]
fn underwater_surface_contact_depends_on_depth_and_buoyancy() {
    let mut e = Liquid::new(Kind::Underwater);
    e.count = 384;
    e.cells = 64;
    let mut run = |depth: f32, b: f32| {
        e.depth = depth;
        e.buoyancy = b;
        let mut s = World::new(&e, 4321);
        let mut scratch = Scratch::default();
        for _ in 0..70 {
            s.step(&e, &mut scratch, None, None).unwrap()
        }
        s.breakout
    };
    let close = run(0.18, 1.).unwrap();
    let deep = run(0.55, 1.).unwrap();
    assert!(close < deep);
    assert!(run(0.95, 0.0).is_none());
}

// For repeatable performance comparisons, exercise every output pixel at
// four times the area of normal previews. The digest covers RGBA including
// transparent frames so optimizations can be checked against the same scene.
#[test]
fn full_water_measurement() {
    let Some(root) = std::env::var_os("OREOFX_WATER_BENCH") else {
        return;
    };
    use std::hash::{DefaultHasher, Hasher};
    let root = std::path::PathBuf::from(root);
    for (src, key) in [("splash", 15), ("underwater", 22), ("stream", 39)] {
        let p = project(src, 712693).unwrap();
        std::fs::write(
            root.join(format!("{src}.json")),
            serde_json::to_vec_pretty(&p).unwrap(),
        )
        .unwrap();
        let w = 512;
        let mut pool = Pool::default();
        let mut hash = DefaultHasher::new();
        let mut ms = vec![];
        let mut border = 0;
        let mut pad = w as usize;
        for i in 0..p.frames {
            let start = std::time::Instant::now();
            let img = sample(&mut pool, &p, i, w);
            ms.push(start.elapsed().as_secs_f64() * 1000.);
            hash.write(&img);
            let side = w as usize;
            for (j, c) in img.chunks_exact(4).enumerate().filter(|(_, c)| c[3] >= 4) {
                let (x, y) = (j % side, j / side);
                let d = x.min(y).min(side - 1 - x).min(side - 1 - y);
                pad = pad.min(d);
                if d == 0 {
                    border = border.max(c[3]);
                }
            }
            if [0, 2, 5, 10, 15, 20, 23, 27, 32, 39, 46, 55, 63, 70, 78].contains(&i) {
                ::image::save_buffer(
                    root.join(format!("{src}-{i:03}.png")),
                    &img,
                    w,
                    w,
                    ::image::ColorType::Rgba8,
                )
                .unwrap();
            }
        }
        ms.sort_by(f64::total_cmp);
        let card = sample(&mut pool, &p, key, 128);
        ::image::save_buffer(
            root.join(format!("{src}.png")),
            &card,
            128,
            128,
            ::image::ColorType::Rgba8,
        )
        .unwrap();
        println!(
            "WaterBench {src} frames={} total={:.1} median={:.2} p95={:.2} hash={:016x} margin={pad} edge={border}",
            p.frames,
            ms.iter().sum::<f64>(),
            ms[ms.len() / 2],
            ms[ms.len() * 95 / 100],
            hash.finish()
        );
    }
}

fn wall() -> crate::mesh::Collider {
    let mut wall = crate::mesh::Mesh::load(std::path::Path::new("tests/wall.obj"), 30).unwrap();
    wall.base.rotation[1] = 90.;
    wall.base.offset = [-0.13, 0.23, 0.];
    wall.base.scale = 1.;
    wall.role = crate::mesh::Role::Solid;
    wall.fill = false;
    wall
}
#[test]
fn water_sweeps_animated_wall_and_cue_follows_the_hit() {
    let mut p = project("jet", 19085).unwrap();
    let mut obstacle = wall();
    let mut pool = Pool::default();
    let free = sample(&mut pool, &p, 16, 144);
    assert_eq!(pool.entries[0].world.solid_hits, 0);
    p.scene.insert(obstacle.clone(), true).unwrap();
    let stopped = sample(&mut pool, &p, 16, 144);
    let (hit, at) = pool.entries[0].world.first_solid.expect("jet crossed wall");
    assert!(hit > 0 && hit < 13);
    assert!((at.x + 0.13).abs() < 0.04);
    assert!(pool.entries[0].world.solid_hits > 400);
    assert_ne!(free, stopped);
    let event_at = |p: &Project| {
        let l = p.stack.layer(1).unwrap();
        let Content::Liquid(e) = &l.content else {
            unreachable!()
        };
        event(e, p, &l.strip, "collision", || true)
    };
    let (frame, pos) = event_at(&p).unwrap();
    assert_eq!(hit, frame);
    assert!((pos[0] - at.x).abs() < 1e-5);
    obstacle.keys.insert(
        0,
        crate::mesh::Pose {
            offset: [0.51, 0.26, 0.],
            ..obstacle.base
        },
    );
    obstacle.keys.insert(16, obstacle.base);
    p.scene.insert(obstacle.clone(), false).unwrap();
    let moving = sample(&mut pool, &p, 16, 144);
    let (later, point) = event_at(&p).unwrap();
    assert!(later > hit && point[0] > pos[0]);
    assert_eq!(later, pool.entries[0].world.first_solid.unwrap().0);
    assert_ne!(moving, stopped);
    let _ = sample(&mut pool, &p, 4, 144);
    assert_eq!(moving, sample(&mut pool, &p, 16, 144));
    obstacle.role = crate::mesh::Role::Emit;
    p.scene.insert(obstacle, false).unwrap();
    assert_eq!(free, sample(&mut pool, &p, 16, 144));
    assert!(event_at(&p).is_err());
}
#[test]
fn animated_mesh_nozzle_uses_area_normals_power_and_inherited_velocity() {
    let mut p = project("jet", 152).unwrap();
    let mut c = wall();
    c.role = crate::mesh::Role::Emit;
    c.base.scale = 0.06;
    c.base.offset = [-0.31, 0.19, 0.];
    c.keys.insert(0, c.base);
    c.keys.insert(
        4,
        crate::mesh::Pose {
            offset: [-0.31, 0.19, 0.20],
            ..c.base
        },
    );
    c.keys.insert(
        5,
        crate::mesh::Pose {
            power: 0.,
            ..c.base
        },
    );
    p.scene.insert(c.clone(), true).unwrap();
    let update = |p: &mut Project, normals: bool, inherit: f32| {
        let Content::Liquid(e) = &mut p.stack.layer_mut(1).unwrap().content else {
            unreachable!()
        };
        e.source = Some(Source {
            mesh: "wall.obj".into(),
            normals,
            inherit,
        });
        e.heading = 180.;
        e.pitch = 0.;
    };
    update(&mut p, true, 1.);
    assert!(p.valid());
    let mut pool = Pool::default();
    let image = sample(&mut pool, &p, 0, 128);
    let drops = &pool.entries[0].world.drops;
    assert!(drops.len() > 50);
    let avg = drops.iter().map(|d| d.v).sum::<Vec3>() / drops.len() as f32;
    assert!(avg.x > 0.04 && avg.z > 0.035, "{avg:?}");
    assert!(drops.iter().all(|d| d.p.y > 0.10 && d.p.x > -0.34));
    let _ = sample(&mut pool, &p, 5, 128);
    let n = pool.entries[0].world.drops.len();
    let _ = sample(&mut pool, &p, 7, 128);
    assert!(pool.entries[0].world.drops.len() <= n);
    assert_eq!(sample(&mut pool, &p, 0, 128), image);
    update(&mut p, false, 0.);
    let _ = sample(&mut pool, &p, 0, 128);
    let drops = &pool.entries[0].world.drops;
    let avg = drops.iter().map(|d| d.v).sum::<Vec3>() / drops.len() as f32;
    assert!(avg.x < -0.04 && avg.z.abs() < 0.01, "{avg:?}");
    p.scene.insert(c, true).unwrap();
    let _ = sample(&mut pool, &p, 0, 128);
    assert!(pool.entries[0].world.drops.is_empty(), "ambiguous source");
    p.scene.remove();
    update(&mut p, true, 1.);
    assert_eq!(sample(&mut pool, &p, 0, 128), image);
}

#[test]
fn highest_liquid_budget_keeps_finite_wave_and_motion() {
    let mut e = Liquid::new(Kind::Splash);
    e.count = 48000;
    e.cells = 384;
    e.substeps = 5;
    e.duration = 2;
    assert!(e.valid());
    let mut s = World::new(&e, 48299);
    let mut temp = Scratch::default();
    for _ in 0..4 {
        s.step(&e, &mut temp, None, None).unwrap()
    }
    assert!(s.drops.len() > 35000);
    assert!(s.drops.iter().all(|d| d.p.is_finite() && d.v.is_finite()));
    assert!(
        s.surface
            .height
            .iter()
            .all(|x| x.is_finite() && x.abs() < 5.)
    );
}

#[test]
fn impact_tracks_primary_water_and_preserves_early_spray_ripples() {
    use solver::{Drop, Phase};
    let mut e = Liquid::new(Kind::Stream);
    e.duration = 1;
    e.substeps = 1;
    e.secondary = 0.;
    let mut world = World::new(&e, 23);
    world.next = 2;
    let mut scratch = Scratch::default();
    let drop = |x, phase| Drop {
        p: Vec3::new(x, 0.003, 0.),
        v: Vec3::new(0., -0.026, 0.),
        r: 0.009,
        air: 0.3,
        age: 2.,
        life: 44.,
        phase,
        id: 9,
    };
    world.drops.push(drop(-0.5, Phase::Spray));
    world.step(&e, &mut scratch, None, None).unwrap();
    assert_eq!(world.contacts, 1);
    assert!(world.first_hit.is_none() && world.surface.height.iter().any(|h| *h != 0.));
    world.drops.extend([
        drop(0.56, Phase::Water),
        drop(0.62, Phase::Water),
        drop(-0.18, Phase::Spray),
    ]);
    world.step(&e, &mut scratch, None, None).unwrap();
    let (frame, p) = world.first_hit.unwrap();
    assert_eq!(frame, 3);
    assert!((p.x - 0.59).abs() < 0.005 && p.y.abs() < 1e-5, "{p:?}");
}

#[test]
#[ignore = "physical GPU required"]
fn gpu_transfer_replay_and_momentum() {
    for (kind, engine) in [
        (Kind::Splash, Engine::Flip),
        (Kind::Stream, Engine::Apic),
        (Kind::Underwater, Engine::Apic),
    ] {
        let mut e = Liquid::new(kind);
        e.count = 1600;
        e.hydro.engine = engine;
        e.hydro.grid = 48;
        let mut world = World::new(&e, 84715);
        let mut scratch = Scratch::default();
        for _ in 0..6 {
            world.step(&e, &mut scratch, None, None).unwrap()
        }
        let mut copy = world.clone();
        for _ in 0..18 {
            world.step(&e, &mut scratch, None, None).unwrap();
            copy.step(&e, &mut scratch, None, None).unwrap()
        }
        assert_eq!(world.drops.len(), copy.drops.len());
        assert!(!world.drops.is_empty() && world.transport.steps > 0);
        for (a, b) in world.drops.iter().zip(&copy.drops) {
            assert_eq!(a.p, b.p);
            assert_eq!(a.v, b.v);
            assert!(a.v.is_finite() && a.v.length() <= 0.311);
        }
        println!(
            "{:?} {:?} device {} nodes {} transfers {} max_y {:.4}",
            kind,
            engine,
            world.transport.device,
            world.transport.nodes,
            world.transport.steps,
            world.drops.iter().map(|p| p.p.y).fold(0., f32::max)
        );
    }
    let mut e = Liquid::default();
    e.hydro.engine = Engine::Flip;
    e.hydro.grid = 128;
    e.hydro.separation = 0.;
    let v = Vec3::new(0.055, -0.02, 0.093);
    let mut particles: Vec<_> = (0..300)
        .map(|i| solver::Drop {
            p: Vec3::new(i as f32 * 0.002, 0., 0.),
            v,
            r: 0.01,
            air: 0.,
            age: 0.,
            life: 50.,
            phase: solver::Phase::Water,
            id: i,
        })
        .collect();
    let mut k = flip::Transport::default();
    k.transfer(&mut particles, &e, 0.5).unwrap();
    assert!(particles.iter().all(|p| (p.v - v).length() < 0.0005));
    assert!(k.nodes < 128u32.pow(3) / 10);
}
