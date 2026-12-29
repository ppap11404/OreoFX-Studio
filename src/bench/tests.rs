// SPDX-License-Identifier: GPL-3.0-only
//! Deterministic fixtures use the packaged CC0 model, original demonstration
//! props and tiny triangle buffers. Tests do not need the author's archive.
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

#[test]
fn scene_multi_attachment_release_axes_and_named_hierarchy() -> Res<()> {
    let mut p = stage();
    p.scene.faces = 8;
    p.yaw = 13.;
    p.stage_mut().actor = Some(Actor::default());
    let mut wing = Object::new(ObjectSource::Actor(Actor::default()));
    wing.keys = serde_json::from_value(
        json!({"0":{"translation":[-0.2,0,0]},"8":{"translation":[0.24,0,0],"rotation":[0,75,0]}}),
    )
    .unwrap();
    let mut gun = model();
    gun.settings.transform.size = 0.115;
    gun.settings
        .sockets
        .insert("end".into(), (0, [0., 0., 0.42]));
    let mut held = Object::new(ObjectSource::Model(gun));
    held.parent = Some("pilot/bone:hand_r".into());
    let s = p.stage_mut();
    // Force topological order to differ from lexical order.
    s.objects.insert("barrel".into(), held);
    s.objects.insert("pilot".into(), wing);
    s.mounts.push(Mount {
        name: "firing".into(),
        target: "barrel/socket:end".into(),
        release: Some(3),
        offset: [0., 0., 0.02],
        local: true,
        follow_rotation: true,
        ..Default::default()
    });
    assert!(p.valid());
    let a = world_marker(&p, "mount:firing", 3)?;
    let b = world_marker(&p, "barrel/socket:end", 3)?;
    assert!((a.w_axis - (b.w_axis + b.z_axis * 0.04)).length() < 1e-5);
    assert!(
        world_marker(&p, "pilot/bone:hand_r", 3)?
            .w_axis
            .distance(world_marker(&p, "barrel/root", 3)?.w_axis)
            < 1e-5
    );
    assert_ne!(world_marker(&p, "barrel/socket:end", 9)?, b);
    for j in 0..8 {
        p.scene.view = j;
        assert_eq!(world_marker(&p, "mount:firing", 9)?, a);
        let s = p.stage.as_ref().unwrap();
        let info = s.marker_info(&p, 9)?;
        let pix = &info["markers"]["mount:firing"]["pixel"];
        let projected = Vec2::new(
            pix[0].as_f64().unwrap() as f32,
            pix[1].as_f64().unwrap() as f32,
        );
        let q = p.evaluated(9);
        let (r, u, _) = q.basis();
        let x = a.w_axis.truncate();
        let expected = Vec2::new(
            1. + q.pan + x.dot(r) * q.zoom,
            1. + q.offset - x.dot(u) * q.zoom,
        ) * 0.5
            * p.size as f32;
        assert!(projected.distance(expected) < 0.0003);
    }
    let restored: Project = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
    assert!(restored.valid());
    assert_eq!(restored, p);
    assert_eq!(
        scene_pass(&restored, 3, 128, "models")?,
        scene_pass(&p, 3, 128, "models")?
    );
    p.stage_mut().objects.get_mut("pilot").unwrap().parent = Some("barrel/root".into());
    assert!(!p.valid());
    Ok(())
}

