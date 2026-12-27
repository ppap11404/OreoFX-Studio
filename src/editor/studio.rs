// SPDX-License-Identifier: GPL-3.0-only
//! Keep the familiar single-effect editor lightweight. A layer owns local
//! time, not another camera, file or export panel.
use super::*;
use crate::{
    animation::Ease,
    layers::{Blend, Content, KINDS, Strip},
    vdb,
};
use std::sync::{
    Arc,
    atomic::AtomicBool,
    mpsc::{self, Receiver},
};

mod inspector;
mod tracks;
pub(super) use inspector::fluid_knobs;

struct Import {
    rx: Receiver<Result<vdb::Clip, String>>,
    steps: Receiver<(usize, usize)>,
    progress: (usize, usize),
    cancel: Arc<AtomicBool>,
    at: usize,
}
impl Drop for Import {
    fn drop(&mut self) {
        self.cancel.store(true, Relaxed);
    }
}
#[derive(Default)]
pub(super) struct Tools {
    pub(super) active: u32,
    pub(super) layers: bool,
    pub(super) tracks: bool,
    pub(super) only: bool,
    pub(super) post: bool,
    pub(super) examples: bool,
    // Opt-in lives only in this editor and is never restored with a project.
    pub(super) reuse_scene: bool,
    follow_list: Option<(u32, usize, usize)>,
    follow_track: Option<(u32, usize, usize)>,
    vdb_settings: bool,
    y_up: bool,
    cursor_import: bool,
    import: Option<Import>,
    change_length: Option<usize>,
    drag: Option<tracks::Drag>,
    zoom: f32,
    scroll: usize,
    auto_key: bool,
    pub(super) view: usize,
}
impl Tools {
    pub(super) fn cancel_drag(&mut self) {
        self.drag = None;
    }
    pub(super) fn for_project(p: &Project) -> Self {
        let show = !p.stack.layers.is_empty() || std::env::args().any(|v| v == "--layers");
        Self {
            layers: show,
            tracks: show,
            zoom: 1.,
            ..Self::default()
        }
    }
    pub(super) fn importing(&self) -> bool {
        self.import.is_some()
    }
}
fn icon(ui: &mut Ui, state: bool, text: &str, tip: &str) -> bool {
    ui.add_sized(
        [23., 23.],
        Button::new(
            RichText::new(text)
                .size(13.)
                .color(if state { HOT } else { MUTED }),
        )
        .selected(state),
    )
    .on_hover_text(tip)
    .clicked()
}
fn note(ui: &mut Ui, s: impl Into<String>) {
    ui.label(RichText::new(s.into()).color(MUTED).size(12.));
}
impl Editor {
    fn layer_selection(&self) -> (u32, usize, usize) {
        let id = self.studio.active;
        let row = self
            .p
            .stack
            .iter()
            .rev()
            .position(|s| s.id == id)
            .unwrap_or_default();
        (id, self.p.stack.layers.len(), row)
    }
    pub(super) fn focus_layer(&mut self, id: u32) {
        if self.p.stack.get(id).is_none() {
            return;
        }
        if id != self.studio.active {
            self.curve.reset_selection();
            self.studio.active = id;
            self.studio.view = 0;
            let effect = if id == 0 {
                Some(&self.p)
            } else {
                self.p.stack.layer(id).and_then(|l| match &l.content {
                    Content::Effect(p) => Some(p.as_ref()),
                    _ => None,
                })
            };
            if let Some(p) = effect {
                self.tab = Self::effect_tab(p);
                self.curve.channel = if p.orb.enabled {
                    62
                } else if p.electric.enabled {
                    42
                } else if p.fx.wave && !p.shading.show_fire {
                    5
                } else {
                    0
                };
            } else {
                self.curve.open = false;
                self.studio.tracks = true;
            }
        }
    }
    pub(super) fn check_layers(&mut self) {
        if self.p.stack.get(self.studio.active).is_none() {
            self.focus_layer(0);
            self.studio.only = false;
        }
        if self.curve.open {
            self.studio.tracks = false;
        }
    }
    fn new_layer(&mut self, result: Result<u32, String>) {
        match result {
            Ok(id) => {
                self.focus_layer(id);
                self.playing = false;
                self.studio.layers = true;
                self.curve.open = false;
                self.studio.tracks = true;
                let strip = self.p.stack.get(id).unwrap();
                self.status = format!("已添加 {}，拖动轨道中部平移，拖动两端裁切", strip.name);
                if let Some(t) = self.p.nearest_strip_output(strip, self.playhead) {
                    self.seek(t);
                }
            }
            Err(e) => self.status = e,
        }
    }
    fn add_menu(&mut self, ui: &mut Ui) {
        ui.menu_button("＋ 添加", |ui| {
            ui.set_min_width(155.);
            ui.menu_button("独立效果", |ui| {
                for (idx, name) in PRESETS.iter().enumerate() {
                    if ui.button(*name).clicked() {
                        let res = self.p.add_layer("volume", idx);
                        self.new_layer(res);
                        ui.close();
                    }
                }
            });
            for (k, (kind, label)) in KINDS.iter().enumerate().skip(1) {
                if k == 4 || k == 8 {
                    ui.separator();
                }
                let b = ui.button(*label);
                if *kind == "jet" && (!self.p.solver() || !self.p.stack.base.enabled) {
                    let b = b.on_hover_text("请先在主效果打开流体烟雾或火焰");
                    if b.clicked() {
                        self.status =
                            "发射源需要主效果显示流体烟火，请先打开烟雾或火焰并关闭解析蘑菇云"
                                .into();
                        ui.close();
                    }
                    continue;
                }
                if b.clicked() {
                    let res = self.p.add_layer(kind, 0);
                    self.new_layer(res);
                    ui.close();
                }
            }
            ui.separator();
            self.volume_buttons(ui);
        });
    }
    pub(super) fn left_side(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding = vec2(6., 3.);
            ui.spacing_mut().item_spacing.x = 4.;
            if ui.selectable_label(!self.studio.layers, "预设").clicked() {
                self.studio.layers = false;
                self.focus_layer(0);
            }
            if ui
                .selectable_label(
                    self.studio.layers,
                    format!("图层 {}", self.p.stack.layers.len() + 1),
                )
                .clicked()
            {
                self.studio.layers = true;
            }
            self.add_menu(ui);
        });
        if !self.studio.layers {
            self.studio.follow_list = None;
            self.preset_header(ui);
            ScrollArea::vertical()
                .id_salt(("presets-scroll", self.studio.examples))
                .show(ui, |ui| self.presets(ui));
            return;
        }
        ui.add_space(3.);
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding.x = 4.;
            if ui
                .small_button("全显")
                .on_hover_text("启用所有层并退出独显")
                .clicked()
            {
                self.p.stack.base.solo = false;
                self.p.stack.base.enabled = true;
                for l in &mut self.p.stack.layers {
                    l.strip.enabled = true;
                    l.strip.solo = false;
                }
            }
            if ui.small_button("退出独显").clicked() {
                self.p.stack.base.solo = false;
                for l in &mut self.p.stack.layers {
                    l.strip.solo = false;
                }
            }
            if ui.small_button("轨道").clicked() {
                self.curve.open = false;
                self.studio.tracks = true;
            }
        });
        ui.separator();
        let id = self.studio.active;
        let idx = self.p.stack.layers.iter().position(|l| l.strip.id == id);
        let unlocked = self.p.stack.unlocked(id).is_ok();
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding = vec2(4., 3.);
            ui.spacing_mut().item_spacing.x = 4.;
            if ui.button("复制").on_hover_text("Ctrl + D").clicked() {
                let res = self.p.copy_layer(id);
                self.new_layer(res);
            }
            for (name, delta) in [("上移", 1isize), ("下移", -1)] {
                let target = idx
                    .and_then(|i| i.checked_add_signed(delta))
                    .filter(|i| *i < self.p.stack.layers.len());
                if ui
                    .add_enabled(unlocked && target.is_some(), Button::new(name))
                    .clicked()
                {
                    if let Err(e) = self.p.stack.move_layer(id, target.unwrap()) {
                        self.status = e;
                    }
                }
            }
            if ui
                .add_enabled(unlocked && id != 0, Button::new("删除"))
                .on_hover_text("可用 Ctrl + Z 撤销")
                .clicked()
            {
                if let Err(e) = self.p.stack.remove(id) {
                    self.status = e;
                } else {
                    self.focus_layer(0);
                    self.studio.only = false;
                }
            }
        });
        ui.separator();
        ui.checkbox(&mut self.studio.only, "仅导出选中层")
            .on_hover_text("不改变预览和独显状态。共享发射源可单独烘焙出画面。");

        let mut pick = None;
        let selection = self.layer_selection();
        let reveal = self.studio.follow_list != Some(selection);
        self.studio.follow_list = Some(selection);
        let mut list = ScrollArea::vertical()
            .id_salt("layer-cards")
            .min_scrolled_height(55.);
        if reveal {
            let card_height =
                2. * ui.spacing().interact_size.y + 10. + 2. * ui.spacing().item_spacing.y;
            let offset =
                (selection.2 as f32 + 0.5) * card_height - ui.available_height().max(55.) * 0.5;
            list = list.vertical_scroll_offset(offset.max(0.));
        }
        list.show(ui, |ui| {
            for idx in (0..=self.p.stack.layers.len()).rev() {
                let (s, kind) = if idx == 0 {
                    (&mut self.p.stack.base, "主效果")
                } else {
                    let l = &mut self.p.stack.layers[idx - 1];
                    let kind = l.kind();
                    (&mut l.strip, kind)
                };
                let selected = self.studio.active == s.id;
                let fill = if selected {
                    Color32::from_rgb(65, 45, 36)
                } else {
                    BASE
                };
                let row = ui.push_id(("row", s.id), |ui| {
                    Frame::new()
                        .fill(fill)
                        .inner_margin(5)
                        .corner_radius(6)
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.spacing_mut().button_padding = vec2(2., 1.);
                                ui.spacing_mut().item_spacing.x = 4.;
                                if icon(
                                    ui,
                                    s.enabled,
                                    if s.enabled { "显" } else { "隐" },
                                    "显示或隐藏图层",
                                ) {
                                    s.enabled = !s.enabled;
                                }
                                if icon(ui, s.solo, "独", "独显这一层，可同时独显多层")
                                {
                                    s.solo = !s.solo;
                                    if s.solo {
                                        s.enabled = true;
                                    }
                                }
                                if icon(ui, s.locked, "锁", "锁定内容、时间和变换") {
                                    s.locked = !s.locked;
                                }
                                if ui
                                    .add_sized(
                                        [65., 22.],
                                        Label::new(RichText::new(kind).color(MUTED).size(12.))
                                            .sense(Sense::click()),
                                    )
                                    .clicked()
                                {
                                    pick = Some(s.id);
                                }
                            });
                            let col = if !s.enabled {
                                MUTED
                            } else if selected {
                                HOT
                            } else {
                                TEXT
                            };
                            let resp = ui.add_sized(
                                [ui.available_width(), 22.],
                                Label::new(RichText::new(&s.name).strong().color(col))
                                    .truncate()
                                    .sense(Sense::click())
                                    .halign(Align::Min),
                            );
                            if resp.clicked() {
                                pick = Some(s.id);
                            }
                            resp.on_hover_cursor(CursorIcon::PointingHand)
                                .on_hover_text(format!(
                                    "{}  ·  {} 到 {} 帧",
                                    s.name,
                                    s.start,
                                    s.last(self.p.frames)
                                ));
                        });
                });
                if selected && reveal {
                    row.response.scroll_to_me_animation(
                        Some(Align::Center),
                        style::ScrollAnimation::none(),
                    );
                }
            }
            if let Some(id) = pick {
                self.focus_layer(id);
            }
            if self.p.stack.graph.enabled {
                note(ui, "当前由节点图合成，图层顺序由连线决定。");
            }
            if ui
                .button("导出选中层 VDB")
                .on_hover_text("烘焙独立流体源的本地空间体素")
                .clicked()
            {
                self.bake_volume();
            }
            ui.add_space(3.);
            note(
                ui,
                "点击层名编辑。图层从下往上合成，主效果提供全局镜头和流场。",
            );
        });
    }
    pub(super) fn studio_menu(&mut self, ui: &mut Ui) {
        ui.menu_button("制作", |ui| {
            ui.set_min_width(166.);
            for (label, flag) in [
                ("后期与循环", &mut self.studio.post),
                ("九宫格变体", &mut self.batch.show_variants),
                ("渲染队列", &mut self.batch.show_queue),
                ("节点合成", &mut self.nodes.open),
            ] {
                if ui.button(label).clicked() {
                    *flag = true;
                    ui.close();
                }
            }
            if ui.button("整体缩放时间轴").clicked() {
                self.studio.change_length = Some(self.p.frames);
                ui.close();
            }
            ui.separator();
            self.volume_buttons(ui);
            if ui.button("烘焙选中层 VDB").clicked() {
                self.bake_volume();
                ui.close();
            }
            if let Some(path) = &self.session_path {
                let backups = session::backups(path);
                if backups.is_dir() {
                    ui.separator();
                    if ui
                        .button("打开草稿备份…")
                        .on_hover_text("用工程文件直接启动时，未恢复的草稿会另存到这里")
                        .clicked()
                    {
                        ui.close();
                        if let Some(file) = rfd::FileDialog::new()
                            .set_directory(backups)
                            .add_filter("Oreo FX", &["json"])
                            .pick_file()
                        {
                            self.open_path(file);
                        }
                    }
                }
            }
        });
    }
    fn volume_buttons(&mut self, ui: &mut Ui) {
        if ui.button("OpenVDB 环境…").clicked() {
            self.studio.vdb_settings = true;
            ui.close();
        }
        ui.checkbox(&mut self.studio.y_up, "外部 VDB 为 Y 向上")
            .on_hover_text("默认按 Z 向上导入，Studio 烘焙会自动识别");
        ui.checkbox(&mut self.studio.cursor_import, "从播放头插入");
        if ui
            .add_enabled(self.studio.import.is_none(), Button::new("导入 VDB 序列…"))
            .clicked()
        {
            ui.close();
            if let Some(files) = rfd::FileDialog::new()
                .add_filter("OpenVDB", &["vdb"])
                .pick_files()
            {
                self.import_vdb(ui.ctx(), files);
            }
        }
    }
    fn bake_volume(&mut self) {
        if self.progress.is_some() || self.dead {
            self.status = "请等待当前导出完成或检查显卡".into();
            return;
        }
        let id = self.studio.active;
        if let Some(path) = rfd::FileDialog::new()
            .set_title("选择父目录，自动创建独立 VDB 文件夹")
            .pick_folder()
        {
            let mut target = path.join(format!("Volume_{id}"));
            let mut count = 2;
            while target.exists() {
                target = path.join(format!("Volume_{id}_{count}"));
                count += 1;
            }
            self.playing = false;
            self.worker.cancel.store(false, Relaxed);
            self.config.clear();
            if self
                .worker
                .tx
                .send(Job::Bake(self.p.clone(), id, target.clone()))
                .is_ok()
            {
                self.progress = Some((0, 1));
                self.output = Some(target);
                self.status = "正在烘焙本地空间体积".into();
            } else {
                self.status = "渲染服务已停止".into();
            }
        }
    }
}
impl Editor {
    pub(super) fn import_vdb(&mut self, ctx: &Context, mut paths: Vec<PathBuf>) {
        if self.studio.import.is_some() {
            self.status = "已有 VDB 序列正在导入".into();
            return;
        }
        self.playing = false;
        paths.sort_by_cached_key(|p| {
            crate::sequence::numbered(p).unwrap_or_else(|_| (p.to_string_lossy().to_string(), 0))
        });
        let y_up = self.studio.y_up;
        let at = if self.studio.cursor_import {
            self.p.source_head(self.playhead)
        } else {
            0
        };
        let (send, rx) = mpsc::channel();
        let (report, steps) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancelled = cancel.clone();
        let grid = self.p.grid;
        let context = ctx.clone();
        std::thread::spawn(move || {
            let update = |done, total| {
                let _ = report.send((done, total));
                context.request_repaint();
                !cancelled.load(Relaxed)
            };
            let r = vdb::load_clip_with(&paths, grid, y_up, update);
            let _ = send.send(r);
            context.request_repaint();
        });
        self.studio.import = Some(Import {
            rx,
            steps,
            cancel,
            at,
            progress: (0, 1),
        });
    }
    pub(super) fn studio_windows(&mut self, ctx: &Context) {
        use std::sync::mpsc::TryRecvError;
        if self.studio.vdb_settings {
            Window::new("OpenVDB 环境")
                .open(&mut self.studio.vdb_settings)
                .default_width(388.)
                .min_width(280.)
                .show(ctx, vdb::settings);
        }
        if let Some(job) = self.studio.import.as_mut() {
            while let Ok(v) = job.steps.try_recv() {
                job.progress = v;
            }
            match job.rx.try_recv() {
                Err(TryRecvError::Empty) => {
                    Window::new("导入 OpenVDB")
                        .collapsible(false)
                        .resizable(false)
                        .show(ctx, |ui| {
                            let (done, total) = job.progress;
                            ui.add(ProgressBar::new(done as f32 / total as f32).show_percentage());
                            ui.horizontal(|ui| {
                                ui.label(format!("统一空间范围，正在读取  {done} / {total}"));
                                if ui.button("取消").clicked() {
                                    job.cancel.store(true, Relaxed);
                                }
                            });
                        });
                    ctx.request_repaint_after(Duration::from_millis(120));
                }
                result => {
                    let at = job.at;
                    let r = if job.cancel.load(Relaxed) {
                        Err("已取消导入".into())
                    } else {
                        result
                            .unwrap_or_else(|_| Err("读取 VDB 失败，未修改工程".into()))
                            .and_then(|v| self.p.insert_vdb(v, at))
                    };
                    self.studio.import = None;
                    self.new_layer(r);
                }
            }
        }
        if self.studio.post {
            let mut open = true;
            let st = &mut self.p.stack;
            let p = &mut st.post;
            let defaults = crate::post::Post::default();
            let bounds = ctx.content_rect();
            Window::new("后期与循环").open(&mut open)
                .default_pos(pos2(bounds.right()-376.,bounds.top()+44.))
                .default_size(vec2(345.,(bounds.height()-140.).clamp(350.,650.)))
                .resizable(false).min_width(334.).max_width(354.).vscroll(true).show(ctx,|ui|{
                ui.set_width(337.);
                title(ui,"镜头");
                scalar(ui,"曝光 EV",&mut p.exposure,-6.,6.,defaults.exposure);
                scalar(ui,"辉光强度",&mut p.bloom,0.,6.,defaults.bloom);
                scalar(ui,"亮度阈值",&mut p.threshold,0.,1.,defaults.threshold);
                scalar(ui,"光晕半径",&mut p.radius,0.001,0.25,defaults.radius);
                scalar(ui,"径向色差",&mut p.aberration,-0.05,0.05,defaults.aberration);
                scalar(ui,"热扰动",&mut p.distortion,0.,0.08,defaults.distortion);
                scalar(ui,"扰动频率",&mut p.frequency,0.01,20.,defaults.frequency);
                ui.separator();title(ui,"运动模糊");
                scalar(ui,"快门帧数",&mut p.shutter,0.,8.,defaults.shutter);
                ui.horizontal(|ui|{
                    ui.label("采样数");ui.add(DragValue::new(&mut p.samples).range(2..=9));
                    if ui.small_button("还原镜头").clicked(){*p=defaults;}
                });
                note(ui,"快门为 0 时关闭。跨相邻帧采样，保留透明边缘。");
                ui.separator();title(ui,"播放和输出");
                ui.horizontal(|ui|{
                    ui.checkbox(&mut st.backwards,"整体倒放");
                    ui.checkbox(&mut st.apng_loop,"APNG 循环播放").on_hover_text("在导出文件中设置无限播放。与时间轴预览的循环开关相互独立。");
                });
                let max=self.p.frames/2;
                ui.horizontal(|ui|{
                    ui.label("循环衔接");
                    ui.add(DragValue::new(&mut st.loop_blend).range(0..=max).suffix(" 帧"));
                    if ui.small_button("自动").clicked(){st.loop_blend=(self.p.frames/6).max(2);}
                    if ui.small_button("关闭").clicked(){st.loop_blend=0;}
                });
                note(ui,"重叠首尾帧并保持总长度。建议使用完整帧段，适合持续烟雾、能量场和粒子循环。");
                quality(ui,&mut st.draft,self.p.grid);
            });
            self.studio.post = open;
        }
        if let Some(mut n) = self.studio.change_length {
            let mut open = true;
            let mut apply = false;
            Window::new("整体缩放时间轴")
                .resizable(false)
                .collapsible(false)
                .open(&mut open)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(format!("{} 帧  →", self.p.frames));
                        ui.add(DragValue::new(&mut n).range(8..=MAX_FRAMES).suffix(" 帧"));
                        if ui.button("减半").clicked() {
                            n = (self.p.frames / 2).max(8);
                        }
                        if ui.button("加倍").clicked() {
                            n = (self.p.frames * 2).min(MAX_FRAMES);
                        }
                    });
                    note(ui, "移动未锁定图层的起止点、变换键、速率键和主效果曲线。");
                    note(
                        ui,
                        "缩短时同帧键会合并。独立素材按原时钟变速，主流体重新计算。",
                    );
                    apply = ui.add(action("应用缩放")).clicked();
                });
            self.studio.change_length = open.then_some(n);
            if apply {
                let h = self.playhead * (n - 1) / (self.p.frames - 1);
                match self.p.stretch(n) {
                    Ok(()) => {
                        self.playing = false;
                        self.seek(h);
                        self.studio.change_length = None;
                        self.curve.reset_selection();
                        self.status = "时间轴已调整，可撤销".into();
                    }
                    Err(e) => self.status = e,
                }
            }
        }
    }
    pub(super) fn copy_active(&mut self) {
        let res = self.p.copy_layer(self.studio.active);
        self.new_layer(res);
    }
}
fn scalar(ui: &mut Ui, name: &str, value: &mut f32, min: f32, max: f32, default: f32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.;
        ui.add_sized([68., 22.], Label::new(name).halign(Align::Min));
        ui.spacing_mut().slider_width = (ui.available_width() - 100.).clamp(65., 170.);
        let mut edit = *value;
        if ui
            .add(
                Slider::new(&mut edit, min..=max)
                    .clamping(SliderClamping::Edits)
                    .max_decimals(if max - min < 0.5 { 5 } else { 3 }),
            )
            .changed()
        {
            *value = edit;
        }
        if Controls::reset_button(ui, *value != default, format!("还原 {name}")) {
            *value = default;
        }
    });
}
fn vector(ui: &mut Ui, name: &str, v: &mut [f32; 3], limit: f32, default: [f32; 3]) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.;
        ui.add_sized([42., 22.], Label::new(name).halign(Align::Min));
        let width = ((ui.available_width() - 31.) / 3.).max(36.);
        for (i, letter) in ["X", "Y", "Z"].iter().enumerate() {
            let step = if limit > 360. {
                0.5
            } else if limit > 2. {
                0.005
            } else {
                0.001
            };
            ui.add_sized(
                [width, 22.],
                DragValue::new(&mut v[i])
                    .clamp_existing_to_range(false)
                    .speed(step)
                    .range(-limit..=limit)
                    .max_decimals(4)
                    .prefix(format!("{letter} ")),
            );
        }
        if Controls::reset_button(ui, *v != default, format!("还原 {name}")) {
            *v = default;
        }
    });
}
fn quality(ui: &mut Ui, draft: &mut u32, grid: u32) {
    ui.horizontal(|ui| {
        ui.label("预览精度");
        ComboBox::from_id_salt("draft-grid")
            .width(116.)
            .selected_text(if *draft == 0 {
                "跟随输出".to_owned()
            } else {
                format!("{}³", (*draft).min(grid))
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(draft, 0, "跟随输出");
                for g in GRIDS {
                    if g <= grid {
                        ui.selectable_value(draft, g, format!("{g}³"));
                    }
                }
            });
        ui.label(RichText::new(format!("输出 {grid}³")).small().color(MUTED));
    })
    .response
    .on_hover_text("草稿预览可以降低计算量。导出始终重新使用工程指定的精度。");
}
