// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use crate::animation::{Ease, KEY_MAX};
use eframe::egui::{self, Color32, DragValue, RichText, Slider, Ui};
const ACCENT: Color32 = Color32::from_rgb(100, 223, 209);

fn line(
    ui: &mut Ui,
    e: &mut Liquid,
    base: &mut Liquid,
    i: usize,
    len: usize,
    key: &str,
) -> Option<usize> {
    let mut seek = None;
    let &(_, title, lo, hi, _) = CONTROLS.iter().find(|v| v.0 == key).unwrap();
    let mut value = *e.channel(key).unwrap();
    let default = *base.channel(key).unwrap();
    let selected = ui.id().with("liquid-curve");
    let mut on = ui.data(|d| d.get_temp::<String>(selected)).as_deref() == Some(key);
    let saved = e.curves.remove(key);
    let existed = saved.is_some();
    let mut erase = false;
    let mut track = saved.unwrap_or_default();
    ui.push_id(key, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.;
            ui.spacing_mut().button_padding.x = 3.;
            let k = track.has(i);
            let b = if track.keys().is_empty() {
                "◇"
            } else {
                "◆"
            };
            let mark = if k {
                Color32::from_rgb(255, 162, 88)
            } else {
                ACCENT
            };
            if ui
                .selectable_label(on, RichText::new(b).color(mark))
                .on_hover_text("打开或收起液体参数曲线")
                .clicked()
            {
                on = !on;
                ui.data_mut(|d| {
                    d.insert_temp(selected, if on { key.to_owned() } else { String::new() })
                });
            }
            ui.add_sized([64., 20.], egui::Label::new(title).halign(egui::Align::Min));
            // Keep the value and reset button inside the fixed inspector
            // even when a previous row displayed a longer decimal.
            ui.spacing_mut().slider_width = (ui.available_width() - 98.).clamp(32., 99.);
            if k {
                let mut v = track.percent(i);
                if ui
                    .add(Slider::new(&mut v, 0..=KEY_MAX).suffix("%"))
                    .on_hover_text("当前源帧的关键帧值，100% 等于基值")
                    .changed()
                {
                    track.set(i, v, track.ease(i));
                }
            } else if ui
                .add(
                    Slider::new(&mut value, lo..=hi)
                        .clamping(egui::SliderClamping::Edits)
                        .max_decimals(if key == "radius" { 5 } else { 4 }),
                )
                .changed()
            {
                *e.channel(key).unwrap() = value;
            }
            if ui
                .small_button("↺")
                .on_hover_text(if k {
                    "关键帧还原为 100%"
                } else {
                    "恢复当前液体类型的默认值"
                })
                .clicked()
            {
                if k {
                    track.set(i, 100, track.ease(i))
                } else {
                    *e.channel(key).unwrap() = default
                }
            }
        });
        if on {
            ui.horizontal_wrapped(|ui| {
                let previous = track.frames().rev().find(|t| *t < i);
                let next = track.frames().find(|t| *t > i && *t < len);
                if ui
                    .add_enabled(previous.is_some(), egui::Button::new("上键").small())
                    .clicked()
                {
                    seek = previous;
                }
                ui.label(format!("F{i}  {:.0}%", track.sample(i as f32)));
                if ui
                    .add_enabled(next.is_some(), egui::Button::new("下键").small())
                    .clicked()
                {
                    seek = next;
                }
                if track.has(i) {
                    if ui.small_button("删键").clicked() {
                        track.remove(i);
                        erase = track.keys().is_empty();
                    } else {
                        let mut mode = track.ease(i);
                        ui.selectable_value(&mut mode, Ease::Smooth, "平滑");
                        ui.selectable_value(&mut mode, Ease::Linear, "线性");
                        ui.selectable_value(&mut mode, Ease::Hold, "保持");
                        if mode != track.ease(i) {
                            track.set(i, track.percent(i), mode)
                        }
                    }
                } else if ui.small_button("加关键帧").clicked() {
                    track.set(i, track.sample(i as f32).round() as u16, Ease::Smooth);
                }
                if !track.keys().is_empty() && ui.small_button("清曲线").clicked() {
                    track = Track::default();
                    erase = true;
                }
            });
            let (r, a) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), 57.),
                egui::Sense::click_and_drag(),
            );
            let last = len.saturating_sub(1).max(1) as f32;
            let top = track
                .keys()
                .iter()
                .map(|k| k.percent)
                .max()
                .unwrap_or(0)
                .max(200) as f32;
            let pos = |t: f32, v: f32| {
                egui::pos2(
                    r.left() + r.width() * t / last,
                    r.bottom() - r.height() * sat(v / top),
                )
            };
            let painter = ui.painter_at(r);
            painter.rect_filled(r, 4., Color32::from_rgb(18, 21, 27));
            painter.hline(r.x_range(), pos(0., 100.).y, (1., Color32::DARK_GRAY));
            painter.vline(pos(i as f32, 0.).x, r.y_range(), (1., Color32::LIGHT_RED));
            let path = (0..=140)
                .map(|k| {
                    let t = last * k as f32 / 140.;
                    pos(t, track.sample(t))
                })
                .collect();
            painter.add(egui::Shape::line(path, (1.45, ACCENT)));
            for k in track.keys() {
                painter.circle_filled(pos(k.frame as f32, k.percent as f32), 3., Color32::WHITE);
            }
            if (a.clicked() || a.drag_started() || a.dragged())
                && let Some(p) = a.interact_pointer_pos()
            {
                let drag_id = a.id.with("drag");
                let local_frame = |x: f32| {
                    ((sat((x - r.left()) / r.width()) * last).round() as usize).min(len - 1)
                };
                let frame = local_frame(p.x);
                let nearest = |time: usize| {
                    track
                        .frames()
                        .filter(|t| *t < len)
                        .min_by_key(|k| k.abs_diff(time))
                        .filter(|k| k.abs_diff(time) as f32 * r.width() / last < 6.)
                };
                let v = (sat((r.bottom() - p.y) / r.height()) * top).round() as u16;
                if a.clicked() {
                    if let Some(at) = nearest(frame) {
                        seek = Some(at)
                    } else {
                        track.set(frame, v, Ease::Smooth);
                        seek = Some(frame)
                    }
                } else {
                    if a.drag_started() {
                        let t = ui
                            .input(|i| i.pointer.press_origin().map(|p| local_frame(p.x)))
                            .unwrap_or(frame);
                        let at = nearest(t).unwrap_or(t);
                        ui.data_mut(|d| d.insert_temp(drag_id, (at, top)));
                    }
                    let (at, limit) = ui
                        .data(|d| d.get_temp::<(usize, f32)>(drag_id))
                        .unwrap_or((i, top));
                    let value = (sat((r.bottom() - p.y) / r.height()) * limit).round() as u16;
                    track.set(at, value.min(KEY_MAX), track.ease(at));
                    seek = Some(at);
                }
            }
        }
    });
    if !track.keys().is_empty() || existed && !erase {
        e.curves.insert(key.into(), track);
    }
    seek
}
fn sat(x: f32) -> f32 {
    x.clamp(0., 1.)
}
pub fn edit(
    ui: &mut Ui,
    e: &mut Liquid,
    i: usize,
    len: usize,
    scene: &crate::mesh::Scene,
) -> Option<usize> {
    let mut seek = None;
    let mut base = Liquid::new(e.kind);
    ui.horizontal_wrapped(|ui| {
        ui.label("流体");
        ui.selectable_value(&mut e.hydro.engine, Engine::Sph, "SPH");
        ui.selectable_value(&mut e.hydro.engine, Engine::Flip, "GPU FLIP");
        ui.selectable_value(&mut e.hydro.engine, Engine::Apic, "GPU APIC");
        if ui.small_button("精细液面").clicked() {
            e.detail(true);
        }
    });
    ui.label(
        RichText::new(format!("{}  ·  源帧 {i}", e.kind.label()))
            .strong()
            .color(ACCENT),
    );
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().interact_size.x = 23.;
        ui.spacing_mut().item_spacing.x = 4.;
        ui.checkbox(&mut e.show_surface, "水面");
        ui.checkbox(&mut e.collision, "刚体碰撞")
            .on_hover_text("对水滴启用网格障碍及已开启液体碰撞的程序化碰撞体");
        ui.label("水色");
        ui.color_edit_button_srgb(&mut e.color);
        ui.label("白沫");
        ui.color_edit_button_srgb(&mut e.crest);
    });
    ui.horizontal_wrapped(|ui| {
        ui.label("喷射时长");
        ui.add(
            DragValue::new(&mut e.duration)
                .range(1..=MAX_FRAMES as u32)
                .suffix(" 帧"),
        );
        if ui.small_button("↺").clicked() {
            e.duration = base.duration;
        }
    });
    if e.kind == Kind::Stream {
        egui::ComboBox::from_id_salt("liquid-source")
            .width(205.)
            .truncate()
            .selected_text(e.source.as_ref().map_or("圆形喷口", |s| s.mesh.as_str()))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut e.source, None, "圆形喷口");
                for c in scene
                    .enabled()
                    .filter(|c| c.role != crate::mesh::Role::Solid)
                {
                    let name = &c.mesh.name;
                    let active = e.source.as_ref().is_some_and(|s| &s.mesh == name);
                    if ui.selectable_label(active, name).clicked() && !active {
                        e.source = Some(Source {
                            mesh: name.clone(),
                            normals: true,
                            inherit: 0.5,
                        });
                    }
                }
                ui.small("可选用已启用的发射网格，按三角面面积分配水滴。");
            });
        if let Some(source) = &mut e.source {
            if source.find(scene).is_none() {
                ui.colored_label(Color32::LIGHT_RED, "未找到唯一的同名发射网格，已暂停出水。");
            }
            ui.checkbox(&mut source.normals, "沿面法线喷射");
            ui.horizontal(|ui| {
                ui.add(
                    Slider::new(&mut source.inherit, 0.0..=2.)
                        .text("继承速度")
                        .clamping(egui::SliderClamping::Edits),
                );
                if ui.small_button("↺").clicked() {
                    source.inherit = 0.5;
                }
            });
            ui.small("网格关键帧的发射强度控制流速，设为 0 时停喷。");
        } else {
            ui.horizontal_wrapped(|ui| {
                ui.label("喷口");
                for k in &mut e.nozzle {
                    ui.add(DragValue::new(k).speed(0.005).range(-3.0..=3.));
                }
            });
        }
    }
    let mut group = |ui: &mut Ui, e: &mut Liquid, base: &mut Liquid, keys: &[&str]| {
        for &key in keys {
            if matches!(key, "heading" | "pitch")
                && (e.kind != Kind::Stream || e.source.as_ref().is_some_and(|s| s.normals))
            {
                continue;
            }
            if matches!(key, "depth" | "bubbles") && e.kind != Kind::Underwater {
                continue;
            }
            if let Some(k) = line(ui, e, base, i, len, key) {
                seek = Some(k);
            }
        }
    };
    group(
        ui,
        e,
        &mut base,
        &[
            "speed",
            "radius",
            "spread",
            "depth",
            "heading",
            "pitch",
            "gravity",
            "turbulence",
            "waves",
            "foam",
            "mist",
            "bubbles",
            "glint",
            "opacity",
        ],
    );
    ui.collapsing("流体与材质", |ui| {
        group(
            ui,
            e,
            &mut base,
            &[
                "drag",
                "viscosity",
                "tension",
                "pressure",
                "buoyancy",
                "damping",
                "secondary",
                "spray",
                "flash",
                "clarity",
                "thickness",
            ],
        );
        ui.horizontal_wrapped(|ui| {
            ui.label("风场");
            for k in &mut e.wind {
                ui.add(DragValue::new(k).speed(0.02).range(-4.0..=4.));
            }
        });
    });
    ui.collapsing("液体精度", |ui| {
        ui.horizontal(|ui| {
            for (name, ratio, n, s) in [
                ("草稿", 0.37, 112, 1),
                ("标准", 1., 192, 2),
                ("精细", 2.15, 288, 3),
                ("极高", 3.6, 384, 4),
            ] {
                if ui.button(name).clicked() {
                    e.count = ((base.count as f32 * ratio) as u32).clamp(128, 48000);
                    e.cells = n;
                    e.substeps = s;
                }
            }
        });
        ui.add(
            DragValue::new(&mut e.count)
                .range(128..=48_000)
                .prefix("发射粒子  ")
                .speed(50.),
        );
        ui.add(
            DragValue::new(&mut e.cells)
                .range(64..=384)
                .prefix("水面单边网格  "),
        );
        ui.add(
            DragValue::new(&mut e.substeps)
                .range(1..=5)
                .prefix("每帧子步  "),
        );
        ui.weak("独立于火烟精度。调整粒子量与子步数会重新计算水体。");
    });
    ui.collapsing("额外水面冲量", |ui| {
        let mut remove = None;
        for (n, v) in e.pulses.iter_mut().enumerate() {
            ui.push_id(n, |ui| {
                ui.horizontal(|ui| {
                    ui.add(
                        DragValue::new(&mut v.frame)
                            .clamp_existing_to_range(false)
                            .range(0..=len - 1)
                            .prefix("F"),
                    );
                    for k in &mut v.position {
                        ui.add(DragValue::new(k).range(-2.0..=2.0).speed(0.005));
                    }
                    if ui.small_button("删").clicked() {
                        remove = Some(n)
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    ui.add(
                        DragValue::new(&mut v.radius)
                            .range(0.006..=0.85)
                            .speed(0.005)
                            .prefix("半径 "),
                    );
                    ui.add(
                        DragValue::new(&mut v.energy)
                            .range(-6.0..=6.)
                            .speed(0.02)
                            .prefix("冲量 "),
                    );
                    ui.add(
                        DragValue::new(&mut v.splash)
                            .range(0.0..=3.)
                            .speed(0.02)
                            .prefix("水花 "),
                    );
                    ui.add(
                        DragValue::new(&mut v.froth)
                            .range(0.0..=5.)
                            .speed(0.02)
                            .prefix("白沫 "),
                    );
                });
            });
        }
        if let Some(k) = remove {
            e.pulses.remove(k);
        }
        if e.pulses.len() < 32 && ui.button("＋ 在此帧触发水波").clicked() {
            e.pulses.push(Pulse {
                frame: i,
                ..Default::default()
            })
        }
    });
    seek
}