#[test]
fn layered_guns_render_twice_with_independent_clocks_and_no_duplicate_base() -> Res<()> {
    let mut p = stage();
    p.elevation = 0.;
    p.stack.base.enabled = true;
    let particle = p.add_layer("particles", 0)?;
    let s = p.stage_mut();
    s.output = Output::Effects;
    for (name, start, x) in [("L", 0, -0.2), ("R", 4, 0.2)] {
        s.mounts.push(Mount {
            name: name.into(),
            target: "center".into(),
            offset: [x, 0., 0.],
            start,
            layers: vec![0],
            size: 0.6,
            ..Default::default()
        });
    }
    assert!(p.valid());
    let s = p.stage.as_ref().unwrap();
    for frame in [0, 6] {
        let mut stamps = vec![];
        let mut ambient = 0;
        let out = s.assemble(&p, frame, 128, |q, f| {
            assert!(q.stage.is_none() && q.simulation.is_none());
            let mut img = vec![0; 128 * 128 * 4];
            if q.stack.base.enabled {
                assert!(!q.stack.get(particle).unwrap().enabled);
                stamps.push(f);
                for y in 58..70 {
                    for x in 58..70 {
                        let i = (y * 128 + x) * 4;
                        img[i..i + 4].copy_from_slice(&[255, 210, 160, 255]);
                    }
                }
            } else {
                assert!(q.stack.active(q.stack.get(particle).unwrap()));
                ambient += 1;
            }
            Ok(img)
        })?;
        assert_eq!(ambient, 1);
        assert_eq!(stamps, if frame == 0 { vec![0] } else { vec![6, 2] });
        let alpha = |x: usize| out[(64 * 128 + x) * 4 + 3];
        assert_eq!(alpha(38), 255);
        assert_eq!(alpha(64), 0);
        assert_eq!(alpha(89), if frame == 0 { 0 } else { 255 });
    }
    p.stage_mut().mounts[1].layers = vec![9999];
    assert!(!p.valid());
    p.stage_mut().mounts[1].layers.clear();
    p.stage_mut().mounts[1].name = "L".into();
    assert!(!p.valid());
    Ok(())
}

#[test]
fn scene_passes_agree_on_nearest_object_and_clip_uses_ray_coordinates() -> Res<()> {
    let mut p = stage();
    p.stack.base.enabled = true;
    p.elevation = 0.;
    p.scene.faces = 8;
    let mut foreground = model();
    foreground.settings.transform.offset[2] = 0.33;
    p.stage_mut().objects.insert(
        "shield".to_string(),
        Object::new(ObjectSource::Model(foreground)),
    );
    let n = 128;
    for (j, id, depth) in [(0, 3, 0.66f32), (4, 2, 0.)] {
        p.scene.view = j;
        let z = scene_depth(&p, 0, n)?.unwrap();
        let center = 64 * 128 + 64;
        assert!((z[center] - depth).abs() < 0.0001);
        assert_eq!(z[0], -f32::MAX);
        let ids = scene_pass(&p, 0, n, "id")?;
        assert_eq!(&ids[center * 4..center * 4 + 4], &[id, 0, 0, 255]);
        let packed = scene_pass(&p, 0, n, "depth")?;
        assert!((packed[center * 4] as f32 / 255. * 4. - 2. - depth).abs() < 0.01);
        for pass in [
            "models",
            "normals",
            "mask",
            "albedo",
            "emission",
            "roughness",
            "team",
        ] {
            let pix = scene_pass(&p, 0, n, pass)?;
            assert_eq!(pix[center * 4 + 3], 255);
            assert_eq!(pix[3], 0);
        }
        let s = p.stage.as_ref().unwrap();
        s.assemble(&p, 0, n, |q, _| {
            let clip = q.stage_clip.as_ref().unwrap();
            assert!(clip.blocked(64, 64, depth - 0.05));
            assert!(!clip.blocked(64, 64, depth + 0.05));
            assert!(!clip.blocked(0, 0, -5.));
            assert!(clip.words(17, 0., 1.).is_err());
            assert!((clip.words(n, 0.12, 0.4)?[center][0] - (depth - 0.12) / 0.4).abs() < 0.0001);
            Ok(vec![0; (n * n * 4) as usize])
        })?;
    }
    assert!(scene_pass(&p, 0, n, "invalid").is_err());
    Ok(())
}

