// SPDX-License-Identifier: GPL-3.0-only
//! The preview worker owns the single GPU. Waiting tasks keep snapshots or
//! filenames only. A UI redraw can enqueue at most one task.
use super::*;
use crate::batch::{self as engine, Active, Event, Source, Task, Work};
use std::sync::{Arc, mpsc::TryRecvError};

const SIDE: u32 = 224;
const OK: Color32 = Color32::from_rgb(107, 213, 181);
use super::exports::FORMATS;

fn can_vary(p: &Project, only: Option<u32>) -> bool {
    use crate::layers::Content;
    let primary = !p.stack.base.locked;
    if only == Some(0) {
        return primary;
    }
    if let Some(id) = only {
        return p.stack.layer(id).is_some_and(|l| {
            !l.strip.locked
                && match l.content {
                    Content::Jet(_) => primary,
                    Content::Vdb(_) => false,
                    Content::Effect(_) | Content::Particles(_) | Content::Liquid(_) => true,
                }
        });
    }
    let system = p.simulation.as_ref().is_some_and(|s| {
        s.emitters.iter().any(|e| {
            e.enabled && e.visible && (e.renderers.is_empty() || e.renderers.iter().any(|r| r.enabled))
        })
    });
    p.visible()
        && (primary && (p.stack.base_active() || system)
            || p.stack.layers.iter().any(|l| {
                !l.strip.locked
                    && p.stack.active(&l.strip)
                    && matches!(
                        l.content,
                        Content::Effect(_) | Content::Particles(_) | Content::Liquid(_)
                    )
            }))
}

enum State {
    Pending,
    Running,
    Cancelled,
    Failed(String),
    Done(PathBuf, bool, String),
}

struct Item {
    source: Source,
    name: String,
    format: Format,
    state: State,
}
impl Item {
    fn new(source: Source, format: Format) -> Self {
        let name = match &source {
            Source::Snapshot(p, seed, only) => {
                let layer = only.map_or_else(String::new, |id| format!("_层{id}"));
                format!("{}_{seed:06}{layer}", PRESETS[p.preset])
            }
            Source::Component(p, id, label) => format!("{}_层{id}_{label}", PRESETS[p.preset]),
            Source::File(path) => path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        };
        Self {
            source,
            name,
            format,
            state: State::Pending,
        }
    }
    fn pending(&self) -> bool {
        matches!(self.state, State::Pending)
    }
    fn running(&self) -> bool {
        matches!(self.state, State::Running)
    }
    fn info(&self) -> String {
        let fmt = match self.format {
            Format::Animation => FORMATS[0].into(),
            Format::Sequence => FORMATS[1].into(),
            Format::Still(i) => format!("单帧 F{i}"),
        };
        match &self.source {
            Source::Snapshot(p, _, only) => {
                let layer = only
                    .and_then(|id| p.stack.get(id))
                    .map_or_else(String::new, |strip| format!("仅 {}   ·   ", strip.name));
                format!(
                    "{layer}{fmt}   ·   {} px   ·   {}³   ·   {} 面   ·   F{}–{}",
                    p.size, p.grid, p.scene.faces, p.first, p.last
                )
            }
            Source::Component(p, id, label) => {
                format!(
                    "层 {id} · {label} · {fmt} · {} px · {} 面 · F{}–{}",
                    p.size, p.scene.faces, p.first, p.last
                )
            }
            Source::File(path) => format!("{fmt}   ·   {}", path.display()),
        }
    }
}

