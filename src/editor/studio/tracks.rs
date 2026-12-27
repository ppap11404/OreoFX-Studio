// SPDX-License-Identifier: GPL-3.0-only
use super::*;
#[derive(Clone, Copy)]
enum Handle {
    Body,
    Left,
    Right,
    Key(usize),
    Rate(usize),
}
pub(super) struct Drag {
    original: Strip,
    at: usize,
    handle: Handle,
}
impl Drag {
    fn apply(&self, to: usize, len: usize) -> Strip {
        let mut s = self.original.clone();
        if s.locked || s.start >= len {
            return s;
        }
        let delta = to as isize - self.at as isize;
        let moved = |t: usize| t.saturating_add_signed(delta).min(len - 1);
        match self.handle {
            // An open-ended layer follows the project end. Its body must
            // still be draggable before the user has ever cut its tail.
            Handle::Body if s.end.is_none() => s.start = moved(s.start),
            Handle::Body => s.move_to(moved(s.start), len),
            Handle::Left => {
                let next = moved(s.start).min(s.last(len));
                let dt = next as isize - s.start as isize;
                // Preserve every local transform and speed key. Cropping
                // advances by the source time consumed at the old rate.
                // Extending uses the first speed before local time zero.
                let clock = if dt < 0 {
                    dt as f32 * s.rate.sample(0.) * 0.01
                } else if s.rate.keys().is_empty() {
                    dt as f32
                } else {
                    (0..dt as usize)
                        .map(|k| s.rate.sample(k as f32 + 0.5) * 0.01)
                        .sum::<f32>()
                };
                let offset = (clock * s.speed).round() as isize;
                s.trim = s.trim.saturating_add_signed(offset).min(MAX_FRAMES - 1);
                s.start = next;
            }
            Handle::Right => s.end = Some(moved(s.last(len)).max(s.start).min(len - 1)),
            Handle::Key(k) => {
                let next = moved(s.start + k).clamp(s.start, s.last(len)) - s.start;
                if !s.keys.contains_key(&next)
                    && let Some(pose) = s.keys.remove(&k)
                {
                    s.keys.insert(next, pose);
                }
            }
            Handle::Rate(k) => {
                let next = moved(s.start + k).clamp(s.start, s.last(len)) - s.start;
                if let Ok((track, _)) = s.rate.retime(&[k], next, 1., 0, len - s.start, false) {
                    s.rate = track;
                }
            }
        }
        s
    }
    fn apply_to(&self, to: usize, len: usize, particle: bool) -> Strip {
        let mut next = self.apply(to, len);
        // Automatic particle duration also sets the emission calendar, texture
        // phase and loop period. A cut must not regenerate the remaining frames.
        if particle && next.source_frames.is_none() && next.length(len) != self.original.length(len)
        {
            next.source_frames = Some(self.original.length(len).max(1));
        }
        next
    }
    fn key_scene(&self, next: &Strip) -> Option<usize> {
        let local = match self.handle {
            Handle::Key(old) => next
                .keys
                .keys()
                .copied()
                .find(|key| !self.original.keys.contains_key(key))
                .unwrap_or(old),
            Handle::Rate(old) => next
                .rate
                .frames()
                .find(|&key| !self.original.rate.has(key))
                .unwrap_or(old),
            _ => return None,
        };
        Some(next.start + local)
    }
}
impl Editor {
    pub(in crate::editor) fn timeline_modes(&mut self, ui: &mut Ui) {
        let id = self.studio.active;
        let allow = id == 0
            || self
                .p
                .stack
                .layer(id)
                .is_some_and(|l| matches!(l.content, Content::Effect(_)));
        if ui
            .selectable_label(self.studio.tracks, "轨道")
            .on_hover_text("图层剪辑与变换键  ·  T")
            .clicked()
        {
            self.studio.tracks = !self.studio.tracks;
            if self.studio.tracks {
                self.curve.open = false;
                self.studio.layers = true;
            }
        }
        if ui
            .add_enabled(
                allow,
                Button::selectable(
                    self.curve.open,
                    if ui.available_width() < 260. {
                        "曲线"
                    } else {
                        "参数曲线"
                    },
                ),
            )
            .on_hover_text("C  展开或收起曲线")
            .clicked()
        {
            self.curve.open = !self.curve.open;
            if self.curve.open {
                self.studio.tracks = false;
            }
        }
        if self.studio.tracks && ui.available_width() > 420. {
            ui.separator();
            ui.spacing_mut().button_padding = vec2(5., 2.);
            if ui.button("缩放时长…").clicked() {
                self.studio.change_length = Some(self.p.frames);
            }
            if ui.button("后期").clicked() {
                self.studio.post = true;
            }
            ui.separator();
            let scene = self.p.pose_head(self.studio.active, self.playhead);
            let st = &mut self.studio;
            for (s, k) in [("−", 0.5), ("+", 2.)] {
                if ui
                    .button(s)
                    .on_hover_text("以当前帧为中心缩放轨道视图")
                    .clicked()
                {
                    st.zoom = (st.zoom * k).clamp(1., (self.p.frames as f32 / 8.).max(1.));
                    let length = (self.p.frames as f32 / st.zoom).ceil() as usize;
                    st.scroll = scene.saturating_sub(length / 2).min(self.p.frames - length);
                }
            }
            if ui.small_button("全览").clicked() {
                st.zoom = 1.;
                st.scroll = 0;
            }
        }
    }
    pub(in crate::editor) fn track_panel(&mut self, ui: &mut Ui) {
        let len = self.p.frames;
        let global = self.p.source_head(self.playhead);
        let solver = if self.p.stack.injectors().next().is_some() {
            self.p.stack.base.source_time(global, len)
        } else {
            global
        };
        let shared = self.p.shared_source(self.studio.active);
        let scene = if shared { solver } else { global };
        self.studio.zoom = self.studio.zoom.clamp(1., (len as f32 / 8.).max(1.));
        let count = (len as f32 / self.studio.zoom.max(1.)).ceil().max(1.) as usize;
        self.studio.scroll = self.studio.scroll.min(len.saturating_sub(count));
        if count < len {
            ui.horizontal(|ui| {
                ui.label("起始帧");
                ui.spacing_mut().slider_width = (ui.available_width() - 150.).max(100.);
                ui.add(Slider::new(&mut self.studio.scroll, 0..=len - count));
                if ui.small_button("回到播放头").clicked() {
                    self.studio.scroll = scene.saturating_sub(count / 2).min(len - count);
                }
            });
        }
        let first = self.studio.scroll;
        let full = (ui.available_width() - 12.).max(100.);
        let name = (full * 0.3).clamp(84., 170.);
        let px = (full - name) / count as f32;
        let (scale, resp) = ui.allocate_exact_size(vec2(full, 22.), Sense::click_and_drag());
        let x0 = scale.left() + name;
        let xx = |i: usize| x0 + (i as f32 - first as f32) * px;
        let frame = |x: f32| ((first as f32 + (x - x0) / px).floor() as usize).min(len - 1);
        let painter = ui.painter_at(scale);
        painter.rect_filled(scale, 4, BASE);
        painter.text(
            scale.left_center() + vec2(7., 0.),
            Align2::LEFT_CENTER,
            format!(
                "图层   /   {} F{scene}",
                if shared { "流体" } else { "场景" }
            ),
            FontId::proportional(12.),
            MUTED,
        );
        let gap = [1, 2, 5, 10, 20, 50, 100, 200, 500, 1000, 2000, 5000]
            .into_iter()
            .find(|&g| g as f32 * px >= 45.)
            .unwrap_or(5000);
        for i in (first..first + count).filter(|i| i % gap == 0) {
            let x = xx(i);
            painter.vline(
                x,
                scale.bottom() - 6. ..=scale.bottom(),
                Stroke::new(1., MUTED),
            );
            painter.text(
                pos2(x + 3., scale.center().y),
                Align2::LEFT_CENTER,
                i.to_string(),
                FontId::monospace(11.),
                MUTED,
            );
        }
        if (resp.clicked() || resp.dragged())
            && let Some(pt) = resp.interact_pointer_pos()
            && pt.x >= x0
        {
            self.playing = false;
            if let Some(at) =
                self.p
                    .pose_output_head(self.studio.active, frame(pt.x), self.playhead)
            {
                self.seek(at);
            }
        }
        let mut select = None;
        let mut seek = None;
        let mut edit = false;
        let max_rows = if ui.ctx().content_rect().height() < 740. {
            3.
        } else {
            5.
        };
        let selection = self.layer_selection();
        let reveal = self.studio.follow_track != Some(selection);
        self.studio.follow_track = Some(selection);
        let mut start_drag = None;
        let mut dragging = None;
        let mut list = ScrollArea::vertical()
            .id_salt("track-layer-area")
            .min_scrolled_height(30.)
            .max_height(max_rows * 31.)
            .auto_shrink([false, true]);
        if reveal {
            let target = (selection.2 as f32 - (max_rows - 1.) * 0.5).max(0.);
            list = list.vertical_scroll_offset(target * 31.);
        }
        list.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.;
            for s in self.p.stack.iter().rev() {
                let selected = self.studio.active == s.id;
                let (r, resp) = ui.allocate_exact_size(vec2(full, 29.), Sense::click_and_drag());

                let brush = ui.painter_at(r);
                let band = Rect::from_min_max(pos2(x0, r.top()), r.max);
                brush.rect_filled(r, 3, if selected { CARD } else { BASE });
                let active = self.p.stack.active(s);
                let col = if selected {
                    HOT
                } else if active {
                    TEXT
                } else {
                    MUTED
                };
                let name_r = Rect::from_min_max(r.min, pos2(x0 - 4., r.bottom()));
                ui.painter_at(name_r).text(
                    r.left_center() + vec2(7., 0.),
                    Align2::LEFT_CENTER,
                    if s.locked {
                        format!("[锁] {}", s.name)
                    } else {
                        s.name.clone()
                    },
                    FontId::proportional(13.),
                    col,
                );
                let clock = ui.painter_at(band);
                let body = Rect::from_min_max(
                    pos2(xx(s.start), r.top() + 1.),
                    pos2(xx(s.last(len) + 1), r.bottom() - 1.),
                );
                let shade = if !active {
                    Color32::from_rgb(50, 53, 61)
                } else if selected {
                    Color32::from_rgb(113, 67, 48)
                } else {
                    Color32::from_rgb(38, 82, 88)
                };
                if s.start < len {
                    clock.rect_filled(body, 3, shade);
                    if selected {
                        clock.rect_stroke(body, 3, Stroke::new(1., HOT), StrokeKind::Inside);
                    }
                    if !s.locked {
                        for x in [body.left() + 2., body.right() - 2.] {
                            clock.vline(x, r.top() + 6. ..=r.bottom() - 6., Stroke::new(2., col));
                        }
                    }
                    if body.width() > 130. {
                        let text = format!(
                            "{} – {}   {}{:.2}×",
                            s.start,
                            s.last(len),
                            if s.reverse { "−" } else { "" },
                            s.speed
                        );
                        clock.text(
                            body.left_center() + vec2(10., -1.),
                            Align2::LEFT_CENTER,
                            text,
                            FontId::monospace(10.),
                            Color32::from_white_alpha(170),
                        );
                    }
                    let top = r.center().y - 5.;
                    let bottom = top + 11.;
                    for (&k, _) in s.keys.range(..s.length(len)) {
                        let c = pos2(xx(s.start + k) + px / 2., top);
                        clock.add(Shape::convex_polygon(
                            [vec2(0., -4.), vec2(4., 0.), vec2(0., 4.), vec2(-4., 0.)]
                                .map(|delta| c + delta)
                                .to_vec(),
                            HOT,
                            Stroke::NONE,
                        ));
                    }
                    for k in s.rate.frames().take_while(|&k| k < s.length(len)) {
                        clock.circle_filled(
                            pos2(xx(s.start + k) + px / 2., bottom),
                            3.4,
                            Color32::from_rgb(82, 218, 205),
                        );
                    }
                }
                let jet = self.p.shared_source(s.id);
                let row_time = if jet { solver } else { global };
                clock.vline(
                    xx(row_time) + px / 2.,
                    r.y_range(),
                    Stroke::new(1.5, if jet { HOT } else { TEXT }),
                );
                let pick = |pt: Pos2| {
                    if pt.x < x0 || !body.contains(pt) || s.start >= len {
                        return None;
                    }
                    let distance = |k: &usize| (xx(s.start + *k) + px / 2. - pt.x).abs();
                    let closest = |k: &usize| (distance(k) * 1000.) as u32;
                    let inside = |k: &usize| *k < s.length(len) && distance(k) < 5.;
                    if pt.y < r.center().y
                        && let Some(k) = s.keys.keys().copied().filter(inside).min_by_key(closest)
                    {
                        return Some(Handle::Key(k));
                    }
                    if pt.y >= r.center().y
                        && let Some(k) = s.rate.frames().filter(inside).min_by_key(closest)
                    {
                        return Some(Handle::Rate(k));
                    }
                    let grip = 6f32.min(body.width() / 3.);
                    Some(if pt.x < body.left() + grip {
                        Handle::Left
                    } else if pt.x >= body.right() - grip {
                        Handle::Right
                    } else {
                        Handle::Body
                    })
                };
                if resp.hovered()
                    && !s.locked
                    && let Some(pt) = resp.hover_pos()
                    && let Some(handle) = pick(pt)
                {
                    ui.ctx().set_cursor_icon(match handle {
                        Handle::Left | Handle::Right => CursorIcon::ResizeHorizontal,
                        _ => CursorIcon::Grab,
                    });
                }
                if resp.clicked()
                    && let Some(pt) = resp.interact_pointer_pos()
                {
                    select = Some(s.id);
                    if pt.x >= x0 {
                        seek = Some(match pick(pt) {
                            Some(Handle::Key(k) | Handle::Rate(k)) => s.start + k,
                            _ => frame(pt.x),
                        });
                        if matches!(pick(pt), Some(Handle::Key(_))) {
                            self.studio.view = 1;
                            edit = true;
                        }
                        if matches!(pick(pt), Some(Handle::Rate(_))) {
                            self.studio.view = 2;
                            edit = true;
                        }
                    }
                }
                if resp.drag_started()
                    && let Some(pt) = ui.input(|s| s.pointer.press_origin())
                {
                    select = Some(s.id);
                    if !s.locked
                        && let Some(handle) = pick(pt)
                    {
                        start_drag = Some(Drag {
                            original: s.clone(),
                            at: frame(pt.x),
                            handle,
                        });
                    }
                }
                if (resp.dragged() || resp.drag_stopped())
                    && let Some(pt) = resp.interact_pointer_pos()
                {
                    dragging = Some(frame(pt.x));
                }
            }
        });
        if let Some(id) = select {
            let view = self.studio.view;
            self.focus_layer(id);
            self.studio.layers = true;
            if edit {
                self.studio.view = view;
            }
        }
        if let Some(d) = start_drag {
            self.playing = false;
            self.studio.drag = Some(d);
        }
        if let Some(t) = dragging {
            if let Some(d) = &self.studio.drag {
                let particle = self
                    .p
                    .stack
                    .layer(d.original.id)
                    .is_some_and(|l| matches!(l.content, Content::Particles(_)));
                if let Some(strip) = self.p.stack.get_mut(d.original.id)
                    && !strip.locked
                    && self.studio.active == strip.id
                {
                    let next = d.apply_to(t, len, particle);
                    if let Some(at) = d.key_scene(&next) {
                        seek = Some(at);
                        if at != t && d.at != t {
                            self.status = "拖动已限制到片段内且未被占用的位置".into()
                        }
                    }
                    *strip = next;
                }
            } else {
                seek = Some(t);
            }
        }
        if !ui.input(|s| s.pointer.primary_down()) {
            self.studio.drag = None;
        }
        if let Some(t) = seek {
            self.playing = false;
            if let Some(at) = self
                .p
                .pose_output_head(self.studio.active, t, self.playhead)
            {
                self.seek(at);
            } else {
                self.status = "主流体不在播放区间内，请调整主效果的剪辑时间。".into();
            }
        }
        note(
            ui,
            "拖动色块平移，边缘裁切。橙色为变换键，青色为变速键。裁切时保留局部键。",
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn particle_cut_keeps_motion_and_texture_clock() {
        let original = Strip::default();
        for reverse in [true, false] {
            let d = Drag {
                original: Strip {
                    reverse,
                    ..original.clone()
                },
                at: 0,
                handle: Handle::Left,
            };
            let cut = d.apply_to(12, 72, true);
            assert_eq!(cut.source_frames, Some(72));
            assert_eq!(d.apply_to(12, 72, false).source_frames, None);
            for frame in 12..72 {
                assert_eq!(
                    cut.source_time(frame, cut.source_frames.unwrap()),
                    d.original.source_time(frame, 72)
                );
            }
            let end = Drag {
                original: cut,
                at: 71,
                handle: Handle::Right,
            }
            .apply_to(33, 72, true);
            assert_eq!(end.source_frames, Some(72));
            assert_eq!(end.end, Some(33));
        }
    }
    #[test]
    fn drag_clip_at_bounds() {
        let s = Strip {
            start: 3,
            end: Some(8),
            ..Default::default()
        };
        let apply = |h, to| {
            Drag {
                original: s.clone(),
                at: 4,
                handle: h,
            }
            .apply(to, 20)
        };
        let moved = apply(Handle::Body, 19);
        assert_eq!((moved.start, moved.end), (14, Some(19)));
        let cut = apply(Handle::Left, 6);
        assert_eq!((cut.start, cut.trim), (5, 2));
        assert_eq!(apply(Handle::Right, 2).end, Some(6));
    }
}