#[test]
#[ignore = "requires a wgpu compute device"]
fn volume_raymarch_clips_against_geometry_and_recovers_on_seek() -> Res<()> {
    let mut p = Project::preset(0);
    p.grid = 128;
    p.yaw = 0.;
    p.elevation = 0.;
    p.zoom = 0.94;
    p.offset = 0.;
    p.pan = 0.;
    p.shading.show_sparks = false;
    p.fx.wave = false;
    let mut wall = model();
    wall.settings.transform.size = 3.;
    wall.settings.transform.offset = [0., 0., 1.1];
    let s = p.stage_mut();
    s.output = Output::Effects;
    s.model = Some(wall);
    let gpu = crate::gpu::Gpu::new(128)?;
    let alpha = |rgba: &[u8]| rgba.chunks_exact(4).map(|p| u64::from(p[3])).sum::<u64>();
    let full = gpu.frame(&p, 8, 128)?;
    assert!(alpha(&full) > 1000);
    p.stage_mut().holdout = true;
    let hidden = gpu.frame(&p, 8, 128)?;
    assert!(alpha(&hidden) < alpha(&full) / 50);
    p.stage_mut()
        .model
        .as_mut()
        .unwrap()
        .settings
        .transform
        .offset[2] = 0.;
    let half = gpu.frame(&p, 8, 128)?;
    assert!(alpha(&half) > alpha(&hidden) && alpha(&half) < alpha(&full));
    p.stage_mut()
        .model
        .as_mut()
        .unwrap()
        .settings
        .transform
        .offset[2] = -1.1;
    let visible = gpu.frame(&p, 8, 128)?;
    assert_eq!(visible, full);
    p.stage_mut().holdout = false;
    assert_eq!(gpu.frame(&p, 8, 128)?, full);
    Ok(())
}

#[test]
fn scene_glb_roundtrips_two_skinned_actors_child_axes_and_cropped_timing() -> Res<()> {
    let mut p = stage();
    p.fps = 60;
    p.first = 2;
    p.last = 11;
    p.yaw = 71.;
    let mut actor = Actor::default();
    actor.settings.transform.offset = [-0.17, 0., 0.];
    actor.settings.transform.size = 0.36;
    let mut wing = Object::new(ObjectSource::Actor(actor.clone()));
    wing.keys = serde_json::from_value(json!({
        "0":{"translation":[0.32,0.,-0.12]},
        "11":{"translation":[0.38,-0.07,0.03],"rotation":[-5.,51.,12.],"scale":[0.94,1.12,1.06]}
    }))
    .unwrap();
    let mut prop = model();
    prop.settings.transform.size = 0.063;
    prop.settings.rotation = [23., -8., -57.];
    prop.settings
        .sockets
        .insert("end".into(), (0, [0.2, 0.1, -0.5]));
    let mut held = Object::new(ObjectSource::Model(prop));
    held.parent = Some("wing/bone:hand_l".into());
    held.keys = serde_json::from_value(json!({
        "0":{"translation":[0.,0.,-0.01],"rotation":[4.,7.,13.]},
        "10":{"rotation":[2.,5.,-3.],"scale":[0.85,1.4,0.66]}
    }))
    .unwrap();
    let s = p.stage_mut();
    s.actor = Some(actor);
    let main = &mut s.model.as_mut().unwrap().settings;
    main.attach_bone = Some("hand_r".into());
    main.transform.size = 0.065;
    s.objects.insert("wing".into(), wing);
    s.objects.insert("tool".into(), held);
    let s = p.stage.as_ref().unwrap();
    let bytes = s.scene_glb(&p)?;
    let (header, _) = io::split(&bytes)?;
    assert_eq!(glb_role(&header), Some("model"));
    let (mannequin, _) = io::split(motion::MANNEQUIN)?;
    assert_eq!(
        header["skins"].as_array().unwrap().len(),
        mannequin["skins"].as_array().unwrap().len() * 2
    );
    let mut imported = p.clone();
    imported.stage = None;
    imported.first = 0;
    imported.last = 9;
    let merged = model::Model::new(Source::embedded("Scene.glb".into(), bytes), None)?;
    assert_eq!(merged.fps(), 60);
    assert_eq!(merged.len_at(60), 10);
    imported.stage_mut().model = Some(merged);
    assert!(imported.valid());
    for f in [0, 3, 9] {
        let a = world_markers(&p, p.first + f)?;
        let b = world_markers(&imported, f)?;
        for (old, new) in [
            ("bone:hand_r", "node:actor/hand_r"),
            ("wing/bone:hand_l", "node:wing/hand_l"),
            ("node:body", "node:model/body"),
            ("tool/node:body", "node:tool/body"),
            ("tool/socket:end", "node:tool/Socket_end"),
        ] {
            let before = a[old];
            let after = b[new];
            assert!(
                before.abs_diff_eq(after, 0.0002),
                "{f} {old} {before:?} {after:?}"
            );
        }
        let mask = |p: &Project, i| scene_pass(p, i, 128, "mask");
        let ma = mask(&p, p.first + f)?;
        let mb = mask(&imported, f)?;
        let diff = ma
            .chunks_exact(4)
            .zip(mb.chunks_exact(4))
            .filter(|(a, b)| a[3] != b[3])
            .count();
        assert!(diff <= 12, "silhouette changed at {diff} pixels");
    }
    // A hidden actor still drives its independently visible prop. No actor
    // or primary model is required for a valid scene export.
    let st = p.stage_mut();
    st.actor = None;
    st.model = None;
    st.objects.get_mut("wing").unwrap().visible = false;
    let bytes = p.stage.as_ref().unwrap().scene_glb(&p)?;
    let file = io::load(&bytes, true)?;
    assert!(!file.rig.skinned);
    assert!(file.rig.names.iter().any(|name| name == "tool/Socket_end"));
    let mut empty = Stage::default();
    assert!(empty.scene_glb(&p).is_err());
    empty.model = Some(model());
    let static_clip = io::load(&empty.scene_glb(&p)?, true)?;
    assert_eq!(static_clip.clips[0].frames(), 10);
    Ok(())
}

