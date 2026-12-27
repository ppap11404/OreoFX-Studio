// SPDX-License-Identifier: GPL-3.0-only

use super::{
    Channel, Emitter, Playback, Shape, Style, Texture,
    curves::{Cursor, HOT, MINT, MUTED, curve, life},
    texture::load_with_cancel,
};
use crate::animation::{KEY_MAX, Track};
use eframe::egui::{self, *};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, Weak},
};

fn title(ui: &mut Ui, name: &str) {
    ui.add_space(3.);
    ui.label(RichText::new(name).strong().color(HOT));
}
fn hint(ui: &mut Ui, s: &str) {
    ui.label(RichText::new(s).small().color(MUTED));
}

fn reset(ui: &mut Ui, changed: bool, message: &str) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(21., 22.), Sense::click());
    let color = if r.hovered() {
        HOT
    } else if changed {
        Color32::WHITE
    } else {
        MUTED.gamma_multiply(0.60)
    };
    let points: Vec<_> = (0..25)
        .map(|i| rect.center() + Vec2::angled(-2.85 + i as f32 * 0.218) * 5.8)
        .collect();
    let a = points[0];
    ui.painter().add(egui::Shape::line(points, (1.45, color)));
    ui.painter().add(egui::Shape::line(
        vec![a - vec2(0., 4.), a, a + vec2(4., 0.)],
        (1.45, color),
    ));
    r.on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(message)
        .clicked()
        && changed
}

struct Controls<'a> {
    cursor: &'a mut Cursor,
    tracks: &'a mut BTreeMap<Channel, Track>,
    len: usize,
}
impl Controls<'_> {
    fn button(&mut self, ui: &mut Ui, id: Channel, name: &str) {
        let active = self.cursor.channel == Some(id);
        let keyed = self.tracks.get(&id).is_some_and(|t| !t.keys().is_empty());
        let (r, resp) = ui.allocate_exact_size(vec2(21., 22.), Sense::click());
        let color = if active {
            HOT
        } else if keyed {
            MINT
        } else {
            MUTED
        };
        let g = ui.painter();
        g.rect_filled(
            r,
            4,
            if active {
                Color32::from_rgb(85, 54, 32)
            } else if resp.hovered() {
                Color32::from_gray(78)
            } else {
                Color32::from_rgb(40, 45, 54)
            },
        );
        let a = r.center() + vec2(-6., 4.);
        let b = r.center() + vec2(6., -4.);
        g.add(epaint::CubicBezierShape::from_points_stroke(
            [a, a + vec2(8., 0.), b - vec2(8., 0.), b],
            false,
            Color32::TRANSPARENT,
            Stroke::new(1.5, color),
        ));
        for p in [a, b] {
            g.circle_filled(p, if keyed { 2.3 } else { 1.5 }, color);
        }
        if resp
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(format!("「{name}」源时间曲线 · 100% 为基础值"))
            .clicked()
        {
            self.cursor.channel = (!active).then_some(id);
            self.cursor.frame = self.cursor.last;
        }
    }
    fn edit_key(&mut self, ui: &mut Ui, id: Channel, name: &str) -> bool {
        let frame = self.cursor.frame;
        if self.cursor.channel != Some(id) {
            return false;
        }
        let Some(t) = self.tracks.get_mut(&id).filter(|t| t.has(frame)) else {
            return false;
        };
        ui.add_sized(
            [58., 22.],
            Label::new(RichText::new(name).color(HOT)).halign(Align::Min),
        );
        let mut v = t.percent(frame);
        ui.spacing_mut().slider_width = (ui.available_width() - 92.).max(25.);
        let change = ui
            .add(Slider::new(&mut v, 0..=KEY_MAX).suffix("%"))
            .on_hover_text(format!("编辑源帧 {frame} 的倍率。收起曲线可以修改基础值。"))
            .changed();
        if reset(ui, v != 100, "还原此键为 100%，保留过渡") {
            v = 100;
        }
        if change || v != t.percent(frame) {
            t.set(frame, v, t.ease(frame));
            self.cursor.seek = true;
        }
        true
    }
    fn graph(&mut self, ui: &mut Ui, id: Channel) {
        if self.cursor.channel != Some(id) {
            return;
        }
        let mut t = self.tracks.get(&id).cloned().unwrap_or_default();
        let had_keys = !t.keys().is_empty();
        curve(ui, self.cursor, &mut t, self.len);
        if t.keys().is_empty() {
            if had_keys {
                self.tracks.remove(&id);
            }
        } else if self.tracks.get(&id) != Some(&t) {
            self.tracks.insert(id, t);
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn slider(
        &mut self,
        ui: &mut Ui,
        id: Channel,
        name: &str,
        x: &mut f32,
        base: f32,
        range: std::ops::RangeInclusive<f32>,
        unit: f32,
        precision: usize,
        tip: &str,
    ) {
        ui.push_id(id as usize, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                self.button(ui, id, name);
                if self.edit_key(ui, id, name) {
                    return;
                }
                ui.add_sized([58., 22.], Label::new(name).halign(Align::Min))
                    .on_hover_text(tip);
                let mut value = *x * unit;
                ui.spacing_mut().slider_width = (ui.available_width() - 88.).max(25.);
                let log = matches!(
                    id,
                    Channel::Count
                        | Channel::Size
                        | Channel::Range
                        | Channel::Radius
                        | Channel::Speed
                        | Channel::Lift
                        | Channel::Attraction
                        | Channel::Gravity
                        | Channel::Turbulence
                        | Channel::Vortex
                );
                let min = *range.start();
                let max = *range.end();
                let slider = Slider::new(&mut value, min * unit..=max * unit)
                    .clamping(SliderClamping::Edits)
                    .fixed_decimals(precision)
                    .logarithmic(log)
                    .smallest_positive(10_f64.powi(-(precision as i32)));
                if ui.add(slider).on_hover_text(tip).changed() {
                    *x = (value / unit).clamp(min, max);
                }
                if reset(
                    ui,
                    *x != base,
                    &format!(
                        "还原预设 · {name} {:.*}，保留参数曲线",
                        precision,
                        base * unit
                    ),
                ) {
                    *x = base;
                }
            });
            self.graph(ui, id);
        });
    }
}

