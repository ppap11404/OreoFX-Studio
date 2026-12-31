// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::reference::Temp;
use std::fs;

fn draw(ctx: &Context, e: &mut Editor, events: Vec<Event>) -> Vec<(String, Pos2)> {
    let raw = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(980., 600.))),
        events,
        ..Default::default()
    };
    ctx.run_ui(raw, |ui| e.layout(ui))
        .shapes
        .into_iter()
        .filter_map(|item| {
            if let epaint::Shape::Text(label) = item.shape {
                let center = label.pos + label.galley.size() * 0.5;
                if item.clip_rect.contains(center) {
                    return Some((label.galley.text().to_owned(), center));
                }
            }
            None
        })
        .collect()
}

fn locate(ctx: &Context, e: &mut Editor, label: &str) -> Pos2 {
    for _ in 0..3 {
        draw(ctx, e, vec![]);
    }
    let labels = draw(ctx, e, vec![]);
    labels
        .iter()
        .rev()
        .find(|(s, _)| s == label)
        .unwrap_or_else(|| panic!("Missing {label:?} in {labels:?}"))
        .1
}

fn click(ctx: &Context, e: &mut Editor, label: &str) {
    let pos = locate(ctx, e, label);
    for pressed in [true, false] {
        draw(
            ctx,
            e,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    pressed,
                    button: PointerButton::Primary,
                    modifiers: Modifiers::NONE,
                },
            ],
        );
    }
}

fn key(ctx: &Context, e: &mut Editor, key: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        draw(
            ctx,
            e,
            vec![
                Event::ModifiersChanged(modifiers),
                Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers,
                },
            ],
        );
    }
}

#[test]
#[ignore = "GPU"]
fn one_entry_on_compact_layout_and_export_settings_are_undoable() {
    let ctx = Context::default();
    let mut p = Project::preset(1);
    p.grid = 128;
    let mut e = Editor::new(&ctx, None, p.clone(), None);
    let pos = locate(&ctx, &mut e, "导出");
    assert!(pos.x > 865. && pos.y < 55.);
    let labels = draw(&ctx, &mut e, vec![]);
    assert_eq!(
        labels.iter().filter(|(s, _)| s.starts_with("导出")).count(),
        1
    );
    for key in ["队列", "APNG 循环播放", "帧段", "仅选中层", "VDB 体积"] {
        assert!(!labels.iter().any(|(s, _)| s == key));
    }
    click(&ctx, &mut e, "导出");
    for (label, tab) in [
        ("BattleFX", Tab::BattleFx),
        ("VDB 体积", Tab::Volume),
        ("序列封装", Tab::Pack),
        ("参考数据", Tab::Reference),
        ("SHP", Tab::Sprite),
        ("图像", Tab::Image),
    ] {
        click(&ctx, &mut e, label);
        assert_eq!(e.exports.tab, tab);
        if tab==Tab::BattleFx {
            assert!(locate(&ctx, &mut e, "烘焙三档工程…").y<595.);
        }
    }
    assert_eq!(e.p, p);
    assert!(e.history.is_empty());
    click(&ctx, &mut e, "8 面");
    assert_eq!(e.p.scene.faces, 8);
    assert!(locate(&ctx, &mut e, "选择目录并导出…").y < 595.);
    key(&ctx, &mut e, Key::Z, Modifiers::COMMAND | Modifiers::CTRL);
    assert_eq!(e.p, p);
    click(&ctx, &mut e, "仅选中层");
    click(&ctx, &mut e, "单帧 PNG");
    assert_eq!(e.image_format(), Format::Still(e.playhead));
    assert_eq!(e.snapshot().unwrap(), p.solo_export(0).unwrap());
    click(&ctx, &mut e, "队列");
    click(&ctx, &mut e, "＋ 当前工程");
    locate(&ctx, &mut e, "1 项等待");
    key(&ctx, &mut e, Key::Escape, Modifiers::NONE);
    assert!(!e.exports.open);
    key(&ctx, &mut e, Key::E, Modifiers::COMMAND | Modifiers::CTRL);
    assert!(e.exports.open);
    locate(&ctx, &mut e, "1 项等待");
    click(&ctx, &mut e, "导出");
    assert!(!e.exports.open);

    e.progress = Some((4, 8));
    click(&ctx, &mut e, "导出  50%");
    click(&ctx, &mut e, "取消导出");
    assert!(e.worker.cancel.load(Relaxed));
    e.progress = None;
    click(&ctx, &mut e, "导出");
    assert!(!e.exports.open);

    let dir = Temp::new();
    let files = [dir.path("img00.png"), dir.path("img01.png")];
    for f in &files {
        ::image::RgbaImage::from_pixel(16, 12, ::image::Rgba([10, 50, 70, 100]))
            .save(f)
            .unwrap();
    }
    e.pack = Some(Pack::open(files.to_vec(), 30));
    click(&ctx, &mut e, "导出");
    assert_eq!(e.exports.tab, Tab::Pack);
    // Loading is asynchronous, including for a two-frame sequence.
    let start = Instant::now();
    while !draw(&ctx, &mut e, vec![])
        .iter()
        .any(|(s, _)| s == "封装为 APNG…")
    {
        assert!(start.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(3));
    }
    click(&ctx, &mut e, "导出");
    assert!(
        !draw(&ctx, &mut e, vec![])
            .iter()
            .any(|(s, _)| s == "封装为 APNG…")
    );
}