#[test]
fn scene_receivers_honor_incidence_unlit_materials_and_contact_occlusion() -> Res<()> {
    let mut p = stage();
    p.elevation = 0.;
    p.scene.faces = 8;
    p.stack.base.enabled = true;
    let center = 64 * 128 + 64;
    for view in [0, 4] {
        p.scene.view = view;
        let (_, n) = scene_receivers(&p, 0, 128, true)?.unwrap();
        assert!(n[center].distance(Vec3::Z) < 0.01);
        assert_eq!(n[0], Vec3::ZERO);
        assert!(scene_receivers(&p, 0, 128, false)?.unwrap().1.is_empty());
    }
    p.scene.view = 0;
    let s = p.stage_mut();
    s.light.ambient = 0.13;
    s.light.key = [0.; 3];
    s.mount = Some(Mount {
        target: "center".into(),
        size: 0.55,
        offset: [0., 0., 0.045],
        ..Default::default()
    });
    let lit = |p: &Project| -> Res<u8> {
        let data = p.stage.as_ref().unwrap().assemble(p, 0, 128, |_, _| {
            let mut fx = vec![0; 128 * 128 * 4];
            for y in 52..76 {
                for x in 74..88 {
                    let i = (y * 128 + x) * 4;
                    fx[i..i + 4].copy_from_slice(&[255, 112, 40, 255]);
                }
            }
            Ok(fx)
        })?;
        assert_eq!(data[center * 4 + 3], 255);
        Ok(data[center * 4])
    };
    let front = lit(&p)?;
    p.stage_mut().mount.as_mut().unwrap().offset[2] = -0.045;
    let back = lit(&p)?;
    p.stage_mut().light.spill = 0.;
    let off = lit(&p)?;
    assert!(
        front > back + 25 && back >= off,
        "front={front} back={back} off={off}"
    );
    let mut contact = model();
    contact.settings.transform.size = 0.22;
    contact.settings.transform.offset = [-0.068, 0., 0.012];
    p.stage_mut()
        .objects
        .insert("flange".into(), Object::new(ObjectSource::Model(contact)));
    let ao = scene_pass(&p, 0, 128, "ao")?;
    assert!(ao.chunks_exact(4).any(|c| c[3] > 0 && c[0] < 230));
    let darker = scene_pass(&p, 0, 128, "models")?;
    p.stage_mut().light.occlusion = 0.;
    let plain = scene_pass(&p, 0, 128, "models")?;
    assert!(
        darker
            .chunks_exact(4)
            .zip(plain.chunks_exact(4))
            .any(|(a, b)| a[0] < b[0] && a[3] == b[3])
    );
    let raw = triangle(|v| v["materials"][0]["extensions"]["KHR_materials_unlit"] = json!({}));
    let st = p.stage_mut();
    st.objects.clear();
    st.model = Some(model::Model::new(
        Source::embedded("lamp.glb".into(), raw),
        None,
    )?);
    let (d, n) = scene_receivers(&p, 0, 128, true)?.unwrap();
    assert_ne!(d[center], -f32::MAX);
    assert_eq!(n[center], Vec3::ZERO);
    Ok(())
}

