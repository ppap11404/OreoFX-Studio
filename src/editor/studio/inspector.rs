// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use crate::{fluid::Fluid, layers::Jet};
fn pose_edit(ui: &mut Ui, s: &mut Strip, index: usize, jet: bool, auto: &mut bool) {
    let mut pose = s.pose_at(index);
    let before = pose;
    let keyed = s.keys.contains_key(&index);
    ui.horizontal(|ui| {
        ui.spacing_mut().button_padding.x = 5.;
        if ui
            .selectable_label(
                keyed,
                if keyed {
                    "◆ 移除键"
                } else {
                    "◇ 添加键"
                },
            )
            .clicked()
        {
            if keyed {
                s.keys.remove(&index);
            } else {
                s.keys.insert(index, pose);
            }
        }
        ui.checkbox(auto, "自动键");
        ui.label(RichText::new(format!("局部 F{index}")).color(MUTED).small());
        if !s.keys.is_empty()
            && ui
                .small_button("清空")
                .on_hover_text("保留当前值，移除全部变换键")
                .clicked()
        {
            s.pose = pose;
            s.keys.clear();
        }
    });
    vector(ui, "位置", &mut pose.position, 16., [0.; 3]);
    vector(ui, "旋转", &mut pose.rotation, 7200., [0.; 3]);
    scalar(ui, "缩放", &mut pose.scale, 0.01, 16., 1.);
    scalar(
        ui,
        if jet { "喷射量" } else { "不透明度" },
        &mut pose.opacity,
        0.,
        1.,
        1.,
    );
    scalar(
        ui,
        if jet { "发射增益" } else { "亮度" },
        &mut pose.gain,
        0.,
        10.,
        1.,
    );
    ui.horizontal(|ui| {
        if !jet {
            ui.label("染色");
            ui.color_edit_button_srgb(&mut pose.tint);
            if Controls::reset_button(ui, pose.tint != [255; 3], "还原白色".into()) {
                pose.tint = [255; 3];
            }
        }
        ui.spacing_mut().button_padding.x = 4.;
        ui.selectable_value(&mut pose.ease, Ease::Smooth, "平滑");
        ui.selectable_value(&mut pose.ease, Ease::Linear, "线性");
        ui.selectable_value(&mut pose.ease, Ease::Hold, "保持");
    });
    if before != pose {
        if keyed || *auto || !s.keys.is_empty() {
            s.keys.insert(index, pose);
        } else {
            s.pose = pose;
        }
    }
    if !s.keys.is_empty() {
        note(ui, "已启用动画，调整变换会在当前帧写入关键帧。");
    }
}
fn timing(
    ui: &mut Ui,
    s: &mut Strip,
    len: usize,
    scene: usize,
    source: usize,
    particle: bool,
    jet: bool,
) {
    ui.horizontal(|ui| {
        ui.label("入点");
        let mut start = s.start;
        if ui
            .add(
                DragValue::new(&mut start)
                    .range(0..=len - 1)
                    .clamp_existing_to_range(false),
            )
            .changed()
        {
            s.start = start;
            if let Some(end) = &mut s.end {
                *end = (*end).max(start);
            }
        }
        ui.label("出点");
        let mut end = s.last(len).max(s.start);
        if ui
            .add(DragValue::new(&mut end).range(s.start..=len.max(s.start + 1) - 1))
            .changed()
        {
            s.end = Some(end);
        }
        if ui
            .small_button("全长")
            .on_hover_text("恢复整段，入点为 0，出点跟随主时间轴")
            .clicked()
        {
            s.start = 0;
            s.end = None;
            s.trim = 0;
        }
    });
    ui.horizontal(|ui| {
        ui.label("淡入");
        ui.add(
            DragValue::new(&mut s.fade_in)
                .range(0..=MAX_FRAMES - 1)
                .suffix(" 帧"),
        );
        ui.label("淡出");
        ui.add(
            DragValue::new(&mut s.fade_out)
                .range(0..=MAX_FRAMES - 1)
                .suffix(" 帧"),
        );
    });
    if jet {
        return;
    }
    ui.horizontal(|ui| {
        ui.label("源偏移");
        ui.add(
            DragValue::new(&mut s.trim)
                .range(0..=MAX_FRAMES - 1)
                .suffix(" 帧"),
        );
        ui.checkbox(&mut s.reverse, "倒放");
        ui.checkbox(&mut s.repeat, "重复");
    });
    if particle {
        ui.horizontal(|ui| {
            ui.label("粒子源长");
            let mut value = source;
            if ui
                .add(
                    DragValue::new(&mut value)
                        .range(1..=MAX_FRAMES)
                        .suffix(" 帧"),
                )
                .changed()
            {
                s.source_frames = Some(value);
            }
            if ui.small_button("跟随剪辑").clicked() {
                s.source_frames = None;
            }
        });
    }
    scalar(ui, "基础速度", &mut s.speed, 0., 10., 1.);
    let local = s.local(scene).min(s.length(len).saturating_sub(1));
    let mut percent = s.rate.sample(local as f32).round() as u16;
    ui.add_enabled_ui(s.covers(scene, len), |ui| {
        ui.horizontal(|ui| {
            ui.label("变速键");
            let at = s.rate.has(local);
            if ui
                .add(DragValue::new(&mut percent).range(0..=1000).suffix(" %"))
                .changed()
            {
                s.rate.set(local, percent, s.rate.ease(local));
            }
            if ui.small_button(if at { "删键" } else { "加键" }).clicked() {
                if at {
                    s.rate.remove(local);
                } else {
                    s.rate.set(local, percent, Ease::Smooth);
                }
            }
            if ui.small_button("清空").clicked() {
                s.rate = Default::default();
            }
            ui.label(RichText::new(format!("F{local}")).small().color(MUTED));
        })
    });
    if s.rate.frames().next().is_some() {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.), Sense::hover());
        let paint = ui.painter_at(r);
        paint.rect_filled(r, 4, BASE);
        let duration = s.length(len).saturating_sub(1).max(1) as f32;
        let max = s
            .rate
            .keys()
            .iter()
            .map(|k| k.percent)
            .max()
            .unwrap_or(100)
            .max(125) as f32;
        let xy = |t: f32, v: f32| {
            pos2(
                r.left() + 3. + t / duration * (r.width() - 6.),
                r.bottom() - 3. - v / max * (r.height() - 6.),
            )
        };
        paint.line_segment([xy(0., 100.), xy(duration, 100.)], Stroke::new(1., CARD));
        let points = (0..=128)
            .map(|i| {
                let k = duration * i as f32 / 128.;
                xy(k, s.rate.sample(k))
            })
            .collect::<Vec<_>>();
        paint.add(Shape::line(points, Stroke::new(1.5, HOT)));
        for k in s.rate.keys() {
            paint.circle_filled(xy(k.frame as f32, k.percent as f32), 3., TEXT);
        }
        paint.vline(xy(local as f32, 0.).x, r.y_range(), Stroke::new(1., TEXT));
    }
    note(
        ui,
        format!(
            "源帧 {} / {}  ·  速度键按时间累计，100% 为原速",
            s.source_time(s.start + local, source),
            source - 1
        ),
    );
}

