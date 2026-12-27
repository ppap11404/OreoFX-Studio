// SPDX-License-Identifier: GPL-3.0-only

//! Image graph editor. Only changes to nodes and wiring enter project undo.
//! The camera, selection, pending wire and notices remain local to this UI.

use super::*;
use crate::{
    graph::{self, Graph, Node, Op, Template},
    layers::{Blend, Stack},
    post::Post,
};

const TEAL: Color32 = Color32::from_rgb(94, 211, 190);
const BLUE: Color32 = Color32::from_rgb(116, 173, 255);
const LILAC: Color32 = Color32::from_rgb(185, 151, 253);
const SIZE: Vec2 = vec2(172., 93.);
const OUT: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Pin {
    id: u32,
    port: usize,
}

#[derive(Clone, Copy)]
enum Drag {
    Node(u32, Vec2),
    Camera,
    Wire(Pin),
}

#[derive(Clone, Copy)]
struct View {
    zoom: f32,
    offset: Vec2,
}
impl Default for View {
    fn default() -> Self {
        Self {
            zoom: 1.,
            offset: vec2(30., 32.),
        }
    }
}
impl View {
    fn at(&self, rect: Rect, p: [f32; 2]) -> Pos2 {
        rect.min + self.offset + vec2(p[0], p[1]) * self.zoom
    }
    fn local(self, rect: Rect, p: Pos2) -> Vec2 {
        (p - rect.min - self.offset) / self.zoom
    }
    fn shape(self, rect: Rect, n: &Node) -> Rect {
        Rect::from_min_size(self.at(rect, n.position), SIZE * self.zoom)
    }
    fn port(self, rect: Rect, n: &Node, port: usize) -> Pos2 {
        let local = if port == OUT {
            vec2(SIZE.x, 59.)
        } else {
            vec2(
                0.,
                if n.op.inputs() < 2 {
                    59.
                } else {
                    47. + 25. * port as f32
                },
            )
        };
        self.at(rect, n.position) + local * self.zoom
    }
    fn pin(self, rect: Rect, g: &Graph, pos: Pos2) -> Option<Pin> {
        let radius = (self.zoom * 10.).clamp(7., 15.);
        for n in g.nodes.iter().rev() {
            let ports = (0..n.op.inputs()).chain((n.op != Op::Output).then_some(OUT));
            for port in ports {
                if self.port(rect, n, port).distance(pos) < radius {
                    return Some(Pin { id: n.id, port });
                }
            }
        }
        None
    }
    fn hit(self, rect: Rect, g: &Graph, p: Pos2) -> Option<u32> {
        g.nodes
            .iter()
            .rev()
            .find(|n| self.shape(rect, n).contains(p))
            .map(|n| n.id)
    }
    fn fit(&mut self, size: Vec2, g: &Graph) {
        if g.nodes.is_empty() {
            *self = Self::default();
            return;
        }
        let mut bounds = Rect::NOTHING;
        for n in &g.nodes {
            bounds = bounds.union(Rect::from_min_size(
                pos2(n.position[0], n.position[1]),
                SIZE,
            ));
        }
        let ratio = (size - vec2(58., 58.)) / bounds.size();
        self.zoom = ratio.x.min(ratio.y).clamp(0.085, 1.25);
        self.offset = size * 0.5 - bounds.center().to_vec2() * self.zoom;
    }
    fn zoom_at(&mut self, r: Rect, p: Pos2, factor: f32) {
        let before = self.local(r, p);
        self.zoom = (self.zoom * factor).clamp(0.085, 2.);
        self.offset = p - r.min - before * self.zoom;
    }
}

pub(super) struct Panel {
    pub(super) open: bool,
    selected: Option<u32>,
    view: View,
    fit: bool,
    drag: Option<Drag>,
    armed: Option<Pin>,
    notice: String,
    seek: Option<usize>,
    size: Vec2,
}
impl Panel {
    pub(super) fn cancel_drag(&mut self) {
        self.drag = None;
        self.armed = None;
        self.seek = None;
    }
}
impl Default for Panel {
    fn default() -> Self {
        Self {
            open: false,
            selected: None,
            view: Default::default(),
            fit: true,
            drag: None,
            armed: None,
            notice: String::new(),
            seek: None,
            size: vec2(640., 440.),
        }
    }
}

fn accent(op: Op) -> Color32 {
    match op {
        Op::Output => HOT,
        Op::Blend { .. } | Op::Mix { .. } | Op::Mask { .. } => LILAC,
        o if o.inputs() == 0 => TEAL,
        _ => BLUE,
    }
}
fn name(n: &Node, stack: &Stack) -> String {
    if !n.name.is_empty() {
        return n.name.clone();
    }
    match n.op {
        Op::Layer { layer } => stack
            .get(layer)
            .map_or_else(|| "无图层".into(), |s| s.name.clone()),
        _ => n.op.label().into(),
    }
}
fn brief(text: &str, n: usize) -> String {
    if text.chars().count() > n {
        format!("{}…", text.chars().take(n).collect::<String>())
    } else {
        text.into()
    }
}
fn input_label(op: Op, port: usize) -> &'static str {
    match (op, port) {
        (Op::Mask { .. }, 0) => "A 原图",
        (Op::Mask { .. }, 1) => "B 遮罩",
        (Op::Blend { .. }, 0) => "A 底层",
        (Op::Blend { .. }, 1) => "B 前景",
        (Op::Mix { .. }, 0) => "A 起始",
        (Op::Mix { .. }, 1) => "B 目标",
        _ => "A 图像",
    }
}