#[test]
fn ten_props_include_embedded_animation_remap_masks_and_moving_hardpoints() -> Res<()> {
    let mut p = stage();
    p.resize(64);
    p.last = 63;
    for (name, n) in [("Ardent", 29), ("Kestrel", 48), ("Breakwater", 60)] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("examples/Ten/Models")
            .join(format!("{name}.glb"));
        add_asset(&mut p, &path, "auto", None, |_| Ok(()))?;
        let m = p.stage.as_ref().unwrap().model.as_ref().unwrap();
        assert!(m.mask.is_some());
        assert_eq!(m.len_at(30), n);
        assert_eq!(m.fps(), 30);
        assert!(m.valid());
        let pos = |target: &str, f| world_marker(&p, target, f).map(|m| m.w_axis.truncate());
        match name {
            "Ardent" => {
                let l = pos("node:Muzzle_L", 5)? - pos("node:Muzzle_L", 3)?;
                let r = pos("node:Muzzle_R", 5)? - pos("node:Muzzle_R", 3)?;
                assert!(l.z > r.z + 0.025);
                assert!(pos("node:Muzzle_R", 9)?.z > pos("node:Muzzle_R", 7)?.z + 0.025);
            }
            "Kestrel" => {
                assert!(pos("node:Relay", 14)?.y - pos("node:Relay", 34)?.y > 0.30);
                assert!(pos("node:Receiver", 14)?.y - pos("node:Receiver", 44)?.y > 0.7);
                assert_eq!(pos("node:Dust", 14)?, pos("node:Dust", 44)?);
            }
            _ => {
                assert_ne!(pos("node:Impact", 0)?, pos("node:Impact", 15)?);
                assert_eq!(pos("node:Impact", 0)?, pos("node:Impact", 60)?);
            }
        }
        let remap = scene_pass(&p, 0, 128, "team")?;
        assert!(remap.chunks_exact(4).any(|c| c[0] > 180 && c[3] > 127));
        let light = p.stage.as_ref().unwrap().light.sun();
        let mut views = std::collections::BTreeSet::new();
        p.scene.faces = 8;
        for facing in 0..8 {
            p.scene.view = facing;
            let data = scene_pass(&p, 0, 96, "models")?;
            let count = data.chunks_exact(4).filter(|c| c[3] > 127).count();
            assert!(count > 100, "{name} view {facing}: {count} pixels");
            assert_eq!(light, p.stage.as_ref().unwrap().light.sun());
            views.insert(data);
        }
        assert_eq!(views.len(), 8);
        p.scene.view = 0;
    }
    Ok(())
}

