// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::animation::{DEFAULT_BEZIER, Ease, KEY_MAX, Key as CurveKey, NAMES, SIM, Track};
use crate::timing::CurveFrames;

const MINT: Color32 = Color32::from_rgb(94, 211, 190);
const KEY_CLIPBOARD: &str = "Oreo FX Studio / Keyframes\n";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CurveCursor {
    source: usize,
    output: usize,
}

fn check_frames(reachable: &CurveFrames, frames: &[usize]) -> Result<(), String> {
    if let Some(f) = frames.iter().find(|&&f| !reachable.contains(f)) {
        return Err(format!("F{f} 不在当前播放区间可达的源帧中，已保留原轨道"));
    }
    Ok(())
}

/// Keep skipped and trimmed keys, including any keys past a shortened source.
fn replace_visible(t: &Track, replacement: &Track, reachable: &CurveFrames) -> Track {
    let keys = t
        .keys()
        .iter()
        .filter(|k| !reachable.contains(k.frame))
        .chain(
            replacement
                .keys()
                .iter()
                .filter(|k| reachable.contains(k.frame)),
        )
        .cloned()
        .collect::<Vec<_>>();
    // Both tracks are validated and the two sets of frames are disjoint.
    Track::try_from(keys).expect("valid disjoint curve keys")
}

struct SelectionDrag {
    start: Pos2,
    prior: Vec<usize>,
}

struct MoveDrag {
    start: Pos2,
    original: Track,
    previous_selection: Vec<usize>,
    cursor: CurveCursor,
    frames: Vec<usize>,
    pivot: usize,
    copy: bool,
}
impl MoveDrag {
    fn moved(
        &self,
        reachable: &CurveFrames,
        dx: i32,
        dy: i32,
        top: u16,
    ) -> Result<(Track, Vec<usize>, usize), String> {
        let first = self.frames[0];
        let last = *self.frames.last().unwrap();
        check_frames(reachable, &self.frames)?;
        let mut low = reachable.first;
        let mut high = reachable.last;
        if self.frames.len() == 1 && !self.copy {
            if let Some(prev) = self.original.frames().rev().find(|&f| f < first) {
                low = low.max(prev + 1)
            }
            if let Some(next) = self.original.frames().find(|&f| f > last) {
                high = high.min(next - 1)
            }
        }
        if low > first || high < last {
            return Err("所选关键帧超出播放区间".into());
        }
        let x = dx.clamp(low as i32 - first as i32, high as i32 - last as i32);
        let (min, max) = self
            .frames
            .iter()
            .map(|&f| self.original.percent(f))
            .fold((top, 0), |(lo, hi), v| (lo.min(v), hi.max(v)));
        let y = dy.clamp(-i32::from(min), i32::from(top) - i32::from(max));
        let target = (first as i32 + x) as usize;
        let (t, frames) =
            self.original
                .retime(&self.frames, target, 1., y, reachable.last + 1, self.copy)?;
        check_frames(reachable, &frames)?;
        Ok((t, frames, (self.pivot as i32 + x) as usize))
    }
}

#[derive(Clone)]
struct Transform {
    frames: Vec<usize>,
    target: usize,
    factor: f32,
    delta: i32,
    copy: bool,
}
impl Transform {
    fn new(frames: Vec<usize>) -> Self {
        Self {
            target: frames[0],
            frames,
            factor: 100.,
            delta: 0,
            copy: false,
        }
    }
    fn apply(&self, t: &Track, reachable: &CurveFrames) -> Result<(Track, Vec<usize>), String> {
        check_frames(reachable, &self.frames)?;
        if self.target < reachable.first {
            return Err("起点早于播放区间".into());
        }
        let (updated, frames) = t.retime(
            &self.frames,
            self.target,
            self.factor * 0.01,
            self.delta,
            reachable.last + 1,
            self.copy,
        )?;
        check_frames(reachable, &frames)?;
        Ok((updated, frames))
    }
}

#[derive(Default)]
pub(super) struct CurveEditor {
    pub open: bool,
    pub(super) wide: bool,
    pub(super) dragging_wide: bool,
    pub focus: Option<usize>,
    pub channel: usize,
    pub(super) drag: Option<usize>,
    source_channel: usize,
    previous_frame: Option<usize>,
    selected: Vec<usize>,
    clipboard: Vec<CurveKey>,
    marquee: Option<SelectionDrag>,
    moving: Option<MoveDrag>,
    transform: Option<Transform>,
    handles: bool,
    handle_drag: Option<usize>,
    editor_drag: Option<usize>,
    full_handles: bool,
    feedback: Option<(String, Instant)>,
    #[cfg(test)]
    pub graph: Option<Rect>,
}

impl Editor {
    pub(super) fn curve_panel(
        &mut self,
        ui: &mut Ui,
        reachable: &CurveFrames,
        output: usize,
    ) -> usize {
        let cursor = CurveCursor {
            source: self.playhead,
            output,
        };
        if let Some(next) = self
            .curve
            .edit(ui, &mut self.p, reachable, cursor, self.playing)
        {
            self.playing = false;
            // Only with_local_time can resolve the actual output to seek.
            self.playhead = next.source;
            return next.output;
        }
        output
    }
}

#[derive(Clone, Copy)]
enum Command {
    SelectAll,
    Copy,
    Paste(bool),
    Delete,
    Clear,
}

impl CurveEditor {
    pub(super) fn new(open: bool, channel: usize) -> Self {
        Self {
            open,
            channel,
            source_channel: channel,
            ..Self::default()
        }
    }

    pub(super) fn reset_selection(&mut self) {
        self.selected.clear();
        self.previous_frame = None;
        self.drag = None;
        self.marquee = None;
        self.moving = None;
        self.transform = None;
        self.handles = false;
        self.handle_drag = None;
        self.editor_drag = None;
        self.feedback = None;
    }