#[cfg(test)]
mod clock_tests {
    use super::*;
    use crate::layers::Pose;

    #[test]
    fn body_delays_open_ended_strips_and_keeps_their_link_to_project_end() {
        let d = Drag {
            original: Strip::default(),
            at: 7,
            handle: Handle::Body,
        };
        let moved = d.apply(17, 30);
        assert_eq!((moved.start, moved.end, moved.trim), (10, None, 0));
        assert_eq!(moved.last(60), 59);
    }

    #[test]
    fn trim_uses_integrated_speed_and_preserves_all_local_keys() {
        let mut s = Strip {
            start: 5,
            trim: 2,
            speed: 1.5,
            ..Default::default()
        };
        s.rate.set(0, 50, Ease::Linear);
        s.rate.set(8, 250, Ease::Smooth);
        s.keys.insert(2, Pose::default());
        let d = Drag {
            original: s.clone(),
            at: 5,
            handle: Handle::Left,
        };
        let cut = d.apply(13, 32);
        assert_eq!(cut.start, 13);
        assert_eq!(cut.trim, s.source_time(13, 64));
        assert_eq!(cut.trim, 20);
        assert_eq!(cut.keys, s.keys);
        assert_eq!(cut.rate, s.rate);
        let extended = d.apply(3, 32);
        assert_eq!(extended.trim, 0);
    }