fn vector(ui: &mut Ui, name: &str, x: &mut [f32; 3], base: [f32; 3], max: f32, mult: f32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.;
        ui.add_sized([33., 22.], Label::new(name).halign(Align::Min));
        for (v, label) in x.iter_mut().zip(["X", "Y", "Z"]) {
            let mut value = *v * mult;
            if ui
                .add(
                    DragValue::new(&mut value)
                        .speed(0.01)
                        .fixed_decimals(2)
                        .range(-max * mult..=max * mult)
                        .prefix(format!("{label} ")),
                )
                .changed()
            {
                *v = (value / mult).clamp(-max, max);
            }
        }
        if reset(ui, *x != base, "还原预设向量") {
            *x = base;
        }
    });
}

fn styles(ui: &mut Ui, e: &mut Emitter, c: &mut Cursor) {
    let options = [
        (Style::Sparks, "爆裂火星"),
        (Style::Swirl, "环流聚能"),
        (Style::Smoke, "随烟余烬"),
        (Style::Comet, "彗星拖尾"),
    ];
    ui.horizontal(|ui| {
        ui.label("粒子样式");
        let mut style = e.style;
        ComboBox::from_id_salt("style")
            .width(106.)
            .selected_text(options[style as usize].1)
            .show_ui(ui, |ui| {
                for (v, label) in options {
                    ui.selectable_value(&mut style, v, label);
                }
            });
        if ui
            .button("重置")
            .on_hover_text("还原整套粒子样式和曲线，保留当前贴图")
            .clicked()
            || style != e.style
        {
            let sprite = e.texture.take();
            *e = style.emitter();
            e.texture = sprite;
            c.channel = None;
            c.life = 0;
        }
    });
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        let w = ((ui.available_width() - 12.) / 4.).max(38.);
        for (i, label) in ["发射", "力场", "生命", "贴图"].into_iter().enumerate() {
            if ui
                .add_sized([w, 24.], Button::selectable(c.tab == i, label))
                .clicked()
            {
                c.tab = i;
            }
        }
    });
}

