// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::animation::{Ease, KEY_MAX, NAMES, SIM, Track};

#[derive(Default)]
pub(super) struct CurveEditor {
    pub open: bool,
    pub(super) wide: bool,
    pub(super) dragging_wide: bool,
    pub focus: Option<usize>,
    pub channel: usize,
    pub(super) drag: Option<usize>,
    #[cfg(test)]
    pub graph: Option<Rect>,
}
const MINT: Color32 = Color32::from_rgb(94, 211, 190);
impl Editor {
    pub(super) fn curve_panel(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding.x = 7.;
            ui.spacing_mut().item_spacing.x = 5.;
            let index = self.curve.channel;
            ui.add_sized(
                [110., 24.],
                Label::new(RichText::new(NAMES[index]).strong().color(MINT)).halign(Align::Min),
            );
            let mut t = self.p.curves[index].clone();
            let f = self.playhead;
            let prev = t.frames().rev().find(|&i| i < f && i >= self.p.first);
            let next = t.frames().find(|&i| i > f && i <= self.p.last);
            for (target, label) in [(prev, "前一键"), (next, "后一键")] {
                if ui
                    .add_enabled(target.is_some(), Button::new(label))
                    .clicked()
                {
                    self.playing = false;
                    self.seek(target.unwrap());
                }
            }
            let mut frame = self.playhead;
            if ui
                .add(
                    DragValue::new(&mut frame)
                        .range(self.p.first..=self.p.last)
                        .prefix("F "),
                )
                .changed()
            {
                self.playing = false;
                self.seek(frame);
            }
            let mut v = t.sample(frame as f32).round() as u16;
            let mut ease = t.ease(frame);
            let change = ui
                .add(DragValue::new(&mut v).range(0..=KEY_MAX).suffix(" %"))
                .on_hover_text("修改数值会在当前帧写入关键帧")
                .changed();
            if ui
                .add_enabled(!t.has(frame), Button::new("加关键帧"))
                .clicked()
                || change
            {
                t.set(frame, v, ease);
            }
            ui.add_enabled_ui(t.has(frame), |ui| {
                for (e, label) in [
                    (Ease::Smooth, "平滑"),
                    (Ease::Linear, "线性"),
                    (Ease::Hold, "保持"),
                ] {
                    ui.selectable_value(&mut ease, e, label)
                        .on_hover_text("从当前关键帧到下一键的过渡");
                }
                if t.has(frame) {
                    t.set(frame, v, ease);
                }
                if ui.button("删键").clicked() {
                    t.remove(frame);
                }
            });
            if ui.button("清空轨道").clicked() {
                t = Track::default();
            }
            if ui.button("还原预设").clicked() {
                t = Project::preset(self.p.preset).curves[index].clone();
            }
            if self.p.frames > 49 {
                let mut enabled = self.curve.focus.is_some();
                if ui
                    .toggle_value(&mut enabled, "局部放大")
                    .on_hover_text("以当前帧为中心查看 49 帧，再点返回全程")
                    .changed()
                {
                    self.curve.focus = enabled.then_some(self.playhead);
                }
            }
            if t != self.p.curves[index] {
                self.playing = false;
                self.p.curves[index] = t;
            }
        });
        let channel = self.curve.channel;
        let end = self.p.frames - 1;
        let span = if self.curve.focus.is_some() {
            48.min(end)
        } else {
            end
        };
        let mut start = self
            .curve
            .focus
            .unwrap_or(0)
            .saturating_sub(span / 2)
            .min(end - span);
        if self.playhead < start || self.playhead > start + span {
            self.curve.focus = Some(self.playhead);
            start = self.playhead.saturating_sub(span / 2).min(end - span);
        }
        let last = start + span;
        let t = self.p.curves[channel].clone();
        let h = if ui.ctx().content_rect().height() < 710. {
            98.
        } else {
            146.
        };
        let (area, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click_and_drag());
        let r = Rect::from_min_max(area.min + vec2(49., 10.), area.max - vec2(18., 20.));
        #[cfg(test)]
        {
            self.curve.graph = Some(r);
        }
        let wide = self.curve.wide
            || (self.curve.drag.is_some() && self.curve.dragging_wide)
            || t.frames().any(|i| t.percent(i) > 200);
        let top = if wide { KEY_MAX as f32 } else { 200. };
        self.curve.dragging_wide = wide;
        let point = |frame: f32, v: f32| {
            pos2(
                r.left() + r.width() * (frame - start as f32) / span as f32,
                r.bottom() - r.height() * v / top,
            )
        };
        let key = |i: usize| point(i as f32, t.percent(i) as f32);
        let hit = |p: Pos2| {
            t.frames()
                .filter(|&i| {
                    i >= start
                        && i <= last
                        && i >= self.p.first
                        && i <= self.p.last
                        && p.distance(key(i)) < 10.
                })
                .min_by_key(|&i| (p.distance(key(i)) * 100.) as u32)
        };
        let painter = ui.painter_at(area);
        painter.rect_filled(area, 5, BASE);
        for v in if wide {
            [0, 100, 400, 700, KEY_MAX]
        } else {
            [0, 50, 100, 150, 200]
        } {
            let y = point(0., v as f32).y;
            painter.hline(
                r.x_range(),
                y,
                Stroke::new(
                    1.,
                    if v == 100 {
                        Color32::from_gray(89)
                    } else {
                        CARD
                    },
                ),
            );
            if v % 100 == 0 {
                painter.text(
                    pos2(r.left() - 7., y),
                    Align2::RIGHT_CENTER,
                    format!("{v}%"),
                    FontId::monospace(11.),
                    MUTED,
                );
            }
        }
        let step = [
            1, 2, 5, 10, 15, 20, 25, 30, 50, 100, 200, 250, 500, 1000, 2000, 5000,
        ]
        .into_iter()
        .find(|&n| n as f32 * r.width() / span as f32 >= 54.)
        .unwrap_or(5000);
        for i in (start..last)
            .step_by(step)
            .filter(|&i| i == start || last - i > step / 2)
            .chain([last])
        {
            let x = point(i as f32, 0.).x;
            painter.vline(x, r.y_range(), Stroke::new(1., CARD));
            painter.text(
                pos2(x, r.bottom() + 9.),
                Align2::CENTER_CENTER,
                format!("{i:02}"),
                FontId::monospace(11.),
                MUTED,
            );
        }
        for i in 0..2 {
            if self.p.fx.enabled[i] && (start..=last).contains(&self.p.fx.delay[i]) {
                let x = point(self.p.fx.delay[i] as f32, 0.).x;
                painter.vline(
                    x,
                    r.y_range(),
                    Stroke::new(1., Color32::from_rgb(163, 129, 213)),
                );
                painter.text(
                    pos2(x + 4., r.top()),
                    Align2::LEFT_TOP,
                    ["二段", "三段"][i],
                    FontId::proportional(11.),
                    Color32::from_rgb(208, 178, 247),
                );
            }
        }
        let mut points = Vec::new();
        // Sample short segments densely. Long views only need one point per frame plus keys.
        let stride = if span > 2000 { 4 } else { 1 };
        for k in (start * 4..=last * 4).step_by(stride) {
            let f = k as f32 * 0.25;
            if k % 4 == 0 && k > 0 && t.has(k / 4) {
                points.push(point(f, t.sample(f - 0.002)));
            }
            points.push(point(f, t.sample(f)));
        }
        painter.add(Shape::line(points, Stroke::new(2., MINT)));
        let play = point(self.playhead as f32, t.sample(self.playhead as f32));
        painter.vline(play.x, r.y_range(), Stroke::new(1.5, HOT));
        painter.circle_filled(play, 3., HOT);
        for i in t
            .frames()
            .skip_while(|&i| i < start)
            .take_while(|&i| i <= last)
        {
            painter.circle_filled(key(i), 5.5, BASE);
            painter.circle_filled(key(i), 4.1, if self.playhead == i { HOT } else { MINT });
        }
        for (a, b) in [(start, self.p.first), (self.p.last, last)] {
            if a < b {
                painter.rect_filled(
                    Rect::from_two_pos(point(a as f32, 0.), point(b as f32, top)),
                    0,
                    Color32::from_black_alpha(149),
                );
            }
        }
        if let Some(pos) = response.hover_pos() {
            ui.ctx().set_cursor_icon(if hit(pos).is_some() {
                CursorIcon::Grab
            } else {
                CursorIcon::Crosshair
            });
        }
        if response.drag_started() {
            self.curve.drag = ui.input(|i| i.pointer.press_origin()).and_then(hit);
        }
        if let Some(pos) = response.interact_pointer_pos() {
            let f = (start + ((pos.x - r.left()) / r.width() * span as f32).round() as usize)
                .min(last)
                .clamp(self.p.first, self.p.last);
            let v = ((r.bottom() - pos.y) / r.height() * top)
                .clamp(0., top)
                .round() as u16;
            if response.double_clicked() {
                self.playing = false;
                self.seek(f);
                self.p.curves[channel].set(f, v, t.ease(f));
            } else if response.clicked() || response.secondary_clicked() {
                self.playing = false;
                let picked = hit(pos);
                self.seek(picked.unwrap_or(f));
                if response.secondary_clicked()
                    && let Some(i) = picked
                {
                    self.p.curves[channel].remove(i);
                }
            } else if response.dragged() || response.drag_stopped() {
                self.playing = false;
                if let Some(old) = self.curve.drag {
                    let low = t
                        .frames()
                        .rev()
                        .find(|&i| i < old)
                        .map_or(0, |i| i + 1)
                        .max(self.p.first);
                    let high = t
                        .frames()
                        .find(|&i| i > old)
                        .map_or(last, |i| i - 1)
                        .min(self.p.last);
                    if low <= high {
                        let dest = f.clamp(low, high);
                        self.p.curves[channel].remove(old);
                        self.p.curves[channel].set(dest, v, t.ease(old));
                        self.seek(dest);
                        self.curve.drag = Some(dest);
                    }
                } else {
                    self.seek(f);
                }
            }
        }
        if response.drag_stopped() {
            self.curve.drag = None;
        }
        let hint = if !self.playing && self.p.curves[channel].has(self.playhead) {
            "已选关键帧 · 右侧橙色参数滑块直接改这一键，收起曲线可调基础值"
        } else {
            match channel {
                13 | 21 => "100% 为原角度，每增减 100% 偏移 180°",
                23 => "每增减 100% 偏移 90°",
                24 => "每增减 100% 偏移 0.5",
                28..=31 | 55 | 70..=72 => "曲线调节所选颜色的亮度，100% 为右侧原色",
                19 => "100% 为原侧风，每增减 100% 偏移 1",
                SIM => "100% 为原始喷发量，仅在各段喷发期间生效",
                12 | 15 | 20 | 27 | 35 | 37 => "100% 为右侧基础值，过低的倍率会保留最小值",
                _ => "100% 为右侧基础值，200% 为两倍，1000% 为十倍",
            }
        };
        ui.horizontal(|ui| {
            ui.toggle_value(&mut self.curve.wide, "1000%")
                .on_hover_text("展开纵轴至 1000%，有关键帧超过 200% 时自动展开");
            ui.label(
                RichText::new("双击加键   ·   拖点改时间和数值   ·   右击删键   ·   拖空白定位")
                    .size(12.)
                    .color(MUTED),
            );
            ui.separator();
            ui.label(RichText::new(hint).size(12.).color(MINT));
            if crate::animation::simulation(channel) {
                ui.label(RichText::new("重新模拟").size(12.).color(HOT));
            }
        });
    }
}