fn link(g: &Painter, src: Pos2, dst: Pos2, color: Color32, zoom: f32) {
    let tangent = vec2(
        ((dst.x - src.x).abs() * 0.47).clamp(26. * zoom, 180. * zoom),
        0.,
    );
    let points = [src, src + tangent, dst - tangent, dst];
    let stroke = (zoom * 2.).clamp(1.2, 3.);
    for (width, ink) in [(stroke + 2.5, BASE), (stroke, color)] {
        g.add(epaint::CubicBezierShape::from_points_stroke(
            points,
            false,
            Color32::TRANSPARENT,
            Stroke::new(width, ink),
        ));
    }
}

impl Panel {
    fn link(&mut self, g: &mut Graph, x: Pin, y: Pin) {
        self.armed = None;
        let (src, dst) = if x.port == OUT { (x, y) } else { (y, x) };
        if src.port != OUT || dst.port >= OUT {
            self.notice = "请从输出圆点连接到左侧输入端口".into();
            return;
        }
        match g.connect(Some(src.id), dst.id, dst.port) {
            Ok(()) => {
                self.notice.clear();
                self.selected = Some(dst.id);
            }
            Err(e) => self.notice = e,
        }
    }

    fn handle(&mut self, ui: &mut Ui, g: &mut Graph, r: Rect, response: &Response) {
        let mouse = response
            .interact_pointer_pos()
            .or_else(|| ui.input(|i| i.pointer.latest_pos()));
        let Some(p) = mouse else {
            if response.drag_stopped() {
                self.drag = None;
            }
            return;
        };
        if response.hovered() {
            let wheel = ui.input(|i| i.smooth_scroll_delta.y);
            if wheel.abs() > 0.01 {
                self.view.zoom_at(r, p, (wheel * 0.0035).exp());
            }
            let icon = if self.view.pin(r, g, p).is_some() {
                CursorIcon::Crosshair
            } else if self.view.hit(r, g, p).is_some() {
                CursorIcon::Grab
            } else {
                CursorIcon::Default
            };
            ui.ctx().set_cursor_icon(icon);
        }
        if response.drag_started() {
            let at = ui.input(|i| i.pointer.press_origin()).unwrap_or(p);
            self.notice.clear();
            self.armed = None;
            self.drag = Some(if response.drag_started_by(PointerButton::Middle) {
                Drag::Camera
            } else if let Some(pin) = self.view.pin(r, g, at) {
                Drag::Wire(pin)
            } else if let Some(id) = self.view.hit(r, g, at) {
                self.selected = Some(id);
                let n = g.node(id).unwrap();
                Drag::Node(
                    id,
                    self.view.local(r, at) - vec2(n.position[0], n.position[1]),
                )
            } else {
                Drag::Camera
            });
        }
        if response.dragged() || response.drag_stopped() {
            match self.drag {
                Some(Drag::Node(id, delta)) => {
                    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                    if let Some(n) = g.node_mut(id) {
                        let pos = (self.view.local(r, p) - delta)
                            .clamp(Vec2::splat(-100000.), Vec2::splat(100000.));
                        n.position = [pos.x, pos.y];
                    }
                }
                Some(Drag::Camera) => {
                    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                    self.view.offset += ui.input(|i| i.pointer.delta());
                }
                Some(Drag::Wire(a)) => {
                    ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
                    if response.drag_stopped()
                        && r.contains(p)
                        && let Some(b) = self.view.pin(r, g, p)
                    {
                        self.link(g, a, b);
                    }
                }
                None => {}
            }
        }
        if response.drag_stopped() {
            self.drag = None;
        }
        if response.clicked() || response.secondary_clicked() {
            self.notice.clear();
            if let Some(pin) = self.view.pin(r, g, p) {
                if response.secondary_clicked() {
                    self.armed = None;
                    if pin.port < OUT
                        && let Err(e) = g.connect(None, pin.id, pin.port)
                    {
                        self.notice = e;
                    }
                } else if let Some(first) = self.armed {
                    if first == pin {
                        self.armed = None;
                    } else {
                        self.link(g, first, pin);
                    }
                } else {
                    self.armed = Some(pin);
                }
            } else {
                self.armed = None;
                self.selected = self.view.hit(r, g, p);
            }
        }
        if response.double_clicked() && self.view.hit(r, g, p).is_none() {
            self.fit = true;
        }
    }