fn body(ui: &mut Ui, e: &mut Emitter, c: &mut Cursor, status: &mut String, len: usize) {
    styles(ui, e, c);
    ui.add_space(3.);
    let base = e.style.emitter();
    let tab = c.tab;
    if tab == 2 {
        life(ui, e, c);
    }
    if tab == 3 {
        sprites(ui, e, status, c.last);
    }
    let mut controls = Controls {
        cursor: c,
        tracks: &mut e.curves,
        len,
    };
    macro_rules! slider {
        ($id:ident, $label:literal,$field:ident,$range:expr,$unit:expr,$precision:literal,$tip:literal) => {
            controls.slider(
                ui,
                Channel::$id,
                $label,
                &mut e.$field,
                base.$field,
                $range,
                $unit,
                $precision,
                $tip,
            )
        };
    }
    match tab {
        0 => {
            let items = [
                (Shape::Point, "点源"),
                (Shape::Sphere, "球体"),
                (Shape::Hemisphere, "上半球"),
                (Shape::Ring, "圆环"),
                (Shape::Cone, "锥体"),
                (Shape::Mesh, "网格表面"),
            ];
            ui.horizontal(|ui| {
                ComboBox::from_id_salt("source")
                    .width(103.)
                    .selected_text(items[e.shape as usize].1)
                    .show_ui(ui, |ui| {
                        for (v, label) in items {
                            ui.selectable_value(&mut e.shape, v, label);
                        }
                    });
                ui.checkbox(&mut e.periodic, "循环预热")
                    .on_hover_text("从上一周期继承未消失的粒子，铺满源片段并关闭尾部渐隐。");
            });
            if e.shape == Shape::Mesh {
                ui.horizontal(|ui| {
                    ui.label("网格槽");
                    ui.add(DragValue::new(&mut e.mesh).range(0..=7));
                    ui.label(RichText::new("0 = 当前网格").small().color(MUTED));
                });
                hint(
                    ui,
                    "先在场景中启用网格。出生点按三角形面积分布，沿动画表面的法线喷射。",
                );
            }
            let mut total = e.count as f32;
            controls.slider(
                ui,
                Channel::Count,
                "总粒数",
                &mut total,
                base.count as f32,
                0.0..=60000.,
                1.,
                0,
                "发射期内的总数。曲线调节每帧新生数量，已出生的粒子会保留。",
            );
            e.count = total.round() as u32;
            if !e.periodic {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.;
                    ui.label("发射帧");
                    ui.add(
                        DragValue::new(&mut e.duration)
                            .range(0..=crate::project::MAX_FRAMES as u32),
                    )
                    .on_hover_text("1 帧齐发，0 表示全程发射");
                    if reset(ui, e.duration != base.duration, "还原发射时长") {
                        e.duration = base.duration;
                    }
                    ui.label("尾淡");
                    ui.add(DragValue::new(&mut e.fade).range(0..=240))
                        .on_hover_text("片段最后几帧淡出");
                    if reset(ui, e.fade != base.fade, "还原尾淡时长") {
                        e.fade = base.fade;
                    }
                });
            }
            let window = if e.periodic || e.duration == 0 {
                len
            } else {
                len.min(e.duration as usize)
            };
            hint(
                ui,
                &format!(
                    "发射 {} 帧 · 基础密度约 {:.1} 粒/帧",
                    window,
                    e.count as f32 / window as f32
                ),
            );
            slider!(
                Life,
                "寿命",
                life,
                1.0..=240.,
                1.,
                1,
                "单粒的最长寿命，单位是帧"
            );
            slider!(
                LifeSpread,
                "寿命随机",
                life_spread,
                0.0..=1.,
                1.,
                2,
                "0 为同寿命，1 为完全随机"
            );
            title(ui, "出生区域与方向");
            if !matches!(e.shape, Shape::Point | Shape::Mesh) {
                slider!(
                    Radius,
                    "半径",
                    radius,
                    0.0..=4.,
                    1.,
                    3,
                    "发射区域的半径，按世界单位设置"
                );
                if e.shape == Shape::Cone {
                    slider!(
                        Height,
                        "锥高",
                        height,
                        0.0..=4.,
                        1.,
                        3,
                        "锥体由原点指向局部 +Y"
                    );
                }
                slider!(
                    Thickness,
                    "填充",
                    thickness,
                    0.0..=1.,
                    1.,
                    2,
                    "0 只从外壳发射，1 在内部均匀分布"
                );
            }
            if e.shape != Shape::Mesh {
                ui.horizontal(|ui| {
                    ui.label("分支数");
                    ui.add(DragValue::new(&mut e.branches).range(0..=256))
                        .on_hover_text("0 为均匀散射，正整数将粒子分成若干束");
                    if reset(ui, e.branches != base.branches, "还原分支数") {
                        e.branches = base.branches;
                    }
                    ui.label(RichText::new("0 = 无束缚").small().color(MUTED));
                });
            }
            slider!(
                Spread,
                "散射角",
                spread,
                0.0..=180.,
                1.,
                1,
                "方向随机偏角上限，单位为度"
            );
            slider!(
                Speed,
                "初速",
                speed,
                -0.5..=0.5,
                1000.,
                2,
                "每帧移动的世界距离 × 1000，负值向内发射"
            );
            slider!(
                SpeedSpread,
                "速度随机",
                speed_spread,
                0.0..=1.,
                1.,
                2,
                "个体相对初速的最大随机衰减"
            );
            slider!(
                Lift,
                "上抛",
                lift,
                -0.5..=0.5,
                1000.,
                2,
                "出生时额外的局部 Y 轴速度 × 1000"
            );
            hint(ui, "初速和上抛以千分之一世界单位 / 帧显示。");
        }
        1 => {
            title(ui, "体积场耦合");
            slider!(
                Flow,
                "随烟流动",
                flow,
                0.0..=4.,
                1.,
                2,
                "跟随主烟雾的实际三维流速。0 关闭采样，1 完全叠加流速。"
            );
            slider!(
                Occlusion,
                "烟雾遮挡",
                occlusion,
                0.0..=4.,
                1.,
                2,
                "沿视线逐像素采样，0 忽略遮挡，1 使用实际透射率"
            );
            title(ui, "动力与碰撞");
            slider!(
                Gravity,
                "重力",
                gravity,
                -0.04..=0.04,
                1000.,
                2,
                "向下加速度 × 1000，负值上浮"
            );
            slider!(Drag, "阻尼", drag, 0.0..=1., 1., 3, "每帧丢失的速度比例");
            slider!(
                Bounce,
                "地面反弹",
                bounce,
                0.0..=1.,
                1.,
                2,
                "0 穿过地面，其他值控制反弹后保留的竖直速度"
            );
            slider!(
                Turbulence,
                "湍流",
                turbulence,
                0.0..=0.04,
                1000.,
                2,
                "时变涡流的加速度 × 1000"
            );
            slider!(
                Frequency,
                "湍流频率",
                frequency,
                0.2..=48.,
                1.,
                1,
                "频率越大，局部翻滚越细碎"
            );
            ui.horizontal(|ui| {
                controls.button(ui, Channel::Wind, "风力");
                if !controls.edit_key(ui, Channel::Wind, "风力") {
                    ui.label("风力曲线 · 同时缩放 XYZ");
                }
            });
            controls.graph(ui, Channel::Wind);
            vector(ui, "风力", &mut e.wind, base.wind, 0.04, 1000.);
            title(ui, "旋涡与吸引");
            vector(ui, "中心", &mut e.center, base.center, 4., 1.);
            vector(ui, "转轴", &mut e.axis, base.axis, 1., 1.);
            slider!(
                Range,
                "作用半径",
                range,
                0.01..=8.,
                1.,
                3,
                "距离中心一个半径时，旋转与吸引力衰减一半"
            );
            slider!(
                Vortex,
                "涡旋",
                vortex,
                -1.0..=1.,
                1.,
                3,
                "绕指定轴转动，弧度 / 帧。负值反转。"
            );
            slider!(
                Attraction,
                "吸引",
                attraction,
                -0.04..=0.04,
                1000.,
                2,
                "正值聚拢，负值排斥，加速度 × 1000"
            );
            hint(ui, "重力、湍流、风力和吸引以千分之一世界单位 / 帧² 显示。");
        }
        2 | 3 => {
            title(ui, "外观与拖尾");
            slider!(
                Size,
                "粒子半径",
                size,
                0.01..=256.,
                1.,
                2,
                "在 512 画布、缩放为 1 时的像素半径。贴图按长边计算。"
            );
            slider!(
                SizeSpread,
                "粒径随机",
                size_spread,
                0.0..=1.,
                1.,
                2,
                "相对于基础尺寸的最大随机缩小比例"
            );
            slider!(
                Opacity,
                "不透明度",
                opacity,
                0.0..=1.,
                1.,
                2,
                "所有粒子与拖尾的不透明度倍率"
            );
            slider!(
                Softness,
                "边缘柔化",
                softness,
                0.0..=1.,
                1.,
                2,
                "0 保留清晰的粒子轮廓，1 将点状粒子和拖尾柔化成雾状光斑"
            );
            slider!(
                Trail,
                "拖尾帧数",
                trail,
                0.0..=32.,
                1.,
                2,
                "保留前几帧的真实三维路径，0 关闭"
            );
            slider!(
                Width,
                "尾部粗细",
                width,
                0.0..=4.,
                1.,
                2,
                "相对于粒子半径的倍率"
            );
            slider!(
                Glow,
                "光晕",
                glow,
                0.0..=5.,
                1.,
                2,
                "控制点状粒子与拖尾的柔光亮度，贴图本身保留原色"
            );
        }
        _ => {}
    }
}