    #[test]
    fn locked_or_out_of_range_strips_cannot_be_dragged() {
        let mut s = Strip {
            start: 12,
            end: Some(23),
            locked: true,
            ..Default::default()
        };
        s.keys.insert(1, Pose::default());
        s.rate.set(1, 140, Ease::Hold);
        for handle in [
            Handle::Body,
            Handle::Left,
            Handle::Right,
            Handle::Key(1),
            Handle::Rate(1),
        ] {
            let d = Drag {
                original: s.clone(),
                at: 13,
                handle,
            };
            assert_eq!(d.apply(16, 30), s);
            let mut out = d;
            out.original.locked = false;
            assert_eq!(out.apply(3, 8), out.original);
        }
    }

    #[test]
    fn key_collisions_leave_the_cursor_at_the_original_key() {
        let mut s = Strip {
            start: 3,
            end: Some(19),
            ..Default::default()
        };
        s.keys.insert(2, Pose::default());
        s.keys.insert(6, Pose::default());
        let d = Drag {
            original: s.clone(),
            at: 5,
            handle: Handle::Key(2),
        };
        let collision = d.apply(9, 20);
        assert_eq!(collision, s);
        assert_eq!(d.key_scene(&collision), Some(5));
        let moved = d.apply(12, 20);
        assert_eq!(d.key_scene(&moved), Some(12));
        assert!(moved.keys.contains_key(&9));
    }
}