    fn canvas(&mut self, ui: &mut Ui, g: &mut Graph, stack: &Stack, size: Vec2) {
        let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        self.size = size;
        if self.fit {
            self.view.fit(size, g);
            self.fit = false;
        }
        self.handle(ui, g, rect, &response);
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 7, BASE);
        let view = self.view;
        let zoom = view.zoom;
        if let Some(pointer) = response.hover_pos()
            && let Some(n) = view.hit(rect, g, pointer).and_then(|id| g.node(id))
        {
            response.clone().on_hover_text(format!(
                "#{} · {}\n{}",
                n.id,
                n.op.label(),
                name(n, stack)
            ));
        }
        let grid = (40. * zoom).max(20.);
        let line = Stroke::new(1., Color32::from_rgb(28, 32, 39));
        let mut x = rect.left() + view.offset.x.rem_euclid(grid);
        while x < rect.right() {
            p.vline(x, rect.y_range(), line);
            x += grid;
        }
        let mut y = rect.top() + view.offset.y.rem_euclid(grid);
        while y < rect.bottom() {
            p.hline(rect.x_range(), y, line);
            y += grid;
        }
        for n in &g.nodes {
            for (port, upstream) in [n.a, n.b].into_iter().enumerate() {
                if let Some(src) = upstream.and_then(|id| g.node(id)) {
                    let color = if self.selected == Some(n.id) || self.selected == Some(src.id) {
                        HOT
                    } else {
                        accent(src.op).gamma_multiply(0.77)
                    };
                    link(
                        &p,
                        view.port(rect, src, OUT),
                        view.port(rect, n, port),
                        color,
                        zoom,
                    );
                }
            }
        }
        let cursor = response
            .interact_pointer_pos()
            .or_else(|| response.hover_pos());
        let pin = cursor.and_then(|p| view.pin(rect, g, p));
        for n in &g.nodes {
            let r = view.shape(rect, n);
            if !rect.intersects(r.expand(10.)) {
                continue;
            }
            let selected = self.selected == Some(n.id);
            let base = if n.bypass {
                Color32::from_gray(38)
            } else {
                CARD
            };
            let color = if n.bypass { MUTED } else { accent(n.op) };
            p.rect_filled(r, 6, base);
            p.rect_stroke(
                r,
                6,
                if selected {
                    Stroke::new(1.8, HOT)
                } else {
                    Stroke::new(1., Color32::from_rgb(69, 76, 89))
                },
                StrokeKind::Inside,
            );
            let header = Rect::from_min_size(r.min, vec2(r.width(), 32. * zoom));
            p.rect_filled(header.shrink(1.), 5, color.gamma_multiply(0.17));
            if (0.25..0.62).contains(&zoom) {
                let cap = ((r.width() - 5.) / 10.).floor().max(2.) as usize;
                p.text(
                    header.center(),
                    Align2::CENTER_CENTER,
                    brief(&name(n, stack), cap),
                    FontId::proportional(10.),
                    color,
                );
                p.text(
                    r.min + vec2(86., 62.) * zoom,
                    Align2::CENTER_CENTER,
                    format!("#{}", n.id),
                    FontId::monospace(10.),
                    MUTED,
                );
            } else if zoom >= 0.62 {
                let heading = (14. * zoom).max(11.);
                let cap = ((r.width() - 36.) / heading).floor().max(3.) as usize;
                p.text(
                    header.left_center() + vec2(10. * zoom, 0.),
                    Align2::LEFT_CENTER,
                    brief(&name(n, stack), cap.min(8)),
                    FontId::proportional(heading),
                    color,
                );
                p.text(
                    header.right_center() - vec2(9. * zoom, 0.),
                    Align2::RIGHT_CENTER,
                    format!("#{}", n.id),
                    FontId::monospace((11. * zoom).max(10.)),
                    MUTED,
                );
                if n.op.inputs() == 0 {
                    let note = match n.op {
                        Op::Layer { layer } => {
                            if stack.get(layer).is_some_and(|s| stack.active(s)) {
                                format!("图层 {layer}")
                            } else {
                                "图层隐藏".into()
                            }
                        }
                        Op::Solid { color, .. } => {
                            format!("#{:02X}{:02X}{:02X}", color[0], color[1], color[2])
                        }
                        Op::Gradient { radial, .. } => {
                            if radial {
                                "径向".into()
                            } else {
                                "线性".into()
                            }
                        }
                        Op::Noise { scale, .. } => format!("频率 {scale:.1}"),
                        _ => "透明输入".into(),
                    };
                    p.text(
                        r.min + vec2(12., 59.) * zoom,
                        Align2::LEFT_CENTER,
                        note,
                        FontId::proportional((12. * zoom).max(10.)),
                        MUTED,
                    );
                }
                let note = if n.bypass {
                    "旁路"
                } else if !n.curve.keys().is_empty() {
                    "曲线"
                } else {
                    match n.op {
                        Op::Output => {
                            if g.enabled {
                                "生效"
                            } else {
                                "关闭"
                            }
                        }
                        Op::Blend { mode, .. } => mode.name(),
                        _ => "",
                    }
                };
                p.text(
                    r.right_top() + vec2(-15., 59.) * zoom,
                    Align2::RIGHT_CENTER,
                    note,
                    FontId::proportional((12. * zoom).max(10.)),
                    color,
                );
            }
            for port in (0..n.op.inputs()).chain((n.op != Op::Output).then_some(OUT)) {
                let at = view.port(rect, n, port);
                let key = Pin { id: n.id, port };
                let ink = if pin == Some(key) || self.armed == Some(key) {
                    HOT
                } else if port == OUT {
                    color
                } else {
                    TEXT
                };
                let filled = port == OUT || [n.a, n.b][port].is_some();
                let rad = (zoom * 5.2).clamp(2.4, 8.);
                p.circle_filled(at, rad + 1.5, BASE);
                p.circle(
                    at,
                    rad,
                    if filled { ink } else { BASE },
                    Stroke::new(1.4, ink),
                );
                if port != OUT && zoom >= 0.62 {
                    p.text(
                        at + vec2(14. * zoom, 0.),
                        Align2::LEFT_CENTER,
                        input_label(n.op, port),
                        FontId::proportional((12. * zoom).max(10.)),
                        TEXT,
                    );
                }
            }
        }
        let wiring = if let Some(Drag::Wire(a)) = self.drag {
            Some(a)
        } else {
            self.armed
        };
        if let Some(pin) = wiring
            && let Some(n) = g.node(pin.id)
            && let Some(cursor) = cursor
        {
            let at = view.port(rect, n, pin.port);
            let (a, b) = if pin.port == OUT {
                (at, cursor)
            } else {
                (cursor, at)
            };
            link(&p, a, b, HOT, zoom);
        }
        p.text(
            rect.left_bottom() + vec2(10., -8.),
            Align2::LEFT_BOTTOM,
            format!("{:.0}%", zoom * 100.),
            FontId::monospace(11.),
            MUTED,
        );
    }
}
fn control(ui: &mut Ui, label: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        ui.add_sized([57., 22.], Label::new(label).halign(Align::Min));
        ui.spacing_mut().slider_width = (ui.available_width() - 68.).max(32.);
        let mut edit = *v;
        let precision = if *range.end() < 1. { 4 } else { 3 };
        if ui
            .add(
                Slider::new(&mut edit, range)
                    .fixed_decimals(precision)
                    .clamping(SliderClamping::Edits),
            )
            .changed()
        {
            *v = edit;
        }
    });
}
fn pair(ui: &mut Ui, name: &str, xy: &mut [f32; 2], max: f32, speed: f32) {
    ui.horizontal(|ui| {
        ui.label(name);
        for (v, axis) in xy.iter_mut().zip(["X ", "Y "]) {
            ui.add(
                DragValue::new(v)
                    .speed(speed)
                    .range(-max..=max)
                    .prefix(axis)
                    .fixed_decimals(if speed < 0.001 { 4 } else { 3 }),
            );
        }
    });
}
fn attributes(ui: &mut Ui, op: &mut Op, stack: &Stack) {
    match op {
        Op::Layer { .. } | Op::Empty => {
            let origin = if let Op::Layer { layer } = op {
                Some(*layer)
            } else {
                None
            };
            let mut pick = origin;
            let current = origin
                .and_then(|id| stack.get(id))
                .map_or("透明", |s| &s.name);
            ComboBox::from_id_salt("source")
                .width(200.)
                .selected_text(brief(current, 12))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut pick, None, "透明");
                    for s in graph::source_ids(stack).filter_map(|id| stack.get(id)) {
                        ui.selectable_value(
                            &mut pick,
                            Some(s.id),
                            format!("#{} · {}", s.id, brief(&s.name, 12)),
                        )
                        .on_hover_text(&s.name);
                    }
                });
            if pick != origin {
                *op = pick.map_or(Op::Empty, |layer| Op::Layer { layer });
            }
            if let Some(s) = pick.and_then(|id| stack.get(id))
                && !stack.active(s)
            {
                ui.colored_label(HOT, "该图层当前隐藏");
            }
        }
        Op::Solid { color, opacity } => {
            ui.horizontal(|ui| {
                ui.label("颜色");
                ui.color_edit_button_srgb(color);
            });
            control(ui, "不透明度", opacity, 0.0..=1.);
        }
        Op::Gradient {
            from,
            to,
            center,
            radial,
            angle,
            radius,
        } => {
            // egui's RGBA picker always round-trips through premultiplied
            // pixels. Keep RGB independent so a fully transparent stop can
            // still be edited without silently erasing its hidden color.
            for (label, rgba) in [("起点", from), ("终点", to)] {
                ui.horizontal(|ui| {
                    ui.label(label);
                    let mut rgb = [rgba[0], rgba[1], rgba[2]];
                    if ui.color_edit_button_srgb(&mut rgb).changed() {
                        rgba[..3].copy_from_slice(&rgb);
                    }
                    ui.add(DragValue::new(&mut rgba[3]).prefix("A ").range(0..=255))
                        .on_hover_text("不透明度 0 到 255");
                });
            }
            ui.horizontal(|ui| {
                ui.selectable_value(radial, true, "径向");
                ui.selectable_value(radial, false, "线性");
            });
            pair(ui, "中心", center, 4., 0.005);
            control(ui, "半径", radius, 0.001..=8.);
            if !*radial {
                control(ui, "角度", angle, -360.0..=360.);
            }
        }
        Op::Noise {
            seed,
            scale,
            octaves,
            velocity,
            contrast,
        } => {
            ui.horizontal(|ui| {
                ui.label("种子");
                ui.add(DragValue::new(seed));
                ui.label("层数");
                ui.add(DragValue::new(octaves).range(1..=6));
            });
            control(ui, "频率", scale, 0.1..=256.);
            control(ui, "对比度", contrast, 0.0..=20.);
            pair(ui, "漂移", velocity, 1., 0.0001);
            ui.small("漂移按每帧的画幅比例计，Y 正向向下。");
        }
        Op::Tint { color, gain } => {
            ui.horizontal(|ui| {
                ui.label("染色");
                ui.color_edit_button_srgb(color);
            });
            control(ui, "增益", gain, 0.0..=10.);
        }
        Op::Opacity { value } => control(ui, "不透明度", value, 0.0..=1.),
        Op::Mix { value } => {
            control(ui, "混合", value, 0.0..=1.);
            ui.small("0 显示 A，1 显示 B。");
        }
        Op::Mask {
            amount,
            luma,
            invert,
            black,
            white,
        } => {
            ui.horizontal(|ui| {
                ui.selectable_value(luma, false, "透明度");
                ui.selectable_value(luma, true, "亮度");
                ui.checkbox(invert, "反相");
            });
            control(ui, "强度", amount, 0.0..=1.);
            control(ui, "黑场", black, 0.0..=(*white - 0.001).max(0.));
            control(ui, "白场", white, (*black + 0.001).min(1.)..=1.);
            ui.small("用 B 裁切 A。亮度遮罩会忽略全透明像素的隐藏颜色。");
        }
        Op::Blend { mode, opacity } => {
            ComboBox::from_id_salt("mode")
                .width(130.)
                .selected_text(mode.name())
                .show_ui(ui, |ui| {
                    for v in Blend::ALL {
                        ui.selectable_value(mode, v, v.name());
                    }
                });
            control(ui, "前景强度", opacity, 0.0..=1.);
        }
        Op::Grade { post } => {
            control(ui, "曝光 EV", &mut post.exposure, -6.0..=6.);
            control(ui, "辉光", &mut post.bloom, 0.0..=6.);
            control(ui, "亮部阈值", &mut post.threshold, 0.0..=1.);
            control(ui, "光晕半径", &mut post.radius, 0.001..=0.25);
            control(ui, "色差", &mut post.aberration, -0.05..=0.05);
            control(ui, "热扭曲", &mut post.distortion, 0.0..=0.08);
            control(ui, "扭曲频率", &mut post.frequency, 0.01..=20.);
            if ui.button("重置后期").clicked() {
                *post = Post::default();
            }
        }
        Op::Output => {
            ui.small("输出交给工程的全局后期和导出流程。");
        }
    }
}

