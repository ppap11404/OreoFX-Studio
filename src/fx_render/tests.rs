// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use serde_json::json;

fn project(emitters: serde_json::Value) -> Project {
    let mut p = Project::preset(0);
    p.stack.base.enabled = false;
    p.grid = 128;
    p.size = 256;
    p.zoom = 1.;
    p.yaw = 0.;
    p.offset = 0.;
    p.pan = 0.;
    p.elevation = 30.;
    p.curves.iter_mut().for_each(|t| *t = Default::default());
    p.simulation = Some(Arc::new(
        serde_json::from_value(json!({
            "backend":"cpu", "emitters":emitters
        }))
        .unwrap(),
    ));
    assert!(p.valid());
    p
}
fn pixels(p: &Project, t: usize) -> Vec<u8> {
    render_pass(p, t, 128, "particles", &mut || true).unwrap()
}
fn area(p: &[u8]) -> usize {
    p.chunks_exact(4).filter(|c| c[3] > 5).count()
}
#[test]
fn sunlight_is_invariant_in_direction_sheets() {
    let mut p = project(json!([{"name":"sun","count":1,"life":10,"size":0.32,
        "renderers":[{"kind":"sprite","material":{"illuminate":1}}]}]));
    p.yaw = 209.;
    p.shading.sun = -51.;
    for stage in [false, true] {
        if stage {
            p.stage_mut().light.azimuth = 37.
        }
        let fixed = Camera::new(&p, 1, 128);
        let reference = pixels(&p, 1);
        for faces in [8, 16, 32] {
            p.scene.faces = faces;
            for d in 0..faces {
                p.scene.view = d;
                let c = Camera::new(&p, 1, 128);
                assert!(fixed.screen_dir(fixed.sun).distance(c.screen_dir(c.sun)) < 0.00001);
                let im = pixels(&p, 1);
                assert!(
                    reference.iter().zip(&im).all(|(a, b)| a.abs_diff(*b) <= 1),
                    "face {d}/{faces}"
                );
            }
            p.scene.view = 0;
        }
    }
}
#[test]
fn renderers_and_numeric_passes_are_real_and_replayable() {
    for kind in ["sprite", "mesh", "ribbon", "beam", "decal", "volume"] {
        let p = project(
            json!([{"name":"head","count":1,"life":16,"size":0.094,"trail":6,
            "position":[-0.25,0,0],"velocity":[0.063,0.01,0],
            "renderers":[{"kind":kind,"target":[0.54,0.33,0.0],"branches":2,
                "material":{"emission":0.5,"illuminate":0.7,"turbulence":0.52}}]}]),
        );
        let a = pixels(&p, 4);
        assert!(area(&a) > 4, "{kind}");
        assert_ne!(a, pixels(&p, 6), "{kind} must follow the particle");
        assert_eq!(a, pixels(&p, 4), "{kind} failed cold seek");
        let mut signatures = std::collections::HashSet::new();
        for pass in ["alpha", "normals", "depth", "emission", "velocity", "id"] {
            let bytes = render_pass(&p, 4, 128, pass, &mut || true).unwrap();
            assert!(area(&bytes) > 4, "{kind} / {pass}");
            assert!(
                signatures.insert(bytes),
                "{kind} repeated a diagnostic pass instead of {pass}"
            );
        }
    }
}
#[test]
fn light_needs_a_receiver_and_warp_sees_previous_emitters() {
    let mut p = project(
        json!([{"name":"warp","size":0.39,"count":1,"renderers":[{"kind":"distortion","material":{"distortion":0.66}}]},
       {"name":"under","position":[0.19,0.02,0.0],"count":1,"size":0.08,"color":[0.2,0.15,0.04,1]},
       {"name":"lamp","size":0.6,"count":1,"renderers":[{"kind":"light","material":{"emission":1.5}}]}]),
    );
    let warped = pixels(&p, 0);
    Arc::make_mut(p.simulation.as_mut().unwrap()).emitters[0].enabled = false;
    let lit = pixels(&p, 0);
    assert_ne!(lit, warped);
    Arc::make_mut(p.simulation.as_mut().unwrap()).emitters[2].enabled = false;
    let unlit = pixels(&p, 0);
    assert_ne!(lit, unlit);
    assert_eq!(area(&lit), area(&unlit));
    for (x, y) in lit.chunks_exact(4).zip(unlit.chunks_exact(4)) {
        assert_eq!(x[3], y[3]);
    }
    let s = Arc::make_mut(p.simulation.as_mut().unwrap());
    s.emitters[2].enabled = true;
    s.emitters[1].enabled = false;
    assert_eq!(area(&pixels(&p, 0)), 0);
}
#[test]
fn hdr_shoulder_keeps_hue_highlights_and_alpha() {
    let a = Vec4::new(2.4, 0.67, 0.12, 0.5);
    let b = highlights(a);
    assert_eq!(a.w, b.w);
    assert!(b.x <= a.w && b.x > b.y && b.y > b.z);
    let dim = Vec4::new(0.11, 0.25, 0.33, 0.7);
    assert_eq!(highlights(dim), dim);
    assert!(highlights(a * 0.25).abs_diff_eq(b * 0.25, 1e-6));
}
#[test]
fn mesh_collider_sweeps_against_animated_import_and_renders_instances() {
    let mut p = project(json!([{"name":"plate","count":1,"life":12,"size":0.23,
                "renderers":[{"kind":"mesh","mesh":0,"double_sided":true,"material":{"illuminate":1}}]}]));
    let mut m = crate::mesh::Mesh::load(std::path::Path::new("tests/wall.obj"), p.fps).unwrap();
    m.base.offset = [0., 0.36, 0.];
    m.base.scale = 0.9;
    let mut moved = m.base;
    moved.offset[2] = 0.24;
    m.keys.insert(0, m.base);
    m.keys.insert(1, moved);
    p.scene.insert(m, false).unwrap();
    let sys = Arc::make_mut(p.simulation.as_mut().unwrap());
    sys.colliders
        .push(serde_json::from_value(json!({"shape":"mesh","mesh":0,"material":7})).unwrap());
    let scene = crate::colliders::World::build(&p, 1).unwrap();
    let hit = scene.sweep(Vec3::Z * 0.44, Vec3::Z * (-0.3), 0.02).unwrap();
    assert_eq!(hit.material, 7);
    assert!(
        hit.normal.z > 0.9 && (hit.velocity.z - 0.24).abs() < 0.0001,
        "{hit:?}"
    );
    assert!((0.38..0.5).contains(&hit.t));
    assert!(area(&pixels(&p, 2)) > 80);
    assert!(
        scene
            .sweep(Vec3::new(1., 0., 0.5), Vec3::new(1., 0., -0.2), 0.01)
            .is_none()
    );
}
#[test]
#[ignore = "GPU"]
fn exported_subranges_and_exposure_keep_source_clock() {
    let mut p = project(
        json!([{"name":"flare","count":1,"size":0.15,"life":32,"velocity":[0.03,0.0,0.0]}]),
    );
    p.finish.fade_out = 6;
    p.stack.post.shutter = 1.8;
    p.stack.post.samples = 5;
    p.stack.post.exposure = 0.4;
    let gpu = crate::gpu::Gpu::new(p.grid).unwrap();
    let source = gpu.frame(&p, 8, 128).unwrap();
    assert!(area(&source) > 45);
    let mut partial = p.clone();
    partial.select_output_range(7, 8);
    assert_eq!(source, gpu.frame(&partial, 8, 128).unwrap());
    p.stack.post.shutter = 0.;
    assert_ne!(source, gpu.frame(&p, 8, 128).unwrap());
    let at = gpu.frame(&p, 8, 128).unwrap();
    p.stack.backwards = true;
    assert_eq!(at, gpu.frame(&p, p.frames - 9, 128).unwrap());
}

