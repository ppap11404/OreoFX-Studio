// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use crate::{
    animation::Track,
    layers::{Content, Pose, Strip},
};
fn energy(p: &[u8]) -> u64 {
    p.chunks_exact(4).map(|p| u64::from(p[3])).sum()
}
fn render_project() -> Project {
    let mut p = Project::default();
    p.grid = 128;
    p.size = 256;
    p.resize(48);
    p
}
#[test]
#[ignore = "GPU"]
fn analytic_crown_ignores_previous_solver_snapshots() -> Result<(), String> {
    let gpu = Gpu::new(128)?;
    let mut crown = crate::gallery::ITEMS[1].project()?;
    crown.grid = 128;
    let frames = [12, 33, 42];
    let render = || {
        frames
            .iter()
            .map(|&i| gpu.frame(&crown, i, 256))
            .collect::<Result<Vec<_>, _>>()
    };
    let clean = render()?;
    let p = render_project();
    for i in 0..=42 {
        gpu.frame(&p, i, 0)?;
    }
    let warm = render()?;
    for (i, (a, b)) in frames.iter().zip(clean.iter().zip(&warm)) {
        let diff = a.iter().zip(b).filter(|(x, y)| x != y).count();
        assert!(energy(a) > 0);
        assert_eq!(diff, 0, "crown at F{i} depends on a previous project");
    }
    Ok(())
}