#[test]
fn palette_validation_is_shared_with_the_cli() {
    let tmp = Temp::new();
    let file = tmp.path("custom.pal");
    for (n, value, valid) in [
        (767, 63, false),
        (769, 63, false),
        (768, 64, false),
        (768, 63, true),
    ] {
        fs::write(&file, vec![value; n]).unwrap();
        assert_eq!(crate::control::shp::read_palette(&file).is_ok(), valid);
    }
}

#[test]
#[ignore = "GPU"]
fn render_from_panel_preserves_scene_and_exports_both_palettes() {
    let dir = Temp::new();
    let ctx = Context::default();
    let mut p = Project::preset(1);
    p.grid = 128;
    p.size = 256;
    p.resize(8);
    p.first = 2;
    p.last = 4;
    p.scene.faces = 8;
    p.scene.view = 2;
    let mut e = Editor::new(&ctx, None, p.clone(), None);
    let render = |e: &mut Editor, job: Render, name: &str| {
        let path = dir.path(name);
        e.start_render(e.snapshot().unwrap(), job, path.clone());
        assert!(!e.export_free());
        let start = Instant::now();
        while e.progress.is_some() {
            e.poll(&ctx);
            assert!(start.elapsed() < Duration::from_secs(50), "{}", e.status);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(e.output.as_ref(), Some(&path), "{}", e.status);
        assert!(e.export_free());
        path
    };
    let mut settings = e.exports.sprite.clone();
    assert!(settings.half && settings.diffusion == 30);
    let out = render(&mut e, Render::Sprite(settings.clone()), "half");
    let pal = crate::control::shp::read_palette(&out.join("FX.pal")).unwrap();
    assert!(pal.iter().any(|&v| v != 0));
    let header = fs::read(out.join("FX.shp")).unwrap();
    assert_eq!(&header[..8], &[0, 0, 128, 0, 128, 0, 3, 0]);
    settings.half = false;
    settings.palette = Some(pal.clone());
    let out = render(&mut e, Render::Sprite(settings), "full");
    assert_eq!(fs::read(out.join("FX.pal")).unwrap(), pal);
    assert_eq!(
        &fs::read(out.join("FX.shp")).unwrap()[..8],
        &[0, 0, 0, 1, 0, 1, 3, 0]
    );
    assert_eq!(e.p, p);
    let out = render(&mut e, Render::BattleFx, "baked-fx");
    for tier in ["low","medium","high"] {
        assert!(out.join(tier).join("BattleFX.json").is_file());
    }
    assert!(out.join("Bake.json").is_file());
    assert_eq!(e.p, p);
    assert!(e.config.is_empty());
    let out = render(&mut e, Render::Image(Format::Still(4)), "faces");
    for i in 0..8 {
        assert!(out.join(format!("D{i:02}.png")).is_file());
    }
    assert!(e.config.is_empty());
    e.p.scene.faces = 1;
    e.p.scene.view = 0;
    let out = render(&mut e, Render::Image(Format::Animation), "test.png");
    assert!(out.is_file() && e.config.contains("test.png"));
    let out = render(&mut e, Render::Image(Format::Sequence), "sequence");
    assert_eq!(fs::read_dir(out).unwrap().count(), 3);
    assert!(e.config.is_empty());
}
