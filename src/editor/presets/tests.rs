// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use crate::{
    mesh::{Mesh, Role},
    reference::Temp,
};
use std::path::Path;

fn eight_sources() -> Project {
    let mut p = Project::preset(5);
    p.grid = 128;
    p.size = 1024;
    p.scene.focus = 0.142;
    p.scene.pitch = -30.;
    p.scene.wire = false;
    let mut emitter = Mesh::load(Path::new("tests/wall.obj"), 30).unwrap();
    emitter.role = Role::Emit;
    for i in 0..8 {
        emitter.base.rotation[1] = 45. * i as f32;
        p.scene.insert(emitter.clone(), true).unwrap();
    }
    p
}

#[test]
fn standalone_resets_the_entire_scene_but_keeps_output_preferences() {
    let scene = eight_sources().scene;
    for item in &crate::gallery::ITEMS {
        let mut old = item.project().unwrap();
        old.scene = scene.clone();
        old.scene.faces = 32;
        old.scene.view = 12;
        old.scene.reverse = true;
        old.stack.base.reverse = true;
        old.stack.base.pose.scale = 1.7;
        old.stack.backwards = true;
        old.stack.loop_blend = 4;
        old.stack.draft = 128;
        old.grid = 320;
        old.size = 1024;
        old.fps = 48;
        old.resize(320);
        assert!(has_scene(&old));
        for i in 0..PRESETS.len() {
            let fresh = main_preset(&old, i, false);
            assert!(fresh.valid() && !has_scene(&fresh));
            let mut expected = Project::preset(i);
            expected.size = 1024;
            expected.grid = 320;
            expected.fps = 48;
            expected.stack.draft = 128;
            if i != 6 {
                expected.resize(320);
            }
            assert!(fresh == expected, "preset {i} after {}", item.id);
            let attached = main_preset(&old, i, true);
            let mut retained = old.stack.clone();
            if old.simulation.is_some() { retained.base.enabled = true; }
            assert!(attached.scene == old.scene && attached.stack == retained,"attached {i} after {}",item.id);
            assert_eq!(attached.simulation, old.simulation);
            assert_eq!(attached.channels, old.channels);
            assert_eq!(attached.stage, old.stage);
            assert_eq!(attached.exchange, old.exchange);
            assert!(attached.valid(), "invalid reuse {i} after {}",item.id);
            assert_eq!(attached.preset, i);
        }
    }
}

#[test]
fn preview_stays_before_the_fade_out_when_the_timeline_is_short() {
    for frames in [8, 10, 11, 15, 19, 30, 96, 320] {
        for i in 0..6 {
            let f = card_frame(i, frames);
            assert!(f > 0 && f < frames - 1);
            if frames >= 30 {
                assert_eq!(f, CARD_FRAME[i]);
            }
        }
    }
}

fn draw(ctx: &Context, e: &mut Editor, events: Vec<Event>, modifiers: Modifiers) -> FullOutput {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400., 1030.))),
        events: std::iter::once(Event::ModifiersChanged(modifiers))
            .chain(events)
            .collect(),
        ..Default::default()
    };
    ctx.run_ui(input, |ui| e.layout(ui))
}

fn click(ctx: &Context, e: &mut Editor, label: &str, mods: Modifiers) {
    let pass = draw(ctx, e, vec![], mods);
    let pos = pass
        .shapes
        .into_iter()
        .find_map(|item| {
            if let epaint::Shape::Text(t) = item.shape
                && t.galley.text() == label
            {
                let r = Rect::from_min_size(t.pos, t.galley.size());
                if r.left() < 185. && item.clip_rect.contains(r.center()) {
                    return Some(r.center());
                }
            }
            None
        })
        .unwrap_or_else(|| panic!("missing visible control {label}"));
    for pressed in [true, false] {
        draw(
            ctx,
            e,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: mods,
                },
            ],
            mods,
        );
    }
}

fn shortcut(ctx: &Context, e: &mut Editor, key: Key) {
    let mods = Modifiers::CTRL | Modifiers::COMMAND;
    for pressed in [true, false] {
        draw(
            ctx,
            e,
            vec![Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: mods,
            }],
            mods,
        );
    }
}