fn influence(ui: &mut Ui, n: &mut Node, frame: usize, frames: usize, seek: &mut Option<usize>) {
    let t = &mut n.curve;
    ui.horizontal(|ui| {
        ui.label("强度曲线");
        if ui
            .add_enabled(t.frames().any(|f| f < frame), Button::new("前键"))
            .clicked()
        {
            *seek = t.frames().rev().find(|&f| f < frame);
        }
        if ui
            .add_enabled(
                t.frames().any(|f| f > frame && f < frames),
                Button::new("后键"),
            )
            .clicked()
        {
            *seek = t.frames().find(|&f| f > frame && f < frames);
        }
        if ui
            .add_enabled(!t.keys().is_empty(), Button::new("清空"))
            .clicked()
        {
            *t = Default::default();
        }
    });
    let (area, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 65.), Sense::click_and_drag());
    let r = area.shrink(7.);
    let painter = ui.painter_at(area);
    painter.rect_filled(area, 5, BASE);
    let last = frames.saturating_sub(1).max(1);
    let point = |f: f32, v: f32| {
        pos2(
            r.left() + r.width() * f / last as f32,
            r.bottom() - r.height() * (v / 100.).min(1.),
        )
    };
    let path = (0..=128)
        .map(|i| {
            let f = last as f32 * i as f32 / 128.;
            point(f, t.sample(f))
        })
        .collect();
    painter.hline(r.x_range(), r.center().y, (1., CARD));
    painter.add(Shape::line(path, (1.5, TEAL)));
    for key in t.keys() {
        painter.circle_filled(point(key.frame as f32, key.percent as f32), 3.5, TEAL);
    }
    painter.vline(point(frame as f32, 0.).x, r.y_range(), (1.3, HOT));
    if let Some(p) = response.interact_pointer_pos() {
        let f = (((p.x - r.left()) / r.width()).clamp(0., 1.) * last as f32).round() as usize;
        let v = (((r.bottom() - p.y) / r.height()).clamp(0., 1.) * 100.).round() as u16;
        if response.clicked() || response.dragged() || response.secondary_clicked() {
            *seek = Some(f);
        }
        if response.double_clicked() {
            t.set(f, v, t.ease(f));
        }
        if response.secondary_clicked() {
            t.remove(f);
        }
    }
    response.on_hover_text("全局时间轴 · 点击定位，双击写入强度键，右键删键。100% 完全应用节点。");
    ui.horizontal(|ui| {
        ui.label(format!("F {frame}"));
        let mut v = t.sample(frame as f32).round() as u16;
        let change = ui
            .add(DragValue::new(&mut v).range(0..=100).suffix("%"))
            .changed();
        if ui.add_enabled(!t.has(frame), Button::new("+ 键")).clicked() || change {
            t.set(frame, v, t.ease(frame));
        }
        if ui.add_enabled(t.has(frame), Button::new("删键")).clicked() {
            t.remove(frame);
        }
    });
    if t.has(frame) {
        use crate::animation::Ease;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.;
            let mut ease = t.ease(frame);
            for (v, label) in [
                (Ease::Smooth, "平滑"),
                (Ease::Linear, "线性"),
                (Ease::Hold, "保持"),
                (Ease::Bezier, "贝塞尔"),
            ] {
                if ui.selectable_value(&mut ease, v, label).changed() {
                    t.set(frame, t.percent(frame), ease);
                }
            }
        });
    }
}