pub fn edit(
    ui: &mut Ui,
    e: &mut Emitter,
    status: &mut String,
    local_frame: usize,
    source_length: usize,
) -> Option<usize> {
    let id = ui.id().with("particle-editor");
    let mut state = ui
        .data_mut(|d| d.get_temp::<Cursor>(id))
        .unwrap_or_default();
    let len = source_length.clamp(1, crate::project::MAX_FRAMES);
    let frame = local_frame.min(len - 1);
    if state.last != frame {
        state.last = frame;
        state.frame = frame;
    }
    state.frame = state.frame.min(len - 1);
    let previous = state.frame;
    state.seek = false;
    body(ui, e, &mut state, status, len);
    let requested = (state.seek || state.frame != previous).then_some(state.frame);
    ui.data_mut(|d| d.insert_temp(id, state));
    requested
}
type LoadJob = Arc<Mutex<Option<Result<Arc<Texture>, String>>>>;

#[derive(Clone)]
struct Thumbnail {
    source: Weak<Texture>,
    frame: usize,
    handle: TextureHandle,
}

fn thumbnail(ui: &mut Ui, texture: &Arc<Texture>, frame: usize) {
    let id = ui.id().with("particle-thumbnail");
    let source = Arc::downgrade(texture);
    let cached = ui.data_mut(|d| d.get_temp::<Thumbnail>(id));
    let frame = frame % texture.len();
    let image = if let Some(cache) = cached.filter(|t| t.frame == frame && t.source.ptr_eq(&source))
    {
        cache.handle
    } else {
        let scale = 74. / texture.width.max(texture.height) as f32;
        let w = ((texture.width as f32 * scale).round() as usize).max(1);
        let h = ((texture.height as f32 * scale).round() as usize).max(1);
        let view = texture.view(frame, 74.);
        let mut pixels = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let p = view.sample((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
                let rgb = |i: usize| ((p[i] / p.w.max(1e-6)).sqrt() * 255.) as u8;
                pixels.push(Color32::from_rgba_unmultiplied(
                    rgb(0),
                    rgb(1),
                    rgb(2),
                    (p.w * 255.) as u8,
                ));
            }
        }
        let tex = ui.ctx().load_texture(
            "particle-sprite",
            ColorImage::new([w, h], pixels),
            TextureOptions::LINEAR,
        );
        ui.data_mut(|d| {
            d.insert_temp(
                id,
                Thumbnail {
                    source,
                    frame,
                    handle: tex.clone(),
                },
            )
        });
        tex
    };
    let (r, _) = ui.allocate_exact_size(vec2(78., 78.), Sense::hover());
    ui.painter()
        .rect_filled(r, 4, Color32::from_rgb(12, 15, 19));
    ui.painter().image(
        image.id(),
        Rect::from_center_size(r.center(), image.size_vec2()),
        Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
        Color32::WHITE,
    );
}

