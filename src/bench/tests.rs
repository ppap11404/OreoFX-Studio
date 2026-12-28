// SPDX-License-Identifier: GPL-3.0-only
//! Deterministic fixtures use only the packaged CC0 model and tiny binary
//! triangle buffers. The public test suite never needs the author's archive.
use super::*;
use glam::Vec2;
use motion::{Actor, Clip, Source, io};

fn triangle(edit: impl FnOnce(&mut Value)) -> Vec<u8> {
    let pos = [-0.42f32, -0.35, 0., 0.42, -0.35, 0., 0., 0.41, 0.];
    let mut d = json!({"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0]}],
      "nodes":[{"mesh":0,"name":"body"}],"meshes":[{"primitives":[{"attributes":{"POSITION":0},"material":0}]}],
      "materials":[{"name":"Paint","pbrMetallicRoughness":{"baseColorFactor":[0.78,0.91,0.99,1.0],"metallicFactor":0}}],
      "buffers":[{"byteLength":36}],"bufferViews":[{"buffer":0,"byteLength":36}],
      "accessors":[{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[-0.42,-0.35,0],"max":[0.42,0.41,0]}]});
    edit(&mut d);
    motion::export::finish(d, bytemuck::cast_slice(&pos).to_vec()).unwrap()
}
fn model() -> model::Model {
    model::Model::new(
        Source::embedded("triangle.glb".into(), triangle(|_| {})),
        None,
    )
    .unwrap()
}
fn stage() -> Project {
    let mut p = Project::preset(0);
    p.stage_only();
    p.resize(12);
    p.last = 11;
    p.stage_mut().model = Some(model());
    p
}

