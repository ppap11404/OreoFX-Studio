// SPDX-License-Identifier: GPL-3.0-only
//! Applying a primary effect must not quietly combine two different scenes.
use super::*;

// The frame shown in the editor matches the material in the card. In particular,
// at frame 10 rolling smoke is still a bright ignition flash.
const CARD_FRAME: [usize; PRESETS.len()] = [10, 10, 19, 10, 10, 10, 28];

fn card_frame(index: usize, frames: usize) -> usize {
    // In short clips the last frame can already be completely transparent.
    CARD_FRAME[index].min(frames * 2 / 3)
}

fn has_scene(p: &Project) -> bool {
    p.stage.is_some()
        || p.simulation.is_some() || p.channels.is_some() || p.exchange.is_some()
        || !p.scene.empty()
        || p.stack
            != crate::layers::Stack {
                draft: p.stack.draft,
                ..Default::default()
            }
}

fn main_preset(source: &Project, index: usize, reuse: bool) -> Project {
    let mut p = Project::preset(index);
    // Resolution and preview quality are workflow choices. The emitter slots,
    // pose, time warp, post processing and graph belong to the old artwork.
    p.size = source.size;
    p.fps = source.fps;
    p.grid = source.grid;
    p.stack.draft = source.stack.draft;
    if reuse {
        p.scene = source.scene.clone();
        p.stage = source.stage.clone();
        p.simulation = source.simulation.clone();
        p.channels = source.channels.clone();
        p.exchange = source.exchange.clone();
        p.brief = source.brief.clone();
        p.stack = source.stack.clone();
        // Staged and program-only projects may intentionally hide the base.
        // Applying a main effect with "keep scene" must make that base visible.
        if p.simulation.is_some() {
            p.stack.base.enabled = true;
            if p.stage.as_ref().is_some_and(|s|s.output==crate::bench::Output::Models) {
                p.stage_mut().output=crate::bench::Output::Composite;
            }
        }
        if source.stage.as_ref().is_some_and(|s| s.visual()) {
            p.environment = source.environment.clone();
            p.shading.sun = source.shading.sun;
            p.zoom = source.zoom;
            p.yaw = source.yaw;
            p.pan = source.pan;
            p.offset = source.offset;
            p.elevation = source.elevation;
            if !p.stack.base.enabled && p.stack.layers.is_empty() {
                p.stack.base.enabled = true;
                p.stage_mut().output = crate::bench::Output::Composite;
            }
        }
    }
    if p.orb.enabled {
        p.stack.loop_blend = p.stack.loop_blend.min(p.frames / 2);
    } else {
        let just_model = reuse
            && source.stage.as_ref().is_some_and(|s| s.visual())
            && !source.stack.base.enabled
            && source.stack.layers.is_empty();
        p.resize(if just_model {
            source.frames.max(p.frames)
        } else {
            source.frames
        });
    }
    p
}

