// SPDX-License-Identifier: GPL-3.0-only

use crate::{
    gpu::Gpu,
    mesh::{Mask, Mesh, Pose, Role},
    output::{self, Format},
    project::Project,
};
use std::{fs, path::Path};
#[test]
fn turns_keep_sun() {
    let mut p = Project::default();
    p.yaw = 17.;
    p.shading.sun = -38.;
    for n in [8, 16, 32] {
        p.scene.faces = n;
        for rev in [false, true] {
            p.scene.reverse = rev;
            for i in 0..n {
                p.scene.view = i;
                let u = p.evaluated(7).uniforms(7, 256);
                assert!((u[8][3] - u[2][0] - (-38f32).to_radians()).abs() < 1e-5);
                assert!(
                    (u[2][0].to_degrees()
                        - 17.
                        - (if rev { -1. } else { 1. }) * 360. * i as f32 / n as f32)
                        .abs()
                        < 0.001
                );
            }
        }
    }
}
#[test]
fn obj_and_pose() {
    let mut c = Mesh::load(Path::new("tests/wall.obj"), 30).unwrap();
    c.base.offset = [0., 0.25, -0.2];
    c.base.scale = 0.7;
    assert!(Mask::bake(Some(&c), 128, 0, 30).blocked([0., -0.18, -0.4]));
    c.keys.insert(0, c.base);
    c.keys.insert(
        10,
        Pose {
            scale: 1.3,
            power: 0.,
            ..c.base
        },
    );
    assert_eq!(c.pose(5).scale, 1.);
    assert_eq!(c.pose(5).power, 0.5);
}

pub(crate) fn motion_fixtures() -> Result<(), String> {
    static PREPARED: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();
    PREPARED
        .get_or_init(|| {
            let ready = || {
                ["travel.glb", "deform.abc"]
                    .iter()
                    .all(|name| Path::new("test-output").join(name).is_file())
            };
            if ready() {
                return Ok(());
            }
            let mut cmd = std::process::Command::new(crate::vdb::blender()?);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0800_0000);
            }
            let out = cmd
                .args([
                    "--background",
                    "--factory-startup",
                    "--disable-autoexec",
                    "--python-exit-code",
                    "1",
                    "--python",
                    "tests/create_motion.py",
                    "--",
                    "--missing-only",
                ])
                .output()
                .map_err(|e| e.to_string())?;
            if !out.status.success() || !ready() {
                return Err(format!(
                    "Unable to prepare motion fixtures ({})\n{}\n{}",
                    out.status,
                    String::from_utf8_lossy(&out.stderr),
                    String::from_utf8_lossy(&out.stdout)
                ));
            }
            Ok(())
        })
        .clone()
}

