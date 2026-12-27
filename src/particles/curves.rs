// SPDX-License-Identifier: GPL-3.0-only

//! Tiny source-time editor and a separate normalized particle life ramp.
//! Editor state is intentionally excluded from the serializable emitter.

use super::{Channel, Emitter};
use crate::animation::{Ease, KEY_MAX, Track};
use eframe::egui::*;

pub(super) const HOT: Color32 = Color32::from_rgb(255, 162, 88);
pub(super) const MUTED: Color32 = Color32::from_rgb(163, 174, 190);
pub(super) const MINT: Color32 = Color32::from_rgb(94, 211, 190);
const BASE: Color32 = Color32::from_rgb(18, 20, 25);
const CARD: Color32 = Color32::from_rgb(40, 45, 54);

#[derive(Clone, Default)]
pub(super) struct Cursor {
    pub tab: usize,
    pub channel: Option<Channel>,
    pub frame: usize,
    pub last: usize,
    pub seek: bool,
    pub life: usize,
    size: bool,
    wide: bool,
    dragging: Option<usize>,
    life_drag: Option<usize>,
}

fn panel(ui: &mut Ui, label: &str, high: f32, reference: f32) -> (Painter, Rect, Response) {
    let (box_rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 106.), Sense::click_and_drag());
    let rect = Rect::from_min_max(box_rect.min + vec2(39., 11.), box_rect.max - vec2(12., 10.));
    let g = ui.painter_at(box_rect);
    g.rect_filled(box_rect, 5, BASE);
    for step in 0..=4 {
        let p = step as f32 / 4.;
        g.vline(rect.left() + p * rect.width(), rect.y_range(), (1., CARD));
        g.hline(
            rect.x_range(),
            rect.bottom() - p * rect.height(),
            (1., CARD),
        );
    }
    let text = |y, s: String| {
        g.text(
            pos2(rect.left() - 5., y),
            Align2::RIGHT_CENTER,
            s,
            FontId::monospace(11.),
            MUTED,
        )
    };
    text(rect.bottom(), "0".into());
    text(rect.top(), label.into());
    if reference > 0. && reference < high {
        let y = rect.bottom() - reference / high * rect.height();
        g.hline(rect.x_range(), y, (1., Color32::from_gray(85)));
        if y < rect.bottom() - 11. {
            text(y, format!("{reference:.0}"));
        }
    }
    (g, rect, response)
}

fn point(g: &Painter, p: Pos2, selected: bool) {
    g.circle_filled(p, 5.7, BASE);
    g.circle_filled(p, 4.2, if selected { HOT } else { MINT });
}

fn nearest(points: impl Iterator<Item = (usize, Pos2)>, pos: Pos2) -> Option<usize> {
    points
        .filter(|(_, p)| p.distance_sq(pos) <= 100.)
        .min_by(|a, b| a.1.distance_sq(pos).total_cmp(&b.1.distance_sq(pos)))
        .map(|x| x.0)
}