impl Editor {
    pub(super) fn preset_header(&mut self, ui: &mut Ui) {
        ui.add_space(5.);
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding = vec2(4., 3.);
            ui.spacing_mut().item_spacing.x = 4.;
            for (text, examples, water, systems) in [
                ("主效果", false, false, false),
                ("分层", true, false, false),
                ("液体", true, true, false),
                ("系统", true, false, true),
            ] {
                if ui
                    .selectable_label(
                        self.studio.examples == examples && self.studio.water == water && self.studio.systems == systems,
                        text,
                    )
                    .clicked()
                {
                    self.studio.examples = examples;
                    self.studio.water = water;
                    self.studio.systems = systems;
                }
            }
        });
        if self.studio.systems && let Some(s) = &self.p.simulation {
            let active = s.emitters.iter().filter(|e|e.enabled).count();
            let events = s.emitters.iter().filter(|e|e.enabled && !e.on.is_empty()).count();
            ui.label(RichText::new(format!("{active} 个发射器   ·   {events} 个事件响应")).size(12.).color(AQUA))
              .on_hover_text(format!("{} 个碰撞体，{} 个行为模块，{} 条动画曲线。\n在时间轴上悬停可查看发射起点。",s.colliders.len(),s.modules.len(),s.curves.len()));
        }
        if self.studio.examples || self.p.stack.base.locked {
            return;
        }
        // Keep the mode and the emitter count in view even at the bottom of the list.
        let count = self.p.scene.enabled().count();
        let emit = self
            .p
            .scene
            .enabled()
            .filter(|m| m.role != crate::mesh::Role::Solid)
            .count();
        let layers = self.p.stack.layers.len();
        let caption = if emit > 0 {
            format!("{emit} 个发射源")
        } else if count > 0 {
            format!("{count} 个网格")
        } else if layers > 0 {
            format!("另有 {layers} 层")
        } else {
            String::new()
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.;
            ui.checkbox(&mut self.studio.reuse_scene, "沿用场景")
                .on_hover_text("默认独立应用，保留画布、帧率和模拟精度。\n勾选后只替换主效果，保留网格、发射源、图层、节点、粒子系统和后期。\n按住 Shift 单击也可沿用一次。Ctrl + Z 撤销。");
            if !caption.is_empty() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let color = if self.studio.reuse_scene || emit > 0 { HOT } else { MUTED };
                    ui.label(RichText::new(caption).size(11.).color(color))
                        .on_hover_text(format!("当前启用 {count} 个网格，其中 {emit} 个参与发射。另有 {layers} 个图层。"));
                });
            }
        });
    }

    fn apply_main_preset(&mut self, index: usize, reuse: bool) {
        if self.p.stack.base.locked {
            self.status = "请先解锁主效果".into();
            return;
        }
        if self.loading.is_some() || self.studio.importing() {
            self.status = "请等网格或体积导入完成后再切换预设".into();
            return;
        }
        let next = main_preset(&self.p, index, reuse);
        let mut backup = false;
        if !reuse
            && self.p != self.saved
            && has_scene(&self.p)
            && let Some(path) = &self.session_path
        {
            // Undo protects the scene during editing. Keep an ordinary JSON for
            // the unsaved composite as well, in case the editor is closed.
            if let Err(err) = session::backup_project(path, &self.p) {
                self.status = format!("无法备份当前场景，原工程已保留。请先保存工程  {err}");
                return;
            }
            backup = true;
        }
        if self.p != next {
            self.forget_preview();
        }
        self.playing = false;
        self.p = next;
        if !reuse {
            self.nodes = Default::default();
            let tracks = self.studio.tracks;
            self.studio = studio::Tools::for_project(&self.p);
            self.studio.layers = false;
            self.studio.tracks = tracks;
        } else {
            self.focus_layer(0);
        }
        self.curve.reset_selection();
        self.curve.focus = None;
        self.tab = Self::effect_tab(&self.p);
        self.curve.channel = match index {
            6 => 62,
            2 | 3 => 1,
            _ => 0,
        };
        self.seek(card_frame(index, self.p.frames));
        let mode = if reuse {
            "沿用场景"
        } else {
            "独立预设"
        };
        let note = if backup {
            "  ·  原场景已存入草稿备份"
        } else {
            ""
        };
        self.status = format!("{mode}  ·  {}  ·  Ctrl + Z 撤销{note}", PRESETS[index]);
    }

    pub(super) fn presets(&mut self, ui: &mut Ui) {
        if self.studio.examples {
            for (index, e) in crate::gallery::ITEMS.iter().enumerate() {
                if e.id.starts_with("Ten") != self.studio.systems ||
                   matches!(e.id, "Splash" | "Underwater" | "Stream") != self.studio.water {
                    continue;
                }
                let (r, resp) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 77.), Sense::click());
                let pen = ui.painter_at(r);
                let active=e.id.strip_prefix("Ten").is_some_and(|tag|self.p.brief.strip_prefix("Oreo 10 / ").is_some_and(|b|b.eq_ignore_ascii_case(tag)));
                pen.rect_filled(r, 7, if active {Color32::from_rgb(40,57,63)}else if resp.hovered() { CARD } else { BASE });
                if active {
                    pen.rect_stroke(r,7,Stroke::new(1.,AQUA),StrokeKind::Inside);
                }
                if let Some(tex) = &self.cards[PRESETS.len() + index] {
                    pen.image(
                        tex.id(),
                        Rect::from_center_size(r.left_center() + vec2(34., 0.), Vec2::splat(77.)),
                        uv(),
                        Color32::WHITE,
                    );
                }
                pen.text(
                    r.left_center() + vec2(69., -11.),
                    Align2::LEFT_CENTER,
                    e.title,
                    FontId::proportional(14.),
                    if active { AQUA } else if resp.hovered() { HOT } else { TEXT },
                );
                pen.text(
                    r.left_center() + vec2(69., 11.),
                    Align2::LEFT_CENTER,
                    e.note,
                    FontId::proportional(11.),
                    MUTED,
                );
                if resp
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text("打开完整工程副本，可逐层调整并另存。")
                    .clicked()
                {
                    match e.project() {
                        Ok(p) => self.replace_project(p, None, e.focus, e.layer),
                        Err(err) => self.status = err,
                    }
                    return;
                }
            }
            ui.label(
                RichText::new("单击打开示例副本，修改后可另存为自己的工程。")
                    .color(MUTED)
                    .size(12.),
            );
            return;
        }
        if self.p.stack.base.locked {
            ui.label("主效果已锁定");
            return;
        }
        for (j, s) in PRESETS.iter().enumerate() {
            let (r, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), 65.), Sense::click());
            let selected = self.p.stack.base.enabled && j == self.p.preset;
            let painter = ui.painter_at(r);
            painter.rect_filled(
                r,
                7,
                if selected {
                    Color32::from_rgb(64, 45, 37)
                } else if response.hovered() {
                    CARD
                } else {
                    BASE
                },
            );
            if let Some(tex) = &self.cards[j] {
                // Keep the outline centered within the thumbnail, including
                // the rising smoke and the low, flat dust ring.
                let (side, dy) = match j {
                    1 => (94., 5.),
                    2 => (164., 16.),
                    3 => (95., -14.),
                    6 => (88., 9.),
                    _ => (82., -8.),
                };
                let thumb = Rect::from_min_size(r.min, vec2(67., r.height()));
                painter.with_clip_rect(thumb).image(
                    tex.id(),
                    Rect::from_center_size(thumb.center() + vec2(0., dy), Vec2::splat(side)),
                    uv(),
                    Color32::WHITE,
                );
            }
            if selected {
                painter.rect_stroke(r, 7, Stroke::new(1., HOT), StrokeKind::Inside);
            }
            painter.text(
                pos2(r.left() + 71., r.center().y),
                Align2::LEFT_CENTER,
                *s,
                FontId::proportional(14.),
                if selected { HOT } else { TEXT },
            );
            let reuse = self.studio.reuse_scene || ui.input(|i| i.modifiers.shift);
            let mode = if reuse {
                "沿用当前网格、图层、后期与节点"
            } else {
                "独立应用。按住 Shift 单击可沿用场景"
            };
            let length = if j == 6 { "  ·  85 帧" } else { "" };
            if response
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(format!("{s}{length}\n{mode}。Ctrl + Z 撤销。"))
                .clicked()
            {
                self.apply_main_preset(j, reuse);
            }
        }
        ui.add_space(9.);
        ui.separator();
        title(ui, "变体种子");
        ui.horizontal(|ui| {
            ui.add(DragValue::new(&mut self.p.seed).range(0..=999999));
            if ui.button("换一个").clicked() {
                self.p.seed = (self.p.seed * 73 + 17197) % 1000000;
            }
        });
        ui.add_space(6.);
        ui.label(
            RichText::new("相同种子可复现形态。切换预设会重置参数。")
                .color(MUTED)
                .size(12.),
        );
    }
}

#[cfg(test)]
mod tests;