struct Sheet {
    source: Arc<Project>,
    only: Option<u32>,
    applied: Option<Project>,
    frame: usize,
    round: u32,
    grid: u32,
    selected: usize,
    tiles: Vec<(u32, TextureHandle)>,
}
impl Sheet {
    fn matches(&self, p: &Project) -> bool {
        self.source.as_ref() == p || self.applied.as_ref() == Some(p)
    }
    fn draw(&mut self, ui: &mut Ui, bg: Color32) -> bool {
        let gap = 6.;
        let width = ((ui.available_width() - 2. * gap) / 3.)
            .floor()
            .clamp(82., 260.);
        let size = vec2(width, width + 24.);
        let (area, _) = ui.allocate_exact_size(3. * size + Vec2::splat(2. * gap), Sense::hover());
        let mut apply = false;
        for i in 0..9 {
            let pos = area.min
                + vec2(
                    (i % 3) as f32 * (width + gap),
                    (i / 3) as f32 * (size.y + gap),
                );
            let rect = Rect::from_min_size(pos, size);
            let response = ui.interact(rect, ui.id().with(("variant", i)), Sense::click());
            let paint = ui.painter();
            let tile = self.tiles.get(i);
            if tile.is_some() && response.clicked() {
                self.selected = i;
                apply = response.double_clicked();
            }
            let selected = self.selected == i && tile.is_some();
            let color = if selected {
                HOT
            } else if response.hovered() {
                TEXT
            } else {
                CARD
            };
            paint.rect_filled(rect, 5, if selected { HOT } else { CARD });
            let image = Rect::from_min_size(pos, Vec2::splat(width)).shrink(2.);
            paint.rect_filled(image, 3, bg);
            let caption = if let Some((seed, handle)) = tile {
                paint.image(handle.id(), image, uv(), Color32::WHITE);
                if i == 0 {
                    format!("原始   {seed:06}")
                } else {
                    format!("{seed:06}")
                }
            } else {
                paint.text(
                    image.center(),
                    Align2::CENTER_CENTER,
                    format!("{:02}", i + 1),
                    FontId::proportional(23.),
                    MUTED,
                );
                "等待预览".into()
            };
            paint.rect_stroke(rect, 5, Stroke::new(1.5, color), StrokeKind::Inside);
            paint.text(
                rect.center_bottom() - vec2(0., 13.),
                Align2::CENTER_CENTER,
                caption,
                FontId::proportional(14.),
                if selected { BASE } else { TEXT },
            );
        }
        apply
    }
}

#[derive(Default)]
pub(super) struct Panel {
    pub(super) show_variants: bool,
    jobs: Vec<Item>,
    folder: Option<PathBuf>,
    running: bool,
    active: Option<Active>,
    sheet: Option<Sheet>,
    only: Option<u32>,
    queue_note: String,
    sheet_note: String,
}

fn progress(ui: &mut Ui, active: &Active) {
    let (done, total) = active.progress();
    let label = if active.cancelled() {
        "正在取消…".into()
    } else if total == 0 {
        "正在加载工程和显卡资源…".into()
    } else {
        format!(
            "{done} / {total}   ·   {:.0}%",
            100. * done as f32 / total as f32
        )
    };
    ui.add(ProgressBar::new(done as f32 / total.max(1) as f32).text(label));
}

impl Panel {
    pub(super) fn busy(&self) -> bool {
        self.active.is_some() || self.running
    }
    pub(super) fn exporting(&self) -> bool {
        self.jobs.iter().any(Item::running)
    }
    fn next(&mut self) -> Option<Task> {
        if !self.running || self.active.is_some() {
            return None;
        }
        let Some(item) = self.jobs.iter_mut().find(|item| item.pending()) else {
            self.running = false;
            let done = self
                .jobs
                .iter()
                .filter(|j| matches!(j.state, State::Done(..)))
                .count();
            let failed = self
                .jobs
                .iter()
                .filter(|j| matches!(j.state, State::Failed(..)))
                .count();
            self.queue_note = format!("队列已结束   ·   {done} 项完成   ·   {failed} 项失败");
            return None;
        };
        let Some(folder) = self.folder.clone() else {
            self.running = false;
            self.queue_note = "请先选择输出目录".into();
            return None;
        };
        item.state = State::Running;
        let (task, active) = Task::new(
            item.source.clone(),
            Work::Render {
                folder,
                label: item.name.clone(),
                format: item.format,
            },
        );
        self.active = Some(active);
        Some(task)
    }

