// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::{
    animation::{Ease, Track},
    field::{Field, RES},
    mesh,
    project::Project,
};
use eframe::egui;
use glam::{Mat4, Vec3};

fn camera() -> Project {
    Project {
        seed: 2845,
        zoom: 1.,
        pan: 0.,
        offset: 0.,
        elevation: 30.,
        yaw: 0.,
        frames: 96,
        fps: 30,
        ..Project::default()
    }
}

fn still() -> Emitter {
    Emitter {
        shape: Shape::Point,
        count: 1,
        duration: 1,
        life: 120.,
        life_spread: 0.,
        speed: 0.,
        speed_spread: 0.,
        lift: 0.,
        fade: 0,
        spread: 0.,
        branches: 0,
        drag: 0.,
        gravity: 0.,
        bounce: 0.,
        vortex: 0.,
        turbulence: 0.,
        size: 12.,
        size_spread: 0.,
        trail: 0.,
        glow: 0.,
        keys: vec![
            LifeKey::new(0., [255; 3], 1., 1.),
            LifeKey::new(1., [255; 3], 1., 1.),
        ],
        ..Default::default()
    }
}

fn paths(e: &Emitter, p: &Project, frame: usize, start: usize, field: &Field) -> Vec<Vec<Vec3>> {
    let mut paths = Vec::new();
    let timeline = automation::Timeline::new(e, frame, p.frames);
    motion::visit(
        e,
        p,
        frame,
        start,
        Mat4::IDENTITY,
        field,
        &timeline,
        timeline.births(),
        |a| paths.push(a.path.to_vec()),
    );
    paths
}
fn render(e: &Emitter, p: &Project, f: usize, field: &Field) -> Vec<u8> {
    let mut pixels = vec![0; 128 * 128 * 4];
    draw(e, p, f, 0, 128, Mat4::IDENTITY, field, &mut pixels).unwrap();
    pixels
}

#[test]
fn seeking_respects_layer_seed_and_all_presets() {
    let field = Field::default();
    let mut p = camera();
    for e in [
        Emitter::default(),
        Emitter::swirl(),
        Emitter::smoke(),
        Emitter::trail(),
    ] {
        assert!(e.valid());
        let round: Emitter = serde_json::from_slice(&serde_json::to_vec(&e).unwrap()).unwrap();
        assert_eq!(round, e);
        let pixels = render(&e, &p, 12, &field);
        assert!(pixels.chunks_exact(4).filter(|px| px[3] > 5).count() > 50);
        assert!(
            pixels
                .chunks_exact(4)
                .all(|px| px[3] != 0 || px[..3] == [0; 3])
        );
        assert_eq!(render(&e, &p, 95, &field), vec![0; 128 * 128 * 4]);
        assert_eq!(render(&e, &p, 12, &field), pixels);
        p.seed += 1;
        assert_ne!(render(&e, &p, 12, &field), pixels);
    }
}
#[test]
fn scalar_channels_use_birth_and_force_time() {
    let mut e = still();
    let p = camera();
    let field = Field::default();
    e.count = 64;
    e.duration = 8;
    e.speed = 0.01;
    let mut count = Track::default();
    count.set(0, 100, Ease::Hold);
    count.set(1, 0, Ease::Hold);
    e.curves.insert(Channel::Count, count.clone());
    e.curves.insert(Channel::Speed, count.clone());
    let before = paths(&e, &p, 0, 0, &field);
    let later = paths(&e, &p, 8, 0, &field);
    assert_eq!(before.len(), 8);
    assert_eq!(later.len(), before.len());
    for (a, b) in before.iter().zip(&later) {
        assert!((b[0].y - a[0].y - 0.08).abs() < 1e-6);
    }
    e.gravity = 0.01;
    e.curves
        .insert(Channel::Gravity, Track::shape(&[(7, 0), (8, 100)]));
    let moved = paths(&e, &p, 8, 0, &field);
    assert!((moved[0][0].y - later[0][0].y + 0.01).abs() < 1e-6);
    e.curves.insert(Channel::Opacity, count);
    assert!(render(&e, &p, 8, &field).iter().all(|v| *v == 0));
    let json = serde_json::to_value(&e).unwrap();
    assert_eq!(json["curves"]["count"][1]["frame"], 1);
}
#[test]
fn periodic_and_long_timelines_only_need_live_births() {
    let mut p = camera();
    let mut e = still();
    e.count = 3072;
    e.periodic = true;
    e.life = 40.;
    e.curves
        .insert(Channel::Radius, Track::shape(&[(1, 100), (60, 150)]));
    let field = Field::default();
    for i in [0, 1, 29, 94, 95] {
        assert!(paths(&e, &p, i, 0, &field).len().abs_diff(40 * 32) <= 4);
    }
    p.frames = crate::project::MAX_FRAMES;
    e.count = 20480;
    e.life = 240.;
    e.trail = 32.;
    for i in [0, 1, 239, 240, 18_300, p.frames - 1] {
        let paths = paths(&e, &p, i, 0, &field);
        assert!(paths.len().abs_diff(240) < 8);
        assert!(paths.iter().all(|p| !p.is_empty() && p.len() <= 33));
    }
}
#[test]
fn soft_particles_use_continuous_falloff_and_accept_animated_sharpness() {
    let mut e = still();
    e.size = 48.;
    let mut p = camera();
    let field = Field::default();
    let alpha = |frame: &[u8], dx: usize| frame[(64 * 128 + 64 + dx) * 4 + 3];
    let sharp = render(&e, &p, 0, &field);
    e.softness = 1.;
    e.curves
        .insert(Channel::Softness, Track::shape(&[(0, 0), (1, 100)]));
    assert_eq!(render(&e, &p, 0, &field), sharp);
    let soft = render(&e, &p, 1, &field);
    assert!(alpha(&soft, 0) > 245);
    assert!(alpha(&soft, 8) < alpha(&sharp, 8));
    assert!(alpha(&soft, 14) > 0 && alpha(&sharp, 14) == 0);
    assert!((0..16).all(|i| alpha(&soft, i) >= alpha(&soft, i + 1)));
    p.pan = 0.125;
    let moved = render(&e, &p, 1, &field);
    assert_eq!(alpha(&moved, 16), alpha(&soft, 8));
}