#[test]
#[ignore = "requires Blender and a GPU"]
fn gpu_scene() -> Result<(), String> {
    motion_fixtures()?;
    let root = Path::new("test-output");
    let dir = root.join(format!("views-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let mut p = Project::preset(1);
    p.grid = 128;
    p.size = 256;
    p.resize(36);
    p.last = 23;
    p.fps = 30;
    p.fx.wave = false;
    p.scene.focus = 0.94;
    p.scene.pitch = 6.;
    p.spread = 0.80;
    p.offset = -0.31;
    p.lift = 0.30;
    p.scene.faces = 8;
    p.shading.sun = -48.;
    let gpu = Gpu::new(128)?;
    println!("{} {:?}", gpu.name, dir);
    let save = |name: &str, project: &Project| {
        let file = root.join(format!("{name}.json"));
        fs::write(&file, serde_json::to_vec(&project).unwrap()).unwrap();
        assert_eq!(crate::editor::load_project(&file).unwrap(), *project);
    };
    save("Directional", &p);
    output::render(&gpu, &p, &dir.join("eight"), Format::Animation, |_, _| true)?;
    assert_eq!(gpu.cached_frames(&p), 24);
    let bytes = gpu.frame(&p, 7, 256)?;
    assert!(bytes.iter().skip(3).step_by(4).any(|&a| a > 20));
    let mut m = Mesh::load(Path::new("tests/wall.obj"), p.fps)?;
    m.base.offset = [0., 0.25, -0.18];
    m.base.scale = 0.8;
    let mut wall = p.clone();
    wall.scene.collider = Some(m);
    assert_eq!(gpu.cached_frames(&wall), 0);
    for i in 0..7 {
        gpu.frame(&wall, i, 0)?;
    }
    let obstructed = gpu.frame(&wall, 7, 256)?;
    assert_ne!(bytes, obstructed);
    output::still(&dir.join("wall.png"), 256, 256, &obstructed)?;
    save("Wall", &wall);
    p.scene.faces = 16;
    p.scene.reverse = true;
    p.first = 4;
    p.last = 6;
    output::render(&gpu, &p, &dir.join("sixteen"), Format::Sequence, |_, _| {
        true
    })?;
    p.scene.faces = 32;
    output::render(
        &gpu,
        &p,
        &dir.join("thirtytwo"),
        Format::Still(6),
        |_, _| true,
    )?;
    let cancel = dir.join("cancel");
    assert!(output::render(&gpu, &p, &cancel, Format::Animation, |i, _| i < 5).is_err());
    assert!(!cancel.exists());
    p.scene.faces = 1;
    p.scene.reverse = false;
    p.first = 0;
    p.last = 29;
    p.scene.focus = 0.;
    for (filename, name) in [
        ("travel.glb", "Node-motion"),
        ("deform.abc", "Baked-motion"),
    ] {
        let mut c = Mesh::load(&root.join(filename), 30)?;
        let f = &c.mesh.clips[0].frames;
        println!("{filename} frames {}", f.len());
        assert!(f.len() >= 12);
        assert_ne!(&f[0], &f[6]);
        let extent =
            |a: &crate::mesh::Geometry| a.vertices.iter().map(|pt| pt[1]).fold(-100f32, f32::max);
        if filename.ends_with("abc") {
            assert!(extent(&f[6]) > extent(&f[0]) + 0.1)
        }
        // At the first frame the center of the closed cube lies over the pivot.
        c.base.offset = [0., 0., 0.];
        assert!(Mask::bake(Some(&c), 128, 0, 30).blocked(crate::mesh::ORIGIN));
        c.fill = false;
        assert!(!Mask::bake(Some(&c), 128, 0, 30).blocked(crate::mesh::ORIGIN));
        c.fill = true;
        c.role = Role::Emit;
        c.looping = false;
        c.base = Pose {
            offset: [-0.28, 0.25, 0.],
            scale: 0.31,
            ..Pose::default()
        };
        c.keys.insert(0, c.base);
        c.keys.insert(
            12,
            Pose {
                offset: [0.15, 0.45, 0.],
                power: 1.4,
                ..c.base
            },
        );
        c.keys.insert(
            16,
            Pose {
                offset: [0.16, 0.47, 0.],
                power: 0.,
                ..c.base
            },
        );
        p.scene.collider = Some(c);
        save(name, &p);
        output::render(
            &gpu,
            &p,
            &root.join(format!("{name}.png")),
            Format::Animation,
            |_, _| true,
        )?;
        let emission = gpu.frame(&p, 8, 256)?;
        assert!(emission.iter().skip(3).step_by(4).any(|&a| a > 64));
        p.scene.collider.as_mut().unwrap().role = Role::Both;
        assert_eq!(gpu.cached_frames(&p), 0);
        let frame = gpu.frame(&p, 0, 256)?;
        assert!(frame.iter().skip(3).step_by(4).any(|&a| a > 10));
    }
    Ok(())
}
#[test]
#[ignore = "requires a GPU"]
fn crown_lifecycle() -> Result<(), String> {
    let mut p = Project::preset(0);
    p.grid = 128;
    p.fx.wave = false;
    p.shading.show_sparks = false;
    p.shading.mushroom = true;
    p.curves.fill(Default::default());
    p.resize(32);
    let g = Gpu::new(128)?;
    let mut frames = Vec::new();
    for i in 0..32 {
        let draw = matches!(i, 0 | 7 | 20 | 31);
        let rgba = g.frame(&p, i, if draw { 256 } else { 0 })?;
        if draw {
            frames.push(rgba);
        }
    }
    let coverage = |im: &[u8]| im.chunks_exact(4).filter(|px| px[3] > 64).count();
    let hot = |im: &[u8]| {
        im.chunks_exact(4)
            .filter(|px| px[0] > 185 && px[3] > 64)
            .count()
    };
    assert!(coverage(&frames[1]) > 2 * coverage(&frames[0]));
    assert!(hot(&frames[1]) > 2000);
    assert!(coverage(&frames[2]) > 2000 && hot(&frames[2]) < 100);
    assert_eq!(coverage(&frames[3]), 0);
    assert_eq!(g.frame(&p, 7, 256)?, frames[1]);
    p.set_mist_tail(16);
    assert_eq!((p.frames, p.last), (48, 47));
    g.prepare(&p, 0);
    let mut density = Vec::new();
    for i in 0..48 {
        let draw = matches!(i, 7 | 21 | 30 | 37 | 47);
        let rgba = g.frame(&p, i, if draw { 256 } else { 0 })?;
        if i == 7 {
            assert_eq!(rgba, frames[1]);
        }
        if draw && i > 7 {
            let alpha: Vec<_> = rgba.chunks_exact(4).map(|px| px[3]).collect();
            if i == 37 {
                assert!(alpha.iter().all(|&a| a < 128));
                assert!(alpha.iter().filter(|&&a| a > 15).count() > 500);
            }
            density.push(alpha.iter().map(|&a| a as u64).sum::<u64>());
        }
    }
    assert!(density.windows(2).all(|pair| pair[0] > pair[1]));
    assert_eq!(density.last(), Some(&0));
    p.set_mist_tail(0);
    assert_eq!((p.frames, p.last), (32, 31));
    p.shading.show_fire = false;
    p.shading.show_smoke = false;
    assert_eq!(coverage(&g.frame(&p, 7, 256)?), 0);
    Ok(())
}

#[test]
#[ignore = "requires a GPU"]
fn arc_depth_and_scattering() -> Result<(), String> {
    let mut p = Project::preset(0);
    p.grid = 128;
    p.fx.wave = false;
    p.shading.show_sparks = false;
    p.shading.show_fire = false;
    p.smoke = 5.;
    p.curves[1] = Default::default();
    let g = Gpu::new(128)?;
    for i in 0..14 {
        g.frame(&p, i, 0)?;
    }
    let base = g.frame(&p, 14, 256)?;
    p.electric.enabled = true;
    p.electric.ring = 0.;
    p.electric.shell = 0.;
    p.electric.radial = 0.;
    p.electric.cloud = 2.;
    p.electric.count = 18.;
    p.electric.height = 0.13;
    p.electric.shell_radius = 0.15;
    p.electric.scatter = 0.;
    p.electric.occlusion = 0.;
    let free = g.frame(&p, 14, 256)?;
    p.electric.occlusion = 2.;
    let covered = g.frame(&p, 14, 256)?;
    p.electric.scatter = 2.;
    let lit = g.frame(&p, 14, 256)?;
    let delta = |frame: &[u8]| {
        frame
            .iter()
            .zip(&base)
            .map(|(a, b)| a.abs_diff(*b) as usize)
            .sum::<usize>()
    };
    assert!(delta(&free) > delta(&covered));
    assert!(delta(&lit) > delta(&covered));
    assert_eq!(g.cached_frames(&p), 15);
    p.shading.show_smoke = false;
    let empty = g.frame(&p, 14, 256)?;
    p.electric.scatter = 0.;
    p.electric.occlusion = 0.;
    assert_eq!(empty, g.frame(&p, 14, 256)?);
    p.electric.enabled = false;
    p.shading.show_smoke = true;
    assert_eq!(base, g.frame(&p, 14, 256)?);
    Ok(())
}

#[test]
#[ignore = "requires a GPU"]
fn white_wave_layers_and_timing() -> Result<(), String> {
    let mut p = Project::preset(0);
    p.grid = 128;
    p.curves.fill(Default::default());
    p.shading.show_fire = false;
    p.shading.show_smoke = false;
    p.shading.show_sparks = false;
    p.fx.wave = true;
    p.fx.vapor = true;
    p.fx.vapor_lift = 0.8;
    p.fx.width = 1.;
    p.fx.radius = 0.67;
    p.fx.duration = 24;
    p.fx.enabled = [false, false];
    let g = Gpu::new(128)?;
    let mut frames = Vec::new();
    for i in 0..=24 {
        let draw = matches!(i, 0 | 3 | 10 | 19 | 24);
        let rgba = g.frame(&p, i, if draw { 256 } else { 0 })?;
        if draw {
            frames.push(rgba);
        }
    }
    let mass = |im: &[u8]| im.chunks_exact(4).map(|px| px[3] as u64).sum::<u64>();
    let top = |im: &[u8]| im.chunks_exact(4).position(|px| px[3] > 32).unwrap() / 256;
    assert_eq!(mass(&frames[0]), 0);
    assert_eq!(mass(&frames[4]), 0);
    assert!(mass(&frames[2]) > mass(&frames[1]) && mass(&frames[2]) > mass(&frames[3]));
    assert!(
        frames[2]
            .chunks_exact(4)
            .any(|p| p[3] > 160 && p[0..3].iter().all(|&x| x > 185))
    );
    assert_eq!(frames[2], g.frame(&p, 10, 256)?);
    p.curves[61] = crate::animation::Track::shape(&[(10, 0)]);
    assert!(top(&g.frame(&p, 10, 256)?) > top(&frames[2]) + 20);
    p.fx.wave = false;
    assert_eq!(mass(&g.frame(&p, 10, 256)?), 0);
    p.fx.wave = true;
    p.fx.enabled[0] = true;
    p.fx.delay = [14, 26];
    g.prepare(&p, 0);
    for i in 0..24 {
        g.frame(&p, i, 0)?;
    }
    assert!(mass(&g.frame(&p, 24, 256)?) > 0);
    Ok(())
}

#[test]
#[ignore = "requires a GPU"]
fn dome_seek_curves_and_mixed_layers() -> Result<(), String> {
    let mut p = Project::preset(6);
    let g = Gpu::new(128)?;
    let mass = |im: &[u8]| im.chunks_exact(4).map(|px| px[3] as u64).sum::<u64>();
    assert!(p.visible());
    let full = g.frame(&p, 28, 256)?;
    let peak = mass(&full);
    assert!((3_000_000..5_400_000).contains(&peak));
    assert!(!output::border(&full, 256));
    for i in [0, 2, 81, 84] {
        assert_eq!(mass(&g.frame(&p, i, 256)?), 0);
    }
    for i in [7, 71] {
        let partial = mass(&g.frame(&p, i, 256)?);
        assert!(partial > 0 && partial < peak * 3 / 4);
    }
    assert_eq!(g.frame(&p, 28, 256)?, full);
    p.resize(169);
    assert_eq!(g.frame(&p, 56, 256)?, full);
    p.resize(85);
    p.yaw = 90.;
    assert_ne!(g.frame(&p, 28, 256)?, full);
    p.yaw = 0.;
    p.curves[64] = crate::animation::Track::shape(&[(0, 0), (27, 0), (28, 100)]);
    assert_ne!(g.frame(&p, 28, 256)?, full);
    p.curves[62] = crate::animation::Track::shape(&[(28, 50)]);
    assert!(mass(&g.frame(&p, 28, 256)?) < peak / 2);
    p.curves[69] = crate::animation::Track::shape(&[(28, 0)]);
    assert_eq!(mass(&g.frame(&p, 28, 256)?), 0);
    p.curves.fill(Default::default());
    p.fx.wave = true;
    for i in 0..9 {
        g.frame(&p, i, 0)?;
    }
    let combined = g.frame(&p, 9, 256)?;
    p.orb.enabled = false;
    let wave = g.frame(&p, 9, 256)?;
    assert!(mass(&combined) > mass(&wave) && mass(&wave) > 0);
    p.fx.wave = false;
    assert!(!p.visible());
    assert_eq!(mass(&g.frame(&p, 9, 256)?), 0);
    Ok(())
}
