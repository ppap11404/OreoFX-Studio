// SPDX-License-Identifier: GPL-3.0-only
//! Exercise the editor itself with actual candidate files and egui pointer
//! events. No visible window or native file dialogs are needed.
use super::*;

pub(in crate::editor) fn run(
    ctx: &Context,
    e: &mut Editor,
    events: Vec<Event>,
    size: Vec2,
) -> Vec<(String, Rect)> {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        events,
        ..Default::default()
    };
    ctx.run_ui(input, |ui| e.layout(ui))
        .shapes
        .into_iter()
        .filter_map(|item| {
            let epaint::Shape::Text(t) = item.shape else {
                return None;
            };
            let r = Rect::from_min_size(t.pos, t.galley.size());
            item.clip_rect
                .contains(r.center())
                .then(|| (t.galley.text().to_string(), r))
        })
        .collect()
}
pub(in crate::editor) fn click(ctx: &Context, e: &mut Editor, size: Vec2, label: &str) {
    for _ in 0..4 {
        run(ctx, e, vec![Event::PointerGone], size);
    }
    let items = run(ctx, e, vec![], size);
    let pos = items
        .iter()
        .rev()
        .find(|(name, _)| name == label)
        .unwrap_or_else(|| panic!("missing {label} at {size:?}"))
        .1
        .center();
    for pressed in [true, false] {
        run(
            ctx,
            e,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ],
            size,
        );
    }
    run(ctx, e, vec![Event::PointerGone], size);
}

#[test]
#[ignore = "Real GPU gallery and headless editor workflow"]
fn review_events_preserve_the_original_and_use_the_single_export_action() {
    let work = crate::reference::Temp::new();
    let path = crate::control::v3_test::render_review_fixture(&work);
    let ctx = Context::default();
    let initial = Project::preset(1);
    let mut e = Editor::new(&ctx, None, initial.clone(), None);
    let small = vec2(980., 600.);
    let wide = vec2(1350., 900.);
    click(&ctx, &mut e, small, "AI 审阅");
    assert!(e.review.open);
    assert!(e.open_review(&path), "{}", e.status);
    let page = e.review.page.as_mut().unwrap();
    page.playback = false;
    page.choose("v002", false);
    let expected = page.g.find("v002").unwrap().project(&page.dir).unwrap();
    click(&ctx, &mut e, small, "地格");
    click(&ctx, &mut e, wide, "单看 B");
    click(&ctx, &mut e, wide, "A/B 对比");
    click(&ctx, &mut e, wide, "烟更薄");
    click(&ctx, &mut e, wide, "记录调整意见");
    let page = e.review.page.as_ref().unwrap();
    assert!(page.dual && page.error.is_empty(), "{}", page.error);
    assert_eq!(page.votes[0].tags, ["less_smoke"]);
    assert_eq!(page.votes[0].action, "adjust");
    assert_eq!(e.p, initial);
    let items = run(&ctx, &mut e, vec![], small);
    assert_eq!(items.iter().filter(|(name, _)| name == "导出").count(), 1);
    click(&ctx, &mut e, small, "导出");
    click(&ctx, &mut e, small, "采用方案并继续");
    assert!(!e.review.open);
    assert_eq!(e.p, expected);
    assert_eq!(e.history.len(), 1);
    click(&ctx, &mut e, small, "导出");
    click(&ctx, &mut e, small, "撤销");
    assert_eq!(e.p, initial);
    click(&ctx, &mut e, wide, "AI 审阅");
    click(&ctx, &mut e, wide, "采用并编辑");
    assert_eq!(e.p, expected);
    assert_eq!(e.history.len(), 1);
}