#[test]
#[ignore = "GPU"]
fn scene_reuse_is_explicit_and_undo_recovers_the_unsaved_composite() {
    let ctx = Context::default();
    let tmp = Temp::new();
    let mut old = eight_sources();
    old.add_layer("jet", 0).unwrap();
    old.add_layer("particles", 0).unwrap();
    let mut e = Editor::new(&ctx, None, old.clone(), None);
    e.studio.layers = false;
    e.studio.only = true;
    e.saved = Project::preset(0);
    let path = tmp.path("session.json");
    e.session_path = Some(path.clone());
    for _ in 0..3 {
        draw(&ctx, &mut e, vec![], Modifiers::NONE);
    }
    assert!(!e.studio.reuse_scene);
    click(&ctx, &mut e, PRESETS[4], Modifiers::SHIFT);
    assert!(e.p.scene == old.scene && e.p.stack == old.stack && e.p.preset == 4);
    assert!(!e.studio.reuse_scene);
    shortcut(&ctx, &mut e, Key::Z);
    assert!(e.p == old);
    click(&ctx, &mut e, "沿用场景", Modifiers::NONE);
    click(&ctx, &mut e, PRESETS[1], Modifiers::NONE);
    assert!(e.p.scene == old.scene && e.p.stack == old.stack && e.p.preset == 1);
    assert!(e.studio.reuse_scene && !session::backups(&path).exists());
    click(&ctx, &mut e, "沿用场景", Modifiers::NONE);
    let unsaved = e.p.clone();
    click(&ctx, &mut e, PRESETS[1], Modifiers::NONE);
    assert!(e.p.scene.empty() && e.p.stack.simple() && !e.studio.only);
    let fresh = e.p.clone();
    let files = std::fs::read_dir(session::backups(&path))
        .unwrap()
        .collect::<Vec<_>>();
    assert_eq!(files.len(), 1);
    assert!(load_project(&files[0].as_ref().unwrap().path()).unwrap() == unsaved);
    shortcut(&ctx, &mut e, Key::Z);
    assert!(e.p == unsaved);
    shortcut(&ctx, &mut e, Key::Y);
    assert!(e.p == fresh);
    shortcut(&ctx, &mut e, Key::Z);
    // Failed backups must never cost a scene.
    let file = tmp.path("blocked");
    std::fs::write(&file, b"unrelated").unwrap();
    e.session_path = Some(file.join("session.json"));
    click(&ctx, &mut e, PRESETS[4], Modifiers::NONE);
    assert!(e.p == unsaved && e.status.contains("备份"));
    assert_eq!(std::fs::read(file).unwrap(), b"unrelated");
}

// Compare the actual texture shown on the canvas to a clean GPU render, not
// just to the project's serialized settings. A cached mesh frame must not leak.
#[test]
#[ignore = "GPU"]
fn picking_the_same_purple_card_replaces_all_eight_emitters_and_their_preview() {
    let ctx = Context::default();
    let repro = std::env::var_os("OREOFX_PRESET_REPRO");
    let old = repro
        .as_ref()
        .map(|file| load_project(Path::new(file)).unwrap())
        .unwrap_or_else(eight_sources);
    assert_eq!(old.preset, 5);
    assert_eq!(old.scene.enabled().count(), 8);
    let mut e = Editor::new(&ctx, None, old.clone(), None);
    let width = old.preview_size();
    let start = Instant::now();
    loop {
        draw(&ctx, &mut e, vec![], Modifiers::NONE);
        if e.last.is_some() {
            break;
        }
        assert!(
            !e.dead && start.elapsed() < Duration::from_secs(42),
            "{}",
            e.status
        );
        std::thread::sleep(Duration::from_millis(12));
    }
    // A click on an already highlighted card must still reset the scene.
    click(&ctx, &mut e, PRESETS[5], Modifiers::NONE);
    assert_eq!(e.playhead, CARD_FRAME[5]);
    assert!(e.last.is_none() && e.frames.iter().all(Option::is_none));
    assert!(e.p.scene.empty() && e.p.stack.simple());
    e.seek(29);
    let start = Instant::now();
    let displayed = loop {
        let out = draw(&ctx, &mut e, vec![], Modifiers::NONE);
        if let Some(tex) = &e.frames[29] {
            assert_eq!(e.last.as_ref().unwrap().id(), tex.id());
            let epaint::ImageData::Color(image) = &out.textures_delta.set[&tex.id()][0].image;
            break image.clone();
        }
        assert!(
            !e.dead && start.elapsed() < Duration::from_secs(42),
            "{}",
            e.status
        );
        std::thread::sleep(Duration::from_millis(12));
    };
    let mut direct = Project::preset(5);
    direct.grid = old.grid;
    direct.size = old.size;
    direct.fps = old.fps;
    assert!(e.p == direct);
    for i in [0, 3, 4, 6, 1, 2, 5] {
        click(&ctx, &mut e, PRESETS[i], Modifiers::NONE);
        assert_eq!(e.p.preset, i);
        assert!(e.p.valid() && !has_scene(&e.p));
        assert_eq!(e.playhead, CARD_FRAME[i]);
    }
    drop(e);
    let gpu = crate::gpu::Gpu::new(direct.grid).unwrap();
    for i in 0..29 {
        gpu.frame(&direct, i, 0).unwrap();
    }
    let pixels = gpu.frame(&direct, 29, width).unwrap();
    let clean = ColorImage::from_rgba_unmultiplied([width as usize; 2], &pixels);
    assert!(
        displayed.pixels == clean.pixels,
        "frame 29 differs from an independent render"
    );
}

#[test]
fn opening_water_and_layering_fire_over_a_model_have_unambiguous_defaults() {
    let water = load_project(std::path::Path::new("examples/Workbench/Quench.json")).unwrap();
    let active = studio::Tools::for_project(&water);
    assert!(active.water && active.examples);
    let mut model =
        super::super::workbench::from_path(std::path::Path::new("assets/motion/model.glb"))
            .unwrap();
    model.yaw = 69.;
    model.zoom = 0.91;
    let layered = main_preset(&model, 1, true);
    assert!(layered.stage.as_ref().is_some_and(|s| s.actor.is_some()));
    assert!(layered.stack.base.enabled && layered.valid());
    assert_eq!(layered.yaw, 69.);
    assert_eq!(layered.zoom, 0.91);
    assert!(layered.frames >= model.frames);
    assert!(main_preset(&model, 1, false).stage.is_none());
}