pub(super) fn curve(ui: &mut Ui, c: &mut Cursor, t: &mut Track, len: usize) {
    let end = len.saturating_sub(1);
    let max = if c.wide || t.keys().iter().any(|k| k.percent > 200) {
        KEY_MAX as f32
    } else {
        200.
    };
    let (g, r, response) = panel(ui, &format!("{max:.0}"), max, 100.);
    let at = |f: f32, v: f32| {
        pos2(
            r.left() + r.width() * f / end.max(1) as f32,
            r.bottom() - r.height() * v / max,
        )
    };
    let n = (r.width() * 1.25).ceil().max(2.) as usize;
    let samples = (0..=n)
        .map(|i| {
            let frame = i as f32 * end as f32 / n as f32;
            at(frame, t.sample(frame))
        })
        .collect();
    g.add(Shape::line(samples, (1.7, MINT)));
    let x = at(c.frame as f32, 0.).x;
    g.vline(x, r.y_range(), (1.5, HOT));
    let pos = |k: &crate::animation::Key| at(k.frame as f32, k.percent as f32);
    for k in t.keys().iter().take_while(|k| k.frame <= end) {
        point(&g, pos(k), k.frame == c.frame);
    }
    let hit = |p| {
        nearest(
            t.keys()
                .iter()
                .take_while(|k| k.frame <= end)
                .map(|k| (k.frame, pos(k))),
            p,
        )
    };
    if response.drag_started() {
        c.dragging = ui.input(|i| i.pointer.press_origin()).and_then(hit);
    }
    if let Some(p) = response.hover_pos() {
        ui.ctx().set_cursor_icon(if hit(p).is_some() {
            CursorIcon::Grab
        } else {
            CursorIcon::Crosshair
        });
    }
    if let Some(p) = response.interact_pointer_pos() {
        c.seek = response.clicked() || response.secondary_clicked() || response.dragged();
        let frame = (((p.x - r.left()) / r.width()).clamp(0., 1.) * end as f32).round() as usize;
        let v = (((r.bottom() - p.y) / r.height()).clamp(0., 1.) * max).round() as u16;
        if response.double_clicked() {
            c.frame = frame;
            t.set(frame, v, t.ease(frame));
        } else if response.clicked() || response.secondary_clicked() {
            let clicked = hit(p);
            c.frame = clicked.unwrap_or(frame);
            if response.secondary_clicked() && clicked.is_some() {
                t.remove(c.frame);
            }
        } else if (response.dragged() || response.drag_stopped())
            && let Some(old) = c.dragging
            && let Some(mut key) = t.keys().iter().find(|k| k.frame == old).cloned()
        {
            let lo = t.frames().rev().find(|&f| f < old).map_or(0, |f| f + 1);
            let hi = t
                .frames()
                .find(|&f| f > old)
                .map_or(end, |f| end.min(f - 1));
            if lo <= hi {
                t.remove(old);
                key.frame = frame.clamp(lo, hi);
                key.percent = v;
                c.frame = key.frame;
                c.dragging = Some(key.frame);
                t.insert_key(key);
            }
        }
    }
    if response.drag_stopped() {
        c.dragging = None;
    }
    response.on_hover_text("粒子源时间轴 · 双击加键，右键删键，拖动移动。100% 为基础值。\n选择关键帧后拖动上方滑块可以修改该键。");
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        ui.add(DragValue::new(&mut c.frame).prefix("F ").range(0..=end));
        let f = c.frame;
        let mut v = t.sample(f as f32).round() as u16;
        let edit = ui
            .add(DragValue::new(&mut v).range(0..=KEY_MAX).suffix("%"))
            .changed();
        if ui.add_enabled(!t.has(f), Button::new("+ 键")).clicked() || edit {
            t.set(f, v, t.ease(f));
        }
        if ui.add_enabled(t.has(f), Button::new("删键")).clicked() {
            t.remove(f);
        }
        ui.toggle_value(&mut c.wide, "全幅")
            .on_hover_text("纵轴显示完整的 0 至 1000%");
    });
    let f = c.frame;
    ui.horizontal(|ui| {
        ui.add_enabled_ui(t.has(f), |ui| {
            ui.spacing_mut().item_spacing.x = 2.;
            let mut ease = t.ease(f);
            for (k, name) in [
                (Ease::Smooth, "平滑"),
                (Ease::Linear, "线性"),
                (Ease::Hold, "保持"),
                (Ease::Bezier, "贝塞尔"),
            ] {
                if ui.selectable_value(&mut ease, k, name).changed() {
                    t.set(f, t.percent(f), ease);
                }
            }
        });
        if ui
            .button("定位")
            .on_hover_text("回到播放头所在的源帧")
            .clicked()
        {
            c.frame = c.last;
        }
    });
    if t.has(f) && t.ease(f) == Ease::Bezier {
        let mut h = t.handles(f);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            let mut changed = false;
            for (i, label) in ["X1", "Y1", "X2", "Y2"].into_iter().enumerate() {
                let range = match i {
                    0 => 0.0..=h[2],
                    2 => h[0]..=1.,
                    _ => -2.0..=3.,
                };
                changed |= ui
                    .add(
                        DragValue::new(&mut h[i])
                            .range(range)
                            .speed(0.01)
                            .fixed_decimals(2),
                    )
                    .on_hover_text(format!("贝塞尔控制点 {label}"))
                    .changed();
            }
            if changed {
                let _ = t.set_handles(f, h);
            }
        });
    }
    ui.add_space(3.);
}