impl Editor {
    pub(in crate::editor) fn studio_properties(&mut self, ui: &mut Ui) {
        if let Some(hold) = &self.p.stack.hold {
            let mut release = false;
            ui.collapsing(format!("已保护 {} 个区域", hold.regions.len()), |ui| {
                for r in &hold.regions {
                    let label = match r.channel {
                        crate::preserve::Channel::Pixels => "完整画面",
                        crate::preserve::Channel::Alpha => "透明度",
                        crate::preserve::Channel::Color => "颜色",
                        crate::preserve::Channel::Smoke => "烟雾",
                        crate::preserve::Channel::Fire => "亮焰",
                    };
                    ui.label(format!("F{}–{}  {label}", r.first, r.last))
                        .on_hover_text(format!("范围 {:?}  羽化 {:.0}%", r.rect, r.feather * 100.));
                }
                release = ui.button("解除区域保护").clicked();
            });
            if release {
                self.p.stack.hold = None;
            }
        }
        let id = self.studio.active;
        let output = self.playhead;
        let head = self.p.pose_head(id, output);
        let len = self.p.frames;
        let source = self.p.layer_source_length(id);
        let kind = self.p.stack.layer(id).map(|l| &l.content);
        let jet = matches!(kind, Some(Content::Jet(_)));
        let particle = matches!(kind, Some(Content::Particles(_) | Content::Liquid(_)));
        let Some(strip) = self.p.stack.get(id) else {
            return;
        };
        let visible = if id == 0 {
            self.p.stack.base_active()
        } else {
            self.p.stack.active(strip)
        };
        let covered = strip.covers(head, len)
            && (!jet || self.p.stack.base.covers(self.p.source_head(output), len));
        let nearest = if covered {
            None
        } else {
            self.p.nearest_strip_output(strip, output)
        };
        let simple = id == 0
            && !self.studio.layers
            && self.p.stack.layers.is_empty()
            && strip.enabled
            && !strip.locked
            && strip.start == 0
            && strip.end.is_none()
            && strip.trim == 0
            && !strip.reverse
            && !strip.repeat
            && strip.speed == 1.
            && strip.rate.keys().is_empty()
            && strip.keys.is_empty()
            && strip.pose == crate::layers::Pose::default();
        if !simple {
            let strip = self.p.stack.get_mut(id).unwrap();
            ui.horizontal(|ui| {
                ui.spacing_mut().button_padding.x = 6.;
                ui.selectable_value(&mut self.studio.view, 0, "内容");
                ui.selectable_value(&mut self.studio.view, 1, "变换");
                ui.selectable_value(&mut self.studio.view, 2, "时间");
                if ui.button("后期").clicked() {
                    self.studio.post = true;
                }
                if icon(ui, strip.locked, "锁", "锁定或解锁图层") {
                    strip.locked = !strip.locked;
                }
            });
            ui.add_enabled_ui(!strip.locked, |ui| {
                ui.horizontal(|ui| {
                    let mut name = strip.name.clone();
                    if ui
                        .add(
                            TextEdit::singleline(&mut name)
                                .char_limit(100)
                                .desired_width(143.),
                        )
                        .changed()
                        && !name.trim().is_empty()
                    {
                        strip.name = name;
                    }
                    if !jet {
                        ComboBox::from_id_salt(("blend", id))
                            .width(93.)
                            .selected_text(strip.blend.name())
                            .show_ui(ui, |ui| {
                                for b in Blend::ALL {
                                    ui.selectable_value(&mut strip.blend, b, b.name());
                                }
                            });
                    }
                });
            });
            if !visible {
                ui.horizontal_wrapped(|ui| {
                    if !strip.enabled {
                        note(ui, "图层已隐藏");
                        if ui.small_button("显示此层").clicked() {
                            strip.enabled = true;
                        }
                    } else {
                        note(ui, "其他层正在独显");
                        if ui.small_button("加入独显").clicked() {
                            strip.solo = true;
                        }
                    }
                });
            }
            if jet {
                note(ui, format!("共享主流体时钟   ·   源帧 F{head}"));
            }
            if !covered {
                ui.horizontal_wrapped(|ui| {
                    if let Some(dest) = nearest {
                        note(ui, "播放头在剪辑外");
                        if ui.small_button(format!("跳到 F{dest}")).clicked() {
                            self.playing = false;
                            self.seek(dest)
                        }
                    } else {
                        note(ui, "剪辑不在播放区间内");
                    }
                    if ui.small_button("调整时间").clicked() {
                        self.studio.view = 2;
                    }
                    if id == 0 && ui.small_button("全局镜头").clicked() {
                        self.tab = 2;
                        self.studio.view = 0;
                    }
                });
            }
            ui.separator();
        }
        let locked = self.p.stack.get(id).is_some_and(|s| s.locked);
        if locked {
            ui.horizontal(|ui| {
                ui.label(RichText::new("图层已锁定").color(HOT));
                if ui.button("解锁").clicked() {
                    self.p.stack.get_mut(id).unwrap().locked = false;
                }
            });
        }
        ui.add_enabled_ui(!locked, |ui| {
            let strip = self.p.stack.get_mut(id).unwrap();
            let index = strip.local(head);
            if self.studio.view == 1 && !simple {
                title(
                    ui,
                    if jet {
                        "发射位置与强度"
                    } else {
                        "图层变换"
                    },
                );
                ui.add_enabled_ui(covered, |ui| {
                    pose_edit(ui, strip, index, jet, &mut self.studio.auto_key)
                });
                note(ui, "Y 向上，角度单位为度。变换不会转动世界光源。");
            } else if self.studio.view == 2 && !simple {
                title(ui, "剪辑与播放");
                timing(ui, strip, len, head, source, particle, jet);
                if ui.button("整体缩放时间轴…").clicked() {
                    self.studio.change_length = Some(len);
                }
            } else {
                if !covered && (id != 0 || self.tab != 2) {
                    note(ui, "在剪辑内编辑内容或设置关键帧。");
                    return;
                }
                self.layer_content(ui, id, head, source);
            }
        });
        if !simple && (id != 0 || self.studio.view != 0) {
            ui.separator();
            ui.horizontal(|ui| {
                ui.label("工程帧数");
                let mut n = self.p.frames;
                if ui
                    .add_enabled(
                        !self.p.stack.base.locked,
                        DragValue::new(&mut n).range(8..=MAX_FRAMES),
                    )
                    .changed()
                {
                    self.p.resize(n);
                    self.playing = false;
                }
                ComboBox::from_id_salt("master-grid")
                    .width(98.)
                    .selected_text(format!("输出 {}³", self.p.grid))
                    .show_ui(ui, |ui| {
                        for g in GRIDS {
                            ui.selectable_value(&mut self.p.grid, g, format!("模拟 {g}³"));
                        }
                    });
            });
        }
        quality(ui, &mut self.p.stack.draft, self.p.grid);
        if ui.button("后期、循环与运动模糊…").clicked() {
            self.studio.post = true;
        }
    }
    fn layer_content(&mut self, ui: &mut Ui, id: u32, head: usize, source: usize) {
        if id != 0 && !self.p.shared_source(id) {
            let strip = self.p.stack.get_mut(id).unwrap();
            ui.horizontal(|ui| {
                ui.label("图层种子");
                ui.add(DragValue::new(&mut strip.seed).range(0..=999999));
                if ui.small_button("换一个").clicked() {
                    strip.seed = (strip.seed * 73 + 17197) % 1_000_000;
                }
            });
        }
        let local = self.p.stack.get(id).unwrap().source_time(head, source);
        match self.p.stack.layer_mut(id).map(|l| &mut l.content) {
            Some(Content::Jet(j)) => {
                title(ui, "共享发射源");
                note(
                    ui,
                    "注入主流体，与其他源共同翻卷、混合。编辑变换键来移动源或改变强度。",
                );
                let d = Jet::default();
                scalar(ui, "半径", &mut j.radius, 0.001, 2., d.radius);
                scalar(ui, "浓度", &mut j.density, 0., 10., d.density);
                scalar(ui, "温度", &mut j.heat, 0., 10., d.heat);
                scalar(ui, "燃料", &mut j.fuel, 0., 10., d.fuel);
                vector(ui, "速度", &mut j.velocity, 1., d.velocity);
                scalar(ui, "扰动", &mut j.turbulence, 0., 10., d.turbulence);
                scalar(ui, "涡旋", &mut j.swirl, -10., 10., d.swirl);
                ui.add_enabled_ui(!self.p.stack.base.locked, |ui| {
                    ui.checkbox(&mut self.p.fluid.jets_only, "主流体仅用自定义发射源");
                });
                if !self.p.solver() {
                    note(ui, "请在主效果开启流体烟火并关闭解析蘑菇云。");
                }
            }
            Some(Content::Liquid(e)) => {
                if let Some(frame) = crate::liquid::edit(ui, e, local, source, &self.p.scene)
                    && let Some(at) = self.p.layer_output_head(
                        self.p.stack.get(id).unwrap(),
                        source,
                        frame,
                        self.playhead,
                    )
                {
                    self.playing = false;
                    self.seek(at);
                }
            }
            Some(Content::Particles(e)) => {
                if let Some(frame) = crate::particles::edit(ui, e, &mut self.status, local, source)
                    && let Some(at) = self.p.layer_output_head(
                        self.p.stack.get(id).unwrap(),
                        source,
                        frame,
                        self.playhead,
                    )
                {
                    self.playing = false;
                    self.seek(at);
                }
            }
            Some(Content::Vdb(v)) => {
                title(ui, "烘焙体积");
                ui.label(&v.name);
                note(
                    ui,
                    format!(
                        "{}³  ·  {} 帧  ·  {:.2} MiB 已内嵌",
                        v.grid,
                        v.len(),
                        v.encoded_size() as f32 / 1048576.
                    ),
                );
                note(ui, format!("源帧 F{local}。使用主效果的光照和烟火颜色。"));
                note(ui, "在变换页独立调节亮度和染色。");
            }
            Some(Content::Effect(_)) | None => self.with_local_time(ui, false),
        }
    }
    pub(in crate::editor) fn with_local_time(&mut self, ui: &mut Ui, curve: bool) {
        let id = self.studio.active;
        let output = self.playhead;
        let scene = self.p.source_head(output);
        let len = self.p.frames;
        let Some(strip) = self.p.stack.get(id).cloned() else {
            return;
        };
        let camera = id == 0
            && (curve || self.tab == 2)
            && self.curve.open
            && camera_channel(self.curve.channel);
        let source = self.p.layer_source_length(id);
        let covered = camera || strip.covers(scene, len);
        let local = if camera {
            scene
        } else {
            strip.source_time(scene, source)
        };
        if curve {
            if !covered {
                ui.horizontal_wrapped(|ui| {
                    if let Some(dest) = self.p.nearest_strip_output(&strip, output) {
                        note(ui, "当前帧在剪辑外，曲线暂时只读。");
                        if ui.small_button(format!("跳到 F{dest}")).clicked() {
                            self.playing = false;
                            self.seek(dest);
                        }
                    } else {
                        note(ui, "当前剪辑不在播放区间内。请先调整剪辑时间。");
                    }
                });
                if self.playhead != output {
                    return;
                }
            } else if self.p.stack.backwards
                || self.p.stack.loop_blend > 0
                || self.p.stack.post.shutter > 0.
                || !camera
                    && (strip.start != 0
                        || strip.end.is_some()
                        || strip.reverse
                        || strip.repeat
                        || strip.trim != 0
                        || strip.speed != 1.
                        || !strip.rate.keys().is_empty()
                        || source != len)
            {
                note(
                    ui,
                    if camera {
                        format!("输出 F{output}   ·   全局镜头 F{scene}")
                    } else {
                        format!("输出 F{output}   ·   场景 F{scene}   ·   源帧 F{local}")
                    },
                );
            }
        }
        let reachable = curve.then(|| self.p.curve_frames((!camera).then_some((&strip, source))));
        let parent = if id == 0 {
            None
        } else if let Some(Content::Effect(e)) = self.p.stack.layer(id).map(|l| &l.content) {
            let child = (**e).clone();
            Some(std::mem::replace(&mut self.p, child))
        } else {
            self.curve.open = false;
            self.studio.tracks = true;
            note(ui, "该图层的参数键位于右侧面板。");
            return;
        };
        // Keep the output occurrence as well as the source coordinate. A
        // cancelled drag must go back to the same turn of a repeating strip.
        self.playhead = local;
        let mut anchor = output;
        if let Some(reachable) = reachable {
            ui.add_enabled_ui(!strip.locked && covered && !reachable.is_empty(), |ui| {
                anchor = self.curve_panel(ui, &reachable, output);
            });
        } else {
            self.effect_controls(ui, id != 0, scene);
        }
        let seek = self.playhead;
        self.playhead = output;
        if let Some(parent) = parent {
            let edited = std::mem::replace(&mut self.p, parent);
            let other_solvers = self
                .p
                .stack
                .layers
                .iter()
                .filter(|l| l.strip.id != id && l.solver())
                .count();
            if let Some(Content::Effect(e)) = self.p.stack.layer_mut(id).map(|l| &mut l.content) {
                if !strip.locked && edited != **e {
                    if edited.solver() && other_solvers >= crate::layers::MAX_SOLVERS {
                        self.status =
                            "独立体积层已满，请先删除一个独立烟火层，或改用共享发射源。".into();
                        return;
                    }
                    if !edited.valid() {
                        self.status = "该组参数超出图层限制，已保留原内容。".into();
                        return;
                    }
                    **e = edited;
                }
            }
        }
        if (seek != local || anchor != output) && covered && !strip.locked {
            let at = if camera {
                Some(self.p.output_head(seek, anchor))
            } else {
                self.p
                    .layer_output_head(&strip, self.p.layer_source_length(id), seek, anchor)
            };
            if let Some(at) = at {
                self.seek(at);
            }
        }
    }
}
fn camera_channel(index: usize) -> bool {
    matches!(index, 12 | 13 | 23 | 24 | 73)
}
pub(in crate::editor) fn fluid_knobs(
    ui: &mut Ui,
    controls: &mut Controls<'_>,
    v: &mut Fluid,
    sub: bool,
) {
    let d = Fluid::default();
    macro_rules! channel {
        ($ui:expr,$i:expr,$label:literal,$field:ident,$min:expr,$max:expr) => {
            controls.slider($ui, $i, $label, &mut v.$field, d.$field, $min, $max)
        };
    }
    ui.checkbox(&mut v.advanced, "高阶流体求解")
        .on_hover_text("更少输运耗散，多尺度涡量、氧气消耗和多次光散射。启用后会重新计算。");
    if v.advanced {
        ui.collapsing("精度、涡量和散射", |ui| {
            channel!(ui, 92, "平流修正", transport, 0., 1.);
            channel!(ui, 93, "涡量级联", cascade, 0., 2.);
            channel!(ui, 94, "氧气混合", mixing, 0., 2.);
            channel!(ui, 95, "多次散射", scattering, 0., 2.);
            channel!(ui, 96, "细节重建", reconstruction, 0., 2.);
            ui.checkbox(&mut v.sparse, "渲染时跳过空区");
        });
    }
    ui.collapsing("燃烧、空气与冷却", |ui| {
        channel!(ui, 74, "燃料", fuel, 0., 6.);
        channel!(ui, 75, "温度", heat, 0., 6.);
        channel!(ui, 76, "燃速", burn, 0., 6.);
        channel!(ui, 91, "含氧量", oxygen, 0., 5.);
        channel!(ui, 77, "冷却", cool, 0., 6.);
        channel!(ui, 78, "热膨胀", expansion, 0., 6.);
        if !sub {
            ui.checkbox(&mut v.jets_only, "关闭内置喷发，仅用自定义源");
        } else if v.jets_only && ui.button("该层无共享源，恢复内置喷发").clicked() {
            v.jets_only = false;
        }
    });
    ui.collapsing("局部风场与湍流", |ui| {
        channel!(ui, 79, "湍流", eddy, 0., 8.);
        channel!(ui, 80, "旋转", swirl, -8., 8.);
        channel!(ui, 81, "半径", radius, 0.01, 3.);
        for (i, label) in ["中心 X", "中心 Y", "中心 Z"].iter().enumerate() {
            controls.slider(ui, 82 + i, label, &mut v.center[i], d.center[i], -2., 2.);
        }
        for (i, label) in ["风力 X", "风力 Y", "风力 Z"].iter().enumerate() {
            controls.slider(ui, 85 + i, label, &mut v.wind[i], 0., -8., 8.);
        }
        vector(ui, "涡轴", &mut v.axis, 1., d.axis);
    });
    ui.collapsing("微结构与体积光", |ui| {
        channel!(ui, 88, "细节", micro, 0., 5.);
        channel!(ui, 89, "内反射", bounce, 0., 5.);
        channel!(ui, 90, "柔影", penumbra, 0., 4.);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::Track;

    #[test]
    #[ignore = "requires a GPU"]
    fn local_panel_edits_camera_source_and_secondary_keys_without_changing_output_time() {
        let mut p = Project::default();
        p.grid = 128;
        p.resize(96);
        p.stack.backwards = true;
        p.stack.base.start = 30;
        p.stack.base.end = Some(68);
        p.stack.base.trim = 7;
        p.stack.base.reverse = true;
        p.first = 8;
        p.last = 70;
        let child = p.add_layer("fire", 0).unwrap();
        let layer = p.stack.layer_mut(child).unwrap();
        layer.strip.start = 31;
        layer.strip.speed = 0.5;
        let Content::Effect(effect) = &mut layer.content else {
            unreachable!()
        };
        effect.curves[0] = Track::shape(&[(18, 90), (28, 101)]);
        let base = Track::shape(&[(28, 100), (51, 120), (67, 130)]);
        p.curves[12] = base.clone();
        p.curves[0] = base;
        let ctx = Context::default();
        let mut editor = Editor::new(&ctx, None, p, None);
        editor.playing = false;
        editor.seek(28);
        editor.curve.open = true;
        let delete = |app: &mut Editor, channel| {
            app.curve.channel = channel;
            for pressed in [true, false] {
                let raw = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1366., 768.))),
                    events: vec![Event::Key {
                        key: Key::Delete,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: Modifiers::NONE,
                    }],
                    ..Default::default()
                };
                let _ = ctx.run_ui(raw, |ui| app.with_local_time(ui, true));
            }
        };
        delete(&mut editor, 12);
        assert!(!editor.p.curves[12].has(67));
        assert!(editor.p.curves[12].has(51));
        delete(&mut editor, 0);
        assert!(!editor.p.curves[0].has(51));
        assert!(editor.p.curves[0].has(67));
        assert_eq!(
            (editor.p.first, editor.p.last, editor.playhead),
            (8, 70, 28)
        );
        editor.focus_layer(child);
        editor.p.stack.get_mut(child).unwrap().locked = true;
        let locked = editor.p.clone();
        delete(&mut editor, 0);
        assert!(editor.p == locked);
        editor.p.stack.get_mut(child).unwrap().locked = false;
        delete(&mut editor, 0);
        let layer = editor.p.stack.layer(child).unwrap();
        let Content::Effect(effect) = &layer.content else {
            unreachable!()
        };
        assert!(!effect.curves[0].has(18));
        assert!(effect.curves[0].has(28));
        editor.seek(70);
        let before = editor.p.clone();
        delete(&mut editor, 0);
        assert!(editor.p == before);
        assert_eq!(
            (editor.p.first, editor.p.last, editor.playhead),
            (8, 70, 70)
        );
        assert!(editor.p.valid());
    }
}
