// SPDX-License-Identifier: GPL-3.0-only

use super::*;

#[cfg(test)]
mod tests;

pub(super) const FORMATS: [&str; 3] = ["APNG 动画", "PNG 序列", "单帧 PNG"];

#[derive(Default, Clone, Copy, Debug, Hash, PartialEq, Eq)]
enum Tab {
    #[default]
    Image,
    BattleFx,
    Queue,
    Sprite,
    Volume,
    Motion,
    Pack,
    Reference,
}

#[derive(Default)]
pub(super) struct Panel {
    open: bool,
    tab: Tab,
    sprite: crate::control::shp::Settings,
    palette_file: Option<PathBuf>,
    palette_error: Option<String>,
}

impl Panel {
    fn width(&self, ctx: &Context) -> f32 {
        (ctx.content_rect().width() - 54.).clamp(300., 406.)
    }

    pub(super) fn reserved(&self, ctx: &Context) -> f32 {
        if self.open { self.width(ctx) + 26. } else { 0. }
    }

    pub(super) fn open_queue(&mut self) {
        self.open = true;
        self.tab = Tab::Queue;
    }
}

impl Editor {
    fn image_format(&self) -> Format {
        match self.format {
            1 => Format::Sequence,
            2 => Format::Still(self.playhead),
            _ => Format::Animation,
        }
    }

    fn export_free(&self) -> bool {
        self.loading.is_none()
            && self.progress.is_none()
            && !self.batch.busy()
            && !self.pack.as_ref().is_some_and(Pack::saving)
    }