    fn targets(&self, t: &Track, f: usize) -> Vec<usize> {
        if !self.selected.is_empty() {
            return self.selected.clone();
        }
        if t.has(f) { vec![f] } else { vec![] }
    }
    fn alert(&mut self, s: impl Into<String>) {
        self.feedback = Some((s.into(), Instant::now()))
    }
    fn set_selection(&mut self, frames: Vec<usize>) {
        if self.selected != frames {
            self.transform = None
        }
        self.selected = frames;
    }
    fn shortcuts(&mut self, ui: &Ui) -> Option<Command> {
        if !ui.is_enabled()
            || ui.ctx().egui_wants_keyboard_input()
            || self.drag.is_some()
            || self.marquee.is_some()
        {
            return None;
        }
        ui.input(|i| {
            let command = i.modifiers.command || i.modifiers.ctrl;
            if command && i.key_pressed(Key::A) {
                return Some(Command::SelectAll);
            }
            if command && i.key_pressed(Key::C) || i.events.iter().any(|e| matches!(e, Event::Copy))
            {
                return Some(Command::Copy);
            }
            if i.key_pressed(Key::Delete) {
                return Some(Command::Delete);
            }
            if i.key_pressed(Key::Escape) {
                return Some(Command::Clear);
            }
            let content = i.events.iter().find_map(|e| {
                if let Event::Paste(s) = e {
                    Some(s)
                } else {
                    None
                }
            });
            if let Some(text) = content {
                let (header, encoded) = text.split_once('\n')?;
                if header.trim_end() != KEY_CLIPBOARD.trim_end() {
                    return None;
                }
                if encoded.len() > 4 << 20 {
                    return None;
                }
                let t: Track = serde_json::from_str(encoded).ok()?;
                if t.keys().is_empty() {
                    return None;
                }
                self.clipboard = t.keys().to_vec();
            }
            if content.is_some() || command && i.key_pressed(Key::V) {
                return Some(Command::Paste(i.modifiers.shift));
            }
            None
        })
    }
    fn command(
        &mut self,
        cmd: Command,
        ctx: &Context,
        reachable: &CurveFrames,
        t: &mut Track,
        frame: usize,
    ) {
        let targets = self.targets(t, frame);
        match cmd {
            Command::SelectAll => {
                self.set_selection(t.frames().filter(|&f| reachable.contains(f)).collect());
            }
            Command::Clear => self.reset_selection(),
            Command::Copy => {
                let keys = t
                    .keys()
                    .iter()
                    .filter(|k| targets.binary_search(&k.frame).is_ok())
                    .cloned()
                    .collect::<Vec<_>>();
                if keys.is_empty() {
                    self.alert("请先选择关键帧");
                    return;
                }
                if let Ok(json) = serde_json::to_string(&keys) {
                    ctx.copy_text(format!("{KEY_CLIPBOARD}{json}"));
                }
                self.clipboard = keys;
                self.alert(format!(
                    "已复制 {} 个关键帧，移动播放头后粘贴",
                    self.clipboard.len()
                ));
            }
            Command::Paste(replace) => {
                // Shift-paste may replace keys. Validate the entire destination
                // before publishing any change, including skipped middle keys.
                let mut pasted = t.clone();
                match pasted
                    .paste(&self.clipboard, frame, 1., 0, reachable.last + 1, replace)
                    .and_then(|frames| {
                        check_frames(reachable, &frames)?;
                        Ok(frames)
                    }) {
                    Ok(frames) => {
                        *t = pasted;
                        self.set_selection(frames);
                        self.alert(format!("已粘贴 {} 个关键帧", self.selected.len()));
                    }
                    Err(e) if e.contains("重叠") => self.alert("目标有键。按住 Shift 粘贴可覆盖"),
                    Err(e) => self.alert(e),
                }
            }
            Command::Delete => {
                for &f in targets.iter().rev() {
                    if reachable.contains(f) {
                        t.remove(f)
                    }
                }
                self.reset_selection()
            }
        }
    }