    fn generate(&mut self, p: &Project, frame: usize, round: u32) -> Task {
        let source = Arc::new(p.clone());
        let (task, active) = Task::new(
            Source::Snapshot(
                source.clone(),
                engine::anchor(p).unwrap_or(p.seed),
                self.only,
            ),
            Work::Sheet {
                frame,
                side: SIDE,
                round,
            },
        );
        self.sheet = Some(Sheet {
            source,
            only: self.only,
            applied: None,
            frame,
            round,
            grid: p.preview_grid(),
            selected: 0,
            tiles: vec![],
        });
        self.sheet_note.clear();
        self.active = Some(active);
        task
    }
    fn recheck(&mut self, full: bool) -> Option<Task> {
        if self.busy() {
            return None;
        }
        let sheet = self.sheet.as_mut()?;
        // Generate from the original source, even after a tile has been applied.
        // Only the preview task gets an override. Keep all project settings.
        let mut source = (*sheet.source).clone();
        if full {
            source.stack.draft = 0;
        }
        sheet.grid = source.preview_grid();
        let (task, active) = Task::new(
            Source::snapshot(&source, sheet.only),
            Work::Sheet {
                frame: sheet.frame,
                side: SIDE,
                round: sheet.round,
            },
        );
        sheet.tiles.clear();
        self.sheet_note.clear();
        self.active = Some(active);
        Some(task)
    }
    fn poll(&mut self, ctx: &Context) -> bool {
        let Some(active) = &self.active else {
            return false;
        };
        loop {
            let event = match active.events.try_recv() {
                Ok(e) => e,
                Err(TryRecvError::Empty) => return false,
                Err(TryRecvError::Disconnected) => Event::Error("渲染线程已断开".into()),
            };
            match event {
                Event::Tile(seed, bytes) => {
                    if let Some(sheet) = self.sheet.as_mut() {
                        let img = ColorImage::from_rgba_unmultiplied([SIDE as usize; 2], &bytes);
                        let handle =
                            ctx.load_texture(format!("seed-{seed}"), img, TextureOptions::LINEAR);
                        sheet.tiles.push((seed, handle));
                    }
                    continue;
                }
                Event::Ready => self.sheet_note = "单击选中，双击应用。锁定图层保留原种子。".into(),
                Event::Rendered(path, clip, warning) => {
                    if let Some(item) = self.jobs.iter_mut().find(|i| i.running()) {
                        self.queue_note = if warning.is_empty() {
                            format!("已导出  {}", path.display())
                        } else {
                            format!("已导出 · {warning}")
                        };
                        item.state = State::Done(path, clip, warning);
                    }
                }
                Event::Error(message) => {
                    if let Some(item) = self.jobs.iter_mut().find(|i| i.running()) {
                        item.state = if active.cancelled() {
                            State::Cancelled
                        } else {
                            State::Failed(message.clone())
                        };
                        self.queue_note = message;
                    } else {
                        self.sheet_note = message;
                    }
                }
            }
            self.active = None;
            return true;
        }
    }

    fn choose_folder(&mut self) -> bool {
        let mut picker = rfd::FileDialog::new().set_title("每个任务会在这里新建独立文件夹");
        if let Some(path) = &self.folder {
            picker = picker.set_directory(path);
        }
        if let Some(path) = picker.pick_folder() {
            self.folder = Some(path);
            true
        } else {
            false
        }
    }

    fn split(&mut self, p: &Project, format: Format, components: bool) {
        use crate::layers::Content;
        // Hold one immutable scene for the group. Materialize each pass only
        // when the worker reaches its turn, including shared source fields.
        let scene = Arc::new(p.clone());
        let before = self.jobs.len();
        if components {
            let id = self.only.unwrap_or(0);
            let effect = if id == 0 {
                p
            } else if let Some(Content::Effect(e)) = p.stack.layer(id).map(|l| &l.content) {
                e.as_ref()
            } else {
                self.queue_note = "分通道需要主效果或独立效果层".into();
                return;
            };
            for (label, active) in [
                ("fire", effect.shading.show_fire && effect.fire > 0.),
                ("smoke", effect.shading.show_smoke && effect.smoke > 0.),
                (
                    "sparks",
                    effect.shading.show_sparks && effect.shading.sparks > 0.,
                ),
                (
                    "wave",
                    effect.fx.wave && effect.fx.intensity > 0. && effect.fx.radius > 0.,
                ),
                ("electric", effect.electric.active()),
                ("orb", effect.orb.visible()),
            ] {
                if active {
                    self.jobs.push(Item::new(
                        Source::Component(scene.clone(), id, label),
                        format,
                    ));
                }
            }
        } else {
            let seed = engine::anchor(p).unwrap_or(p.seed);
            for s in p.stack.iter().filter(|s| p.stack.active(s)) {
                if p.stack
                    .layer(s.id)
                    .is_some_and(|l| matches!(l.content, Content::Jet(_)))
                {
                    continue;
                }
                self.jobs.push(Item::new(
                    Source::Snapshot(scene.clone(), seed, Some(s.id)),
                    format,
                ));
            }
        }
        self.queue_note = if self.jobs.len() == before {
            "没有可拆分的图层或通道".into()
        } else {
            format!("已添加 {} 个独立任务", self.jobs.len() - before)
        };
    }