fn sprites(ui: &mut Ui, e: &mut Emitter, status: &mut String, frame: usize) {
    let id = ui.id().with("particle-import");
    let mut pending = ui.data_mut(|d| d.get_temp::<LoadJob>(id));
    if let Some(job) = &pending {
        let done = job.lock().unwrap_or_else(|p| p.into_inner()).clone();
        match done {
            Some(Ok(t)) => {
                title(ui, "新贴图预览");
                ui.horizontal(|ui| {
                    thumbnail(ui, &t, frame);
                    ui.vertical(|ui| {
                        ui.label(format!("{} × {} · {} 帧", t.width, t.height, t.len()));
                        ui.add(Label::new(&t.name).truncate());
                        ui.horizontal(|ui| {
                            if ui.button("应用").clicked() {
                                *status = format!("已嵌入粒子贴图 {}", t.name);
                                e.texture = Some(t.clone());
                                pending = None;
                            }
                            if ui.button("取消").clicked() {
                                pending = None;
                            }
                        });
                    });
                });
            }
            Some(Err(message)) => {
                *status = format!("贴图导入失败 · {message}");
                pending = None;
            }
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("正在解码序列…");
                    if ui.button("取消").clicked() {
                        pending = None;
                    }
                });
            }
        }
    } else if ui.button("选择贴图或多选序列…").clicked()
        && let Some(files) = rfd::FileDialog::new()
            .add_filter("PNG / APNG / GIF", &["png", "apng", "gif"])
            .pick_files()
    {
        let job = LoadJob::default();
        let dest = Arc::downgrade(&job);
        let ctx = ui.ctx().clone();
        let result = std::thread::Builder::new()
            .name("particle-import".into())
            .spawn(move || {
                let loaded = std::panic::catch_unwind(|| {
                    load_with_cancel(&files, || dest.strong_count() == 0)
                })
                .unwrap_or_else(|_| Err("贴图无法读取".into()));
                if let Some(dest) = dest.upgrade() {
                    *dest.lock().unwrap_or_else(|p| p.into_inner()) = Some(loaded);
                    ctx.request_repaint();
                }
            });
        match result {
            Ok(_) => pending = Some(job),
            Err(err) => *status = format!("贴图导入失败 · {err}"),
        }
    }
    let importing = pending.is_some();
    ui.data_mut(|d| {
        if let Some(job) = pending {
            d.insert_temp(id, job);
        } else {
            d.remove::<LoadJob>(id)
        }
    });
    if importing {
        return;
    }
    let Some(t) = e.texture.clone() else {
        hint(
            ui,
            "支持带透明度的 PNG、动画 PNG、GIF 和等尺寸 PNG 序列。按文件名尾部数字排序，应用后嵌入工程。",
        );
        return;
    };
    ui.horizontal(|ui| {
        thumbnail(ui, &t, frame);
        ui.vertical(|ui| {
            ui.add(Label::new(&t.name).truncate())
                .on_hover_text(&t.name);
            ui.label(format!("{} × {} · {} 帧", t.width, t.height, t.len()));
            if ui.button("移除贴图").clicked() {
                e.texture = None;
            }
        });
    });
    if ui
        .button("调整为大贴图粒子")
        .on_hover_text("设为 96 粒、半径 24、关闭拖尾。保留生命曲线与力场。")
        .clicked()
    {
        e.count = 96;
        e.size = 24.;
        e.trail = 0.;
    }
    if t.len() > 1 {
        ui.horizontal(|ui| {
            for (mode, name) in [
                (Playback::Life, "随寿命"),
                (Playback::Loop, "循环"),
                (Playback::Once, "末帧停留"),
            ] {
                ui.selectable_value(&mut e.playback, mode, name);
            }
        });
        if e.playback != Playback::Life {
            ui.horizontal(|ui| {
                ui.label("播放速度");
                ui.add(
                    DragValue::new(&mut e.rate)
                        .range(0.0..=12.)
                        .speed(0.01)
                        .suffix(" x"),
                );
                if reset(ui, e.rate != 1., "每个源帧前进一张") {
                    e.rate = 1.;
                }
            });
        }
    }
    ui.horizontal(|ui| {
        ui.checkbox(&mut e.tint, "叠加生命色");
        ui.checkbox(&mut e.random_angle, "随机朝向");
    });
    for (name, value, max) in [
        ("初始角", &mut e.rotation, 1080.),
        ("自旋 / 帧", &mut e.spin, 360.),
    ] {
        ui.horizontal(|ui| {
            ui.add_sized([68., 22.], Label::new(name).halign(Align::Min));
            ui.add(
                DragValue::new(value)
                    .range(-max..=max)
                    .speed(0.5)
                    .suffix("°"),
            );
            if reset(ui, *value != 0., "还原至 0°") {
                *value = 0.;
            }
        });
    }
}