#[test]
fn static_single_node_material_image_and_anchor_are_in_sync() {
    let mut p = stage();
    let m = p.stage_mut().model.as_mut().unwrap();
    m.settings.keys =
        serde_json::from_value(json!({"0":{"0":{},"9":{"translation":[0.21,0,0]}}})).unwrap();
    m.settings
        .sockets
        .insert("barrel".into(), (0, [0., 0., 0.]));
    assert!(p.valid());
    let s = p.stage.as_ref().unwrap();
    let q = s.marker_info(&p, 9).unwrap();
    assert_eq!(q["markers"]["node:body"], q["markers"]["socket:barrel"]);
    let pix = |j| s.render(&p, j, 128, vec![]).unwrap();
    let a = pix(0);
    let b = pix(9);
    let center = |img: &[u8]| -> f32 {
        let mut w = 0.;
        let mut x = 0.;
        for (i, v) in img.chunks_exact(4).enumerate() {
            w += v[3] as f32;
            x += (i % 128) as f32 * v[3] as f32
        }
        x / w
    };
    assert!((center(&b) - center(&a) - 0.69 * 0.25 * 128.).abs() < 0.25);
    let bytes = serde_json::to_vec(&p).unwrap();
    let p2: Project = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(p, p2);
    assert_eq!(
        b,
        p2.stage
            .as_ref()
            .unwrap()
            .render(&p2, 9, 128, vec![])
            .unwrap()
    );
    let baked = s.model.as_ref().unwrap().glb(&p, "model").unwrap();
    let doc = io::load(&baked, true).unwrap();
    assert_eq!(doc.rig.names[1], "Socket_barrel");
    let sample = doc.clips[0].sample(&doc.rig, 9. / 30.);
    assert!((sample[0].p.x - 0.21).abs() < 0.00001);
}
#[test]
fn invalid_document_hierarchy_bounds_external_resources_and_modes() {
    let reject = |f: fn(&mut Value)| assert!(io::load(&triangle(f), true).is_err());
    reject(|d| d["nodes"][0]["children"] = json!([0]));
    reject(|d| d["accessors"][0]["count"] = json!(900000000));
    reject(|d| d["buffers"][0]["uri"] = json!("external.blob"));
    reject(|d| d["bufferViews"][0]["byteOffset"] = json!(24));
    reject(|d| d["meshes"][0]["primitives"][0]["material"] = json!(9999));
    reject(|d| d["scenes"][0]["nodes"] = json!([7]));
    let mut p = stage();
    let s = p.stage_mut();
    s.mount = Some(Mount {
        target: "node:missing".into(),
        ..Default::default()
    });
    assert!(!p.valid());
    p.stage_mut().mount = None;
    p.stage_mut().model.as_mut().unwrap().settings.attach_bone = Some("hand_r".into());
    assert!(!p.valid());
    let data = triangle(|_| {});
    for n in [0, 1, 7, 10, 16, 19, data.len() - 1] {
        assert!(io::load(&data[..n], true).is_err())
    }
    assert!(
        Actor::default()
            .set_model(Source::embedded("mesh.glb".into(), data))
            .is_err()
    );
}
#[test]
fn packaged_motions_reach_the_expected_skeleton_and_animate() {
    assert_eq!(motion::LIB.len(), 35);
    let mut actor = Actor::default();
    let mut frames = 0;
    for &(name, _) in motion::LIB {
        actor.play(Clip::Library(name.into())).unwrap();
        assert!(actor.valid(), "{name}");
        let (n, fps) = actor.duration().unwrap();
        frames += n;
        let a = actor.scene_poses(0, fps).unwrap();
        let b = actor.scene_poses(n / 2, fps).unwrap();
        assert_eq!(a.len(), b.len());
        assert!(b.iter().all(|p| p.local().is_finite()));
        assert_ne!(a, b, "{name}");
    }
    assert_eq!(frames, 1542);
}
#[test]
fn right_hand_attachment_keeps_the_pivot_and_inherits_orientation() {
    let mut p = stage();
    let s = p.stage_mut();
    s.actor = Some(Actor::default());
    let m = s.model.as_mut().unwrap();
    m.settings.attach_bone = Some("hand_r".into());
    m.settings.transform.size = 0.095;
    m.settings.pivot = Some([0., -0.19, 0.]);
    m.settings.sockets.insert("tip".into(), (0, [0., 0.2, 0.]));
    s.mount = Some(Mount {
        target: "socket:tip".into(),
        ..Default::default()
    });
    assert!(p.valid());
    let s = p.stage.as_ref().unwrap();
    for yaw in [0., 45., 90., 157., 270., 315.] {
        let cam = Camera::new(yaw, 30., 384);
        for frame in [0, 4, 7, 10] {
            let pose = s.markers(frame, 30, &cam).unwrap();
            let xy = |k: &str| -> Vec2 { cam.project(pose[k].w_axis.truncate()).truncate() };
            assert!(xy("bone:hand_r").distance(xy("model")) < 0.001);
            assert!(
                (pose["socket:tip"].w_axis.distance(pose["model"].w_axis) - 0.39 * 0.095 / 0.84)
                    .abs()
                    < 0.0001
            )
        }
    }
    let data = s.model.as_ref().unwrap().glb(&p, "assembly").unwrap();
    let d = io::load(&data, true).unwrap();
    let i = d.rig.find("Oreo_Mount").unwrap();
    let father = d.rig.parent[i].unwrap();
    assert_eq!(d.rig.names[father], "hand_r");
    assert!(d.rig.skinned);
    assert_eq!(d.clips.len(), 1);
    assert_eq!(
        d.rig.geometry.len(),
        s.actor
            .as_ref()
            .unwrap()
            .model()
            .unwrap()
            .rig
            .geometry
            .len()
            + 1
    );
}
#[test]
fn key_edits_foot_locks_and_interchange_are_reversible() {
    let mut actor = Actor::default();
    let src = actor.scene_poses(1, 30).unwrap();
    actor.apply_commands(&json!({"format":"MotionDesk/commands1","steps":[{"bone":"Head","frame":2,"degrees":[0,21,0]}]})).unwrap();
    let dst = actor.scene_poses(1, 30).unwrap();
    assert_ne!(src, dst);
    let mut copy = actor.clone();
    assert!(
        copy.apply_commands(
            &json!({"format":"MotionDesk/commands1","steps":[{"frame":0,"bone":"Head"}]})
        )
        .is_err()
    );
    actor.settings.locks.push(motion::Lock {
        side: "l".into(),
        from: 1,
        to: 3,
        anchor: None,
    });
    let r = &actor.model().unwrap().rig;
    let foot = r.find("foot_l").unwrap();
    let at = |i| r.matrices(&actor.scene_poses(i, 30).unwrap())[foot].w_axis;
    assert!(at(1).distance(at(3)) < 0.01);
    let desk = actor.desk().unwrap();
    let loaded = Actor::from_desk(&desk).unwrap();
    assert_eq!(actor.duration(), loaded.duration());
    assert!(actor.bvh().unwrap().contains("MOTION"));
    assert!(actor.max_script().unwrap().contains("biped"));
    let glb = actor.glb().unwrap();
    let source = io::load(&glb, true).unwrap();
    assert_eq!(source.clips.len(), 1);
    assert!(source.rig.skinned);
}
#[test]
fn fixed_sun_and_animated_socket_do_not_turn_together() {
    let mut p = stage();
    p.scene.faces = 8;
    let mut pts = vec![];
    p.stage_mut()
        .model
        .as_mut()
        .unwrap()
        .settings
        .sockets
        .insert("port".to_string(), (0, [0.3, 0., 0.]));
    let initial = p.stage.as_ref().unwrap().light.sun();
    for j in 0..8 {
        p.scene.view = j;
        let s = p.stage.as_ref().unwrap();
        pts.push(s.marker_info(&p, 0).unwrap()["markers"]["socket:port"]["pixel"].clone());
        assert_eq!(initial, s.light.sun())
    }
    assert_ne!(pts[0], pts[4]);
    assert_ne!(pts[2], pts[6]);
}