impl Panel {
    fn attributes(
        &mut self,
        ui: &mut Ui,
        g: &mut Graph,
        stack: &Stack,
        frame: usize,
        frames: usize,
    ) {
        let Some(id) = self.selected else {
            ui.label("选择一个节点查看参数。");
            ui.small("要插入后期，先选输出前的节点，再点“添加”。");
            return;
        };
        let Some(n) = g.node(id) else {
            return;
        };
        let op = n.op;
        ui.label(
            RichText::new(format!("#{}    {}", id, op.label()))
                .strong()
                .color(accent(op)),
        );
        let mut remove = false;
        let mut copy = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.;
            if op != Op::Output {
                if ui
                    .button("接到输出")
                    .on_hover_text("把此节点直接连到最终输出并启用节点图")
                    .clicked()
                {
                    match g.route(id) {
                        Ok(()) => self.notice.clear(),
                        Err(e) => self.notice = e,
                    }
                }
                copy = ui.button("复制").clicked();
                remove = ui
                    .button("删除")
                    .on_hover_text("删除节点，后续连线改为接收输入 A")
                    .clicked();
            }
        });
        if remove {
            g.remove(id);
            self.selected = None;
            self.armed = None;
            return;
        }
        if copy {
            let old = g.node(id).unwrap().clone();
            let at = [old.position[0], (old.position[1] + 108.).min(100_000.)];
            match g.add(op, at) {
                Ok(new_id) => {
                    *g.node_mut(new_id).unwrap() = Node {
                        id: new_id,
                        position: at,
                        ..old
                    };
                    self.selected = Some(new_id);
                }
                Err(e) => self.notice = e,
            }
            return;
        }
        let n = g.node_mut(id).unwrap();
        ui.add(
            TextEdit::singleline(&mut n.name)
                .char_limit(64)
                .hint_text("自定义节点名"),
        );
        if n.op != Op::Output {
            ui.checkbox(&mut n.bypass, "旁路")
                .on_hover_text("跳过处理并透传 A，源节点旁路时输出透明。");
        }
        for port in 0..op.inputs() {
            let old = if port == 0 {
                g.node(id).unwrap().a
            } else {
                g.node(id).unwrap().b
            };
            let mut next = old;
            ui.horizontal(|ui| {
                ui.label(input_label(op, port));
                let link_name = |n: &Node| format!("#{} · {}", n.id, brief(&name(n, stack), 7));
                let selected = old
                    .and_then(|key| g.node(key))
                    .map_or_else(|| "未连接".into(), link_name);
                ComboBox::from_id_salt(("node-port", id, port))
                    .width(139.)
                    .selected_text(selected)
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut next, None, "断开");
                        for src in g
                            .nodes
                            .iter()
                            .filter(|node| node.id != id && node.op != Op::Output)
                        {
                            ui.selectable_value(&mut next, Some(src.id), link_name(src));
                        }
                    });
            });
            if next != old {
                match g.connect(next, id, port) {
                    Ok(()) => self.notice.clear(),
                    Err(e) => self.notice = e,
                }
            }
        }
        ui.separator();
        let n = g.node_mut(id).unwrap();
        attributes(ui, &mut n.op, stack);
        if n.op != Op::Output {
            ui.separator();
            influence(ui, n, frame, frames, &mut self.seek);
        }
    }

    fn add(&mut self, g: &mut Graph, op: Op) {
        let anchor = self
            .selected
            .and_then(|id| g.node(id))
            .filter(|n| n.op != Op::Output)
            .or_else(|| g.output().and_then(|o| o.a).and_then(|id| g.node(id)));
        let upstream = anchor.map(|n| n.id);
        let splice =
            upstream.is_some() && g.output().and_then(|o| o.a) == upstream && op.inputs() > 0;
        let mut at = if let Some(n) = anchor {
            if op.inputs() == 0 {
                [n.position[0], n.position[1] + 115.]
            } else {
                [n.position[0] + 219., n.position[1]]
            }
        } else {
            let center = (self.size * 0.5 - self.view.offset) / self.view.zoom - SIZE * 0.5;
            [center.x, center.y]
        };
        while g.nodes.iter().any(|n| {
            (!splice || n.op != Op::Output)
                && (n.position[0] - at[0]).abs() < SIZE.x
                && (n.position[1] - at[1]).abs() < SIZE.y
        }) {
            at[1] += 115.;
        }
        let result = (|| {
            let id = g.add(op, at)?;
            if op.inputs() > 0
                && let Some(prev) = upstream
            {
                g.connect(Some(prev), id, 0)?;
            }
            if splice {
                let out = g.output().unwrap().id;
                g.connect(Some(id), out, 0)?;
                g.node_mut(out).unwrap().position = [(at[0] + 219.).min(100_000.), at[1]];
            }
            Ok::<_, String>(id)
        })();
        match result {
            Ok(id) => {
                self.selected = Some(id);
                self.armed = None;
                self.notice.clear();
                if matches!(op, Op::Mask { .. }) {
                    self.notice = "请将遮罩图像连接到 B 端口".into();
                }
                self.fit = true;
            }
            Err(e) => self.notice = e,
        }
    }

    fn palette(&mut self, ui: &mut Ui, g: &mut Graph, stack: &Stack) {
        let mut op = None;
        ui.menu_button("添加节点", |ui| {
            ui.menu_button("图层输入", |ui| {
                for s in graph::source_ids(stack).filter_map(|id| stack.get(id)) {
                    if ui
                        .button(format!("#{} · {}", s.id, brief(&s.name, 14)))
                        .clicked()
                    {
                        op = Some(Op::Layer { layer: s.id });
                        ui.close();
                    }
                }
            });
            for item in [
                Op::Solid {
                    color: [255, 197, 94],
                    opacity: 0.7,
                },
                Op::Gradient {
                    from: [155, 227, 255, 255],
                    to: [63, 70, 235, 0],
                    center: [0.5, 0.5],
                    radius: 0.54,
                    radial: true,
                    angle: 0.,
                },
                Op::Noise {
                    seed: 2845,
                    scale: 8.,
                    octaves: 4,
                    contrast: 1.4,
                    velocity: [0., -0.003],
                },
                Op::Blend {
                    mode: Blend::Screen,
                    opacity: 1.,
                },
                Op::Mix { value: 0.5 },
                Op::Mask {
                    luma: false,
                    invert: false,
                    black: 0.,
                    white: 1.,
                    amount: 1.,
                },
                Op::Opacity { value: 0.75 },
                Op::Tint {
                    color: [135, 193, 255],
                    gain: 1.13,
                },
                Op::Grade {
                    post: Post {
                        bloom: 0.72,
                        ..Default::default()
                    },
                },
                Op::Output,
            ] {
                if item == Op::Output && g.output().is_some() {
                    continue;
                }
                if matches!(item, Op::Blend { .. } | Op::Opacity { .. } | Op::Output) {
                    ui.separator();
                }
                if ui.button(item.label()).clicked() {
                    op = Some(item);
                    ui.close();
                }
            }
        });
        if let Some(op) = op {
            self.add(g, op);
        }
    }
}
struct Preview {
    frame: usize,
    frames: usize,
    image: Option<TextureId>,
    bg: Color32,
}