    fn edit(
        &mut self,
        ui: &mut Ui,
        p: &mut Project,
        reachable: &CurveFrames,
        initial: CurveCursor,
        playing: bool,
    ) -> Option<CurveCursor> {
        let channel = self.channel;
        let mut t = p.curves[channel].clone();
        let mut frame = reachable.nearest(initial.source);
        let mut output = initial.output;
        let mut seek = false;
        if self.source_channel != channel {
            self.reset_selection();
            self.source_channel = channel;
        }
        self.selected.retain(|&f| reachable.contains(f) && t.has(f));
        if self.selected.len() == 1
            && self.selected[0] != frame
            && self.previous_frame != Some(frame)
            && self.moving.is_none()
            && self.marquee.is_none()
        {
            self.selected.clear()
        }
        if let Some(cmd) = self.shortcuts(ui) {
            self.command(cmd, ui.ctx(), reachable, &mut t, frame)
        }
        ui.horizontal(|ui| {
            let narrow = ui.available_width() < 990.;
            ui.spacing_mut().button_padding.x = if narrow { 4. } else { 7. };
            ui.spacing_mut().item_spacing.x = if narrow { 3. } else { 5. };
            ui.add_sized(
                [if narrow { 82. } else { 110. }, 24.],
                Label::new(RichText::new(NAMES[channel]).strong().color(MINT))
                    .truncate()
                    .halign(Align::Min),
            )
            .on_hover_text(NAMES[channel]);
            let prev = t
                .frames()
                .rev()
                .find(|&i| i < frame && reachable.contains(i));
            let next = t.frames().find(|&i| i > frame && reachable.contains(i));
            for (target, label) in [(prev, "前一键"), (next, "后一键")] {
                if ui
                    .add_enabled(target.is_some(), Button::new(label))
                    .clicked()
                {
                    frame = target.unwrap();
                    seek = true;
                    self.set_selection(vec![frame]);
                }
            }
            if ui
                .add(
                    DragValue::new(&mut frame)
                        .range(reachable.first..=reachable.last)
                        .prefix("F "),
                )
                .changed()
            {
                frame = reachable.nearest(frame);
                seek = true;
                self.set_selection(vec![]);
            }
            let mut value = t.sample(frame as f32).round() as u16;
            let changed = ui
                .add(DragValue::new(&mut value).range(0..=KEY_MAX).suffix(" %"))
                .on_hover_text("修改当前帧的数值。未设键时自动插入。")
                .changed();
            if ui
                .add_enabled(!t.has(frame), Button::new("加关键帧"))
                .clicked()
                || changed
            {
                t.set(frame, value, t.ease(frame));
                self.set_selection(vec![frame]);
            }
            let targets = self.targets(&t, frame);
            ui.add_enabled_ui(!targets.is_empty(), |ui| {
                for (ease, label) in [
                    (Ease::Smooth, "平滑"),
                    (Ease::Linear, "线性"),
                    (Ease::Hold, "保持"),
                    (Ease::Bezier, "贝塞尔"),
                ] {
                    let all = targets.iter().all(|&f| t.ease(f) == ease);
                    if ui
                        .selectable_label(all, label)
                        .on_hover_text("设置所选各键到下一键的过渡方式")
                        .clicked()
                    {
                        for &f in &targets {
                            t.set(f, t.percent(f), ease)
                        }
                        self.handles = ease == Ease::Bezier;
                    }
                }
            });
            let all =
                reachable.is_full() && t.frames().next_back().is_none_or(|f| f <= reachable.last);
            if ui
                .button(if all {
                    "清空轨道"
                } else {
                    "清空可见键"
                })
                .on_hover_text("清空播放区间内可达的键，保留灰色键和被裁掉的源帧键")
                .clicked()
            {
                t = replace_visible(&t, &Track::default(), reachable);
                self.reset_selection()
            }
            if ui
                .button(if all {
                    "还原预设"
                } else {
                    "还原可见键"
                })
                .on_hover_text("仅对播放区间内可达的源帧还原预设键")
                .clicked()
            {
                t = replace_visible(&t, &Project::preset(p.preset).curves[channel], reachable);
                self.reset_selection();
            }
        });
        let mut cursor = CurveCursor {
            source: frame,
            output,
        };
        if self.graph_ui(ui, p, reachable, &mut t, &mut cursor) {
            frame = cursor.source;
            output = cursor.output;
            seek = true
        }
        let targets = self.targets(&t, frame);
        let mut action = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding.x = 5.;
            ui.spacing_mut().item_spacing.x = 4.;
            ui.toggle_value(&mut self.wide, "1000%")
                .on_hover_text("展开纵轴至 1000%。有关键帧超过 200% 时自动展开。");
            if p.frames > 49 {
                let mut enabled = self.focus.is_some();
                if ui
                    .toggle_value(&mut enabled, "局部放大")
                    .on_hover_text("以当前帧为中心查看 49 帧，再点返回全程")
                    .changed()
                {
                    self.focus = enabled.then_some(frame);
                }
            }
            ui.separator();
            ui.colored_label(MINT, format!("已选 {}", targets.len()));
            if ui
                .small_button("全选")
                .on_hover_text("Ctrl+A 选中本轨在播放区间内可达的全部键。灰色键会保留。")
                .clicked()
            {
                action = Some(Command::SelectAll)
            }
            let any = !targets.is_empty();
            if ui
                .add_enabled(any, Button::new("复制"))
                .on_hover_text("Ctrl+C 复制所选关键帧及其过渡和手柄")
                .clicked()
            {
                action = Some(Command::Copy)
            }
            if ui
                .add_enabled(!self.clipboard.is_empty(), Button::new("粘贴"))
                .on_hover_text("Ctrl+V 以播放头为起点粘贴。按住 Shift 可覆盖已有键。")
                .clicked()
            {
                action = Some(Command::Paste(ui.input(|i| i.modifiers.shift)))
            }
            if ui
                .add_enabled(any, Button::new("删键"))
                .on_hover_text("Delete 删除选中的键")
                .clicked()
            {
                action = Some(Command::Delete)
            }
            if ui
                .add_enabled(any, Button::new("移动与缩放…"))
                .on_hover_text("平移、缩放所选时间段，调整数值或复制一组关键帧。")
                .clicked()
            {
                self.transform = Some(Transform::new(targets.clone()));
                self.handles = false;
            }
            if ui
                .add_enabled(any, Button::new("手柄…"))
                .on_hover_text("编辑贝塞尔曲线手柄")
                .clicked()
            {
                self.handles = true;
                self.transform = None;
            }
            ui.separator();
            if crate::animation::simulation(channel) {
                ui.label(RichText::new("重新模拟").size(12.).color(HOT));
            }
            let hint = if !playing && t.has(frame) {
                "右侧橙色滑块修改当前键，收起曲线后调整基础值"
            } else {
                match channel {
                    13 | 21 => "每增减 100% 偏移 180°",
                    23 => "每增减 100% 偏移 90°",
                    24 | 73 => "每增减 100% 偏移 0.5",
                    28..=31 | 55 | 70..=72 => "曲线调节颜色亮度，100% 为右侧原色",
                    19 => "100% 为原侧风，每增减 100% 偏移 1",
                    SIM => "100% 为原始喷发量，仅在各段喷发期间生效",
                    12 | 15 | 20 | 27 | 35 | 37 => "100% 为右侧基础值，过低的倍率会保留最小值",
                    _ => "100% 为右侧基础值，200% 为两倍，1000% 为十倍",
                }
            };
            let text = if let Some((message, at)) = &self.feedback
                && at.elapsed() < Duration::from_secs(3)
            {
                ui.ctx()
                    .request_repaint_after(Duration::from_secs(3).saturating_sub(at.elapsed()));
                RichText::new(message).color(HOT)
            } else {
                RichText::new("Shift 拖框多选   ·   双击加键   ·   右击删键   ·   Alt 拖动复制")
                    .color(MUTED)
            };
            ui.add(Label::new(text.size(12.)).truncate())
                .on_hover_text(format!(
                    "{hint}\n拖空白定位，Shift 单击加减选，Esc 取消选择。"
                ));
        });
        if let Some(cmd) = action {
            self.command(cmd, ui.ctx(), reachable, &mut t, frame)
        }
        if ui.is_enabled() {
            if let Some(f) = self.transform_window(ui.ctx(), reachable, &mut t, frame) {
                frame = f;
                seek = true
            }
            self.handle_window(ui.ctx(), &mut t, frame);
        }
        if ui.is_enabled() && t != p.curves[channel] {
            p.curves[channel] = t;
            seek = true;
        }
        self.previous_frame = Some(frame);
        (seek && ui.is_enabled()).then_some(CurveCursor {
            source: frame,
            output,
        })
    }

    fn graph_ui(
        &mut self,
        ui: &mut Ui,
        p: &Project,
        reachable: &CurveFrames,
        t: &mut Track,
        cursor: &mut CurveCursor,
    ) -> bool {
        let head = &mut cursor.source;
        let mut seek = false;
        let end = p.frames - 1;
        let span = if self.focus.is_some() {
            48.min(end)
        } else {
            end
        };
        let mut start = self
            .focus
            .unwrap_or(0)
            .saturating_sub(span / 2)
            .min(end - span);
        if *head < start || *head > start + span {
            self.focus = Some(*head);
            start = head.saturating_sub(span / 2).min(end - span);
        }
        let last = start + span;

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
            self.graph = Some(r);
        }
        let wide = self.wide
            || (self.drag.is_some() && self.dragging_wide)
            || t.frames().any(|i| t.percent(i) > 200);
        let top = if wide { KEY_MAX as f32 } else { 200. };
        self.dragging_wide = wide;
        let point = |frame: f32, v: f32| {
            pos2(
                r.left() + r.width() * (frame - start as f32) / span as f32,
                r.bottom() - r.height() * v / top,
            )
        };
        let key = |i: usize| point(i as f32, t.percent(i) as f32);
        let hit = |pos: Pos2| {
            t.frames()
                .filter(|&i| i >= start && i <= last && pos.distance(key(i)) < 10.)
                .min_by_key(|&i| (pos.distance(key(i)) * 100.) as u32)
                .filter(|&i| reachable.contains(i))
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
            if p.fx.enabled[i] && (start..=last).contains(&p.fx.delay[i]) {
                let x = point(p.fx.delay[i] as f32, 0.).x;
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
        painter
            .with_clip_rect(r.expand(1.))
            .add(Shape::line(points, Stroke::new(2., MINT)));
        let play = point(*head as f32, t.sample(*head as f32));
        painter.vline(play.x, r.y_range(), Stroke::new(1.5, HOT));
        painter.circle_filled(play, 3., HOT);
        for i in t
            .frames()
            .skip_while(|&i| i < start)
            .take_while(|&i| i <= last)
        {
            if self.selected.binary_search(&i).is_ok() {
                painter.circle_stroke(key(i), 7.5, Stroke::new(1.2, MINT));
            }
            painter.circle_filled(key(i), 5.5, BASE);
            if reachable.contains(i) {
                painter.circle_filled(key(i), 4.1, if *head == i { HOT } else { MINT });
            } else {
                painter.circle_stroke(key(i), 3.6, Stroke::new(1.4, MUTED));
            }
        }
        for (a, b) in [
            (start, reachable.first.min(last)),
            (reachable.last.max(start), last),
        ] {
            if a < b {
                painter.rect_filled(
                    Rect::from_two_pos(point(a as f32, 0.), point(b as f32, top)),
                    0,
                    Color32::from_black_alpha(149),
                );
            }
        }

        // A segment stores its two control points on the left key. The same
        // normalized handles are also editable in the magnified editor.
        let handles = if t.ease(*head) == Ease::Bezier
            && let Some(next) = t.frames().find(|&f| f > *head)
            && next <= last
            && key(next).x - key(*head).x >= 44.
        {
            let segment = Segment {
                a: key(*head),
                b: key(next),
            };
            let controls = t.handles(*head);
            segment.draw(&painter.with_clip_rect(r.expand(5.)), controls);
            Some((segment, controls))
        } else {
            None
        };
        let handle_hit = |pos: Pos2| handles.and_then(|(s, h)| s.hit(pos, h));
        if let Some(pos) = response.hover_pos() {
            ui.ctx()
                .set_cursor_icon(if self.moving.is_some() || self.handle_drag.is_some() {
                    CursorIcon::Grabbing
                } else if hit(pos).is_some() || handle_hit(pos).is_some() {
                    CursorIcon::Grab
                } else {
                    CursorIcon::Crosshair
                });
        }
        if !ui.is_enabled() {
            return false;
        }
        let mods = ui.input(|i| i.modifiers);
        if response.drag_started()
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
        {
            self.marquee = None;
            self.moving = None;
            self.handle_drag = None;
            if mods.shift {
                self.marquee = Some(SelectionDrag {
                    start: origin,
                    prior: if mods.command || mods.ctrl {
                        self.selected.clone()
                    } else {
                        vec![]
                    },
                });
            } else if let Some(pivot) = hit(origin) {
                let previous_selection = self.selected.clone();
                if self.selected.binary_search(&pivot).is_err() {
                    self.set_selection(vec![pivot])
                }
                self.drag = Some(pivot);
                self.moving = Some(MoveDrag {
                    start: origin,
                    original: t.clone(),
                    previous_selection,
                    cursor: CurveCursor {
                        source: *head,
                        output: cursor.output,
                    },
                    frames: self.selected.clone(),
                    pivot,
                    copy: mods.alt,
                });
            } else {
                self.handle_drag = handle_hit(origin);
                if self.handle_drag.is_none() {
                    self.set_selection(vec![])
                }
            }
        }
        if let Some(pos) = response.interact_pointer_pos() {
            let f =
                (start + ((pos.x - r.left()) / r.width() * span as f32).round() as usize).min(last);
            let v = ((r.bottom() - pos.y) / r.height() * top)
                .clamp(0., top)
                .round() as u16;
            if response.double_clicked() && !mods.shift && !mods.command {
                if reachable.contains(f) {
                    t.set(f, v, t.ease(f));
                    self.set_selection(vec![f]);
                    *head = f;
                    seek = true;
                } else {
                    self.alert(format!("当前播放区间无法到达源帧 F{f}，未添加关键帧"));
                }
            } else if response.clicked() || response.secondary_clicked() {
                if let Some(clicked) = hit(pos) {
                    *head = clicked;
                    seek = true;
                    if response.secondary_clicked() {
                        t.remove(clicked);
                        self.selected.retain(|&at| at != clicked);
                    } else if mods.shift || mods.command || mods.ctrl {
                        match self.selected.binary_search(&clicked) {
                            Ok(i) => {
                                self.selected.remove(i);
                                if let Some(&f) = self.selected.first() {
                                    *head = f
                                }
                            }
                            Err(i) => self.selected.insert(i, clicked),
                        }
                        self.transform = None;
                    } else {
                        self.set_selection(vec![clicked]);
                    }
                } else if handle_hit(pos).is_none() {
                    self.set_selection(vec![]);
                    *head = reachable.nearest(f);
                    seek = true;
                }
            } else if response.dragged() || response.drag_stopped() {
                seek = true;
                if let Some(selection) = &self.marquee {
                    let box_rect = Rect::from_two_pos(selection.start, pos).intersect(r.expand(5.));
                    painter.rect_filled(
                        box_rect,
                        2,
                        Color32::from_rgba_unmultiplied(94, 211, 190, 38),
                    );
                    painter.rect_stroke(box_rect, 2, Stroke::new(1., MINT), StrokeKind::Inside);
                    let mut frames = selection.prior.clone();
                    frames.extend(t.frames().filter(|&i| {
                        i >= start
                            && i <= last
                            && reachable.contains(i)
                            && box_rect.contains(key(i))
                    }));
                    frames.sort_unstable();
                    frames.dedup();
                    if response.drag_stopped()
                        && let Some(&first) = frames.first()
                    {
                        *head = first
                    }
                    self.set_selection(frames);
                } else if let Some(moving) = &self.moving {
                    let delta = pos - moving.start;
                    let dx = (delta.x / r.width() * span as f32).round() as i32;
                    let dy = (-delta.y / r.height() * top).round() as i32;
                    match moving.moved(reachable, dx, dy, top as u16) {
                        Ok((track, frames, dest)) => {
                            *t = track;
                            self.set_selection(frames);
                            self.drag = Some(dest);
                            *head = dest;
                            self.feedback = None;
                        }
                        Err(e) => {
                            // Each pointer sample is a fresh projection of the
                            // press snapshot. Never commit an intermediate
                            // preview when the drop itself is invalid.
                            *t = moving.original.clone();
                            *head = moving.cursor.source;
                            cursor.output = moving.cursor.output;
                            self.drag = Some(moving.pivot);
                            self.set_selection(moving.previous_selection.clone());
                            self.alert(e);
                        }
                    }
                } else if let (Some(index), Some((segment, mut h))) = (self.handle_drag, handles) {
                    segment.adjust(index, pos, &mut h, [-2., 3.]);
                    let selected = self.targets(t, *head);
                    if selected.contains(head) {
                        for f in selected {
                            let _ = t.set_handles(f, h);
                        }
                    } else {
                        let _ = t.set_handles(*head, h);
                    }
                } else {
                    *head = reachable.nearest(f)
                }
            }
        }
        if response.drag_stopped() || !ui.input(|i| i.pointer.any_down()) {
            self.marquee = None;
            self.moving = None;
            self.handle_drag = None;
            self.drag = None;
        }
        seek
    }

    fn transform_window(
        &mut self,
        ctx: &Context,
        reachable: &CurveFrames,
        t: &mut Track,
        head: usize,
    ) -> Option<usize> {
        let mut change = self.transform.take()?;
        if self.targets(t, head) != change.frames {
            return None;
        }
        let mut open = true;
        let mut apply = false;
        Window::new("移动与缩放")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_pos(pos2(32., 100.))
            .default_width(285.)
            .show(ctx, |ui| {
                let first = change.frames[0];
                let last = *change.frames.last().unwrap();
                ui.colored_label(
                    MINT,
                    format!(
                        "{}   ·   {} 键     F{first} – F{last}",
                        NAMES[self.channel],
                        change.frames.len()
                    ),
                );
                ui.horizontal(|ui| {
                    ui.label("新起点");
                    ui.add(
                        DragValue::new(&mut change.target)
                            .range(reachable.first..=reachable.last)
                            .prefix("F "),
                    );
                    if ui.button("对齐播放头").clicked() {
                        change.target = head
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("时间倍率");
                    ui.add_enabled(
                        first != last,
                        DragValue::new(&mut change.factor)
                            .range(0.1..=100_000.)
                            .suffix(" %")
                            .speed(0.5),
                    );
                    for percent in [50, 100, 200] {
                        if ui
                            .add_enabled(first != last, Button::new(format!("{percent}%")))
                            .clicked()
                        {
                            change.factor = percent as f32;
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label("数值增减");
                    ui.add(
                        DragValue::new(&mut change.delta)
                            .range(-(KEY_MAX as i32)..=KEY_MAX as i32)
                            .suffix(" %"),
                    );
                    ui.checkbox(&mut change.copy, "保留原键");
                });
                let end =
                    change.target + ((last - first) as f32 * change.factor * 0.01).round() as usize;
                let valid = end <= reachable.last;
                ui.colored_label(
                    if valid { TEXT } else { HOT },
                    format!(
                        "结果   F{} – F{end}{}",
                        change.target,
                        if valid { "" } else { "   超出播放区间" }
                    ),
                );
                ui.weak("时间倍率以起点为中心。数值限制在 0% 至 1000%。遇到键重叠或目标帧不可达时保留原轨道。");
                ui.horizontal(|ui| {
                    apply = ui.add_enabled(valid, action("应用")).clicked();
                    if ui.button("重置").clicked() {
                        change = Transform::new(change.frames.clone())
                    }
                });
                if let Some((message, at)) = &self.feedback
                    && at.elapsed() < Duration::from_secs(3)
                {
                    ui.colored_label(HOT, message);
                }
            });
        if apply {
            match change.apply(t, reachable) {
                Ok((updated, keys)) => {
                    *t = updated;
                    self.set_selection(keys);
                    self.feedback = None;
                    return Some(change.target);
                }
                Err(e) => self.alert(e),
            }
        }
        if open {
            self.transform = Some(change)
        }
        None
    }

    fn handle_window(&mut self, ctx: &Context, t: &mut Track, frame: usize) {
        let targets = self.targets(t, frame);
        if !self.handles || targets.is_empty() {
            self.handles = false;
            self.editor_drag = None;
            return;
        }
        let anchor = if targets.contains(&frame) {
            frame
        } else {
            targets[0]
        };
        let mut h = t.handles(anchor);
        let before = h;
        let mut apply = false;
        Window::new("贝塞尔手柄")
            .open(&mut self.handles)
            .collapsible(false)
            .resizable(false)
            .default_pos(pos2(32., 80.))
            .default_width(310.)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.colored_label(MINT, format!("F{anchor}   ·   {} 个起始键", targets.len()));
                    ui.checkbox(&mut self.full_handles, "显示超调范围");
                });
                if h[1].min(h[3]) < -0.5 || h[1].max(h[3]) > 1.5 {
                    self.full_handles = true
                }
                let full = self.full_handles;
                let bounds = if full { [-2., 3.] } else { [-0.5, 1.5] };
                let (r, response) =
                    ui.allocate_exact_size(vec2(304., 198.), Sense::click_and_drag());
                let pen = ui.painter_at(r);
                pen.rect_filled(r, 5, BASE);
                let inner = r.shrink(13.);
                let y = |v: f32| {
                    inner.bottom() - inner.height() * (v - bounds[0]) / (bounds[1] - bounds[0])
                };
                let segment = Segment {
                    a: pos2(inner.left(), y(0.)),
                    b: pos2(inner.right(), y(1.)),
                };
                for j in 0..=4 {
                    let f = j as f32 / 4.;
                    pen.vline(
                        inner.left() + f * inner.width(),
                        inner.y_range(),
                        Stroke::new(1., CARD),
                    );
                    pen.hline(
                        inner.x_range(),
                        y(f),
                        Stroke::new(1., if j == 0 || j == 4 { MUTED } else { CARD }),
                    );
                }
                if response.drag_started() {
                    self.editor_drag = ui
                        .input(|i| i.pointer.press_origin())
                        .and_then(|pos| segment.hit(pos, h));
                }
                if let Some(idx) = self.editor_drag
                    && let Some(pos) = response.interact_pointer_pos()
                {
                    segment.adjust(idx, pos, &mut h, bounds);
                }
                if response.drag_stopped() {
                    self.editor_drag = None
                }
                if response
                    .hover_pos()
                    .is_some_and(|pos| segment.hit(pos, h).is_some())
                {
                    ui.ctx().set_cursor_icon(CursorIcon::Grab)
                }
                let [p1, p2] = segment.control_points(h);
                pen.add(epaint::CubicBezierShape::from_points_stroke(
                    [segment.a, p1, p2, segment.b],
                    false,
                    Color32::TRANSPARENT,
                    Stroke::new(2.2, MINT),
                ));
                segment.draw(&pen, h);
                for (point, label) in [(p1, "1"), (p2, "2")] {
                    pen.text(
                        point + vec2(0., -9.),
                        Align2::CENTER_BOTTOM,
                        label,
                        FontId::monospace(11.),
                        HOT,
                    );
                }
                for (index, label) in [(0, "手柄 1"), (2, "手柄 2")] {
                    ui.horizontal(|ui| {
                        ui.label(label);
                        let x = if index == 0 { 0.0..=h[2] } else { h[0]..=1.0 };
                        ui.add(
                            DragValue::new(&mut h[index])
                                .range(x)
                                .speed(0.005)
                                .fixed_decimals(3)
                                .prefix("X  "),
                        );
                        ui.add(
                            DragValue::new(&mut h[index + 1])
                                .range(-2.0..=3.0)
                                .speed(0.01)
                                .fixed_decimals(3)
                                .prefix("Y  "),
                        );
                    });
                }
                ui.horizontal(|ui| {
                    for (name, preset) in [
                        ("平滑", DEFAULT_BEZIER),
                        ("快入", [0.1, 0.7, 0.2, 1.]),
                        ("慢入", [0.65, 0., 0.9, 0.4]),
                        ("回弹", [0.2, 1.4, 0.7, 1.1]),
                    ] {
                        if ui.button(name).clicked() {
                            h = preset;
                            apply = true
                        }
                    }
                    if ui.button("应用手柄").clicked() {
                        apply = true
                    }
                });
                ui.weak("X 为段内时间，Y 为相对变化量。拖动手柄实时应用到每个所选键的下一段。");
            });
        if h != before || apply {
            for f in targets {
                let _ = t.set_handles(f, h);
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Segment {
    a: Pos2,
    b: Pos2,
}
impl Segment {
    fn control_points(self, h: [f32; 4]) -> [Pos2; 2] {
        let offset = self.b - self.a;
        [
            self.a + vec2(h[0] * offset.x, h[1] * offset.y),
            self.a + vec2(h[2] * offset.x, h[3] * offset.y),
        ]
    }
    fn hit(self, pos: Pos2, h: [f32; 4]) -> Option<usize> {
        let points = self.control_points(h);
        (0..2)
            .filter(|&i| pos.distance(points[i]) < 10.)
            .min_by_key(|&i| (pos.distance(points[i]) * 100.) as u32)
    }
    fn adjust(self, index: usize, pos: Pos2, h: &mut [f32; 4], bounds: [f32; 2]) {
        let d = self.b - self.a;
        if d.x.abs() > 0.01 {
            let x = (pos.x - self.a.x) / d.x;
            if index == 0 {
                h[0] = x.clamp(0., h[2])
            } else {
                h[2] = x.clamp(h[0], 1.)
            }
        }
        if d.y.abs() > 0.01 {
            h[index * 2 + 1] = ((pos.y - self.a.y) / d.y).clamp(bounds[0], bounds[1]);
        }
    }
    fn draw(self, pen: &Painter, h: [f32; 4]) {
        for (base, point) in [self.a, self.b].into_iter().zip(self.control_points(h)) {
            pen.line_segment([base, point], Stroke::new(1.5, HOT));
            pen.circle_filled(point, 5.5, BASE);
            pen.circle_stroke(point, 4., Stroke::new(2., HOT));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> Track {
        let mut t = Track::shape(&[(4, 25), (10, 90), (20, 130), (36, 50)]);
        t.set_handles(10, [0.1, -0.2, 0.8, 1.3]).unwrap();
        t.set(20, 130, Ease::Hold);
        t
    }

    #[test]
    fn drag_preserves_relative_spacing_and_stops_at_playback_bounds() {
        let mut p = Project::default();
        p.resize(96);
        p.first = 2;
        p.last = 65;
        let reachable = p.curve_frames(None);
        let drag = MoveDrag {
            start: Pos2::ZERO,
            original: track(),
            previous_selection: vec![10, 20],
            cursor: CurveCursor {
                source: 20,
                output: 20,
            },
            frames: vec![10, 20],
            pivot: 20,
            copy: false,
        };
        let (moved, frames, pivot) = drag.moved(&reachable, 200, 210, 200).unwrap();
        assert_eq!(frames, [55, 65]);
        assert_eq!(pivot, 65);
        assert_eq!(moved.percent(55), 160);
        assert_eq!(moved.percent(65), 200);
        assert_eq!(moved.handles(55), drag.original.handles(10));
        assert_eq!(moved.ease(65), Ease::Hold);
        assert_eq!(moved.percent(36), 50);
        assert!(drag.moved(&reachable, 16, 0, 200).is_err());
        let copy = MoveDrag { copy: true, ..drag };
        let (copied, frames, _) = copy.moved(&reachable, 30, -200, 200).unwrap();
        assert_eq!(frames, [40, 50]);
        assert_eq!(copied.percent(40), 0);
        assert_eq!(copied.percent(50), 40);
        assert_eq!(copied.percent(10), 90);
        assert_eq!(copied.percent(20), 130);
    }

    #[test]
    fn numeric_transform_rejects_collisions_without_losing_keys() {
        let reachable = Project::default().curve_frames(None);
        let mut x = Transform::new(vec![10, 20]);
        let t = track();
        x.factor = 50.;
        x.delta = 15;
        x.target = 12;
        let (moved, frames) = x.apply(&t, &reachable).unwrap();
        assert_eq!(frames, [12, 17]);
        assert_eq!(moved.percent(12), 105);
        assert_eq!(moved.percent(17), 145);
        assert_eq!(moved.handles(12), t.handles(10));
        x.target = 31;
        assert!(x.apply(&t, &reachable).is_err());
        x.target = 20;
        x.factor = 0.1;
        assert!(x.apply(&t, &reachable).is_err());
        assert_eq!(t, track());
    }

    #[test]
    fn handles_are_draggable_in_both_axes_including_falling_segments() {
        let segment = Segment {
            a: pos2(100., 45.),
            b: pos2(200., 145.),
        };
        let mut h = DEFAULT_BEZIER;
        segment.adjust(0, pos2(142., 25.), &mut h, [-2., 3.]);
        segment.adjust(1, pos2(170., 165.), &mut h, [-2., 3.]);
        assert_eq!(h, [0.42, -0.2, 0.7, 1.2]);
        segment.adjust(0, pos2(220., -800.), &mut h, [-2., 3.]);
        assert_eq!(h[0], 0.7);
        assert_eq!(h[1], -2.);
        let mut t = track();
        t.set_handles(10, h).unwrap();
        let json = serde_json::to_string(&t).unwrap();
        assert_eq!(t, serde_json::from_str::<Track>(&json).unwrap());
    }

    struct UiTest {
        p: Project,
        curve: CurveEditor,
        ctx: Context,
        frame: usize,
        output: usize,
        locked: bool,
    }
    impl UiTest {
        fn new() -> Self {
            let mut p = Project::default();
            p.resize(96);
            p.first = 0;
            p.last = 95;
            p.curves[0] = track();
            let mut test = Self {
                p,
                curve: CurveEditor::new(true, 0),
                ctx: Context::default(),
                frame: 0,
                output: 0,
                locked: false,
            };
            for _ in 0..4 {
                test.step(vec![], Modifiers::NONE)
            }
            test
        }
        fn step(&mut self, events: Vec<Event>, mods: Modifiers) {
            let _ = self.ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(980., 600.))),
                    events: std::iter::once(Event::ModifiersChanged(mods))
                        .chain(events)
                        .collect(),
                    ..Default::default()
                },
                |ui| {
                    ui.add_enabled_ui(!self.locked, |ui| {
                        let reachable = self
                            .p
                            .curve_frames(Some((&self.p.stack.base, self.p.frames)));
                        let cursor = CurveCursor {
                            source: self.frame,
                            output: self.output,
                        };
                        if let Some(next) =
                            self.curve.edit(ui, &mut self.p, &reachable, cursor, false)
                        {
                            self.frame = next.source;
                            self.output = self
                                .p
                                .layer_output_head(
                                    &self.p.stack.base,
                                    self.p.frames,
                                    next.source,
                                    next.output,
                                )
                                .unwrap();
                        }
                    });
                },
            );
        }
        fn drag(&mut self, from: Pos2, to: Pos2, mods: Modifiers) {
            let button = |pos, pressed| Event::PointerButton {
                pos,
                pressed,
                modifiers: mods,
                button: PointerButton::Primary,
            };
            self.step(vec![Event::PointerMoved(from), button(from, true)], mods);
            self.step(vec![Event::PointerMoved(to)], mods);
            self.step(vec![button(to, false)], mods);
        }
        fn point(&self, frame: usize, value: usize) -> Pos2 {
            let graph = self.curve.graph.unwrap();
            pos2(
                graph.left() + graph.width() * frame as f32 / (self.p.frames - 1) as f32,
                graph.bottom() - graph.height() * value as f32 / 200.,
            )
        }
        fn key(&mut self, key: Key, command: bool) {
            let modifiers = Modifiers {
                ctrl: command,
                command,
                ..Default::default()
            };
            for pressed in [true, false] {
                self.step(
                    vec![Event::Key {
                        key,
                        pressed,
                        modifiers,
                        physical_key: None,
                        repeat: false,
                    }],
                    modifiers,
                );
            }
        }
    }

    #[test]
    fn marquee_move_clipboard_delete_and_locked_layer() {
        let mut ui = UiTest::new();
        let graph = ui.curve.graph.unwrap();
        let point = |f: f32, v: f32| {
            pos2(
                graph.left() + graph.width() * f / 95.,
                graph.bottom() - graph.height() * v / 200.,
            )
        };
        ui.drag(point(8., 160.), point(22., 60.), Modifiers::SHIFT);
        assert_eq!(ui.curve.selected, [10, 20]);
        assert_eq!(ui.frame, 10);
        ui.drag(point(10., 90.), point(13., 100.), Modifiers::NONE);
        assert_eq!(ui.curve.selected, [13, 23]);
        assert_eq!(ui.p.curves[0].percent(13), 100);
        assert_eq!(ui.p.curves[0].percent(23), 140);
        ui.key(Key::C, true);
        assert_eq!(ui.curve.clipboard.len(), 2);
        ui.frame = 50;
        ui.key(Key::V, true);
        assert_eq!(ui.curve.selected, [50, 60]);
        assert_eq!(ui.p.curves[0].handles(50), track().handles(10));
        assert_eq!(ui.p.curves[0].ease(60), Ease::Hold);
        ui.locked = true;
        ui.key(Key::Delete, false);
        assert!(ui.p.curves[0].has(50));
        ui.locked = false;
        ui.key(Key::Delete, false);
        assert!(!ui.p.curves[0].has(50));
        assert!(!ui.p.curves[0].has(60));
        assert!(ui.p.curves[0].has(23));
        ui.key(Key::A, true);
        assert_eq!(ui.curve.selected, [4, 13, 23, 36]);
        ui.curve.reset_selection();
        assert!(ui.curve.selected.is_empty());
        assert_eq!(ui.curve.clipboard.len(), 2);
    }

    #[test]
    fn select_all_and_delete_only_touch_reachable_keys_across_a_loop() {
        for reverse in [false, true] {
            let mut ui = UiTest::new();
            ui.p.last = 3;
            ui.p.stack.base.trim = 94;
            ui.p.stack.base.repeat = true;
            ui.p.stack.base.reverse = reverse;
            ui.frame = ui.p.stack.base.source_time(0, 96);
            ui.p.curves[0] = Track::shape(&[(0, 100), (1, 80), (50, 120), (94, 10), (95, 70)]);
            ui.key(Key::A, true);
            assert_eq!(ui.curve.selected, [0, 1, 94, 95]);
            ui.key(Key::Delete, false);
            assert_eq!(ui.p.curves[0], Track::shape(&[(50, 120)]));
        }
    }

    #[test]
    fn skipped_keys_survive_marquee_paste_retime_and_reset() {
        let mut ui = UiTest::new();
        ui.p.stack.base.speed = 2.;
        ui.p.last = 19;
        ui.p.curves[0].set(11, 110, Ease::Linear);
        ui.p.curves[0].set(100, 150, Ease::Hold);
        let before = ui.p.curves[0].clone();
        ui.drag(ui.point(8, 160), ui.point(22, 60), Modifiers::SHIFT);
        assert_eq!(ui.curve.selected, [10, 20]);
        let block = Track::shape(&[(2, 12), (3, 14)]);
        let payload = format!("{KEY_CLIPBOARD}{}", serde_json::to_string(&block).unwrap());
        ui.step(vec![Event::Paste(payload)], Modifiers::SHIFT);
        assert_eq!(ui.p.curves[0], before);
        let reachable = ui.p.curve_frames(Some((&ui.p.stack.base, 96)));
        let mut x = Transform::new(ui.curve.selected.clone());
        x.factor = 50.;
        assert!(x.apply(&before, &reachable).unwrap_err().contains("F15"));
        let reset = replace_visible(&before, &Track::shape(&[(6, 60), (11, 5)]), &reachable);
        assert_eq!(reset.frames().collect::<Vec<_>>(), [6, 11, 100]);
        assert_eq!(reset.percent(11), 110);
        assert_eq!(reset.ease(11), Ease::Linear);
        assert_eq!(reset.ease(100), Ease::Hold);
        ui.key(Key::Delete, false);
        assert_eq!(
            ui.p.curves[0].frames().collect::<Vec<_>>(),
            [4, 11, 36, 100]
        );
        // A single eligible key must stay selected even away from the playhead.
        ui.p.last = 6;
        ui.key(Key::A, true);
        assert_eq!(ui.curve.selected, [4]);
        ui.key(Key::Delete, false);
        assert_eq!(ui.p.curves[0].frames().collect::<Vec<_>>(), [11, 36, 100]);
    }

    #[test]
    fn invalid_drop_restores_curve_selection_and_playhead_after_valid_preview() {
        for (copy, speed, drop, previous) in [
            (true, 1., 20, vec![4]),
            (false, 1., 26, vec![10, 20]),
            (true, 2., 17, vec![4]),
        ] {
            let mut ui = UiTest::new();
            ui.p.stack.base.speed = speed;
            ui.p.stack.base.repeat = true;
            ui.frame = previous[0];
            ui.output = if speed == 2. { 50 } else { ui.frame };
            let origin = (ui.frame, ui.output);
            ui.curve.selected = previous.clone();
            let mods = Modifiers {
                alt: copy,
                ..Default::default()
            };
            let button = |pos, pressed| Event::PointerButton {
                pos,
                pressed,
                modifiers: mods,
                button: PointerButton::Primary,
            };
            let from = ui.point(10, 90);
            let preview = ui.point(16, 90);
            let end = ui.point(drop, 90);
            ui.step(vec![Event::PointerMoved(from), button(from, true)], mods);
            ui.step(vec![Event::PointerMoved(preview)], mods);
            assert!(ui.p.curves[0].has(16));
            assert_eq!(ui.frame, 16);
            ui.step(vec![Event::PointerMoved(end), button(end, false)], mods);
            assert_eq!(ui.p.curves[0], track());
            assert_eq!(ui.curve.selected, previous);
            assert_eq!((ui.frame, ui.output), origin);
            assert!(ui.curve.moving.is_none());
        }
    }

    #[test]
    fn paste_with_clipboard_event_preserves_existing_keys_until_explicit_overwrite() {
        let mut ui = UiTest::new();
        let payload = format!(
            "{KEY_CLIPBOARD}{}",
            serde_json::to_string(&track()).unwrap()
        );
        ui.frame = 10;
        ui.step(vec![Event::Paste(payload.clone())], Modifiers::NONE);
        assert_eq!(ui.p.curves[0], track());
        ui.step(vec![Event::Paste(payload)], Modifiers::SHIFT);
        assert_eq!(ui.p.curves[0].percent(10), 25);
        assert_eq!(ui.p.curves[0].ease(16), Ease::Bezier);
        assert_eq!(ui.p.curves[0].handles(16), track().handles(10));
        assert!(ui.p.valid());
    }
}