#[test]
fn scene_roundtrip_preserves_independent_team_masks_and_validates_png_ranges() -> Res<()> {
    let mut p = stage();
    p.last = 4;
    p.yaw = 208.;
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/Ten/Models");
    add_asset(&mut p, &dir.join("Ardent.glb"), "model", None, |_| Ok(()))?;
    let primary = p.stage_mut().model.as_mut().unwrap();
    primary.settings.transform.size = 0.43;
    primary.settings.transform.offset[0] = -0.239;
    primary.settings.team = Some([239, 53, 28]);
    let mut wing = primary.clone();
    wing.settings.transform.offset[0] = 0.239;
    wing.settings.team = Some([42, 112, 242]);
    p.stage_mut()
        .objects
        .insert("wing".into(), Object::new(ObjectSource::Model(wing)));
    let original = scene_pass(&p, 2, 256, "models")?;
    let team = scene_pass(&p, 2, 256, "team")?;
    assert!(team.chunks_exact(4).any(|v| v[0] > 200 && v[3] > 100));
    for j in 0..2 {
        let bytes = p.stage.as_ref().unwrap().scene_glb(&p)?;
        let (mut doc, bin) = io::split(&bytes)?;
        let list = &mut doc["asset"]["extras"]["oreoMasks"];
        assert_eq!(list.as_array().unwrap().len(), 2);
        assert_eq!(list[0]["view"], list[1]["view"]);
        list[0]["view"] = json!(usize::MAX);
        let malformed = motion::export::finish(doc, bin.to_vec())?;
        assert!(model::Model::new(Source::embedded("wrong.glb".into(), malformed), None).is_err());
        p.stage = None;
        p.stage_mut().model = Some(model::Model::new(
            Source::embedded("Scene.glb".into(), bytes),
            None,
        )?);
        let actual = scene_pass(&p, 2, 256, "models")?;
        let actual_mask = scene_pass(&p, 2, 256, "team")?;
        for (a, b) in [(&original, &actual), (&team, &actual_mask)] {
            let changed = a.iter().zip(b).filter(|(x, y)| x.abs_diff(**y) > 3).count();
            assert!(changed < 48, "bake {j} differs by >3 in {changed} channels");
        }
    }
    Ok(())
}

#[test]
fn arbitrary_emitter_origin_stays_pinned_through_nested_rotations() -> Res<()> {
    let mut p = stage();
    p.stack.base.enabled = true;
    p.yaw = 193.;
    let origin = Vec3::new(0.21, -0.14, 0.07);
    p.stack.base.keys = serde_json::from_value(json!({
        "0":{"rotation":[12.,-20.,-170.],"position":[0.,0.028,0.]},
        "8":{"rotation":[44.,81.,178.],"position":[0.04,0.06,0.01]}
    }))
    .unwrap();
    let s = p.stage_mut();
    s.model.as_mut().unwrap().settings.rotation = [68., 14., 29.];
    s.mount = Some(Mount {
        target: "node:body".into(),
        start: 2,
        origin: Some(origin.to_array()),
        follow_rotation: true,
        ..Default::default()
    });
    let f = 6;
    let m = world_marker(&p, "node:body", f)?;
    let mut inner = p.clone();
    p.stage.as_ref().unwrap().local_effect(&p, f, &mut inner)?;
    let before = p.stack.base.pose_at(4).model();
    let actual = inner.stack.base.pose_at(4).model();
    let rot = scene::rotation(m);
    for pos in [origin, Vec3::X, Vec3::Z] {
        let expected = origin + rot * (before.transform_point3(pos) - origin);
        assert!(actual.transform_point3(pos).distance(expected) < 0.0001);
    }
    Ok(())
}