#[test]
fn erase_mask_can_be_exported_as_a_source() -> Result<(), String> {
    use crate::layers::Blend;
    let mut p = render_project();
    let id = p.add_layer("particles", 0)?;
    p.stack.get_mut(id).unwrap().blend = Blend::Erase;
    let isolated = p.solo_export(id)?;
    assert_eq!(p.stack.get(id).unwrap().blend, Blend::Erase);
    assert_eq!(isolated.stack.get(id).unwrap().blend, Blend::Normal);
    assert!(!isolated.stack.base_active());
    Ok(())
}
#[test]
fn memory_fallback_preserves_ping_pong() {
    for grid in crate::project::GRIDS {
        let mut n = super::cache_slots(grid);
        while let Some(next) = super::smaller_cache(n) {
            assert!(next < n && next >= 2 && next % 2 == 0);
            n = next;
        }
        assert_eq!(n, 2);
    }
}
#[test]
fn clip_integrals_and_loop() {
    let mut x = Strip {
        start: 5,
        ..Default::default()
    };
    x.rate = Track::shape(&[(0, 100), (4, 300)]);
    assert_eq!(x.source_time(9, 20), 8);
    x.reverse = true;
    assert_eq!(x.source_time(9, 20), 11);
    let mut p = render_project();
    p.stack.loop_blend = 10;
    p.stack.post.shutter = 1.6;
    p.stack.post.samples = 5;
    for t in 0..p.frames {
        let weights = Gpu::exposures(&p, t);
        assert!(weights.keys().all(|k| *k < p.frames));
        assert!((weights.values().sum::<f32>() - 1.).abs() < 0.0002);
    }
    assert_eq!(Gpu::exposures(&p, p.frames), Gpu::exposures(&p, 0));
}
#[test]
fn layers_invariants() -> Result<(), String> {
    use crate::layers::KINDS;
    for (kind, _) in KINDS {
        let mut p = render_project();
        let id = p.add_layer(kind, 0).map_err(|e| format!("{kind} {e}"))?;
        let b = p.copy_layer(id)?;
        assert_ne!(id, b);
        p.stack.get_mut(id).unwrap().locked = true;
        assert!(p.stack.move_layer(id, 1).is_err());
        assert!(p.stack.remove(id).is_err());
        p.stack.move_layer(b, 0)?;
        assert!(p.valid());
        let q: Project =
            serde_json::from_str(&serde_json::to_string(&p).unwrap()).map_err(|e| e.to_string())?;
        assert_eq!(q, p);
        p.stack.isolated(b)?;
        assert!(p.stack.active(p.stack.get(b).unwrap()));
    }
    Ok(())
}
#[test]
#[ignore = "GPU"]
fn stack_random_access() -> Result<(), String> {
    let gpu = Gpu::new(128)?;
    let mut p = render_project();
    p.shading.show_sparks = false;
    p.add_layer("flow", 0)?;
    p.add_layer("jet", 0)?;
    p.add_layer("electric", 0)?;
    let vol = p.add_layer("smoke", 2)?;
    let s = p.stack.get_mut(vol).unwrap();
    s.pose.opacity = 0.38;
    s.pose.position = [-0.32, 0., 0.];
    s.pose.scale = 0.7;
    s.start = 3;
    s.keys.insert(0, s.pose);
    s.keys.insert(
        42,
        Pose {
            rotation: [0., 60., 0.],
            ..s.pose
        },
    );
    let at = 10;
    let a = gpu.frame(&p, at, 192)?;
    assert!(energy(&a) > 65000);
    assert!(gpu.field.borrow().has(at));
    assert!(gpu.field.borrow().has_profiles());
    let mut max_speed = 0f32;
    for i in -8..8 {
        max_speed = max_speed.max(
            gpu.field
                .borrow()
                .velocity(5, glam::Vec3::new(i as f32 * 0.04, -0.31, 0.))
                .length(),
        );
    }
    assert!(max_speed > 0.0001);
    let b = gpu.frame(&p, at + 2, 192)?;
    assert!(a != b);
    assert!(
        a == gpu.frame(&p, at, 192)?,
        "nonsequential seek changed output"
    );
    gpu.clear_cache();
    for t in 0..at {
        gpu.frame(&p, t, 0)?;
    }
    assert!(a == gpu.frame(&p, at, 192)?, "pre-roll changed output");
    p.stack.post.shutter = 2.;
    let moving = gpu.frame(&p, at, 192)?;
    assert!(moving != a);
    p.stack.backwards = true;
    assert!(moving == gpu.frame(&p, p.frames - 1 - at, 192)?);
    p.stack.post.shutter = 0.;
    p.stack.backwards = false;
    p.stack.get_mut(vol).unwrap().enabled = false;
    assert!(a != gpu.frame(&p, at, 192)?);
    p.stack.base.enabled = false;
    for s in &mut p.stack.layers {
        s.strip.enabled = false;
    }
    assert_eq!(energy(&gpu.frame(&p, at, 192)?), 0);
    Ok(())
}
#[test]
#[ignore = "GPU"]
fn depth_and_particles() -> Result<(), String> {
    let gpu = Gpu::new(128)?;
    let mut p = render_project();
    p.shading.show_sparks = false;
    p.fx.wave = false;
    p.fire = 0.;
    p.smoke = 5.;
    p.elevation = 0.;
    p.yaw = 0.;
    let id = p.add_layer("particles", 0)?;
    let layer = p.stack.layer_mut(id).unwrap();
    let Content::Particles(e) = &mut layer.content else {
        unreachable!()
    };
    e.duration = 1;
    e.life = 40.;
    e.radius = 0.02;
    e.speed = 0.;
    e.lift = 0.004;
    e.gravity = 0.;
    e.size = 7.;
    e.count = 20;
    e.turbulence = 0.;
    e.trail = 0.;
    let at = 10;
    p.stack.get_mut(id).unwrap().enabled = false;
    let blank = gpu.frame(&p, at, 256)?;
    let difference = |a: &[u8]| {
        a.iter()
            .zip(&blank)
            .map(|(x, y)| u64::from(x.abs_diff(*y)))
            .sum::<u64>()
    };
    p.stack.get_mut(id).unwrap().enabled = true;
    p.stack.get_mut(id).unwrap().pose.position[2] = 0.95;
    let front = difference(&gpu.frame(&p, at, 256)?);
    p.stack.get_mut(id).unwrap().pose.position[2] = -0.95;
    let back = difference(&gpu.frame(&p, at, 256)?);
    eprintln!("Smoke depth: particle contribution front {front}, behind {back}");
    assert!(front > 500 && back < front / 2);
    Ok(())
}
#[test]
#[ignore = "GPU and Blender OpenVDB"]
fn vdb_from_gpu() -> Result<(), String> {
    let gpu = Gpu::new(128)?;
    let mut p = render_project();
    p.fx.wave = false;
    p.shading.show_sparks = false;
    let dir = std::env::temp_dir().join(format!("Oreo-Scene-{}", std::process::id()));
    gpu.export_vdb(&p, 0, 7, 9, &dir, |_, _| true)?;
    let paths = (7..=9)
        .map(|i| dir.join(format!("volume_{i:05}.vdb")))
        .collect::<Vec<_>>();
    let clip = crate::vdb::load_clip_axis(&paths, 128, false)?;
    for i in 7..=9 {
        let a = gpu.snapshot(&p, i, || true)?;
        let b = clip.frame(i - 7, 128)?;
        assert!(a.packed == b.packed && a.history == b.history);
        assert!(a.packed.iter().any(|v| *v != 0));
    }
    let original = gpu.frame(&p, 8, 256)?;
    let s = Strip {
        start: 7,
        seed: p.seed,
        ..Default::default()
    };
    p.stack.insert(crate::layers::Layer {
        strip: s,
        content: Content::Vdb(clip),
    })?;
    p.stack.base.enabled = false;
    let baked = gpu.frame(&p, 8, 256)?;
    assert!(energy(&baked) > 20000);
    let diff = original
        .iter()
        .zip(&baked)
        .map(|(x, y)| x.abs_diff(*y) as u64)
        .sum::<u64>();
    eprintln!(
        "Baked vs original mean difference {}",
        diff as f64 / original.len() as f64
    );
    assert!(diff < original.len() as u64);
    for path in paths {
        let _ = std::fs::remove_file(path);
    }
    let _ = std::fs::remove_dir(dir);
    Ok(())
}
#[test]
#[ignore = "GPU"]
fn solver_clock_and_particle_time() -> Result<(), String> {
    let gpu = Gpu::new(128)?;
    let mut p = render_project();
    p.resize(24);
    let id = p.add_layer("flow", 0)?;
    p.add_layer("jet", 0)?;
    p.stack.base.trim = 3;
    p.stack.base.start = 2;
    p.stack.base.reverse = true;
    p.stack.get_mut(id).unwrap().start = 3;
    p.stack.get_mut(id).unwrap().speed = 1.5;
    let l = p.stack.layer_mut(id).unwrap();
    if let Content::Particles(e) = &mut l.content {
        e.occlusion = 0.;
        e.flow = 0.92;
        e.count = 230;
        e.duration = 6;
        e.life = 20.;
    }
    let original = gpu.frame(&p, 13, 192)?;
    let solo = gpu.frame(&p.solo_export(id)?, 13, 192)?;
    assert!(energy(&solo) > 0);
    let mut hidden = p.clone();
    hidden.stack.base.enabled = false;
    let clean = gpu.frame(&hidden, 13, 192)?;
    assert_ne!(solo.len(), 0);
    assert!(
        solo != clean,
        "isolating particles must preserve field advection"
    );
    assert!(!gpu.field.borrow().has(9));
    gpu.clear_cache();
    assert!(clean == gpu.frame(&hidden, 13, 192)?);
    for i in 0..=14 {
        gpu.frame(&p, i, 192)?;
    }
    assert!(
        original == gpu.frame(&p, 13, 192)?,
        "backwards base must agree on random seek"
    );
    p.stack.base.pose.position = [0.26, 0.07, 0.1];
    p.stack.base.pose.rotation[1] = 65.;
    let moved = gpu.frame(&p, 13, 192)?;
    gpu.clear_cache();
    assert!(
        moved == gpu.frame(&p, 13, 192)?,
        "cached field must use edited transforms"
    );
    assert!(moved != original);
    Ok(())
}
#[test]
#[ignore = "GPU"]
fn interrupted_preroll_can_resume() -> Result<(), String> {
    let gpu = Gpu::new(128)?;
    let mut p = render_project();
    p.stack.backwards = true;
    let mut steps = 0;
    let r = gpu.frame_checked(&p, 3, 128, || {
        steps += 1;
        steps < 6
    });
    assert!(r.is_err() && steps == 6);
    assert_eq!(gpu.cached_frames(&p), 5);
    let restarted = gpu.frame(&p, 3, 128)?;
    gpu.clear_cache();
    assert!(gpu.frame(&p, 3, 128)? == restarted);
    Ok(())
}