#[test]
fn fx_heading_tracks_the_node_only_once_and_the_pixel_stays_pinned() {
    let mut p = stage();
    p.scene.faces = 8;
    p.zoom = 1.09;
    p.pan = 0.1;
    p.offset = -0.09;
    p.yaw = 11.;
    let s = p.stage_mut();
    s.model.as_mut().unwrap().settings.keys = serde_json::from_value(
        json!({"0":{"0":{},"9":{"rotation":[0,70,0],"translation":[0.09,0,0]}}}),
    )
    .unwrap();
    s.mount = Some(Mount {
        target: "node:body".into(),
        heading: 3.,
        offset: [0., 0., 0.06],
        local: true,
        follow_yaw: true,
        framing: Some([0.91, 0.03, -0.11]),
        ..Default::default()
    });
    s.output = Output::Effects;
    let n = 128;
    let mut dot = vec![0; n * n * 4];
    for x in 60..68 {
        for y in 60..68 {
            dot[(y * n + x) * 4 + 3] = 255;
        }
    }
    for j in 0..8 {
        p.scene.view = j;
        for f in [0, 9] {
            let s = p.stage.as_ref().unwrap();
            let mut inner = p.clone();
            inner.stage = None;
            s.local_effect(&p, f, &mut inner).unwrap();
            let angle = if f == 0 { 0f32 } else { 70. };
            assert!((inner.yaw - (14. - angle).rem_euclid(360.)).abs() < 0.001);
            assert_eq!([inner.zoom, inner.pan, inner.offset], [0.91, 0.03, -0.11]);
            let cam = Stage::cam(&p, f, n as u32);
            let node = s.markers(f, p.fps, &cam).unwrap()["node:body"];
            let offset = cam.turn * Quat::from_rotation_y(angle.to_radians()) * Vec3::Z * 0.06;
            let expected = cam.project(node.w_axis.truncate() + offset).truncate();
            let rgba = s.render(&p, f, n as u32, dot.clone()).unwrap();
            let mut mean = Vec2::ZERO;
            let mut total = 0.;
            for (i, c) in rgba.chunks_exact(4).enumerate() {
                let a = c[3] as f32;
                mean += Vec2::new((i % n) as f32 + 0.5, (i / n) as f32 + 0.5) * a;
                total += a;
            }
            assert!(
                (mean / total).distance(expected) < 0.5,
                "{} {} {:?} {:?}",
                j,
                f,
                expected,
                mean / total
            );
        }
    }
}

#[test]
fn motion_only_glb_uses_the_same_auto_detection_as_dragging() {
    let mut p = Project::preset(1);
    p.stage_only();
    let path = Path::new("assets/motion/clips/Walk_forwards.glb");
    assert_eq!(crate::editor::workbench::drag_kind(path), Some("motion"));
    add_asset(&mut p, path, "auto", None, |_| Ok(())).unwrap();
    match_length(&mut p).unwrap();
    assert!(p.valid());
    let s = p.stage.as_ref().unwrap();
    assert!(s.model.is_none());
    let actor = s.actor.as_ref().unwrap();
    let mut same = Actor::default();
    same.play(Clip::Library("Walk_forwards".into())).unwrap();
    assert_eq!(actor.duration().unwrap(), same.duration().unwrap());
    for t in [0, 4, p.last] {
        assert_eq!(
            actor.scene_poses(t, p.fps).unwrap(),
            same.scene_poses(t, p.fps).unwrap()
        );
    }
}

fn baked_triangle(rate: u16, count: usize) -> Vec<u8> {
    let mut p = stage();
    p.resize(24);
    p.fps = rate;
    p.last = count - 1;
    p.stage_mut().model.as_mut().unwrap().settings.keys =
        serde_json::from_value(json!({"0":{"0":{},"23":{"translation":[0.23,0,0]}}})).unwrap();
    p.stage
        .as_ref()
        .unwrap()
        .model
        .as_ref()
        .unwrap()
        .glb(&p, "model")
        .unwrap()
}