#[test]
fn phase_sweeps_the_same_bind_space_in_color_shadow_holdout_and_passes() -> Res<()> {
    let mut p = stage();
    let s = p.stage_mut();
    let mut o = Object::new(ObjectSource::Model(s.model.take().unwrap()));
    o.phase = Some(
        serde_json::from_value(json!({"keys":{"2":0,"8":1},
        "noise":0.21,"width":0.09,"axis":[0,1,0]}))
        .unwrap(),
    );
    s.objects.insert("jump".into(), o);
    s.shadow = true;
    assert!(p.valid());
    let n = 160;
    let coverage = |a: &[u8]| a.chunks_exact(4).filter(|v| v[3] != 0).count();
    let mut count = 0;
    for t in 0..=9 {
        let mask = scene_pass(&p, t, n, "mask")?;
        let occupied = coverage(&mask);
        assert!(occupied >= count, "frame {t}");
        if t <= 2 {
            assert_eq!(occupied, 0)
        }
        if (3..=8).contains(&t) {
            assert!(occupied > count)
        }
        count = occupied;
        for pass in ["id", "depth"] {
            let image = scene_pass(&p, t, n, pass)?;
            for (px, expected) in image.chunks_exact(4).zip(mask.chunks_exact(4)) {
                assert_eq!(px[3], expected[3]);
                if pass == "id" && px[3] > 0 {
                    assert_eq!(px, [3, 0, 0, 255]);
                }
            }
        }
    }
    assert!(count > 100);
    let glow = scene_pass(&p, 5, n, "emission")?;
    assert!(glow.chunks_exact(4).any(|v| v[2] > 180 && v[1] > v[0]));
    let s = p.stage.as_ref().unwrap();
    let mut shadows = vec![];
    for i in [0, 5, 9] {
        let layer = s.rasterize(&p, i, n, false, assembly::Pass::Color)?;
        shadows.push(layer.rgba.iter().filter(|v| v[3] == 92).count());
    }
    assert!(
        shadows[0] == 0 && shadows[1] > 0 && shadows[1] < shadows[2],
        "{shadows:?}"
    );
    assert_eq!(
        world_marker(&p, "jump/root", 0)?,
        world_marker(&p, "jump/root", 8)?
    );
    let mut full = p.clone();
    full.stage_mut().objects.get_mut("jump").unwrap().phase = None;
    for pass in [
        "models",
        "mask",
        "emission",
        "id",
        "albedo",
        "normals",
        "ao",
        "team",
        "roughness",
    ] {
        assert!(scene_pass(&p, 1, n, pass)?.iter().all(|b| *b == 0));
        assert_eq!(scene_pass(&p, 9, n, pass)?, scene_pass(&full, 9, n, pass)?);
    }
    // An orthographic 180 degree turn of this flat triangle should exactly
    // mirror the visibility field. Allow only edge-roundoff disagreements.
    p.elevation = 0.;
    let a = scene_pass(&p, 5, n, "mask")?;
    p.yaw = 180.;
    let b = scene_pass(&p, 5, n, "mask")?;
    let diff = a
        .chunks_exact(4)
        .enumerate()
        .filter(|(i, v)| {
            let x = *i % n as usize;
            let j = *i - x + (n as usize - 1 - x);
            v[3] != b[j * 4 + 3]
        })
        .count();
    assert!(diff <= 4, "{diff} pixels shifted");
    p.stage_mut().output = Output::Effects;
    p.stage_mut().holdout = true;
    for i in [0, 5, 8] {
        let d = scene_depth(&p, i, n)?.unwrap();
        let m = scene_pass(&p, i, n, "mask")?;
        for (z, c) in d.iter().zip(m.chunks_exact(4)) {
            assert_eq!(*z > -f32::MAX, c[3] > 0)
        }
    }
    p.stage_mut().holdout = false;
    assert!(scene_depth(&p, 5, n)?.is_none());
    let restored: Project = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
    assert_eq!(
        scene_pass(&restored, 5, n, "models")?,
        scene_pass(&p, 5, n, "models")?
    );
    Ok(())
}