    pub(super) fn export_button(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let label = if let Some((done, total)) = self.progress {
            format!("导出  {:.0}%", 100. * done as f32 / total.max(1) as f32)
        } else if self.batch.exporting() {
            "导出 · 队列中".into()
        } else if self.pack.as_ref().is_some_and(Pack::saving) {
            "导出 · 封装中".into()
        } else {
            "导出".into()
        };
        let toggle = ui
            .add(action(&label).min_size(vec2(86., 28.)))
            .on_hover_text("图像、BattleFX、队列、模型动作、VDB、序列封装与参考数据   ·   Ctrl + E")
            .clicked()
            || ctx.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::E));
        if toggle {
            self.exports.open = !self.exports.open;
            if self.exports.open {
                if self.batch.exporting() {
                    self.exports.tab = Tab::Queue;
                } else if self.pack.is_some() && self.progress.is_none() {
                    self.exports.tab = Tab::Pack;
                } else if self.exports.tab == Tab::Pack && self.pack.is_none() {
                    self.exports.tab = Tab::Image;
                }
            }
        }
    }

    pub(super) fn export_window(&mut self, ctx: &Context) {
        if !self.exports.open {
            return;
        }
        if !ctx.egui_wants_keyboard_input()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape))
        {
            self.exports.open = false;
            return;
        }
        let mut open = true;
        let mut show_sheet = false;
        let bounds = ctx.content_rect();
        let width = self.exports.width(ctx);
        Window::new("导出设置")
            .id(Id::new("export-window"))
            .order(Order::Foreground)
            .fade_in(false)
            .fade_out(false)
            .open(&mut open)
            .anchor(Align2::RIGHT_TOP, vec2(-12., 56.))
            .collapsible(false)
            .resizable(false)
            .default_size(vec2(width, (bounds.height() - 150.).max(220.)))
            .show(ctx, |ui| {
                ui.set_width(width);
                if self.review_export(ui) {
                    return;
                }
                ui.spacing_mut().button_padding.x = 8.;
                ui.spacing_mut().item_spacing.x = 5.;
                ui.horizontal_wrapped(|ui| {
                    for (tab, name) in [
                        (Tab::Image, "图像"),
                        (Tab::BattleFx, "BattleFX"),
                        (Tab::Queue, "队列"),
                        (Tab::Sprite, "SHP"),
                        (Tab::Volume, "VDB 体积"),
                        (Tab::Motion, "模型动作"),
                        (Tab::Pack, "序列封装"),
                        (Tab::Reference, "参考数据"),
                    ] {
                        if tab != Tab::Motion || self.p.stage.as_ref().is_some_and(|s| s.visual()) {
                            ui.selectable_value(&mut self.exports.tab, tab, name);
                        }
                    }
                });
                ui.separator();
                if let Some((done, total)) = self.progress {
                    ui.horizontal(|ui| {
                        ui.add(
                            ProgressBar::new(done as f32 / total.max(1) as f32)
                                .desired_width(width - 128.)
                                .text(format!("{done} / {total}")),
                        );
                        if ui
                            .add_enabled(!self.worker.cancel.load(Relaxed), Button::new("取消导出"))
                            .clicked()
                        {
                            self.worker.cancel.store(true, Relaxed);
                        }
                    });
                }
                if let Some((server, _)) = &self.ai.live {
                    let job = server.job();
                    if job["state"] != "idle" {
                        let path = job["path"].as_str().unwrap_or_default();
                        ui.add(
                            Label::new(format!(
                                "AI  ·  {}  ·  {path}",
                                job["state"].as_str().unwrap_or_default()
                            ))
                            .truncate(),
                        )
                        .on_hover_text(path);
                        if job["state"] == "running" {
                            ui.horizontal(|ui| {
                                ui.add(
                                    ProgressBar::new(job["progress"].as_f64().unwrap_or(0.) as f32)
                                        .desired_width(width - 128.)
                                        .show_percentage(),
                                );
                                if ui.button("取消 AI 导出").clicked() {
                                    server.cancel();
                                }
                            });
                            ctx.request_repaint_after(Duration::from_millis(250));
                        }
                    }
                }
                let height = (bounds.bottom() - ui.cursor().top() - 32.).max(150.);
                ScrollArea::vertical()
                    .id_salt(("export-body", self.exports.tab))
                    .max_height(height)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        let free = self.export_free();
                        if !free && self.progress.is_none() && self.exports.tab != Tab::Queue {
                            ui.weak(if self.batch.exporting() {
                                "队列正在渲染，可在「队列」中查看进度。"
                            } else if self.loading.is_some() {
                                "请等待网格转换完成。"
                            } else if self.batch.busy() {
                                "请等待九宫格计算完成。"
                            } else {
                                "正在封装 PNG 序列…"
                            });
                        }
                        match self.exports.tab {
                            Tab::Image => self.image_ui(ui, free),
                            Tab::Queue => {
                                self.image_source(ui);
                                ui.separator();
                                show_sheet =
                                    self.batch.queue_ui(ui, &self.p, self.image_format(), free);
                            }
                            Tab::BattleFx => self.battlefx_ui(ui, free),
                            Tab::Sprite => self.sprite_ui(ui, free),
                            Tab::Volume => self.volume_ui(ui, free),
                            Tab::Motion => self.motion_export_ui(ui, free),
                            Tab::Pack => {
                                if let Some(pack) = &mut self.pack {
                                    pack.export_ui(ui, free);
                                } else {
                                    ui.label(
                                        "拖入一组连续编号的 PNG，或用顶部「导入序列」选择文件。",
                                    );
                                    ui.weak("序列载入后可在这里封装成 APNG 并复制 Oreo 配置。");
                                }
                            }
                            Tab::Reference => self.reference.export_ui(ui),
                        }
                    });
            });
        self.exports.open = open && !show_sheet;
    }

    fn image_source(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("格式");
            for (i, label) in FORMATS.into_iter().enumerate() {
                ui.selectable_value(&mut self.format, i, label);
            }
        });
        self.scope_ui(ui);
    }

    fn scope_ui(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label("范围");
            ui.selectable_value(&mut self.studio.only, false, "工程合成");
            ui.selectable_value(&mut self.studio.only, true, "仅选中层")
                .on_hover_text("保留预览和独显状态。共享发射源可单独渲染。");
            if self.studio.only
                && let Some(s) = self.p.stack.get(self.studio.active)
            {
                ui.add(Label::new(RichText::new(&s.name).color(HOT)).truncate())
                    .on_hover_text(&s.name);
            }
        });
    }

    fn frame_range(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label("帧段");
            ui.add(DragValue::new(&mut self.p.first).range(0..=self.p.last - 1));
            ui.label("至");
            ui.add(DragValue::new(&mut self.p.last).range(self.p.first + 1..=self.p.frames - 1));
            if ui.small_button("全部").clicked() {
                self.p.first = 0;
                self.p.last = self.p.frames - 1;
            }
            ui.weak(format!("共 {} 帧", self.p.last + 1 - self.p.first));
        });
    }

    fn size_ui(&mut self, ui: &mut Ui) {
        ui.label("画布");
        ComboBox::from_id_salt("size")
            .width(122.)
            .selected_text(format!("{} × {}", self.p.size, self.p.size))
            .show_ui(ui, |ui| {
                for n in SIZES {
                    ui.selectable_value(&mut self.p.size, n, format!("{n} × {n}"));
                }
            });
    }

    fn image_ui(&mut self, ui: &mut Ui, free: bool) {
        self.image_source(ui);
        ui.horizontal_wrapped(|ui| {
            self.size_ui(ui);
            if self.format == 2 {
                ui.label(format!("当前帧 F{}", self.playhead));
            } else {
                ui.add(
                    DragValue::new(&mut self.p.fps)
                        .range(1..=300)
                        .suffix(" fps"),
                );
            }
            if self.format == 0 {
                ui.checkbox(&mut self.p.stack.apng_loop, "APNG 循环播放")
                    .on_hover_text("仅设置导出文件的无限播放标记，时间轴循环独立控制。");
            }
        });
        if self.format != 2 {
            self.frame_range(ui);
        }
        self.directions(ui, self.p.source_head(self.playhead));
        ui.separator();
        let faces = self.p.scene.faces;
        let n = faces
            * if self.format == 2 {
                1
            } else {
                self.p.last + 1 - self.p.first
            };
        ui.weak(format!(
            "{faces} 面  ·  {n} 帧  ·  {}³ 模拟  ·  RGBA 展开 {:.1} MiB",
            self.p.grid,
            n as f32 * (self.p.size as f32).powi(2) / 262144.
        ));
        ui.horizontal_wrapped(|ui| {
            let label = if self.format == 1 || faces > 1 {
                "选择目录并导出…"
            } else {
                "选择文件并导出…"
            };
            if ui.add_enabled(free && !self.dead, action(label)).clicked() {
                self.export(Render::Image(self.image_format()));
            }
            if ui
                .add_enabled(
                    !self.config.is_empty() && self.progress.is_none(),
                    Button::new("复制上次 APNG 配置"),
                )
                .on_hover_text(format!("使用半尺寸游戏画布\n{}", self.config))
                .clicked()
            {
                ui.ctx().copy_text(self.config.clone());
                self.status = "已复制 Picture 与 PictureSize".into();
            }
        });
    }

    fn battlefx_ui(&mut self, ui: &mut Ui, free: bool) {
        self.scope_ui(ui);
        self.frame_range(ui);
        ui.label(format!(
            "当前方向  {} × {}    {} fps    {}³ 模拟",
            self.p.size, self.p.size, self.p.fps, self.p.grid
        ));
        ui.weak("自动裁边，保留原画布中心。每个画质目录均为独立的 Oreo 工坊工程，内含透明图集与播放曲线。");
        ui.weak("默认监听 BakedFX 信号。可在游戏工坊改绑命中事件，或用 AI 工具 battlefx_bake 指定锚点和触发方式。");
        if ui.add_enabled(free && !self.dead, action("烘焙三档工程…")).clicked() {
            self.export(Render::BattleFx);
        }
    }

    fn volume_ui(&mut self, ui: &mut Ui, free: bool) {
        let id = self.studio.active;
        let allowed = if id == 0 {
            self.p.solver()
        } else {
            self.p
                .stack
                .layer(id)
                .is_some_and(|l| l.solver() || matches!(l.content, crate::layers::Content::Vdb(_)))
        };
        if let Some(s) = self.p.stack.get(id) {
            ui.add(
                Label::new(format!("选中层   ·   {}   ·   {}³", s.name, self.p.grid)).truncate(),
            )
            .on_hover_text(&s.name);
        }
        self.frame_range(ui);
        if allowed {
            ui.weak("烘焙本地空间体积，不含镜头与后期。共享发射源随主流体导出。");
        } else {
            ui.colored_label(HOT, "请在图层栏选择主流体、独立流体或已导入的 VDB。");
        }
        ui.separator();
        if ui
            .add_enabled(free && !self.dead && allowed, action("烘焙选中层 VDB…"))
            .clicked()
        {
            self.bake_volume();
        }
    }

    fn sprite_ui(&mut self, ui: &mut Ui, free: bool) {
        self.scope_ui(ui);
        ui.horizontal_wrapped(|ui| {
            self.size_ui(ui);
            ui.checkbox(&mut self.exports.sprite.half, "半尺寸");
            let size = self.p.size / if self.exports.sprite.half { 2 } else { 1 };
            ui.weak(format!("输出 {size} × {size}"));
        });
        self.frame_range(ui);
        ui.horizontal(|ui| {
            ui.label("透明度扩散仿色");
            ui.spacing_mut().slider_width = 150.;
            ui.add(Slider::new(&mut self.exports.sprite.diffusion, 0..=100).suffix("%"));
        });
        ui.horizontal(|ui| {
            ui.label("色盘");
            if ui
                .selectable_label(self.exports.palette_file.is_none(), "自动生成")
                .clicked()
            {
                self.exports.sprite.palette = None;
                self.exports.palette_file = None;
                self.exports.palette_error = None;
            }
            if ui.button("载入 PAL…").clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("6 位色盘", &["pal"])
                    .pick_file()
            {
                match crate::control::shp::read_palette(&path) {
                    Ok(pal) => {
                        self.exports.palette_file = Some(path);
                        self.exports.sprite.palette = Some(pal);
                        self.exports.palette_error = None;
                    }
                    Err(_) => {
                        self.exports.palette_error =
                            Some("色盘读取失败，请选择 768 字节的 6 位 PAL 或改回自动生成。".into())
                    }
                }
            }
            if let Some(path) = &self.exports.palette_file {
                let name = path.file_name().unwrap_or_default().to_string_lossy();
                ui.add(Label::new(name).truncate())
                    .on_hover_text(path.display().to_string());
            }
        });
        if let Some(error) = &self.exports.palette_error {
            ui.colored_label(HOT, error);
        }
        ui.separator();
        if self.p.scene.faces > 1 {
            ui.label(format!(
                "仅输出预览方向 D{:02}，可在「图像」中换面。",
                self.p.scene.view
            ));
        }
        ui.weak("在新目录生成 FX.shp 和 FX.pal。索引 0 保留透明。");
        if ui
            .add_enabled(
                free && !self.dead && self.exports.palette_error.is_none(),
                action("导出 SHP + PAL…"),
            )
            .clicked()
        {
            self.export(Render::Sprite(self.exports.sprite.clone()));
        }
    }

    fn snapshot(&self) -> Result<Project, String> {
        let project = if self.studio.only {
            self.p.solo_export(self.studio.active)?
        } else {
            self.p.clone()
        };
        if !project.visible() {
            return Err("请至少开启一个有强度的图层".into());
        }
        Ok(project)
    }

    fn export(&mut self, render: Render) {
        let export = match self.snapshot() {
            Ok(q) => q,
            Err(e) => {
                self.status = e;
                return;
            }
        };
        self.playing = false;
        let base = format!("FX_{:02}_{}", self.p.preset + 1, self.p.seed);
        let path = match &render {
            Render::BattleFx => folder(&format!("{base}_BattleFX")),
            Render::Sprite(_) => folder(&format!("{base}_SHP")),
            Render::Image(fmt) if *fmt == Format::Sequence || export.scene.faces > 1 => {
                folder(&base)
            }
            Render::Image(fmt) => {
                let name = if let Format::Still(frame) = fmt {
                    format!("{base}_F{frame:02}.png")
                } else {
                    format!("{base}.png")
                };
                rfd::FileDialog::new()
                    .add_filter("PNG", &["png"])
                    .set_file_name(name)
                    .save_file()
            }
        };
        if let Some(path) = path {
            self.start_render(export, render, path);
        }
    }

    fn start_render(&mut self, mut p: Project, render: Render, path: PathBuf) {
        let config = matches!(render, Render::Image(Format::Animation)) && p.scene.faces == 1;
        let size = p.size;
        let message = if matches!(render, Render::BattleFx) {
            "正在烘焙 BattleFX 图集与播放曲线"
        } else if matches!(render, Render::Sprite(_)) {
            // A classic sprite contains the currently previewed direction.
            p.yaw = (p.yaw + p.scene.angle()).rem_euclid(360.);
            p.scene.faces = 1;
            p.scene.view = 0;
            "正在生成 SHP 与色盘"
        } else {
            "正在输出透明帧"
        };
        self.start_export(Job::Export(p, render, path.clone()), path, message);
        if config && let Some(path) = &self.output {
            self.config = output::config(path, size);
        }
    }

    fn bake_volume(&mut self) {
        let id = self.studio.active;
        if let Some(path) = folder(&format!("Volume_{id}")) {
            let job = Job::Bake(self.p.clone(), id, path.clone());
            self.start_export(job, path, "正在烘焙本地空间体积");
        }
    }

    fn start_export(&mut self, job: Job, path: PathBuf, message: &str) {
        self.playing = false;
        self.worker.cancel.store(false, Relaxed);
        self.config.clear();
        if self.worker.tx.send(job).is_ok() {
            self.progress = Some((0, 1));
            self.output = Some(path);
            self.status = message.into();
        } else {
            self.output = None;
            self.status = "渲染服务已停止".into();
        }
    }
}

fn folder(base: &str) -> Option<PathBuf> {
    let root = rfd::FileDialog::new()
        .set_title("选择父目录，将新建独立的渲染文件夹")
        .pick_folder()?;
    let mut dir = root.join(base);
    let mut k = 2;
    while dir.exists() {
        dir = root.join(format!("{base}_{k}"));
        k += 1;
    }
    Some(dir)
}