    pub(super) fn queue_ui(
        &mut self,
        ui: &mut Ui,
        p: &Project,
        format: Format,
        free: bool,
    ) -> bool {
        let mut show_sheet = false;
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("＋ 当前工程")
                .on_hover_text("保留现在的参数，后续编辑不影响此项")
                .clicked()
            {
                self.jobs
                    .push(Item::new(Source::snapshot(p, self.only), format));
            }
            if ui
                .button("＋ 工程文件…")
                .on_hover_text("可多选，每项开始时读取对应的 JSON 文件")
                .clicked()
                && let Some(files) = rfd::FileDialog::new()
                    .add_filter("Oreo FX 工程", &["json"])
                    .pick_files()
            {
                self.jobs.extend(
                    files
                        .into_iter()
                        .map(|path| Item::new(Source::File(path), format)),
                );
            }
            ui.menu_button("＋ 拆分", |ui| {
                if ui
                    .button("可见图层逐层入队")
                    .on_hover_text("拆分工程中的可见层，共享发射源跟随主流体")
                    .clicked()
                {
                    self.split(p, format, false);
                    ui.close();
                }
                let label = if self.only.is_some() {
                    "选中层分通道入队"
                } else {
                    "主效果分通道入队"
                };
                if ui
                    .button(label)
                    .on_hover_text("分别渲染启用的火、烟、火星、波环、电流和穹顶")
                    .clicked()
                {
                    self.split(p, format, true);
                    ui.close();
                }
            });
            if ui.button("种子九宫格").clicked() {
                self.show_variants = true;
                show_sheet = true;
                ui.ctx().request_repaint();
            }
        });
        if let Some(sheet) = &self.sheet {
            // A still of a saved variant belongs to the sheet's own frame.
            let fmt = if matches!(format, Format::Still(_)) {
                Format::Still(sheet.frame)
            } else {
                format
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(format!(
                    "九宫格   F{}   ·   第 {} 格",
                    sheet.frame,
                    sheet.selected + 1
                ));
                let one = ui
                    .add_enabled(sheet.selected < sheet.tiles.len(), Button::new("选中入队"))
                    .clicked();
                let all = ui
                    .add_enabled(sheet.tiles.len() == 9, Button::new("九格入队"))
                    .clicked();
                if one || all {
                    let from = self.jobs.len();
                    for (i, (seed, _)) in sheet.tiles.iter().enumerate() {
                        if all || i == sheet.selected {
                            self.jobs.push(Item::new(
                                Source::Snapshot(sheet.source.clone(), *seed, sheet.only),
                                fmt,
                            ));
                        }
                    }
                    self.queue_note = format!("已添加 {} 个种子快照", self.jobs.len() - from);
                }
            });
        }
        if let Some(strip) = self.only.and_then(|id| p.stack.get(id)) {
            ui.colored_label(
                HOT,
                format!(
                    "当前快照仅导出「{}」   ·   文件任务使用各自的工程",
                    strip.name
                ),
            );
        }
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!self.busy(), Button::new("输出目录…"))
                .clicked()
            {
                self.choose_folder();
            }
            let target = self.folder.as_ref().map_or_else(
                || "开始时选择，每个任务单独建目录".into(),
                |p| p.display().to_string(),
            );
            ui.add(Label::new(&target).truncate())
                .on_hover_text(&target);
        });
        ui.separator();
        let waiting = self.jobs.iter().filter(|i| i.pending()).count();
        let exporting = self.exporting();
        ui.horizontal_wrapped(|ui| {
            if exporting {
                ui.toggle_value(&mut self.running, "自动继续")
                    .on_hover_text("关闭后会在本项完成时暂停");
                if ui.button("跳过本项").clicked()
                    && let Some(active) = &self.active
                {
                    active.cancel();
                }
                if ui
                    .button("停止队列")
                    .on_hover_text("取消本项并保留后续任务")
                    .clicked()
                {
                    self.running = false;
                    if let Some(active) = &self.active {
                        active.cancel();
                    }
                }
            } else if self.running {
                if ui.button("暂停队列").clicked() {
                    self.running = false;
                }
            } else if ui
                .add_enabled(free && !self.busy() && waiting > 0, action("开始队列"))
                .clicked()
                && (self.folder.is_some() || self.choose_folder())
            {
                self.running = true;
                ui.ctx().request_repaint();
            }
            if ui
                .button("清除已完成")
                .on_hover_text("仅移除列表记录，保留文件")
                .clicked()
            {
                self.jobs.retain(|j| !matches!(j.state, State::Done(..)));
            }
            ui.label(format!("{waiting} 项等待"));
        });
        if exporting && let Some(active) = &self.active {
            progress(ui, active);
        }
        if !self.queue_note.is_empty() {
            ui.add(Label::new(RichText::new(&self.queue_note).color(MUTED)).truncate())
                .on_hover_text(&self.queue_note);
        }
        ui.separator();
        if self.jobs.is_empty() {
            ui.label("把当前工程、多个 JSON 文件或种子变体加入队列。");
            ui.label(
                RichText::new("任务按顺序使用正式精度和工程方向设置。队列仅本次运行有效。")
                    .color(MUTED),
            );
        }
        // Long queues scroll independently so the stop/pause controls stay visible.
        let space = (ui.ctx().content_rect().bottom() - ui.cursor().top() - 38.).max(100.);
        ScrollArea::vertical()
            .id_salt("jobs")
            .max_height(space)
            .auto_shrink([false, true])
            .show(ui, |ui| self.rows(ui));
        show_sheet
    }
    fn rows(&mut self, ui: &mut Ui) {
        let mut swap = None;
        let mut remove = None;
        for i in 0..self.jobs.len() {
            let (up, down) = if self.jobs[i].pending() {
                (
                    self.jobs[..i].iter().rposition(Item::pending),
                    self.jobs[i + 1..]
                        .iter()
                        .position(Item::pending)
                        .map(|j| i + 1 + j),
                )
            } else {
                (None, None)
            };
            let item = &mut self.jobs[i];
            ui.push_id(i, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("{:02}", i + 1));
                    if item.pending() {
                        ui.add(
                            TextEdit::singleline(&mut item.name)
                                .desired_width(170.)
                                .char_limit(64),
                        );
                        if ui.add_enabled(up.is_some(), Button::new("上移")).clicked() {
                            swap = up.map(|j| (i, j));
                        }
                        if ui
                            .add_enabled(down.is_some(), Button::new("下移"))
                            .clicked()
                        {
                            swap = down.map(|j| (i, j));
                        }
                    } else {
                        ui.label(RichText::new(&item.name).strong());
                    }
                    match &item.state {
                        State::Pending => {}
                        State::Running => {
                            ui.colored_label(HOT, "渲染中");
                        }
                        State::Failed(_) | State::Cancelled => {
                            ui.colored_label(
                                HOT,
                                if matches!(item.state, State::Cancelled) {
                                    "已取消"
                                } else {
                                    "失败"
                                },
                            );
                            if ui.button("重试").clicked() {
                                item.state = State::Pending;
                            }
                        }
                        State::Done(path, clipped, warning) => {
                            ui.colored_label(
                                if *clipped || !warning.is_empty() { HOT } else { OK },
                                if *clipped {
                                    "完成 · 边缘有像素"
                                } else if !warning.is_empty() {
                                    "完成 · 有降级"
                                } else {
                                    "已完成"
                                },
                            );
                            if ui
                                .button("复制路径")
                                .on_hover_text(path.display().to_string())
                                .clicked()
                            {
                                ui.ctx().copy_text(path.to_string_lossy().into_owned());
                            }
                            #[cfg(windows)]
                            if let Some(folder) = path.parent()
                                && ui.button("打开目录").clicked()
                            {
                                let result = folder.canonicalize().and_then(|_| {
                                    std::process::Command::new("explorer.exe")
                                        .arg(folder)
                                        .spawn()
                                });
                                if let Err(e) = result {
                                    self.queue_note = format!("无法打开目录  {e}");
                                }
                            }
                            if ui.button("再次排队").clicked() {
                                item.state = State::Pending;
                            }
                        }
                    }
                    if !item.running() && ui.button("移除").clicked() {
                        remove = Some(i);
                    }
                });
                if let State::Failed(error) = &item.state {
                    ui.colored_label(HOT, error);
                }
                if let State::Done(_, _, warning) = &item.state
                    && !warning.is_empty()
                {
                    ui.colored_label(HOT, warning);
                }
                let info = item.info();
                ui.add(Label::new(RichText::new(&info).size(12.).color(MUTED)).truncate())
                    .on_hover_text(info);
                ui.separator();
            });
        }
        if let Some((i, j)) = swap {
            self.jobs.swap(i, j);
        }
        if let Some(i) = remove {
            self.jobs.remove(i);
        }
    }

    fn sheet_window(
        &mut self,
        ctx: &Context,
        p: &Project,
        frame: usize,
        bg: Color32,
        free: bool,
    ) -> (Option<Task>, Option<(Project, usize)>) {
        let mut task = None;
        let mut apply = None;
        if !self.show_variants {
            return (None, None);
        }
        let mut open = true;
        let max_width = (ctx.content_rect().height() - 256.).clamp(312., 705.);
        Window::new("种子九宫格")
            .open(&mut open)
            .default_width(max_width.min(552.))
            .default_height(max_width + 210.)
            .min_width(305.)
            .max_width(max_width)
            .vscroll(true)
            .show(ctx, |ui| {
                let can_vary = can_vary(p, self.only);
                let can_start = free && !self.busy() && can_vary;
                let working = self.active.is_some() && !self.exporting();
                ui.horizontal_wrapped(|ui| {
                    if ui.add_enabled(can_start, action("生成九格")).clicked() {
                        task = Some(self.generate(p, frame, 0));
                    }
                    if ui
                        .add_enabled(can_start && self.sheet.is_some(), Button::new("换一组"))
                        .clicked()
                    {
                        let round = self.sheet.as_ref().map_or(0, |s| s.round.wrapping_add(1));
                        task = Some(self.generate(p, frame, round));
                    }
                    if working
                        && ui.button("取消").clicked()
                        && let Some(active) = &self.active
                    {
                        active.cancel();
                    }
                    if can_start && task.is_none() && let Some(sheet)=&self.sheet
                        && sheet.matches(p) && self.only==sheet.only && p.grid!=p.preview_grid(){
                        let full=sheet.grid!=p.grid;
                        let label=if full{format!("成片复核 {}³",p.grid)}else{format!("重看草稿 {}³",p.preview_grid())};
                        if ui.button(label).on_hover_text("保留这组种子、选中位置和帧号，仅切换模拟精度。九格缩略图尺寸不变。").clicked(){
                            task=self.recheck(full);
                        }
                    }
                    ui.label(format!("当前 F{frame}   ·   预览 {}³", p.preview_grid()));
                });
                if working && let Some(active) = &self.active {
                    progress(ui, active);
                }
                if let Some(strip) = self.only.and_then(|id| p.stack.get(id)) {
                    ui.colored_label(
                        HOT,
                        format!(
                            "仅预览和导出「{}」   ·   应用种子保留工程图层开关",
                            strip.name
                        ),
                    );
                }
                if !can_vary {
                    ui.colored_label(HOT, "请开启并解锁可更换种子的效果。VDB 烘焙内容固定。");
                }
                if !self.sheet_note.is_empty() {
                    ui.label(RichText::new(&self.sheet_note).color(MUTED));
                }
                let Some(sheet) = &mut self.sheet else {
                    ui.label(
                        "在时间轴停到想比较的帧。第一格保留原种子，其余八格按同一组参数生成。",
                    );
                    return;
                };
                let fresh = sheet.matches(p) && self.only == sheet.only;
                if !fresh {
                    ui.colored_label(
                        HOT,
                        "工程或导出范围已修改，请重新生成后再应用。原快照仍可入队。",
                    );
                }
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!(
                        "第 {} 组   ·   F{}   ·   {}³",
                        u64::from(sheet.round) + 1,
                        sheet.frame,sheet.grid
                    ));
                    if let Some((seed, _)) = sheet.tiles.get(sheet.selected) {
                        ui.label(format!("选中 {seed:06}"));
                    }
                });
                let clicked = sheet.draw(ui, bg);
                ui.horizontal_wrapped(|ui| {
                    let allowed = fresh && free && !working && sheet.selected<sheet.tiles.len();
                    if (ui.add_enabled(allowed, action("应用选中")).clicked() || clicked) && allowed
                    {
                        let seed = sheet.tiles[sheet.selected].0;
                        let q = engine::seeded(&sheet.source, seed);
                        sheet.applied = Some(q.clone());
                        apply = Some((q, sheet.frame));
                    }
                    ui.weak("在右上角「导出 → 队列」添加选中变体或全部九格");
                });
            });
        self.show_variants = open;
        (task, apply)
    }
}

