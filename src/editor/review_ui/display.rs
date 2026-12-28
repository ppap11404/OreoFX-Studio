// SPDX-License-Identifier: GPL-3.0-only
use super::*;

fn small(s: impl Into<String>, color: Color32) -> RichText {
    RichText::new(s).size(12.).color(color)
}
fn panel(m: i8) -> Frame {
    Frame::new().fill(PANEL).inner_margin(m)
}
fn badge(paint: &Painter, r: Rect, text: &str, tone: Color32) {
    let w = 18. + text.chars().count() as f32 * 7.4;
    let rect = Rect::from_min_size(r.min + vec2(8., 8.), vec2(w, 22.));
    paint.rect_filled(rect, 5, Color32::from_black_alpha(166));
    paint.text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::monospace(12.),
        tone,
    );
}
fn dims(c: &Card) -> String {
    format!(
        "{:.0} × {:.0}",
        c.stats["width_px"].as_f64().unwrap_or(0.),
        c.stats["height_px"].as_f64().unwrap_or(0.)
    )
}
fn state_label(action: &str) -> &'static str {
    match action {
        "select" => "已选中",
        "keep" => "保留",
        "reject" => "略过",
        "adjust" => "待细调",
        "note" => "已备注",
        _ => "",
    }
}
impl Page {
    pub(super) fn list(&mut self, ui: &mut Ui) {
        let compact = ui.available_width() < 196.;
        ui.horizontal(|ui| {
            ui.heading("候选");
            ui.label(small(
                format!("{:02} / {:02}", self.g.cards.len(), self.g.planned),
                MUTED,
            ));
        });
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.picks_only, false, "全部");
            ui.selectable_value(
                &mut self.picks_only,
                true,
                format!("推荐 {}", self.g.top.len()),
            );
        });
        ui.add_space(3.);
        let rows = if self.picks_only {
            self.g.top.clone()
        } else {
            self.g.ranking.clone()
        };
        ScrollArea::vertical()
            .id_salt("candidate-list")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (idx, id) in rows.iter().enumerate() {
                    let Ok(c) = self.g.find(id) else { continue };
                    let (rect, response) = ui.allocate_exact_size(
                        vec2(ui.available_width(), if compact { 63. } else { 77. }),
                        Sense::click(),
                    );
                    if !ui.is_rect_visible(rect) {
                        continue;
                    }
                    let (b, a) = (self.b == *id, self.a == *id);
                    let paint = ui.painter();
                    let color = if b {
                        HOT
                    } else if a {
                        GREEN
                    } else {
                        MUTED
                    };
                    paint.rect_filled(
                        rect,
                        7,
                        if b {
                            Color32::from_rgb(61, 44, 36)
                        } else if response.hovered() {
                            CARD
                        } else {
                            BASE
                        },
                    );
                    if a || b {
                        paint.rect_stroke(rect, 7, Stroke::new(1.4, color), StrokeKind::Inside);
                    }
                    if !self.cards.contains_key(id)
                        && let Ok(img) = c.still(&self.dir, self.g.width)
                    {
                        self.cards.insert(
                            id.clone(),
                            texture(ui.ctx(), &format!("poster-{}-{id}", self.g.run), &img),
                        );
                    }
                    let side = rect.height() - 10.;
                    let pic = Rect::from_min_size(rect.min + vec2(5., 5.), Vec2::splat(side));
                    paint.rect_filled(pic, 4, BG[0]);
                    if let Some(tex) = self.cards.get(id) {
                        paint.image(tex.id(), pic, uv(), Color32::WHITE);
                    }
                    let x = pic.max.x + 7.;
                    let center = rect.center().y;
                    let key = if b {
                        "B"
                    } else if a {
                        "A"
                    } else {
                        ""
                    };
                    let line = if key.is_empty() {
                        format!("{:02}  {id}", idx + 1)
                    } else {
                        format!("{key}    {id}")
                    };
                    paint.text(
                        pos2(x, center - 12.),
                        Align2::LEFT_CENTER,
                        line,
                        FontId::monospace(13.),
                        if a || b { color } else { TEXT },
                    );
                    let vote = self
                        .votes
                        .iter()
                        .find(|v| v.id == *id)
                        .map(|v| state_label(&v.action));
                    let tag = vote.unwrap_or_else(|| {
                        if !c.passed {
                            "注意"
                        } else if c.verified {
                            "复核"
                        } else if self.g.top.contains(id) {
                            "推荐"
                        } else {
                            "初选"
                        }
                    });
                    paint.text(
                        pos2(x, center + 10.),
                        Align2::LEFT_CENTER,
                        format!("{:.1}   {tag}", c.score),
                        FontId::proportional(12.),
                        if !c.passed {
                            ACCENT
                        } else if vote.is_some() {
                            GREEN
                        } else {
                            MUTED
                        },
                    );
                    let clicked = response
                        .on_hover_text(format!(
                            "{}   ·   {}³   ·   {} px\n点击切换 B，Shift + 点击设为 A",
                            c.label,
                            c.grid,
                            dims(c)
                        ))
                        .clicked();
                    if clicked {
                        self.choose(id, ui.input(|i| i.modifiers.shift))
                    }
                }
            });
    }

    pub(super) fn right(&mut self, ui: &mut Ui, status: &mut String) -> bool {
        let Ok(c) = self.g.find(&self.b).cloned() else {
            ui.weak("正在准备第一组预览…");
            return false;
        };
        let mut adopt = false;
        let w = ui.available_width();
        ui.horizontal(|ui| {
            ui.heading(RichText::new(&c.id).color(HOT));
            ui.add(Label::new(RichText::new(&c.label).strong()).truncate());
        });
        ui.add_space(5.);
        if ui
            .add_sized([w, 33.], action("采用并编辑"))
            .on_hover_text("将 B 载入编辑器并记录选择。可用 Ctrl + Z 恢复当前工程。")
            .clicked()
        {
            adopt = true
        }
        ui.add_space(5.);
        ui.separator();
        ScrollArea::vertical()
            .id_salt(("review-inspector", &c.id))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let mark = if !c.passed {
                        "需检查"
                    } else if c.verified {
                        "原精度采样"
                    } else {
                        "草稿采样"
                    };
                    ui.label(small(
                        format!("{}³  ·  {mark}", c.grid),
                        if c.passed { GREEN } else { ACCENT },
                    ));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(RichText::new(format!("{:.1} 分", c.score)).strong());
                    });
                });
                let n = |k: &str| c.stats[k].as_f64().unwrap_or(0.);
                let space = ui.available_width();
                ui.add(
                    ProgressBar::new(c.score as f32 / 100.)
                        .desired_width(space)
                        .desired_height(4.)
                        .fill(if c.passed { GREEN } else { ACCENT }),
                );
                ui.add_space(2.);
                for (name, value) in [
                    ("最大范围", format!("{} px", dims(&c))),
                    ("地面宽度", format!("{:.2} 格", n("width_tiles"))),
                    (
                        "覆盖峰值",
                        format!("F{:.0}  ·  {:.1}%", n("peak_frame"), n("coverage") * 100.),
                    ),
                    ("末帧 / 峰值", format!("{:.1}%", n("tail_ratio") * 100.)),
                ] {
                    ui.horizontal(|ui| {
                        ui.label(small(name, MUTED));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(RichText::new(value).size(13.));
                        });
                    });
                }
                if n("terms") > 0. {
                    ui.label(small(
                        format!(
                            "目标匹配 {:.0}%   ·   达标 {:.0} / {:.0}",
                            n("match"),
                            n("met"),
                            n("terms")
                        ),
                        if c.stats["all_met"] == true {
                            GREEN
                        } else {
                            ACCENT
                        },
                    ));
                }
                for note in c.notes.iter().take(2) {
                    ui.add(Label::new(small(note, if c.passed { MUTED } else { ACCENT })).wrap());
                }
                ui.collapsing("参数变化与检查详情", |ui| {
                    for note in c.notes.iter().skip(2) {
                        ui.label(small(note, MUTED));
                    }
                    if let Some(changes) = c.changes.as_object() {
                        for (key, value) in changes {
                            let base = self.g.cards[0].changes[key].as_f64().unwrap_or(0.);
                            let label = if key == "_seed" { "随机种子" } else { key };
                            let new = value.as_f64().unwrap_or(0.);
                            if key == "_seed" {
                                ui.label(small(format!("{label}   {new:.0}"), TEXT));
                            } else if (base - new).abs() > 0.00001 {
                                ui.label(small(format!("{label}    {base:.2} → {new:.2}"), TEXT));
                            }
                        }
                    }
                    ui.label(small("数值由采样帧估算。最终输出可再做整段检查。", MUTED));
                });
                ui.add_space(3.);
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(RichText::new("给 AI 的反馈").strong());
                    if let Some(last) = self.votes.iter().find(|v| v.id == self.b) {
                        ui.label(small(state_label(&last.action), GREEN))
                            .on_hover_text(&last.note);
                    }
                });
                let mut submit = None;
                ui.spacing_mut().item_spacing = vec2(4., 5.);
                ui.spacing_mut().button_padding = vec2(6., 4.);
                ui.horizontal_wrapped(|ui| {
                    for (word, command) in
                        [("选这版", "select"), ("保留", "keep"), ("略过", "reject")]
                    {
                        if ui.button(word).clicked() {
                            submit = Some(command)
                        }
                    }
                });
                let draft = self.drafts.entry(self.b.clone()).or_default();
                ui.horizontal_wrapped(|ui| {
                    for (i, (tag, text)) in review::ADJUSTMENTS.iter().enumerate() {
                        let on = draft.tags.iter().any(|t| t == tag);
                        if ui
                            .selectable_label(on, RichText::new(*text).size(12.))
                            .clicked()
                        {
                            draft
                                .tags
                                .retain(|k| k != tag && k != review::ADJUSTMENTS[i ^ 1].0);
                            if !on {
                                draft.tags.push(tag.to_string())
                            }
                        }
                    }
                });
                ui.add_sized(
                    [ui.available_width(), 53.],
                    TextEdit::multiline(&mut draft.body)
                        .char_limit(1200)
                        .hint_text("例如，保留 A 的余烟，沿用 B 的爆发节奏"),
                );
                if ui
                    .add_enabled(
                        !draft.body.trim().is_empty() || !draft.tags.is_empty(),
                        Button::new("记录调整意见"),
                    )
                    .clicked()
                {
                    submit = Some("adjust")
                }
                ui.label(small("反馈只写入此批次，供 AI 继续细调。", MUTED));
                if let Some(action) = submit {
                    match self.vote(action) {
                        Ok(m) => {
                            *status = m;
                            self.error.clear();
                        }
                        Err(e) => self.error = e,
                    }
                }
                if !self.votes.is_empty() {
                    ui.collapsing("反馈记录", |ui| {
                        for v in self.votes.iter().take(20) {
                            let tags = v
                                .tags
                                .iter()
                                .filter_map(|t| {
                                    review::ADJUSTMENTS.iter().find(|a| a.0 == t).map(|a| a.1)
                                })
                                .collect::<Vec<_>>()
                                .join(" · ");
                            ui.label(small(
                                format!("{}  {}   {tags}", v.id, state_label(&v.action)),
                                GREEN,
                            ));
                            if !v.note.is_empty() {
                                ui.label(small(&v.note, TEXT));
                            }
                        }
                    });
                }
            });
        adopt
    }

    pub(super) fn stage(&mut self, ui: &mut Ui, bg: &mut usize, ground: &mut bool) {
        let small_layout = ui.available_width() < 560.;
        let ctx = ui.ctx().clone();
        if !ctx.egui_wants_keyboard_input() {
            if ctx.input(|i| i.key_pressed(Key::Space)) {
                self.playback = !self.playback
            }
            if ctx.input(|i| i.key_pressed(Key::ArrowLeft)) {
                self.step(-1)
            }
            if ctx.input(|i| i.key_pressed(Key::ArrowRight)) {
                self.step(1)
            }
            if ctx.input(|i| i.key_pressed(Key::G)) {
                *ground = !*ground
            }
        }
        ui.spacing_mut().item_spacing.x = 5.;
        ui.spacing_mut().button_padding.x = if small_layout { 5. } else { 9. };
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.dual, false, "单看 B");
            ui.add_enabled_ui(!self.a.is_empty() && self.a != self.b, |ui| {
                ui.selectable_value(&mut self.dual, true, "A/B 对比");
            });
            if ui
                .button("固定为 A")
                .on_hover_text("将右侧选定方案固定到左侧，再从候选列表选另一版")
                .clicked()
            {
                self.a = self.b.clone();
                self.dual = false;
                self.follow = false;
            }
            ui.separator();
            ComboBox::from_id_salt("review-bg")
                .selected_text(BG_NAMES[*bg])
                .width(75.)
                .show_ui(ui, |ui| {
                    for (i, name) in BG_NAMES.iter().enumerate() {
                        ui.selectable_value(bg, i, *name);
                    }
                });
            ui.toggle_value(ground, "地格");
        });
        if self.g.state == "running" {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.add(Label::new(small(&self.g.message, ACCENT)).truncate());
                ui.checkbox(&mut self.follow, "跟随推荐");
            });
            ui.add(
                ProgressBar::new(self.g.cards.len() as f32 / self.g.planned.max(1) as f32)
                    .desired_height(5.)
                    .fill(ACCENT),
            );
        } else if self.g.state != "completed" || self.g.message == "已达到时间预算" {
            ui.label(small(&self.g.message, ACCENT));
        }
        if !self.error.is_empty() {
            ui.add(Label::new(small(&self.error, ACCENT)).truncate())
                .on_hover_text(&self.error);
        }
        if self.b.is_empty() {
            ui.centered_and_justified(|ui| ui.label("等待 AI 完成首个候选…"));
            return;
        }
        let ids = if self.dual && self.a != self.b {
            vec![(self.a.clone(), "A", GREEN), (self.b.clone(), "B", HOT)]
        } else {
            vec![(self.b.clone(), "B", HOT)]
        };
        let f = self.sample();
        let h = (ui.available_height() - 92.).max(130.);
        let w = ui.available_width();
        let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        let width = (w - 8. * (ids.len() as f32 - 1.)) / ids.len() as f32;
        let side = width.min(h - 42.).max(48.);
        for (i, (id, prefix, tone)) in ids.into_iter().enumerate() {
            let center = pos2(
                r.left() + width * 0.5 + i as f32 * (width + 8.),
                r.center().y - 10.,
            );
            let rect = Rect::from_center_size(center, Vec2::splat(side));
            let paint = ui.painter_at(r);
            paint.rect_filled(rect, 7, BG[*bg]);
            if *bg == 4 {
                let step = side / 24.;
                for y in 0..24 {
                    for x in 0..24 {
                        if (x + y) % 2 == 0 {
                            paint.rect_filled(
                                Rect::from_min_size(
                                    rect.min + vec2(x as f32, y as f32) * step,
                                    Vec2::splat(step),
                                ),
                                0,
                                Color32::from_gray(95),
                            );
                        }
                    }
                }
            }
            if *ground {
                let game = crate::ground::game_side(
                    self.g.brief["size"]
                        .as_u64()
                        .unwrap_or(512)
                        .clamp(128, 2048) as u32,
                );
                crate::ground::draw(&paint, rect, Vec2::splat(game as f32), BG[*bg]);
            }
            match self.image(&ctx, &id, f) {
                Ok(texture) => {
                    paint.image(texture.id(), rect, uv(), Color32::WHITE);
                }
                Err(message) => self.error = message,
            }
            paint.rect_stroke(
                rect,
                7,
                Stroke::new(1., tone.gamma_multiply(0.9)),
                StrokeKind::Inside,
            );
            badge(&paint, rect, &format!("{prefix}  {id}"), tone);
            if let Ok(c) = self.g.find(&id) {
                let info = format!(
                    "{}   ·   {:.1} 分   ·   {}³",
                    c.label.chars().take(16).collect::<String>(),
                    c.score,
                    c.grid
                );
                paint.text(
                    rect.center_bottom() + vec2(0., 17.),
                    Align2::CENTER_CENTER,
                    info,
                    FontId::proportional(if small_layout { 11. } else { 13. }),
                    TEXT,
                );
            }
        }
        ui.horizontal(|ui| {
            if ui.small_button("上帧").clicked() {
                self.step(-1)
            }
            if ui
                .button(if self.playback { "暂停" } else { "播放" })
                .clicked()
            {
                self.playback = !self.playback
            }
            if ui.small_button("下帧").clicked() {
                self.step(1)
            }
            ui.label(small(format!("F {f} / {}", self.g.last), TEXT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for (scale, label) in [(1., "1×"), (0.5, "½×"), (0.25, "¼×")] {
                    ui.selectable_value(&mut self.speed, scale, label);
                }
            });
        });
        let (bar, response) =
            ui.allocate_exact_size(vec2(ui.available_width(), 21.), Sense::click_and_drag());
        let step = bar.width() / (self.g.last - self.g.first).max(1) as f32;
        if response.is_pointer_button_down_on()
            && let Some(pos) = response.interact_pointer_pos()
        {
            self.cursor = (self.g.first as f32 + (pos.x - bar.min.x) / step)
                .clamp(self.g.first as f32, self.g.last as f32);
            self.playback = false;
        }
        let pos = |n: f32| pos2(bar.min.x + (n - self.g.first as f32) * step, bar.center().y);
        let handle = pos(self.cursor.min(self.g.last as f32));
        ui.painter().line_segment(
            [bar.left_center(), bar.right_center()],
            Stroke::new(3., CARD),
        );
        ui.painter()
            .line_segment([bar.left_center(), handle], Stroke::new(2., HOT));
        for &s in &self.g.frames {
            ui.painter()
                .circle_filled(pos(s as f32), 2.4, if s > f { DIM } else { HOT });
        }
        ui.painter().circle_filled(handle, 5., HOT);
        let label = format!(
            "同步采样  ·  {} 帧预览  ·  播放区间 {}–{}   /   {} fps",
            self.g.frames.len(),
            self.g.first,
            self.g.last,
            self.g.fps
        );
        ui.add(Label::new(small(label, MUTED)).truncate())
            .on_hover_text("圆点为实际采样时刻。用 ← → 切换相邻采样帧，空格暂停。");
    }
}