impl Panel {
    fn toolbar(&mut self, ui: &mut Ui, g: &mut Graph, stack: &Stack, frames: usize) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding = vec2(8., 4.);
            let mut on = g.enabled;
            if ui
                .toggle_value(&mut on, "启用节点图")
                .on_hover_text("关闭后使用普通图层合成，所有连线都会保留")
                .changed()
            {
                if on && g.output().is_none_or(|out| out.a.is_none()) {
                    self.notice = "请先将图像连接到最终输出".into();
                } else {
                    self.notice.clear();
                    g.enabled = on;
                }
            }
            ui.menu_button("模板", |ui| {
                ui.set_min_width(152.);
                for (kind, name, tip) in Template::ITEMS {
                    if ui.button(name).on_hover_text(tip).clicked() {
                        *g = Graph::template(stack, kind, frames);
                        self.selected = g.output().and_then(|n| n.a);
                        self.armed = None;
                        self.notice.clear();
                        self.fit = true;
                        ui.close();
                    }
                }
                ui.separator();
                ui.small("替换当前节点图，可撤销。");
            });
            self.palette(ui, g, stack);
            if ui
                .button("整理连线")
                .on_hover_text("根据输入顺序重排位置，保留接线关系")
                .clicked()
            {
                g.arrange();
                self.fit = true;
            }
            if ui.button("适应画布").clicked() {
                self.fit = true;
            }
            if ui
                .button("1:1")
                .on_hover_text("居中选中节点并恢复原始字号")
                .clicked()
            {
                self.view.zoom = 1.;
                if let Some(n) = self.selected.and_then(|id| g.node(id)) {
                    self.view.offset =
                        (self.size - SIZE) * 0.5 - vec2(n.position[0], n.position[1]);
                }
            }
            ui.label(RichText::new(format!("{} 节点", g.nodes.len())).color(MUTED));
        });
    }
    fn inspect(&mut self, ui: &mut Ui, g: &mut Graph, stack: &Stack, preview: &Preview) {
        let frame = preview.frame;
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding = vec2(5., 3.);
            let (r, _) = ui.allocate_exact_size(vec2(104., 104.), Sense::hover());
            ui.painter().rect_filled(r, 5, preview.bg);
            if let Some(texture) = preview.image {
                ui.painter().image(texture, r, uv(), Color32::WHITE);
            }
            ui.vertical(|ui| {
                ui.label(
                    RichText::new(if g.enabled {
                        "节点输出"
                    } else {
                        "图层输出"
                    })
                    .strong()
                    .color(if g.enabled { TEAL } else { MUTED }),
                );
                let mut f = frame;
                if ui
                    .add(
                        DragValue::new(&mut f)
                            .range(0..=preview.frames.saturating_sub(1))
                            .prefix("场景 F "),
                    )
                    .changed()
                {
                    self.seek = Some(f);
                }
                if preview.image.is_none() {
                    ui.small("等待渲染");
                } else if g.enabled
                    && let Some(n) = g.output()
                    && let Some(id) = n.a
                {
                    if ui.button(format!("查看 #{id}")).clicked() {
                        self.selected = Some(id);
                    }
                } else {
                    ui.small("未启用节点");
                }
            });
        });
        ui.separator();
        ui.push_id(self.selected, |ui| {
            self.attributes(ui, g, stack, frame, preview.frames);
        });
    }

    fn show(&mut self, ui: &mut Ui, stack: &mut Stack, preview: &Preview) {
        // The first opening displays the current stack as an editable draft.
        // Looking at it or panning the canvas cannot dirty the project.
        let draft = stack.graph.nodes.is_empty();
        let mut g = if draft {
            let mut g = Graph::template(stack, Template::Stack, preview.frames);
            g.enabled = false;
            g
        } else {
            stack.graph.clone()
        };
        let before = g.clone();
        if self.selected.is_some_and(|id| g.node(id).is_none()) {
            self.selected = None;
        }
        if self.armed.is_some_and(|pin| g.node(pin.id).is_none()) {
            self.armed = None;
        }
        ui.spacing_mut().item_spacing = vec2(6., 5.);
        ui.spacing_mut().button_padding = vec2(6., 3.);
        self.toolbar(ui, &mut g, stack, preview.frames);
        ui.separator();
        let h = (ui.available_height() - 33.).max(220.);
        let w = (ui.available_width() - 246.).max(220.);
        ui.horizontal_top(|ui| {
            self.canvas(ui, &mut g, stack, vec2(w, h));
            ui.allocate_ui_with_layout(vec2(238., h), Layout::top_down(Align::Min), |ui| {
                ui.set_max_width(238.);
                ScrollArea::vertical()
                    .id_salt("graph-inspector")
                    .max_height(h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        self.inspect(ui, &mut g, stack, preview);
                    });
            });
        });
        if self.notice.is_empty() {
            let tip = if self.armed.is_some() {
                "点击另一端完成连线，点击空白处取消。"
            } else {
                "拖动圆点连线，右击输入断线。拖动空白处平移，滚轮缩放。双击空白处适应画布。"
            };
            ui.add(Label::new(RichText::new(tip).size(12.).color(MUTED)).truncate())
                .on_hover_text(tip);
        } else {
            ui.colored_label(HOT, &self.notice);
        }
        if g != before {
            match g.check() {
                Ok(()) => stack.graph = g,
                Err(err) => self.notice = err,
            }
        }
    }
}