#[test]
fn slanted_contact_reconstructs_local_normal() {
    let n = Vec3::ONE.normalize();
    let (y, x, z) = Quat::from_rotation_arc(Vec3::Y, n).to_euler(EulerRot::YXZ);
    let rot = particle_rotation(Vec3::new(x, y, z));
    assert!((rot * Vec3::Y - n).length() < 1e-5);
    assert!((rot.conjugate() * n - Vec3::Y).length() < 1e-5);
}

#[test]
fn white_mask_and_white_texture_do_not_relight_a_cloud() {
    let mut p = project(
        json!([{"name":"cloud","count":1,"life":8,"size":0.34,"color":[0.18,0.22,0.14,1],
        "renderers":[{"kind":"volume","material":{"illuminate":1,"emission":1.2,"turbulence":0.65}}]}]),
    );
    let base = pixels(&p, 1);
    assert!(area(&base) > 100);
    let white = Arc::new(
        serde_json::from_value::<crate::particles::Texture>(json!({
            "name":"white","width":1,"height":1,"rgba_z":"eJz7////fwAJ+gP9"
        }))
        .unwrap(),
    );
    let m = &mut Arc::make_mut(p.simulation.as_mut().unwrap()).emitters[0].renderers[0].material;
    m.mask = Some(white.clone());
    m.texture = Some(white);
    assert!(base == pixels(&p, 1));
}
#[test]
fn diagnostics_match_playback_clock_and_transparent_matte() {
    let mut p = project(
        json!([{"name":"pulse","start":13,"count":1,"life":7,"size":0.21},
        {"name":"light","start":0,"count":1,"life":16,"size":0.42,"renderers":[{"kind":"light"}]}]),
    );
    p.resize(16);
    p.stack.backwards = true;
    let pass = |p: &Project, t: usize, n: &str| render_pass(p, t, 128, n, &mut || true).unwrap();
    assert!(area(&pass(&p, 0, "depth")) > 0);
    assert_eq!(area(&pass(&p, 15, "depth")), 0);
    assert_eq!(area(&pass(&p, 15, "id")), 0);
    p.stack.post.shutter = 1.5;
    p.stack.post.samples = 5;
    for i in 0..5 {
        let img = pixels(&p, i);
        let alpha = pass(&p, i, "alpha");
        for (pixel, mask) in img.chunks_exact(4).zip(alpha.chunks_exact(4)) {
            assert_eq!(pixel[3], mask[3]);
        }
    }
}

#[test]
fn opacity_controls_distortion_as_well_as_color() {
    for kind in ["distortion", "sprite", "beam"] {
        let mut p = project(json!([{"name":"warp","size":0.39,"count":1,
            "renderers":[{"kind":kind,"target":[0.42,0.1,0.03],"material":{"distortion":0.66,"tint":[1,1,1,0.5]}}]},
           {"name":"under","position":[0.19,0.02,0.0],"count":1,"size":0.08,"color":[0.2,0.15,0.04,1]}]));
        let with = pixels(&p, 0);
        Arc::make_mut(p.simulation.as_mut().unwrap()).emitters[0].renderers[0]
            .material
            .dissolve = 1.;
        let hidden = pixels(&p, 0);
        Arc::make_mut(p.simulation.as_mut().unwrap()).emitters[0].enabled = false;
        assert!(with != hidden, "visible {kind}");
        assert!(hidden == pixels(&p, 0), "dissolved {kind}");
    }
}