impl Editor {
    pub(in crate::editor) fn review_surface(&mut self, root: &mut Ui) {
        if self.review.page.is_none() {
            CentralPanel::default()
                .frame(frame().fill(BASE))
                .show(root, |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space((ui.available_height() * 0.5 - 124.).max(8.));
                        ui.heading(RichText::new("AI 候选审阅").strong().size(24.));
                        ui.add_space(12.);
                        ui.label("拖入 AI 生成的 gallery.json，比较候选动画、记录修改意见。");
                        ui.add_space(18.);
                        if ui.add_sized([156., 36.], action("选择候选清单")).clicked() {
                            self.choose_gallery()
                        }
                        ui.add_space(12.);
                        ui.label(small(
                            "可用 generate_variants 或 optimize_parameters 创建候选。",
                            MUTED,
                        ));
                        if !self.review.error.is_empty() {
                            ui.colored_label(ACCENT, &self.review.error);
                        }
                    });
                });
            return;
        }
        let page = self.review.page.as_mut().unwrap();
        page.update(root.ctx());
        let width = root.available_width();
        let thin = width < 1120.;
        let mut apply = false;
        Panel::left("review-list")
            .resizable(false)
            .exact_size(if thin { 184. } else { 230. })
            .frame(panel(10))
            .show(root, |ui| page.list(ui));
        Panel::right("review-inspector")
            .resizable(false)
            .exact_size(if thin { 236. } else { 276. })
            .frame(panel(13))
            .show(root, |ui| {
                apply = page.right(ui, &mut self.status);
            });
        CentralPanel::default()
            .frame(frame().fill(BASE))
            .show(root, |ui| page.stage(ui, &mut self.bg, &mut self.ground));
        if apply {
            self.adopt_review()
        }
    }
}