impl Editor {
    pub(super) fn batch_windows(&mut self, ctx: &Context) {
        self.batch.only = self.studio.only.then_some(self.studio.active);
        let exporting = self.batch.exporting();
        let finished = self.batch.poll(ctx);
        let free = self.progress.is_none()
            && self.loading.is_none()
            && !self.pack.as_ref().is_some_and(Pack::saving);
        let (mut task, apply) = if self.review.open {
            (None, None)
        } else {
            self.batch
                .sheet_window(ctx, &self.p, self.playhead, BG[self.bg], free)
        };
        if let Some((p, frame)) = apply {
            self.p = p;
            self.playing = false;
            self.seek(frame);
            self.status = "已应用种子变体，可撤销".into();
        }
        if task.is_none() && free {
            task = self.batch.next();
        }
        if let Some(task) = task {
            self.playing = false;
            // Interrupt background frame prefetch. Keep the current textures
            // displayed and allow the next real edit to request a new preview.
            self.worker.revision.store(u64::MAX, Relaxed);
            let _ = self.worker.tx.send(Job::Batch(task));
        } else if finished || !self.batch.busy() {
            if self.worker.revision.load(Relaxed) == u64::MAX {
                self.worker.revision.store(self.revision, Relaxed);
                if self.frames.iter().any(Option::is_none) {
                    let _ = self.worker.tx.send(Job::Preview(
                        self.revision,
                        self.p.clone(),
                        self.playhead,
                        false,
                    ));
                }
            }
            if finished && exporting {
                self.status = self.batch.queue_note.clone();
            } else if finished && !exporting && !self.batch.show_variants {
                self.status = format!("种子九宫格   ·   {}", self.batch.sheet_note);
            }
        }
        if self.batch.busy() {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Event as Input;

    #[test]
    fn workbench_queue_runs_and_finishes_after_changing_pages() {
        use crate::editor::review_ui::tests::run;
        let ctx = Context::default();
        let mut p = Project::preset(0);
        p.grid = 128;
        let mut app = Editor::new(&ctx, None, p.clone(), None);
        // Capture requests at the worker boundary. No file picker, output
        // files or timing assumptions about the GPU are needed.
        let (tx, jobs) = std::sync::mpsc::channel();
        let old = std::mem::replace(&mut app.worker.tx, tx);
        let draw = |app: &mut Editor| {
            run(&ctx, app, vec![], vec2(1180., 800.));
        };
        let task = || jobs.try_iter().find_map(|j| match j {
            Job::Batch(t) => Some(t),
            _ => None,
        }).expect("editor did not dispatch a batch job");
        app.batch.folder = Some(std::env::temp_dir());
        for i in 0..2 {
            app.batch.jobs.push(Item::new(Source::snapshot(&p, None), Format::Still(i)));
        }
        assert!(!app.desk.detail);
        app.batch.running = true;
        draw(&mut app);
        let first = task();
        assert!(app.batch.exporting());
        app.batch.running = false;
        app.batch.active.as_ref().unwrap().cancel();
        first.fail("cancelled".into());
        draw(&mut app);
        assert!(matches!(app.batch.jobs[0].state, State::Cancelled));
        assert!(app.batch.jobs[1].pending());
        assert!(!app.batch.busy());

        app.desk.detail = true;
        app.batch.running = true;
        draw(&mut app);
        let second = task();
        app.desk.detail = false;
        second.fail("test error".into());
        draw(&mut app);
        assert!(matches!(app.batch.jobs[1].state, State::Failed(_)));
        assert!(!app.batch.busy());
        assert_eq!(app.worker.revision.load(Relaxed), app.revision);
        app.worker.tx = old;
    }

    #[test]
    fn system_only_projects_can_generate_seed_sheets() {
        let mut p = Project::preset(0);
        p.stack.base.enabled = false;
        assert!(!can_vary(&p, None));
        p.simulation = Some(Arc::new(serde_json::from_value(serde_json::json!({
            "emitters":[{"name":"spark","count":4}]
        })).unwrap()));
        assert!(can_vary(&p, None));
        p.stack.base.locked = true;
        assert!(!can_vary(&p, None));
    }

    #[test]
    fn queue_continues_after_failure_and_can_pause_and_retry() {
        let ctx = Context::default();
        let p = Project::preset(0);
        let mut panel = Panel {
            folder: Some(std::env::temp_dir()),
            running: true,
            jobs: vec![
                Item::new(Source::snapshot(&p, None), Format::Animation),
                Item::new(Source::snapshot(&p, None), Format::Still(3)),
            ],
            ..Default::default()
        };
        let first = panel.next().unwrap();
        assert!(panel.next().is_none());
        first.fail("test failure".into());
        assert!(panel.poll(&ctx));
        assert!(matches!(panel.jobs[0].state, State::Failed(_)));
        let second = panel.next().unwrap();
        assert!(panel.jobs[1].running());
        panel.running = false;
        panel.active.as_ref().unwrap().cancel();
        second.fail(second.load().unwrap_err());
        assert!(panel.poll(&ctx));
        assert!(matches!(panel.jobs[1].state, State::Cancelled));
        assert!(!panel.busy());
        panel.jobs[0].state = State::Pending;
        assert!(panel.next().is_none());
        panel.running = true;
        let again = panel.next().unwrap();
        assert_eq!(again.load().unwrap().0, p);
    }

    #[test]
    fn split_passes_keep_the_snapshot_and_shared_sources() {
        let mut p = Project::preset(0);
        let jet = p.add_layer("jet", 0).unwrap();
        let volume = p.add_layer("volume", 0).unwrap();
        let mut panel = Panel {
            folder: Some(std::env::temp_dir()),
            running: true,
            ..Default::default()
        };
        panel.split(&p, Format::Sequence, false);
        assert_eq!(panel.jobs.len(), 2);
        let first = panel.next().unwrap();
        let main = first.load().unwrap().0;
        assert!(main.stack.get(jet).unwrap().enabled);
        assert!(!main.stack.get(volume).unwrap().enabled);
        first.fail("test".into());
        let ctx = Context::default();
        panel.poll(&ctx);
        let second = panel.next().unwrap();
        assert_eq!(second.load().unwrap().0, p.solo_export(volume).unwrap());
        second.fail("test".into());
        panel.poll(&ctx);
        panel.only = Some(volume);
        panel.split(&p, Format::Animation, true);
        let initial = p.clone();
        p.stack.remove(volume).unwrap();
        let pass = panel.next().unwrap().load().unwrap().0;
        let mut expected = initial.solo_export(volume).unwrap();
        crate::control::isolate_component(&mut expected, volume, "fire").unwrap();
        assert_eq!(pass, expected);
    }

    #[test]
    fn full_recheck_keeps_round_selection_and_draft() {
        let ctx = Context::default();
        let mut p = Project::preset(0);
        p.grid = 256;
        p.stack.draft = 128;
        let mut panel = Panel::default();
        let task = panel.generate(&p, 17, 3);
        assert_eq!(task.load().unwrap().1, 128);
        task.fail(String::new());
        panel.poll(&ctx);
        panel.sheet.as_mut().unwrap().selected = 8;
        let task = panel.recheck(true).unwrap();
        let (sample, grid) = task.load().unwrap();
        assert_eq!((grid, sample.seed), (256, p.seed));
        task.fail(String::new());
        panel.poll(&ctx);
        let s = panel.sheet.as_ref().unwrap();
        assert_eq!((s.frame, s.selected, s.round, s.grid), (17, 8, 3, 256));
        assert_eq!(s.source.as_ref(), &p);
        assert_eq!(panel.recheck(false).unwrap().load().unwrap().1, 128);
    }

    // Locate actual painted labels to exercise hit testing and clipping on
    // a populated contact sheet, including the action row after tile nine.
    #[test]
    fn sheet_pick_apply_and_enqueue_do_not_replace_later_edits() {
        let ctx = Context::default();
        let mut p = Project::preset(0);
        let layer = p.add_layer("electric", 0).unwrap();
        let seeds = engine::seeds(p.seed, 0);
        let mut panel = Panel {
            show_variants: true,
            only: Some(layer),
            ..Default::default()
        };
        let task = panel.generate(&p, 6, 0);
        task.fail(String::new());
        assert!(panel.poll(&ctx));
        let sheet = panel.sheet.as_mut().unwrap();
        for seed in seeds {
            let image = ColorImage::from_rgba_unmultiplied([1, 1], &[62, 71, 81, 255]);
            sheet.tiles.push((
                seed,
                ctx.load_texture(format!("sample{seed}"), image, TextureOptions::LINEAR),
            ));
        }
        let draw = |panel: &mut Panel, p: &Project, events: Vec<Input>| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1100., 850.))),
                events,
                ..Default::default()
            };
            let mut applied = None;
            let frame = ctx.run_ui(input, |root| {
                if !panel.show_variants {
                    CentralPanel::default().show(root, |ui| {
                        panel.queue_ui(ui, p, Format::Still(40), true);
                    });
                    return;
                }
                let (task, action) = panel.sheet_window(&ctx, p, 6, BG[0], true);
                assert!(task.is_none());
                if action.is_some() {
                    applied = action;
                }
            });
            let labels = frame
                .shapes
                .into_iter()
                .filter_map(|s| {
                    let Shape::Text(label) = s.shape else {
                        return None;
                    };
                    let center = label.pos + label.galley.size() * 0.5;
                    s.clip_rect
                        .contains(center)
                        .then(|| (label.galley.text().to_owned(), center))
                })
                .collect::<std::collections::HashMap<_, _>>();
            (labels, applied)
        };
        let click = |panel: &mut Panel, p: &Project, label: &str| {
            for _ in 0..2 {
                draw(panel, p, vec![]);
            }
            let labels = draw(panel, p, vec![]).0;
            let pos = *labels
                .get(label)
                .unwrap_or_else(|| panic!("{label:?} missing from {labels:?}"));
            let mut result = None;
            for pressed in [true, false] {
                let events = vec![
                    Input::PointerMoved(pos),
                    Input::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ];
                if let Some(action) = draw(panel, p, events).1 {
                    result = Some(action);
                }
            }
            result
        };
        click(&mut panel, &p, &format!("{:06}", seeds[8]));
        assert_eq!(panel.sheet.as_ref().unwrap().selected, 8);
        let (applied, frame) = click(&mut panel, &p, "应用选中").unwrap();
        assert_eq!(frame, 6);
        assert_eq!(applied, engine::seeded(&p, seeds[8]));
        panel.show_variants = false;
        click(&mut panel, &applied, "选中入队");
        assert_eq!(panel.jobs.len(), 1);
        assert_eq!(panel.jobs[0].format, Format::Still(6));
        panel.folder = Some(std::env::temp_dir());
        panel.running = true;
        let queued = panel.next().unwrap();
        assert_eq!(
            queued.load().unwrap().0,
            applied.solo_export(layer).unwrap()
        );
        queued.fail(String::new());
        panel.poll(&ctx);
        panel.running = false;
        panel.show_variants = true;
        let mut edited = applied;
        edited.size = if edited.size == 256 { 384 } else { 256 };
        assert!(click(&mut panel, &edited, "应用选中").is_none());
    }
}