impl Editor {
    pub(super) fn graph_window(&mut self, ctx: &Context) {
        if !self.nodes.open {
            return;
        }
        let mut open = true;
        let screen = ctx.content_rect().size();
        let size = vec2(
            (screen.x - 80.).clamp(630., 1100.),
            (screen.y - 100.).clamp(410., 665.),
        );
        let image = self
            .frames
            .get(self.playhead)
            .and_then(Option::as_ref)
            .or(self.last.as_ref())
            .map(TextureHandle::id);
        let preview = Preview {
            frame: self.p.source_head(self.playhead),
            frames: self.p.frames,
            image,
            bg: BG[self.bg],
        };
        Window::new("节点合成")
            .open(&mut open)
            .default_pos(pos2((screen.x - size.x) * 0.5, 52.))
            .default_size(size)
            .min_size(vec2(560., 360.))
            .resizable(true)
            .show(ctx, |ui| self.nodes.show(ui, &mut self.p.stack, &preview));
        if let Some(f) = self.nodes.seek.take() {
            self.playing = false;
            self.seek(self.p.output_head(f, self.playhead));
        }
        self.nodes.open = open;
        if !open {
            self.nodes.armed = None;
            self.nodes.drag = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn frame(events: Vec<Event>) -> RawInput {
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900., 560.))),
            events,
            ..Default::default()
        }
    }
    fn button(pos: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }
    #[test]
    fn graph_canvas_handles_real_pointer_drag_and_rewire() {
        let ctx = Context::default();
        let stack = Stack::default();
        let mut g = Graph::template(&stack, Template::Stack, 60);
        let src = g.output().unwrap().a.unwrap();
        let mut panel = Panel {
            fit: false,
            ..Default::default()
        };
        let opacity = g.add(Op::Opacity { value: 0.5 }, [220., 170.]).unwrap();
        let other = g.add(Op::Empty, [0., 170.]).unwrap();
        let input = |p: &mut Panel, g: &mut Graph, events| {
            let _ = ctx.run_ui(frame(events), |ui| {
                p.canvas(ui, g, &stack, vec2(870., 510.))
            });
        };
        input(&mut panel, &mut g, vec![]);
        let from = pos2(110., 58.);
        let to = from + vec2(32., 46.);
        input(
            &mut panel,
            &mut g,
            vec![Event::PointerMoved(from), button(from, true)],
        );
        input(&mut panel, &mut g, vec![Event::PointerMoved(to)]);
        input(&mut panel, &mut g, vec![button(to, false)]);
        assert_eq!(panel.selected, Some(src));
        assert_eq!(g.node(src).unwrap().position, [32., 46.]);
        let canvas = Rect::from_min_size(Pos2::ZERO, vec2(870., 510.));
        let a = panel.view.port(canvas, g.node(other).unwrap(), OUT);
        let b = panel.view.port(canvas, g.node(opacity).unwrap(), 0);
        input(
            &mut panel,
            &mut g,
            vec![Event::PointerMoved(a), button(a, true)],
        );
        input(&mut panel, &mut g, vec![Event::PointerMoved(b)]);
        input(&mut panel, &mut g, vec![button(b, false)]);
        assert_eq!(g.node(opacity).unwrap().a, Some(other));
        assert!(g.valid());
    }
    #[test]
    #[ignore = "GPU"]
    fn node_seeking_uses_scene_time_when_reversed() {
        let ctx = Context::default();
        let mut p = Project::preset(6);
        p.grid = 128;
        p.stack.backwards = true;
        let mut editor = Editor::new(&ctx, None, p, None);
        editor.seek(0);
        editor.nodes.open = true;
        editor.nodes.seek = Some(7);
        let _ = ctx.run_ui(frame(vec![]), |_| editor.graph_window(&ctx));
        assert_eq!(editor.playhead, editor.p.frames - 1 - 7);
        assert_eq!(editor.p.source_head(editor.playhead), 7);
    }

    #[test]
    fn graph_draft_and_inspector_do_not_dirty_the_project() {
        let ctx = Context::default();
        let mut stack = Stack::default();
        let preview = Preview {
            frame: 5,
            frames: 60,
            image: None,
            bg: BASE,
        };
        let mut panel = Panel::default();
        let show = |panel: &mut Panel, stack: &mut Stack| {
            let _ = ctx.run_ui(frame(vec![]), |ui| panel.show(ui, stack, &preview));
        };
        show(&mut panel, &mut stack);
        assert_eq!(stack, Stack::default());
        for (template, _, _) in Template::ITEMS {
            stack.graph = Graph::template(&stack, template, preview.frames);
            let expected = stack.clone();
            for n in &expected.graph.nodes {
                panel.selected = Some(n.id);
                show(&mut panel, &mut stack);
                assert_eq!(stack, expected);
            }
        }
    }
    #[test]
    fn graph_palette_splices_process_but_never_silently_replaces_input() {
        let mut panel = Panel::default();
        let mut g = Graph::template(&Stack::default(), Template::Stack, 64);
        let src = g.output().unwrap().a;
        panel.add(
            &mut g,
            Op::Grade {
                post: Post::default(),
            },
        );
        assert_eq!(g.output().unwrap().a, panel.selected);
        let process = panel.selected.unwrap();
        assert_eq!(g.node(process).unwrap().a, src);
        panel.add(
            &mut g,
            Op::Solid {
                color: [0; 3],
                opacity: 0.6,
            },
        );
        assert_eq!(g.output().unwrap().a, Some(process));
        assert!(g.valid());
    }
}