fn insert_stop(e: &mut Emitter, c: &mut Cursor, x: f32) -> bool {
    let i = e.keys.partition_point(|key| key.t < x);
    if e.keys.len() >= 16 || i == 0 || i >= e.keys.len() || x <= e.keys[i - 1].t || x >= e.keys[i].t
    {
        return false;
    }
    e.keys.insert(i, e.sample(x));
    c.life = i;
    true
}

fn remove_stop(e: &mut Emitter, c: &mut Cursor) {
    if c.life > 0 && c.life + 1 < e.keys.len() {
        e.keys.remove(c.life);
    }
}

fn move_stop(e: &mut Emitter, i: usize, x: f32) {
    if i > 0 && i + 1 < e.keys.len() {
        let lo = e.keys[i - 1].t + 0.001;
        let hi = e.keys[i + 1].t - 0.001;
        if lo <= hi {
            e.keys[i].t = x.clamp(lo, hi);
        }
    }
}

pub(super) fn life(ui: &mut Ui, e: &mut Emitter, c: &mut Cursor) {
    if e.keys.len() < 2 {
        return;
    }
    c.life = c.life.min(e.keys.len() - 1);
    ui.horizontal(|ui| {
        ui.selectable_value(&mut c.size, false, "透明度");
        ui.selectable_value(&mut c.size, true, "半径倍率");
        if ui.button("还原渐变").clicked() {
            e.keys = e.style.emitter().keys;
            c.life = 0;
        }
    });
    let high = if c.size {
        if e.keys.iter().any(|k| k.size > 2.) {
            5.
        } else {
            2.
        }
    } else {
        1.
    };
    let (g, r, response) = panel(
        ui,
        if c.size {
            if high > 2. { "5x" } else { "2x" }
        } else {
            "100%"
        },
        high,
        1.,
    );
    let at = |t: f32, v: f32| pos2(r.left() + r.width() * t, r.bottom() - r.height() * v / high);
    let stop = |k: &super::LifeKey| at(k.t, if c.size { k.size } else { k.opacity });
    g.add(Shape::line(e.keys.iter().map(stop).collect(), (1.7, MINT)));
    g.vline(stop(&e.keys[c.life]).x, r.y_range(), (1., HOT));
    for (i, k) in e.keys.iter().enumerate() {
        point(&g, stop(k), i == c.life);
    }
    let hit = |p| nearest(e.keys.iter().enumerate().map(|(i, k)| (i, stop(k))), p);
    if response.drag_started() {
        c.life_drag = ui.input(|i| i.pointer.press_origin()).and_then(hit);
    }
    if let Some(p) = response.hover_pos() {
        ui.ctx().set_cursor_icon(if hit(p).is_some() {
            CursorIcon::Grab
        } else {
            CursorIcon::Crosshair
        });
    }
    if let Some(p) = response.interact_pointer_pos() {
        let x = ((p.x - r.left()) / r.width()).clamp(0., 1.);
        let y = ((r.bottom() - p.y) / r.height()).clamp(0., 1.) * high;
        let mut drag = false;
        if response.double_clicked() {
            drag = insert_stop(e, c, x);
        } else if response.clicked() || response.secondary_clicked() {
            if let Some(i) = hit(p) {
                c.life = i;
                if response.secondary_clicked() {
                    remove_stop(e, c);
                }
            }
        } else if (response.dragged() || response.drag_stopped())
            && let Some(i) = c.life_drag
            && i < e.keys.len()
        {
            c.life = i;
            move_stop(e, i, x);
            drag = true;
        }
        if drag {
            let key = &mut e.keys[c.life];
            if c.size {
                key.size = y;
            } else {
                key.opacity = y;
            }
        }
    }
    if response.drag_stopped() {
        c.life_drag = None;
    }
    response.on_hover_text("每粒从出生到消失的过程。双击加点，拖动修改，右键删除中间点。\n颜色、透明度、半径共用节点。");
    let (area, ramp) = ui.allocate_exact_size(vec2(ui.available_width(), 24.), Sense::click());
    let painter = ui.painter_at(area);
    let stripe = Rect::from_min_max(
        pos2(r.left(), area.top() + 1.),
        pos2(r.right(), area.bottom() - 6.),
    );
    let n = stripe.width().max(1.) as usize;
    for i in 0..n {
        let key = e.sample(i as f32 / n as f32);
        let [red, green, blue] = key.color;
        let x = stripe.left() + i as f32;
        painter.rect_filled(
            Rect::from_min_max(pos2(x, stripe.top()), pos2(x + 1.5, stripe.bottom())),
            0,
            Color32::from_rgb(red, green, blue),
        );
    }
    for (i, key) in e.keys.iter().enumerate() {
        let p = pos2(at(key.t, 0.).x, stripe.bottom());
        painter.circle_filled(p, 5.2, BASE);
        painter.circle_filled(p, 3.4, if i == c.life { HOT } else { Color32::WHITE });
    }
    if ramp.clicked()
        && let Some(p) = ramp.interact_pointer_pos()
    {
        let x = (p.x - stripe.left()) / stripe.width();
        c.life = e
            .keys
            .iter()
            .enumerate()
            .min_by(|a, b| (a.1.t - x).abs().total_cmp(&(b.1.t - x).abs()))
            .unwrap()
            .0;
    }
    ui.horizontal(|ui| {
        ui.label(format!("节点 {}/{}", c.life + 1, e.keys.len()));
        ui.color_edit_button_srgb(&mut e.keys[c.life].color);
        if ui
            .add_enabled(e.keys.len() < 16, Button::new("插入"))
            .clicked()
        {
            let i = c.life.min(e.keys.len() - 2);
            insert_stop(e, c, (e.keys[i].t + e.keys[i + 1].t) * 0.5);
        }
        if ui
            .add_enabled(c.life > 0 && c.life + 1 < e.keys.len(), Button::new("删除"))
            .clicked()
        {
            remove_stop(e, c);
        }
    });
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        let mut t = e.keys[c.life].t * 100.;
        if ui
            .add_enabled(
                c.life > 0 && c.life + 1 < e.keys.len(),
                DragValue::new(&mut t)
                    .speed(0.1)
                    .prefix("T ")
                    .suffix("%")
                    .range(0.0..=100.),
            )
            .on_hover_text("生命进度")
            .changed()
        {
            move_stop(e, c.life, t * 0.01);
        }
        let mut alpha = e.keys[c.life].opacity * 100.;
        if ui
            .add(
                DragValue::new(&mut alpha)
                    .speed(0.1)
                    .prefix("A ")
                    .suffix("%")
                    .range(0.0..=100.),
            )
            .on_hover_text("不透明度")
            .changed()
        {
            e.keys[c.life].opacity = alpha * 0.01;
        }
        ui.add(
            DragValue::new(&mut e.keys[c.life].size)
                .speed(0.01)
                .suffix(" x")
                .range(0.0..=5.),
        )
        .on_hover_text("半径倍率");
    });
    ui.label(
        RichText::new("双击加点，右键删除。点选色带可切换节点。")
            .small()
            .color(MUTED),
    );
}