#[test]
fn baked_glb_reopens_at_native_rate_and_loops_without_a_dropped_pose() {
    for rate in [12, 24, 25, 30, 32, 48, 60, 120, 300] {
        let data = baked_triangle(rate, 24);
        let (mut doc, bin) = io::split(&data).unwrap();
        assert_eq!(doc["animations"][0]["extras"]["oreoFps"], rate);
        // Files made elsewhere have no Workbench metadata.
        doc["animations"][0]
            .as_object_mut()
            .unwrap()
            .remove("extras");
        let raw = motion::export::finish(doc, bin.to_vec()).unwrap();
        let m = model::Model::new(Source::embedded("baked.glb".into(), raw), None).unwrap();
        let mut p = stage();
        p.stage_mut().model = Some(m);
        match_length(&mut p).unwrap();
        assert_eq!((p.fps, p.frames, p.first, p.last), (rate, 24, 0, 23));
        let s = p.stage.as_ref().unwrap();
        let cam = Camera::new(0., 0., 384);
        let node = |i, fps| s.markers(i, fps, &cam).unwrap()["node:body"].w_axis;
        assert!(node(23, rate).distance(node(0, rate)) > 0.1);
        assert!(node(24, rate).distance(node(0, rate)) < 1e-6);
        assert!(node(47, rate).distance(node(23, rate)) < 1e-6);
        if rate <= 120 {
            assert!(node(48, rate * 2).distance(node(0, rate)) < 1e-6);
            assert!(node(46, rate * 2).distance(node(23, rate)) < 1e-6);
        }
        if rate == 32 {
            let view = s.model.as_ref().unwrap().info();
            assert_eq!(view["fps"], 32);
            assert_eq!(view["frames"], 24);
            assert_eq!(view["frames_at_30"], 23);
        }
    }
}

#[test]
fn glb_seconds_fallback_for_ambiguous_clips_and_inconsistent_metadata() {
    let short = baked_triangle(8, 3);
    let curve = io::load(&short, true).unwrap();
    assert_eq!(curve.clips[0].sample_rate, Some(8));
    let (mut doc, bin) = io::split(&short).unwrap();
    doc["animations"][0]["extras"]["oreoFps"] = json!(120);
    let masked = motion::export::finish(doc, bin.to_vec()).unwrap();
    let curve = io::load(&masked, true).unwrap();
    assert_eq!(curve.clips[0].sample_rate, None);
    assert_eq!(curve.clips[0].fps(), 30);
    let full = baked_triangle(32, 24);
    let (doc, bin) = io::split(&full).unwrap();
    let mut bin = bin.to_vec();
    let idx = doc["animations"][0]["samplers"][0]["input"]
        .as_u64()
        .unwrap() as usize;
    let view = doc["accessors"][idx]["bufferView"].as_u64().unwrap() as usize;
    let ptr = doc["bufferViews"][view]["byteOffset"].as_u64().unwrap() as usize;
    bin[ptr + 4..ptr + 8].copy_from_slice(&0.022f32.to_le_bytes());
    let irregular = motion::export::finish(doc, bin).unwrap();
    let curve = io::load(&irregular, true).unwrap();
    assert_eq!(curve.clips[0].sample_rate, None);
    assert_eq!(curve.clips[0].fps(), 30);
    assert!((curve.clips[0].sample(&curve.rig, 0.022)[0].p.x - 0.01).abs() < 1e-6);
}

#[test]
fn assembled_and_external_skeletal_clips_keep_the_selected_time_base() {
    let mut p = stage();
    p.fps = 60;
    p.first = 2;
    p.last = 11;
    let s = p.stage_mut();
    s.actor = Some(Actor::default());
    s.model.as_mut().unwrap().settings.attach_bone = Some("hand_r".into());
    let s = p.stage.as_ref().unwrap();
    let d = s.model.as_ref().unwrap().glb(&p, "assembly").unwrap();
    let mut actor = Actor::default();
    actor
        .set_model(Source::embedded("held.glb".into(), d.clone()))
        .unwrap();
    actor.play(Clip::Embedded(0)).unwrap();
    assert_eq!(actor.duration().unwrap(), (10, 60));
    let output = actor.glb().unwrap();
    let reopened = io::load(&output, true).unwrap();
    assert_eq!(
        (reopened.clips[0].fps(), reopened.clips[0].frames()),
        (60, 10)
    );
    let mut guest = Actor::default();
    guest
        .play(Clip::External(
            Arc::new(Source::embedded("moving.glb".into(), d)),
            0,
        ))
        .unwrap();
    assert_eq!(guest.duration().unwrap(), (10, 60));
}