#[test]
fn velocity_advection_respects_start_and_smoke_occlusion() {
    let mut e = still();
    let mut field = Field::default();
    let mut p = camera();
    field.record(11, vec![[0.1, 0., 0., 0.]; RES.pow(3)], Mat4::IDENTITY);
    e.flow = 1.;
    assert!((paths(&e, &p, 1, 10, &field)[0][0].x - 0.1).abs() < 1e-5);
    assert_eq!(paths(&e, &p, 1, 8, &field)[0][0], Vec3::ZERO);
    e.flow = 0.;
    let center = |v: &[u8]| v[(64 * 128 + 64) * 4 + 3];
    assert_eq!(center(&render(&e, &p, 1, &field)), 255);
    p.pan = 0.5;
    let moved = render(&e, &p, 1, &field);
    assert_eq!(center(&moved), 0);
    assert_eq!(moved[(64 * 128 + 96) * 4 + 3], 255);
    p.pan = 0.;
    let mut profile = vec![0; 128 * 128 * 16];
    for depth in profile.chunks_exact_mut(16) {
        depth[8..].fill(255);
    }
    field.profile(128, 0., 1., 1., profile);
    assert_eq!(center(&render(&e, &p, 1, &field)), 128);
    e.occlusion = 0.;
    assert_eq!(center(&render(&e, &p, 1, &field)), 255);
}
#[test]
fn area_weighted_birth_shapes_and_animated_mesh() {
    let mut e = still();
    e.radius = 0.4;
    e.height = 0.6;
    e.thickness = 0.;
    e.count = 1200;
    let mut p = camera();
    let field = Field::default();
    for shape in [
        Shape::Point,
        Shape::Sphere,
        Shape::Hemisphere,
        Shape::Ring,
        Shape::Cone,
    ] {
        e.shape = shape;
        let samples = paths(&e, &p, 0, 0, &field);
        assert_eq!(samples.len(), e.count as usize);
        for path in &samples {
            let x = path[0];
            assert!(match shape {
                Shape::Point => x == Vec3::ZERO,
                Shape::Sphere => (x.length() - 0.4).abs() < 1e-5,
                Shape::Hemisphere => x.y >= 0. && (x.length() - 0.4).abs() < 1e-5,
                Shape::Ring => x.y == 0. && (x.length() - 0.4).abs() < 1e-5,
                Shape::Cone =>
                    (0.0..=0.6).contains(&x.y)
                        && ((x - Vec3::Y * x.y).length() - x.y * 2. / 3.).abs() < 1e-5,
                Shape::Mesh => unreachable!(),
            });
        }
    }
    e.shape = Shape::Mesh;
    assert!(paths(&e, &p, 0, 0, &field).is_empty());
    let geom = |y| mesh::Geometry {
        vertices: vec![
            [0., y, 0.],
            [0.1, y, 0.],
            [0., y, 0.1],
            [0.5, y, 0.],
            [0.8, y, 0.],
            [0.5, y, 0.3],
        ],
        faces: vec![[0, 2, 1], [3, 5, 4]],
    };
    p.scene.collider = Some(mesh::Collider {
        mesh: Arc::new(mesh::Mesh {
            name: "test".into(),
            clips: vec![mesh::Clip {
                name: "clip".into(),
                frames: vec![geom(0.), geom(0.3)],
            }],
            fps: 30,
        }),
        base: mesh::Pose {
            scale: 1.,
            offset: [0.; 3],
            ..Default::default()
        },
        keys: Default::default(),
        enabled: true,
        fill: false,
        role: mesh::Role::Emit,
        replace: false,
        clip: 0,
        speed: 1.,
        looping: false,
        start: 0,
    });
    let small = paths(&e, &p, 0, 0, &field)
        .iter()
        .filter(|path| path[0].x < 0.4)
        .count();
    assert!((80..170).contains(&small));
    e.duration = 2;
    e.life = 1.;
    let paths = paths(&e, &p, 1, 0, &field);
    assert_eq!(paths.len(), 600);
    assert!(paths.iter().all(|path| (path[0].y - 0.3).abs() < 1e-5));
}
#[test]
fn forces_change_paths_and_trail_is_curved() {
    let field = Field::default();
    let p = camera();
    let mut e = still();
    e.shape = Shape::Ring;
    e.radius = 0.32;
    e.thickness = 0.;
    e.vortex = 0.18;
    e.trail = 9.5;
    let path = paths(&e, &p, 16, 0, &field).remove(0);
    assert_eq!(path.len(), 11);
    // First vertex is a half-frame linear interpolation on the final segment.
    assert!(
        path[1..]
            .iter()
            .all(|x| (x.length() - e.radius).abs() < 1e-5)
    );
    assert!(path[0].length() < e.radius);
    assert!((path[0].lerp(path[10], 0.5) - path[5]).length() > 0.05);
    e.attraction = 0.001;
    assert!(paths(&e, &p, 16, 0, &field)[0].last().unwrap().length() < 0.32);
    e.attraction = -0.001;
    assert!(paths(&e, &p, 16, 0, &field)[0].last().unwrap().length() > 0.32);
    e.gravity = 0.01;
    e.bounce = 0.5;
    assert!(
        paths(&e, &p, 16, 0, &field)[0]
            .iter()
            .all(|v| v.y >= -0.385)
    );
}
#[test]
fn invalid_ranges_bad_stops_and_unknown_fields_rejected() {
    let mut e = still();
    e.keys[0].t = 0.5;
    assert!(!e.valid());
    e.keys[0].t = 0.;
    e.flow = f32::NAN;
    assert!(!e.valid());
    e.flow = 1.;
    e.life = 241.;
    assert!(!e.valid());
    assert!(serde_json::from_str::<Emitter>(r#"{"unknown":1}"#).is_err());
    assert!(serde_json::from_str::<Emitter>(r#"{"texture":{"file":"anything.png"}}"#).is_err());
    assert!(
        serde_json::from_str::<Emitter>(
            r#"{"curves":{"speed":[{"frame":0,"percent":1200,"ease":"Smooth"}]}}"#
        )
        .is_err()
    );
}

#[test]
fn texture_sequence_embeds_and_filtered_edges_ignore_hidden_color() {
    use image::{ImageBuffer, Rgba};
    let dir = std::env::temp_dir().join(format!(
        "oreofx-sprite-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::create_dir(&dir).unwrap();
    let p2 = dir.join("sprite2.png");
    let p10 = dir.join("sprite10.png");
    let mismatch = dir.join("sprite11.png");
    let mut a = ImageBuffer::from_pixel(4, 4, Rgba([255u8, 0, 0, 0]));
    a.put_pixel(2, 2, Rgba([0u8, 255, 0, 255]));
    a.save(&p2).unwrap();
    let b = ImageBuffer::from_pixel(4, 4, Rgba([0u8, 0, 255, 255]));
    b.save(&p10).unwrap();
    ImageBuffer::from_pixel(4, 3, Rgba([0u8, 0, 255, 255]))
        .save(&mismatch)
        .unwrap();
    assert!(load_texture(&[p2.clone(), mismatch.clone()]).is_err());
    assert!(
        texture::load_with_cancel(std::slice::from_ref(&p2), || true)
            .unwrap_err()
            .contains("取消")
    );
    let texture = load_texture(&[p10.clone(), p2.clone()]).unwrap();
    assert_eq!(texture.len(), 2);
    assert_eq!(texture.name, "sprite2.png");
    let first = texture.view(0, 1.).sample(0.5, 0.5);
    assert!(first.x == 0. && first.y > 0. && first.w > 0.);
    let gif = dir.join("animation.gif");
    {
        let mut out = image::codecs::gif::GifEncoder::new(std::fs::File::create(&gif).unwrap());
        for frame in [a.clone(), b.clone()] {
            out.encode_frame(image::Frame::new(frame)).unwrap();
        }
    }
    assert_eq!(load_texture(std::slice::from_ref(&gif)).unwrap().len(), 2);
    let apng = dir.join("animation.apng");
    {
        let mut enc = png::Encoder::new(std::fs::File::create(&apng).unwrap(), 4, 4);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_animated(2, 0).unwrap();
        let mut w = enc.write_header().unwrap();
        w.write_image_data(a.as_raw()).unwrap();
        w.write_image_data(b.as_raw()).unwrap();
        w.finish().unwrap();
    }
    assert_eq!(load_texture(std::slice::from_ref(&apng)).unwrap().len(), 2);
    for file in [p2, p10, mismatch, gif, apng] {
        std::fs::remove_file(file).unwrap();
    }
    std::fs::remove_dir(dir).unwrap();
    let mut e = still();
    e.texture = Some(texture);
    let mut json = serde_json::to_value(&e).unwrap();
    let copy: Emitter = serde_json::from_value(json.clone()).unwrap();
    assert_eq!(copy, e);
    assert!(Arc::ptr_eq(
        e.texture.as_ref().unwrap(),
        e.clone().texture.as_ref().unwrap()
    ));
    let field = Field::default();
    let pixels = render(&copy, &camera(), 65, &field);
    assert_eq!(&pixels[(64 * 128 + 64) * 4..][..4], &[0, 0, 255, 255]);
    {
        use base64::{Engine, engine::general_purpose::STANDARD};
        let mut missing = json.clone();
        let mut bytes = STANDARD
            .decode(missing["texture"]["rgba_z"].as_str().unwrap())
            .unwrap();
        bytes.truncate(bytes.len() - 2);
        missing["texture"]["rgba_z"] = serde_json::Value::String(STANDARD.encode(bytes));
        assert!(serde_json::from_value::<Emitter>(missing).is_err());
    }
    json["texture"]["width"] = serde_json::json!(9000);
    assert!(serde_json::from_value::<Emitter>(json.clone()).is_err());
    json["texture"]["width"] = serde_json::json!(4);
    json["texture"]["rgba_z"] = serde_json::json!("invalid");
    assert!(serde_json::from_value::<Emitter>(json).is_err());
}

#[test]
fn every_editor_tab_can_open_without_rounding_or_inserting_keys() {
    let ctx = egui::Context::default();
    let mut e = Emitter::swirl();
    e.curves
        .insert(Channel::Speed, Track::shape(&[(0, 100), (12, 50)]));
    let original = e.clone();
    for (tab, channel) in [
        (0, Channel::Count),
        (0, Channel::Speed),
        (1, Channel::Wind),
        (1, Channel::Gravity),
        (2, Channel::Size),
        (3, Channel::Trail),
    ] {
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(288., 1200.),
            )),
            ..Default::default()
        };
        let _ = ctx.run_ui(raw, |ui| {
            let id = ui.id().with("particle-editor");
            let mut cursor = curves::Cursor::default();
            cursor.channel = Some(channel);
            cursor.tab = tab;
            ui.data_mut(|d| d.insert_temp(id, cursor));
            edit(ui, &mut e, &mut String::new(), 12, 96);
            assert!(
                ui.min_rect().width() < 295.,
                "tab {tab}, width {}",
                ui.min_rect().width()
            );
        });
        assert_eq!(e, original);
    }
}
