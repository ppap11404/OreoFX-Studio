use super::*;
use crate::animation::{Ease, NAMES, SIM, Track};

#[derive(Default)]
pub(super) struct CurveEditor {
    pub open: bool,
    pub channel: usize,
    pub(super) drag: Option<usize>,
    #[cfg(test)]
    pub graph: Option<Rect>,
}
const MINT: Color32 = Color32::from_rgb(94, 211, 190);
impl Editor {
    pub(super) fn curve_panel(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ComboBox::from_id_salt("channel")
                .width(133.)
                .height(370.)
                .selected_text(NAMES[self.curve.channel])
                .show_ui(ui, |ui| {
                    for (i, name) in NAMES.iter().enumerate() {
                        if i == SIM {
                            ui.separator();
                        }
                        let mark = if self.p.curves[i].frames().next().is_some() {
                            "◆ "
                        } else {
                            "     "
                        };
                        ui.selectable_value(&mut self.curve.channel, i, format!("{mark}{name}"));
                    }
                });
            let index = self.curve.channel;
            let mut t = self.p.curves[index];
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
                .add(DragValue::new(&mut v).range(0..=200).suffix(" %"))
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
                ComboBox::from_id_salt("ease")
                    .width(72.)
                    .selected_text(["平滑", "线性", "保持"][ease as usize])
                    .show_ui(ui, |ui| {
                        for (e, label) in [
                            (Ease::Smooth, "平滑"),
                            (Ease::Linear, "线性"),
                            (Ease::Hold, "保持"),
                        ] {
                            ui.selectable_value(&mut ease, e, label);
                        }
                    })
                    .response
                    .on_hover_text("从当前关键帧到下一键的过渡");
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
                t = Project::preset(self.p.preset).curves[index];
            }
            if t != self.p.curves[index] {
                self.playing = false;
                self.p.curves[index] = t;
            }
        });
        let channel = self.curve.channel;
        let t = self.p.curves[channel];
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
        let point = |frame: f32, v: f32| {
            pos2(
                r.left() + r.width() * frame / 59.,
                r.bottom() - r.height() * v / 200.,
            )
        };
        let key = |i: usize| point(i as f32, t.percent(i) as f32);
        let hit = |p: Pos2| {
            t.frames()
                .filter(|&i| i >= self.p.first && i <= self.p.last && p.distance(key(i)) < 10.)
                .min_by_key(|&i| (p.distance(key(i)) * 100.) as u32)
        };
        let painter = ui.painter_at(area);
        painter.rect_filled(area, 5, BASE);
        for v in [0, 50, 100, 150, 200] {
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
        for i in (0..59).step_by(5).chain([59]) {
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
            if self.p.fx.enabled[i] {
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
        for k in 0..=236 {
            let f = k as f32 * 0.25;
            if k % 4 == 0 && k > 0 && t.has(k / 4) {
                points.push(point(f, t.sample(f - 0.001)));
            }
            points.push(point(f, t.sample(f)));
        }
        painter.add(Shape::line(points, Stroke::new(2., MINT)));
        let play = point(self.playhead as f32, t.sample(self.playhead as f32));
        painter.vline(play.x, r.y_range(), Stroke::new(1.5, HOT));
        painter.circle_filled(play, 3., HOT);
        for i in t.frames() {
            painter.circle_filled(key(i), 5.5, BASE);
            painter.circle_filled(key(i), 4.1, if self.playhead == i { HOT } else { MINT });
        }
        for (a, b) in [(0, self.p.first), (self.p.last, 59)] {
            if a < b {
                painter.rect_filled(
                    Rect::from_two_pos(point(a as f32, 0.), point(b as f32, 200.)),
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
            let f = (((pos.x - r.left()) / r.width() * 59.).round() as usize)
                .clamp(self.p.first, self.p.last);
            let v = ((r.bottom() - pos.y) / r.height() * 200.)
                .clamp(0., 200.)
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
                        .map_or(59, |i| i - 1)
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
        let hint = match channel {
            13 => "0% 至 200% 对应水平角偏移 −180° 至 +180°",
            19 => "0% 至 200% 对应侧风偏移 −1 至 +1",
            SIM => "100% 为原始喷发量，仅在各段喷发期间生效",
            12 | 15 | 17 | 18 => "100% 为右侧基础值，极端数值会限制在可用范围内",
            _ => "100% 为右侧基础值，0% 为零，200% 为两倍",
        };
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("双击加键   ·   拖点改时间和数值   ·   右击删键   ·   拖空白定位")
                    .size(12.)
                    .color(MUTED),
            );
            ui.separator();
            ui.label(RichText::new(hint).size(12.).color(MINT));
            if channel >= SIM {
                ui.label(RichText::new("重新模拟").size(12.).color(HOT));
            }
        });
    }
}
