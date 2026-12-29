// SPDX-License-Identifier: GPL-3.0-only

mod batch;
mod capture;
pub(crate) use capture::Capture;
mod curves;
mod exports;
mod graph_ui;
mod presets;
mod review_ui;
mod scene;
pub(crate) mod session;
mod studio;
pub(crate) mod workbench;
const AQUA: Color32 = Color32::from_rgb(91, 215, 198);
use crate::{
    output::{self, Format},
    project::*,
    worker::*,
};
use eframe::egui::*;
use std::{
    path::PathBuf,
    sync::atomic::Ordering::Relaxed,
    time::{Duration, Instant},
};

const HOT: Color32 = Color32::from_rgb(255, 162, 88);
const BASE: Color32 = Color32::from_rgb(18, 20, 25);
const PANEL: Color32 = Color32::from_rgb(27, 30, 37);
const CARD: Color32 = Color32::from_rgb(40, 45, 54);
const MUTED: Color32 = Color32::from_rgb(163, 174, 190);
const TEXT: Color32 = Color32::from_rgb(235, 237, 243);
const BG: [Color32; 5] = [
    Color32::from_rgb(35, 40, 51),
    Color32::from_rgb(8, 10, 15),
    Color32::from_rgb(95, 104, 70),
    Color32::from_rgb(221, 224, 228),
    Color32::from_rgb(65, 70, 80),
];
const BG_NAMES: [&str; 5] = ["石墨", "夜色", "草地", "雪地", "透明格"];
fn title(ui: &mut Ui, s: &str) {
    ui.add_space(5.);
    ui.label(RichText::new(s).strong().color(HOT).size(15.));
    ui.add_space(1.);
}
fn action(label: &str) -> Button<'_> {
    Button::new(RichText::new(label).color(BASE).strong())
        .fill(HOT)
        .corner_radius(6)
}
fn uv() -> Rect {
    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.))
}
struct Controls<'a> {
    curve: &'a mut curves::CurveEditor,
    tracks: &'a mut [crate::animation::Track],
    defaults: &'a Project,
    frame: usize,
    paused: bool,
}
impl Controls<'_> {
    fn wave(
        &mut self,
        ui: &mut Ui,
        fx: &mut crate::animation::Effects,
        defaults: &crate::animation::Effects,
    ) {
        if fx.vapor {
            self.slider(
                ui,
                61,
                "白烟抬升",
                &mut fx.vapor_lift,
                defaults.vapor_lift,
                0.,
                2.,
            );
        }
        self.slider(
            ui,
            5,
            "波环亮度",
            &mut fx.intensity,
            defaults.intensity,
            0.,
            10.,
        );
        self.slider(
            ui,
            6,
            "波环半径",
            &mut fx.radius,
            defaults.radius,
            0.04,
            6.5,
        );
        self.slider(ui, 7, "波环厚度", &mut fx.width, defaults.width, 0.05, 15.);
        ui.horizontal(|ui| {
            self.button(ui, 27);
            if self.keyed(27) {
                self.edit_key(ui, 27, "持续帧数");
                return;
            }
            ui.label("持续帧数");
            ui.add(DragValue::new(&mut fx.duration).range(1..=180));
            if Controls::reset_button(
                ui,
                fx.duration != defaults.duration,
                format!("还原预设 · {} 帧", defaults.duration),
            ) {
                fx.duration = defaults.duration;
            }
        });
    }

    fn button(&mut self, ui: &mut Ui, i: usize) {
        let active = self.curve.open && self.curve.channel == i;
        let keyed = self.tracks[i].frames().next().is_some();
        let name = crate::animation::NAMES[i];
        let (rect, response) = ui.allocate_exact_size(vec2(21., 22.), Sense::click());
        let color = if active {
            HOT
        } else if keyed {
            Color32::from_rgb(94, 211, 190)
        } else {
            MUTED
        };
        ui.painter().rect_filled(
            rect,
            4,
            if active {
                Color32::from_rgb(85, 54, 32)
            } else if response.hovered() {
                Color32::from_gray(78)
            } else {
                CARD
            },
        );
        let c = rect.center();
        let a = c + vec2(-6., 4.);
        let b = c + vec2(6., -4.);
        ui.painter()
            .add(epaint::CubicBezierShape::from_points_stroke(
                [a, a + vec2(8., 0.), b - vec2(8., 0.), b],
                false,
                Color32::TRANSPARENT,
                Stroke::new(1.5, color),
            ));
        for p in [a, b] {
            ui.painter()
                .circle_filled(p, if keyed { 2.3 } else { 1.5 }, color);
        }
        if response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(format!(
                "{}「{}」曲线",
                if active { "收起" } else { "打开" },
                name
            ))
            .clicked()
        {
            self.curve.channel = i;
            self.curve.open = !active;
            self.curve.drag = None;
        }
    }
    fn keyed(&self, i: usize) -> bool {
        self.paused && self.curve.open && self.curve.channel == i && self.tracks[i].has(self.frame)
    }
    fn reset_button(ui: &mut Ui, changed: bool, tooltip: String) -> bool {
        let (r, response) = ui.allocate_exact_size(vec2(22., 22.), Sense::click());
        let color = if response.hovered() {
            HOT
        } else if changed {
            TEXT
        } else {
            MUTED.gamma_multiply(0.6)
        };
        ui.painter()
            .rect_filled(r, 4, if response.hovered() { CARD } else { BASE });
        let center = r.center();
        let arc: Vec<_> = (0..=24)
            .map(|i| center + Vec2::angled(-2.85 + i as f32 * 0.218) * 5.8)
            .collect();
        let stroke = Stroke::new(1.45, color);
        let tip = arc[0];
        ui.painter().add(Shape::line(arc, stroke));
        ui.painter().add(Shape::line(
            vec![tip + vec2(0., -4.), tip, tip + vec2(4., 0.)],
            stroke,
        ));
        response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text(tooltip)
            .clicked()
            && changed
    }
    // Edit the full range even when the graph is zoomed in vertically.
    fn edit_key(&mut self, ui: &mut Ui, i: usize, label: &str) {
        let t = &mut self.tracks[i];
        let f = self.frame;
        let mut value = t.percent(f);
        ui.add_sized(
            [60., 23.],
            Label::new(RichText::new(label).color(HOT).strong()),
        );
        ui.spacing_mut().slider_width = (ui.available_width() - 94.).max(30.);
        let response = ui
            .add(Slider::new(&mut value, 0..=crate::animation::KEY_MAX).suffix("%"))
            .on_hover_text(format!("编辑第 {f} 帧的曲线值。收起曲线后可调整基础值。"));
        let original = self.defaults.curves[i].sample(f as f32).round() as u16;
        let reset = Self::reset_button(
            ui,
            value != original,
            format!("还原预设 · 第 {f} 帧 {original}%\n只还原这一键的数值，保留过渡和其他关键帧"),
        );
        if response.changed() || reset {
            t.set(f, if reset { original } else { value }, t.ease(f));
            ui.ctx().request_repaint();
        }
    }
    fn slider(
        &mut self,
        ui: &mut Ui,
        i: usize,
        label: &str,
        x: &mut f32,
        original: f32,
        min: f32,
        max: f32,
    ) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.;
            self.button(ui, i);
            if self.keyed(i) {
                self.edit_key(ui, i, label);
                return;
            }
            ui.add_sized([60., 23.], Label::new(label).halign(Align::Min));
            ui.spacing_mut().slider_width = (ui.available_width() - 87.).max(30.);
            // A display slider quantizes its bound value even on first layout.
            // Do not round camera drags or imported values when visiting this tab.
            let shown = (*x * 100.).round() / 100.;
            let mut edit = shown;
            let response = ui.add(
                Slider::new(&mut edit, min..=max)
                    .fixed_decimals(2)
                    .step_by(0.01),
            );
            if response.changed() && edit != shown {
                *x = edit;
            }
            if Self::reset_button(
                ui,
                *x != original,
                format!("还原预设 · {label} {original:.2}\n只还原基础值，保留参数曲线"),
            ) {
                *x = original;
            }
        });
    }
}
fn frame() -> Frame {
    Frame::new().fill(PANEL).inner_margin(14)
}
use crate::sequence::Pack;
mod ai;
mod reference_ui;
pub struct Editor {
    desk: workbench::Desk,
    ai: ai::Panel,
    review: review_ui::Review,
    reference: reference_ui::Panel,
    batch: batch::Panel,
    exports: exports::Panel,
    nodes: graph_ui::Panel,
    studio: studio::Tools,
    loading: Option<scene::Loading>,
    pack: Option<Pack>,
    session_path: Option<PathBuf>,
    p: Project,
    saved: Project,
    history: Vec<Project>,
    redo: Vec<Project>,
    pending: Option<Project>,
    cancelling_drag: bool,
    worker: Worker,
    revision: u64,
    draft_floor: u64,
    frames: Vec<Option<TextureHandle>>,
    cards: Vec<Option<TextureHandle>>,
    last: Option<TextureHandle>,
    playhead: usize,
    playing: bool,
    repeat: bool,
    tick: Instant,
    bg: usize,
    ground: bool,
    tab: usize,
    curve: curves::CurveEditor,
    reused: usize,
    adapter: String,
    clip: bool,
    status: String,
    progress: Option<(usize, usize)>,
    file: Option<PathBuf>,
    output: Option<PathBuf>,
    config: String,
    dead: bool,
    format: usize,
    shot: Option<Capture>,
    requested: bool,
    changed: Instant,
}
impl Editor {
    fn effect_tab(p: &Project) -> usize {
        if p.orb.enabled {
            6
        } else if p.electric.enabled {
            5
        } else if p.fx.vapor && p.fx.wave {
            3
        } else {
            0
        }
    }

    fn new(
        ctx: &Context,
        shot: Option<Capture>,
        p: Project,
        session: Option<session::Session>,
    ) -> Self {
        let mut fonts = FontDefinitions::default();
        let windir = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
        for name in ["msyh.ttc", "simhei.ttf", "simsun.ttc", "Deng.ttf"] {
            if let Ok(b) = std::fs::read(PathBuf::from(&windir).join("Fonts").join(name)) {
                fonts
                    .font_data
                    .insert("zh".into(), FontData::from_owned(b).into());
                fonts
                    .families
                    .get_mut(&FontFamily::Proportional)
                    .unwrap()
                    .insert(0, "zh".into());
                break;
            }
        }
        ctx.set_fonts(fonts);
        // Windows can report a light preference after the first egui frame.
        // The workbench panels and canvas are intentionally always dark.
        ctx.set_theme(ThemePreference::Dark);
        ctx.all_styles_mut(|s| {
            s.visuals=Visuals::dark();
            s.spacing.item_spacing = vec2(7., 5.);
            s.spacing.button_padding = vec2(11., 6.);
            s.spacing.interact_size.y = 25.;
            s.visuals.panel_fill = PANEL;
            s.visuals.window_fill = PANEL;
            s.visuals.extreme_bg_color = BASE;
            s.visuals.override_text_color = Some(TEXT);
            s.visuals.widgets.inactive.bg_fill = CARD;
            s.visuals.widgets.inactive.weak_bg_fill = CARD;
            s.visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(68, 74, 86);
            s.visuals.widgets.active.bg_fill = HOT;
            s.visuals.selection.bg_fill = Color32::from_rgb(118, 65, 37);
            s.visuals.selection.stroke = Stroke::new(1., HOT);
            s.visuals.widgets.inactive.fg_stroke.color = HOT;
            for t in [TextStyle::Body, TextStyle::Button] {
                s.text_styles.insert(t, FontId::proportional(14.));
            }
        });
        let mut me = Self {
            desk: workbench::Desk::new(&p),
            loading: None,
            p: p.clone(),
            saved: p.clone(),
            history: vec![],
            redo: vec![],
            pending: None,
            cancelling_drag: false,
            worker: Worker::new(ctx.clone()),
            revision: 0,
            draft_floor: 0,
            pack: None,
            session_path: None,
            ai: Default::default(),
            review: Default::default(),
            reference: Default::default(),
            batch: Default::default(),
            exports: Default::default(),
            nodes: Default::default(),
            studio: studio::Tools::for_project(&p),
            frames: vec![None; p.frames],
            cards: vec![None; PRESETS.len() + crate::gallery::ITEMS.len()],
            last: None,
            playhead: if shot.is_some() && std::env::args().any(|v| v == "--curves") {
                12
            } else if p.orb.enabled || p.electric.enabled {
                p.frames / 3
            } else {
                10usize
            }
            .clamp(p.first, p.last),
            playing: false,
            repeat: true,
            tick: Instant::now(),
            bg: 0,
            ground: std::env::args().any(|v| v == "--ground"),
            tab: if std::env::args().any(|s| s == "--electric") {
                5
            } else if std::env::args().any(|s| s == "--scene") {
                4
            } else {
                Self::effect_tab(&p)
            },
            curve: curves::CurveEditor::new(
                std::env::args().any(|v| v == "--curves"),
                if p.orb.enabled { 62 } else { 0 },
            ),
            reused: 0,
            adapter: "正在连接显卡".into(),
            clip: false,
            status: "拖动旋转，光源固定，滚轮缩放，双击复位".into(),
            progress: None,
            file: None,
            output: None,
            config: String::new(),
            dead: false,
            format: 0,
            shot,
            requested: false,
            changed: Instant::now(),
        };
        if let Some(session) = session {
            session.apply(&mut me);
        }
        if me.shot.is_some() {
            // Screenshot mode is an isolated, read-only UI smoke test. No
            // session restore, no project writes, no interaction required.
            let args = std::env::args().collect::<Vec<_>>();
            let has = |key: &str| args.iter().any(|v| v == key);
            if let Some(frame) = me.shot.as_ref().and_then(|s| s.frame) {
                me.seek(frame);
            }
            if let Some(id) = me.shot.as_ref().and_then(|s| s.layer) {
                me.studio.layers = true;
                me.focus_layer(id);
            }
            if has("--systems") || has("--examples") || has("--water") {
                me.studio.systems = has("--systems");
                me.studio.water = false;
            }
            if has("--examples") || has("--systems") {
                me.studio.layers = false;
                me.studio.examples = true;
            }
            if has("--water") {
                me.studio.layers = false;
                me.studio.examples = true;
                me.studio.water = true;
            }
            if has("--events") {
                me.studio.show_events();
            }
            if has("--post") {
                me.studio.post = true;
            }
            if has("--nodes") {
                me.nodes.open = true;
            }
            if has("--queue") {
                me.exports.open_queue();
            }
            if has("--variants") {
                me.batch.show_variants = true;
            }
            if has("--reference") {
                me.reference.open = true;
            }
            if has("--tracks") {
                me.studio.tracks = true;
                me.curve.open = false;
            }
            if has("--pose") {
                me.studio.view = 1;
            }
            if has("--retime") {
                me.studio.view = 2;
            }
        }
        me.refresh();
        me
    }
    // Old drafts help during continuous edits, but cannot stand in for a
    // different scene, even if they arrive after the new preview was requested.
    fn forget_preview(&mut self) {
        self.last = None;
        self.frames.clear();
        self.reused = 0;
        self.draft_floor = self.revision + 1;
    }
    // History and live MCP edits both replace a project without going through
    // the file picker. Keep the library selection exclusive on these paths.
    fn sync_project_ui(&mut self, old: &Project, replacement: bool) {
        let systems = self.p.simulation.is_some();
        let changed = old.simulation.is_some() != systems
            || studio::Tools::has_water(old) != studio::Tools::has_water(&self.p);
        if replacement || changed {
            self.studio.systems = systems;
            self.studio.water = !systems && studio::Tools::has_water(&self.p);
            self.studio.examples = systems || self.studio.water;
            if systems && (replacement || old.simulation.is_none()) {
                self.studio.layers = false;
            }
        }
        let page = workbench::Desk::page_for(&self.p);
        if replacement || changed || workbench::Desk::page_for(old) != page {
            self.desk.page = page;
            self.desk.compare = 0;
        }
    }
    fn refresh(&mut self) {
        self.revision += 1;
        self.frames = vec![None; self.p.frames];
        self.clip = false;
        self.changed = Instant::now();
        self.worker.focus.store(usize::MAX, Relaxed);
        self.worker.revision.store(self.revision, Relaxed);
        self.dead = false;
        if self
            .worker
            .tx
            .send(Job::Preview(
                self.revision,
                self.p.clone(),
                self.playhead,
                self.ai.reset,
            ))
            .is_err()
        {
            self.dead = true;
            self.status = "后台渲染线程已停止，请保存工程后重启".into();
        }
        self.ai.reset = false;
    }
    fn poll(&mut self, ctx: &Context) {
        while let Ok(msg) = self.worker.rx.try_recv() {
            match msg {
                Reply::Adapter(s) => {
                    self.adapter = s;
                    self.dead = false;
                }
                Reply::Cache(n, count) if n == self.revision => self.reused = count,
                Reply::Card(n, img) => {
                    self.cards[n] =
                        Some(ctx.load_texture(format!("card-{n}"), img, TextureOptions::LINEAR))
                }
                Reply::Frame(r, i, img, clip) if r == self.revision => {
                    self.reference.capture(self.revision, i, &img);
                    self.frames[i] =
                        Some(ctx.load_texture(format!("frame-{i}"), img, TextureOptions::LINEAR));
                    self.clip |= clip;
                    if self.playhead == i {
                        self.last = self.frames[i].clone();
                    }
                }
                Reply::Draft(rev, i, img)
                    if rev >= self.draft_floor
                        && self.playhead == i
                        && self.frames.get(i).is_some_and(Option::is_none) =>
                {
                    self.last = Some(ctx.load_texture("interactive", img, TextureOptions::LINEAR))
                }
                Reply::Progress(i, n) => self.progress = Some((i, n)),
                Reply::Done(result) => {
                    self.progress = None;
                    self.status = match result {
                        Ok((clip,warning)) => format!(
                            "{}已导出 {}{}",
                            if warning.is_empty() {String::new()} else {format!("{warning} · ")},
                            self.output.as_ref().unwrap().display(),
                            if clip { "  ·  边缘有像素" } else { "" }
                        ),
                        Err(e) => {
                            self.config.clear();
                            self.output = None;
                            e
                        }
                    };
                }
                Reply::GridError(rev, e) if rev == self.revision => {
                    self.status = e;
                    self.adapter = "请切换模拟精度".into();
                    self.dead = true;
                    self.playing = false;
                }
                Reply::PreviewError(rev, e) if rev == self.revision => {
                    self.status = e;
                    self.adapter = "预览已暂停".into();
                    self.dead = true;
                    self.playing = false;
                }
                Reply::Error(e) => {
                    self.status = e;
                    self.progress = None;
                    self.dead = true;
                }
                _ => {}
            }
        }
    }
    fn seek(&mut self, i: usize) {
        self.playhead = i.clamp(self.p.first, self.p.last);
        if self.frames.get(self.playhead).is_some_and(Option::is_none) {
            self.worker.focus.store(self.playhead, Relaxed);
        }
        self.tick = Instant::now();
    }
    fn toggle(&mut self) {
        if !self.playing && self.playhead == self.p.last {
            self.seek(self.p.first);
        }
        self.playing = !self.playing;
        self.tick = Instant::now();
    }
    fn save(&mut self) {
        self.playing = false;
        let mut dialog = rfd::FileDialog::new()
            .add_filter("素材工程", &["json"])
            .set_file_name("OreoFX.json");
        if let Some(path) = &self.file {
            if let Some(dir) = path.parent() {
                dialog = dialog
                    .set_directory(dir)
                    .set_file_name(path.file_name().unwrap_or_default().to_string_lossy());
            }
        }
        if let Some(path) = dialog.save_file() {
            if !self.p.valid() {
                self.status = "工程参数不完整，请检查图层、节点和帧段".into();
                return;
            }
            self.status = match session::write_json(&path, &self.p, true) {
                Ok(_) => {
                    self.saved = self.p.clone();
                    self.file = Some(path.clone());
                    format!("工程已保存  {}", path.display())
                }
                Err(e) => e.to_string(),
            };
        }
    }
    fn open(&mut self) {
        if self.loading.is_some() {
            self.status = "请等待网格转换完成".into();
            return;
        }
        self.playing = false;
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("素材与工程", &["json", "glb"])
            .pick_file()
        {
            self.open_path(path);
        }
    }
    fn open_path(&mut self, path: PathBuf) {
        if let Some(role) = workbench::drag_kind(&path) {
            let before = self.p.clone();
            self.use_asset(&path, role);
            if before != self.p {
                self.pending.get_or_insert(before);
                self.refresh()
            }
            return;
        }
        if path
            .file_name()
            .is_some_and(|s| s.eq_ignore_ascii_case(crate::review::FILE))
            && self.open_review(&path)
        {
            return;
        }
        if self.loading.is_some()
            || self.studio.importing()
            || self.progress.is_some()
            || self.pack.as_ref().is_some_and(Pack::saving)
        {
            self.status = "请等转换或导出结束后再打开工程".into();
            return;
        }
        let p = match load_project(&path) {
            Ok(p) => p,
            Err(err) => {
                self.status = err;
                return;
            }
        };
        self.replace_project(p, Some(path), 0, 0);
    }
    fn replace_project(&mut self, p: Project, path: Option<PathBuf>, focus: usize, layer: u32) {
        if self.loading.is_some()
            || self.studio.importing()
            || self.progress.is_some()
            || self.pack.as_ref().is_some_and(Pack::saving)
        {
            self.status = "请等转换或导出结束后再打开工程".into();
            return;
        }
        self.playing = false;
        if self.p != self.saved {
            use rfd::{MessageButtons, MessageDialog, MessageDialogResult};
            match MessageDialog::new()
                .set_title("切换工程")
                .set_description(
                    "当前工程有未保存的修改。打开新工程前保存吗？\n选择“否”会放弃当前修改。",
                )
                .set_buttons(MessageButtons::YesNoCancel)
                .show()
            {
                MessageDialogResult::Yes => {
                    self.save();
                    if self.p != self.saved {
                        return;
                    }
                    if path.is_some() && self.file == path {
                        return;
                    }
                }
                MessageDialogResult::No => {}
                _ => return,
            }
        }
        self.review.open = false;
        self.studio = studio::Tools::for_project(&p);
        self.p = p.clone();
        self.saved = p;
        self.pack = None;
        self.curve = Default::default();
        self.history.clear();
        self.redo.clear();
        self.pending = None;
        self.cancelling_drag = false;
        self.output = None;
        self.config.clear();
        self.forget_preview();
        self.tab = Self::effect_tab(&self.p);
        if self.p.orb.enabled {
            self.curve.channel = 62;
        }
        if self.p.orb.enabled || self.p.electric.enabled {
            self.seek(self.p.frames / 3);
        } else {
            self.seek(10);
        }
        self.nodes = Default::default();
        if let Some(file) = &path {
            self.status = format!("已打开工程  {}", file.display());
        } else {
            self.studio.examples = true;
            self.studio.systems = self.p.simulation.is_some();
            self.studio.water = !self.studio.systems && studio::Tools::has_water(&self.p);
            self.focus_layer(layer);
            self.seek(focus);
            self.status = "已打开示例副本  ·  Ctrl + S 另存工程，T 展开或收起轨道".into();
        }
        self.desk.page = workbench::Desk::page_for(&self.p);
        self.desk.compare = 0;
        if self.desk.page != 0 {
            self.desk.detail = false
        }
        self.file = path;
        self.refresh();
    }
    fn reset_view(&mut self) {
        if self.p.stage.as_ref().is_some_and(|s| s.visual()) {
            self.p.scene.view = 0;
            self.p.yaw = 0.;
            self.p.zoom = 1.;
            self.p.elevation = 24.;
            self.p.pan = 0.;
            self.p.offset = 0.;
            self.p.scene.pitch = 0.;
            return;
        }
        self.p.scene.view = 0;
        self.p.yaw = 0.;
        self.p.elevation = 30.;
        self.p.pan = 0.;
        let defaults = Project::preset(self.p.preset);
        self.p.zoom = defaults.zoom;
        self.p.pan = defaults.pan;
        self.p.offset = defaults.offset;
    }
    fn effect_controls(&mut self, ui: &mut Ui, sub: bool, scene_frame: usize) {
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding.x = 5.;
            ui.spacing_mut().item_spacing.x = 3.;
            for (i, label) in ["烟火", "光照", "镜头", "喷发", "网格", "电流", "穹顶"]
                .iter()
                .enumerate()
            {
                if !sub || i != 4 {
                    ui.selectable_value(
                        &mut self.tab,
                        i,
                        if sub && i == 2 { "运动" } else { *label },
                    );
                }
            }
        });
        ui.add_space(6.);
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.p.shading.show_fire, "火焰");
            ui.checkbox(&mut self.p.shading.show_smoke, "烟雾");
            ui.checkbox(&mut self.p.shading.show_sparks, "火星");
            ui.checkbox(&mut self.p.fx.wave, "冲击波");
        });
        ui.horizontal(|ui| {
            ui.label(if sub{"源帧数"}else{"总帧数"});
            let mut n = self.p.frames;
            if ui
                .add(DragValue::new(&mut n).range(8..=MAX_FRAMES))
                .on_hover_text("8 至 20480 帧，缩短时间轴会保留范围外的关键帧")
                .changed()
            {
                self.p.resize(n);
                self.playing = false;
            }
            ui.label(format!(
                "{:.2} 秒",
                self.p.frames as f32 / self.p.fps as f32
            ));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if sub{return;}
                ComboBox::from_id_salt("grid")
                    .width(116.)
                    .selected_text(format!("模拟 {}³", self.p.grid))
                    .show_ui(ui, |ui| {
                        for (grid, name) in
                            GRIDS.into_iter().zip(["草稿", "标准", "精细", "超精细", "高精度", "极高显存"])
                        {
                            if ui
                                .selectable_value(
                                    &mut self.p.grid,
                                    grid,
                                    format!("{grid}³  {name}"),
                                )
                                .on_hover_text(format!(
                                    "峰值模拟约 {:.1} GiB，含同时可见的独立体积层，另需预览和系统显存",
                                    crate::gpu::estimate(&self.p,grid)
                                ))
                                .changed()
                            {
                                self.playing = false;
                            }
                        }
                    })
                    .response
                    .on_hover_text("模拟网格决定烟火运动细节。导出尺寸单独设置。");
            });
        });
        ui.separator();
        if self.tab == 0 && self.p.shading.mushroom {
            ui.horizontal(|ui| {
                ui.label("烟尾延长");
                let mut extra = self.p.shading.mist_tail;
                let limit = MAX_FRAMES - self.p.frames + extra;
                let changed = ui
                    .add(DragValue::new(&mut extra).range(0..=limit).suffix(" 帧"))
                    .on_hover_text("自动增减总帧数，仅放慢转烟后的翻卷并渐隐，0 恢复原时长。")
                    .changed();
                let add = ui
                    .add_enabled(extra < limit, Button::new("+1 秒"))
                    .clicked();
                if ui.add_enabled(extra > 0, Button::new("还原")).clicked() {
                    self.p.set_mist_tail(0);
                    self.playing = false;
                } else if changed || add {
                    self.p
                        .set_mist_tail(extra + if add { self.p.fps as usize } else { 0 });
                    self.playing = false;
                }
            });
        }
        let defaults = Project::preset(self.p.preset);
        let mut controls = Controls {
            defaults: &defaults,
            curve: &mut self.curve,
            tracks: &mut self.p.curves,
            frame: self.playhead,
            paused: !self.playing,
        };
        if self.tab == 0 {
            ui.add_space(5.);
            ui.horizontal(|ui| {
                ui.label(RichText::new("火焰与余烬").strong().color(HOT).size(15.));
                ui.add_space(12.);
                ui.checkbox(&mut self.p.shading.mushroom, "环形蘑菇云")
                    .on_hover_text("按总帧数生成火环、烟柱和翻卷云冠。独立控制火光、烟量与颜色。局部翻卷由本层的种子和时间决定。");
            });
            ui.add_space(1.);
            controls.slider(ui, 0, "火光", &mut self.p.fire, defaults.fire, 0., 8.);
            controls.slider(
                ui,
                20,
                "余热时长",
                &mut self.p.shading.warmth,
                defaults.shading.warmth,
                0.1,
                8.,
            );
            controls.slider(
                ui,
                39,
                "分支变化",
                &mut self.p.variation,
                defaults.variation,
                0.,
                5.,
            );
            controls.slider(
                ui,
                8,
                "火舌破碎",
                &mut self.p.shading.breakup,
                defaults.shading.breakup,
                0.,
                10.,
            );
            controls.slider(
                ui,
                2,
                "辉光",
                &mut self.p.shading.glow,
                defaults.shading.glow,
                0.,
                10.,
            );
            controls.slider(
                ui,
                3,
                "火星数量",
                &mut self.p.shading.sparks,
                defaults.shading.sparks,
                0.,
                10.,
            );
            ui.separator();
            title(ui, "烟团层次");
            controls.slider(
                ui,
                38,
                "涡旋细节",
                &mut self.p.vortex,
                defaults.vortex,
                0.,
                10.,
            );
            controls.slider(ui, 1, "烟量", &mut self.p.smoke, defaults.smoke, 0., 10.);
            controls.slider(
                ui,
                9,
                "烟团卷边",
                &mut self.p.shading.billows,
                defaults.shading.billows,
                0.,
                10.,
            );
            controls.slider(
                ui,
                10,
                "细节强度",
                &mut self.p.detail,
                defaults.detail,
                0.,
                9.,
            );
            controls.slider(
                ui,
                32,
                "消散速度",
                &mut self.p.decay,
                defaults.decay,
                0.1,
                8.,
            );
            if !self.p.shading.mushroom {
                studio::fluid_knobs(ui, &mut controls, &mut self.p.fluid, sub);
            }
        } else if self.tab == 1 {
            title(ui, "火焰色带");
            let colors = [self.p.shading.ember, self.p.flame, self.p.shading.core];
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 24.), Sense::hover());
            for i in 0..128 {
                let k = i / 64;
                let f = (i % 64) as f32 / 63.;
                let t = f * f * (3. - 2. * f);
                let rgb: [u8; 3] = std::array::from_fn(|n| {
                    (colors[k][n] as f32 * (1. - t) + colors[k + 1][n] as f32 * t).round() as u8
                });
                let x = r.left() + i as f32 * r.width() / 128.;
                ui.painter().rect_filled(
                    Rect::from_min_size(pos2(x, r.top()), vec2(r.width() / 128. + 0.5, r.height())),
                    0,
                    Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
                );
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.;
                controls.button(ui, 28);
                ui.label("余烬");
                ui.color_edit_button_srgb(&mut self.p.shading.ember);
                controls.button(ui, 29);
                ui.label("中焰");
                ui.color_edit_button_srgb(&mut self.p.flame);
                controls.button(ui, 30);
                ui.label("火芯");
                ui.color_edit_button_srgb(&mut self.p.shading.core);
            });
            ui.horizontal(|ui| {
                controls.button(ui, 31);
                ui.label("烟色");
                ui.color_edit_button_srgb(&mut self.p.ash);
                if ui.button("恢复预设颜色").clicked() {
                    let q = Project::preset(self.p.preset);
                    self.p.ash = q.ash;
                    self.p.flame = q.flame;
                    self.p.shading.ember = q.shading.ember;
                    self.p.shading.core = q.shading.core;
                }
            });
            ui.separator();
            let channel = controls.curve.channel;
            if (28..=31).contains(&channel) && controls.keyed(channel) {
                ui.horizontal(|ui| {
                    controls.edit_key(ui, channel, crate::animation::NAMES[channel]);
                });
            }
            title(ui, "体积光照");
            controls.slider(
                ui,
                21,
                "光源方位",
                &mut self.p.shading.sun,
                defaults.shading.sun,
                -900.,
                900.,
            );
            controls.slider(
                ui,
                11,
                "烟雾受光",
                &mut self.p.light,
                defaults.light,
                0.04,
                10.,
            );
            controls.slider(
                ui,
                22,
                "自阴影",
                &mut self.p.shading.shadow,
                defaults.shading.shadow,
                0.,
                10.,
            );
            controls.slider(
                ui,
                40,
                "烟内透光",
                &mut self.p.scatter,
                defaults.scatter,
                0.,
                5.,
            );
            controls.slider(
                ui,
                41,
                "暗部层次",
                &mut self.p.depth,
                defaults.depth,
                0.,
                5.,
            );
            controls.slider(
                ui,
                2,
                "辉光",
                &mut self.p.shading.glow,
                defaults.shading.glow,
                0.,
                10.,
            );
            controls.slider(ui, 0, "火光", &mut self.p.fire, defaults.fire, 0., 8.);
        } else if self.tab == 2 {
            title(ui, "形态与运动");
            controls.slider(ui, 15, "扩散", &mut self.p.spread, defaults.spread, 0.1, 7.);
            controls.slider(ui, 16, "升腾", &mut self.p.lift, defaults.lift, 0., 8.);
            controls.slider(ui, 17, "翻滚", &mut self.p.curl, defaults.curl, 0., 10.);
            controls.slider(ui, 18, "放射", &mut self.p.spikes, defaults.spikes, 0., 5.);
            controls.slider(ui, 19, "侧风", &mut self.p.wind, defaults.wind, -5., 5.);
            ui.separator();
            if !sub {
                title(ui, "正交镜头");
                controls.slider(
                    ui,
                    13,
                    "特效旋转",
                    &mut self.p.yaw,
                    defaults.yaw,
                    -900.,
                    900.,
                );
                controls.slider(
                    ui,
                    23,
                    "俯角",
                    &mut self.p.elevation,
                    defaults.elevation,
                    0.,
                    450.,
                );
                controls.slider(ui, 12, "缩放", &mut self.p.zoom, defaults.zoom, 0.1, 10.);
                controls.slider(
                    ui,
                    24,
                    "垂直偏移",
                    &mut self.p.offset,
                    defaults.offset,
                    -2.5,
                    2.5,
                );
                controls.slider(ui, 73, "水平构图", &mut self.p.pan, defaults.pan, -2.5, 2.5);
                if ui.button("恢复游戏视角").clicked() {
                    self.reset_view();
                }
            }
        } else if self.tab == 6 {
            let orb = &mut self.p.orb;
            let d = defaults.orb;
            ui.horizontal(|ui| {
                ui.checkbox(&mut orb.enabled, "启用粒子穹顶");
                ui.label(RichText::new("负速度反向旋转").color(MUTED).size(12.));
            });
            ui.label(
                RichText::new("展开、环流和消散随总帧数伸缩。高度为半径的倍数。")
                    .size(12.)
                    .color(MUTED),
            );
            title(ui, "形态与环流");
            controls.slider(ui, 62, "穹顶半径", &mut orb.radius, d.radius, 0., 2.);
            controls.slider(ui, 63, "穹顶高度", &mut orb.height, d.height, 0., 2.);
            controls.slider(ui, 64, "环流速度", &mut orb.spin, d.spin, -5., 5.);
            controls.slider(ui, 67, "内核规模", &mut orb.core, d.core, 0., 2.);
            title(ui, "光丝与色彩");
            controls.slider(ui, 65, "光丝密度", &mut orb.density, d.density, 0., 4.);
            controls.slider(ui, 66, "光丝长度", &mut orb.streak, d.streak, 0., 4.);
            controls.slider(ui, 68, "成束程度", &mut orb.breakup, d.breakup, 0., 3.);
            controls.slider(ui, 69, "穹顶亮度", &mut orb.power, d.power, 0., 4.);
            for (i, color, original) in [
                (70, &mut orb.rim, d.rim),
                (71, &mut orb.tint, d.tint),
                (72, &mut orb.hot, d.hot),
            ] {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.;
                    controls.button(ui, i);
                    let label = crate::animation::NAMES[i];
                    if controls.keyed(i) {
                        controls.edit_key(ui, i, label);
                        return;
                    }
                    ui.add_sized([60., 23.], Label::new(label).halign(Align::Min));
                    ui.spacing_mut().interact_size.x = (ui.available_width() - 27.).max(30.);
                    ui.color_edit_button_srgb(color);
                    if Controls::reset_button(ui, *color != original, format!("还原预设 · {label}"))
                    {
                        *color = original;
                    }
                });
            }
        } else if self.tab == 5 {
            let e = &mut self.p.electric;
            let d = defaults.electric;
            ui.horizontal(|ui| {
                ui.checkbox(&mut e.enabled, "启用电流");
                controls.button(ui, 55);
                ui.label("弧光");
                ui.color_edit_button_srgb(&mut e.color);
                if ui.small_button("还原").clicked() {
                    e.color = d.color;
                }
            });
            ui.horizontal(|ui| {
                for (name, values) in [
                    ("复合", [1., 0.8, 0.9, 0.]),
                    ("电环", [1., 0., 0., 0.]),
                    ("落雷", [0., 1., 0., 0.]),
                    ("电球", [0., 0., 1., 0.]),
                    ("云闪", [0., 0., 0., 1.]),
                ] {
                    if ui
                        .button(name)
                        .on_hover_text("启用电流并设置四类电弧的强度，保留现有曲线")
                        .clicked()
                    {
                        e.enabled = true;
                        [e.ring, e.radial, e.shell, e.cloud] = values;
                    }
                }
            });
            title(ui, "放电强度");
            controls.slider(ui, 42, "电流强度", &mut e.power, d.power, 0., 8.);
            controls.slider(ui, 43, "地面电环", &mut e.ring, d.ring, 0., 3.);
            controls.slider(ui, 44, "落地电弧", &mut e.radial, d.radial, 0., 3.);
            controls.slider(ui, 45, "球面游丝", &mut e.shell, d.shell, 0., 3.);
            controls.slider(ui, 56, "云内闪电", &mut e.cloud, d.cloud, 0., 3.);
            title(ui, "白黑闪击");
            let t = self.playhead;
            let fits = t + 2 <= self.p.last;
            let insert=ui.add_enabled(fits && !self.playing, Button::new("此帧插入白黑闪"))
             .on_hover_text("从当前帧起，白闪 2 帧、黑闪 1 帧。覆盖这段内的白闪和黑闪键，可用 Ctrl+Z 撤销。")
             .on_disabled_hover_text("请暂停并在播放范围内留出 3 帧");
            if insert.clicked() {
                e.insert_flash(controls.tracks, t);
                controls.curve.open = true;
                controls.curve.channel = 59;
                controls.curve.focus = Some(t);
            }
            controls.slider(
                ui,
                59,
                "白闪强度",
                &mut e.white_flash,
                d.white_flash,
                0.,
                1.,
            );
            controls.slider(
                ui,
                60,
                "黑闪强度",
                &mut e.black_flash,
                d.black_flash,
                0.,
                1.,
            );
            title(ui, "烟雾与电光");
            controls.slider(ui, 57, "烟雾遮挡", &mut e.occlusion, d.occlusion, 0., 4.);
            controls.slider(ui, 58, "云内透光", &mut e.scatter, d.scatter, 0., 6.);
            ui.label(
                RichText::new("遮挡越高，越难看清烟后的电弧。透光控制附近烟团的亮度。")
                    .size(12.)
                    .color(MUTED),
            );
            title(ui, "空间位置");
            controls.slider(ui, 46, "电环半径", &mut e.radius, d.radius, 0., 3.);
            controls.slider(ui, 47, "球心高度", &mut e.height, d.height, 0., 2.);
            controls.slider(
                ui,
                48,
                "球体半径",
                &mut e.shell_radius,
                d.shell_radius,
                0.,
                2.,
            );
            title(ui, "弧线细节");
            controls.slider(ui, 49, "弧线粗细", &mut e.width, d.width, 0.1, 6.);
            controls.slider(ui, 50, "曲折程度", &mut e.roughness, d.roughness, 0., 3.);
            controls.slider(ui, 51, "分叉密度", &mut e.branches, d.branches, 0., 3.);
            controls.slider(ui, 52, "辉光强度", &mut e.glow, d.glow, 0., 6.);
            controls.slider(ui, 53, "跳动速率", &mut e.speed, d.speed, 0., 5.);
            controls.slider(ui, 54, "电弧组数", &mut e.count, d.count, 1., 32.);
            ui.label(
                RichText::new("电环半径控制落点。跳动速率设为 0 可冻结电弧。")
                    .size(12.)
                    .color(MUTED),
            );
        } else if self.tab == 4 && !sub {
            self.scene_controls(ui, scene_frame);
        } else {
            let fx = &mut self.p.fx;
            ui.add_space(5.);
            ui.horizontal(|ui| {
                ui.label(RichText::new("多阶段喷发").strong().color(HOT).size(15.));
                ui.add_space(12.);
                if ui
                    .checkbox(&mut fx.vapor, "白烟冲击波")
                    .on_hover_text("启用体积白烟。抬升为 0 时贴地扩散，调高后向上卷起。")
                    .changed()
                    && fx.vapor
                {
                    fx.wave = true;
                }
            });
            ui.add_space(1.);
            if fx.vapor {
                controls.wave(ui, fx, &defaults.fx);
                ui.separator();
            }
            controls.slider(
                ui,
                14,
                "喷发强度",
                &mut self.p.emission,
                defaults.emission,
                0.,
                10.,
            );
            let end = self.p.frames - 2;
            for i in 0..2 {
                ui.push_id(i, |ui| {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut fx.enabled[i], ["二段", "三段"][i]);
                        ui.label("起始帧");
                        let (a, b) = if i == 0 {
                            (
                                3,
                                if fx.enabled[1] {
                                    fx.delay[1] - 1
                                } else {
                                    end - 1
                                },
                            )
                        } else {
                            (if fx.enabled[0] { fx.delay[0] + 1 } else { 4 }, end)
                        };
                        let range = a..=b;
                        ui.add(DragValue::new(&mut fx.delay[i]).range(range));
                        if ui.small_button("用当前帧").clicked() {
                            fx.delay[i] = (self.playhead).clamp(a, b);
                        }
                        if i == 0 {
                            fx.delay[1] = fx.delay[1].max(fx.delay[0] + 1);
                        } else {
                            fx.delay[0] = fx.delay[0].min(fx.delay[1] - 1);
                        }
                    });
                    if fx.enabled[i] {
                        controls.slider(
                            ui,
                            34 + i * 2,
                            "强度",
                            &mut fx.gain[i],
                            defaults.fx.gain[i],
                            0.01,
                            8.,
                        );
                        controls.slider(
                            ui,
                            35 + i * 2,
                            "规模",
                            &mut fx.scale[i],
                            defaults.fx.scale[i],
                            0.06,
                            6.,
                        );
                    }
                });
            }
            ui.separator();
            title(ui, "放射与粒子");
            controls.slider(ui, 33, "张角", &mut fx.fan, defaults.fx.fan, 0.05, 6.);
            controls.slider(
                ui,
                3,
                "火星数量",
                &mut self.p.shading.sparks,
                defaults.shading.sparks,
                0.,
                10.,
            );
            controls.slider(ui, 25, "粒径", &mut fx.size, defaults.fx.size, 0.06, 15.);
            controls.slider(ui, 4, "拖尾长度", &mut fx.trail, defaults.fx.trail, 0., 15.);
            controls.slider(
                ui,
                26,
                "下坠",
                &mut fx.gravity,
                defaults.fx.gravity,
                0.,
                15.,
            );
            ui.separator();
            if !fx.vapor {
                title(ui, "冲击波");
                controls.wave(ui, fx, &defaults.fx);
            }
        }
    }
    fn canvas(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if ui.available_width()<540. {ui.spacing_mut().item_spacing.x=4.;ui.spacing_mut().button_padding.x=4.;}
            for (j, name) in BG_NAMES.iter().enumerate() {
                ui.selectable_value(&mut self.bg, j, *name);
            }
            let size=crate::ground::game_side(self.p.size);
            ui.toggle_value(&mut self.ground,"地格").on_hover_text(format!("G  红警 2 地面网格，每格 60 × 30 像素\n游戏画布 {size} × {size}，仅用于对比，不导出"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("复位").clicked() {
                    self.reset_view();
                }
                let camera = self.p.evaluated(self.p.source_head(self.playhead));
                let label = if ui.available_width() < 150. {
                    format!("{:.0}%", 100. * camera.zoom)
                } else {
                    format!(
                        "{:.0}° / {:.0}°    {:.0}%",
                        camera.yaw.rem_euclid(360.),
                        camera.elevation,
                        100. * camera.zoom
                    )
                };
                ui.label(RichText::new(label).color(MUTED));
            });
        });
        let (area, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
        let r = self
            .reference
            .region(ui, area, self.playhead, &self.p, self.bg);
        let dim = r.width();
        let response = ui
            .interact(r, ui.id().with("camera"), Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::Grab);
        if response.dragged() {
            let d = response.drag_delta();
            let visual = self.p.stage.as_ref().is_some_and(|s| s.visual());
            if visual
                && (response.dragged_by(PointerButton::Secondary)
                    || response.dragged_by(PointerButton::Middle)
                    || ui.input(|i| i.modifiers.shift))
            {
                self.p.pan = (self.p.pan + d.x * 2. / dim.max(1.)).clamp(-2.5, 2.5);
                self.p.offset = (self.p.offset + d.y * 2. / dim.max(1.)).clamp(-2.5, 2.5);
            } else {
                let yaw = self.p.yaw + d.x * 0.62;
                let elevation = self.p.elevation + d.y * 0.42;
                self.p.yaw = if visual {
                    (yaw + 180.).rem_euclid(360.) - 180.
                } else {
                    yaw.clamp(-900., 900.)
                };
                self.p.elevation = if visual {
                    elevation.rem_euclid(360.)
                } else {
                    elevation.clamp(0., 450.)
                };
            }
        }
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            self.p.zoom = (self.p.zoom + scroll * 0.0015).clamp(0.1, 10.);
        }
        if response.double_clicked() {
            self.reset_view();
        }
        let paint = ui.painter_at(area);
        paint.rect_filled(r, 4, BG[self.bg]);
        if self.bg == 4 {
            let size = dim / 32.;
            for x in 0..32 {
                for y in 0..32 {
                    if (x + y) % 2 == 0 {
                        paint.rect_filled(
                            Rect::from_min_size(
                                r.min + vec2(x as f32, y as f32) * size,
                                Vec2::splat(size),
                            ),
                            0,
                            Color32::from_gray(90),
                        );
                    }
                }
            }
        }
        if self.ground {
            let side = crate::ground::game_side(self.p.size);
            crate::ground::draw(&paint, r, Vec2::splat(side as f32), BG[self.bg]);
        }
        if let Some(tex) = self.frames.get(self.playhead).and_then(Option::as_ref) {
            self.last = Some(tex.clone());
        }
        if let Some(tex) = &self.last
            && (!self.reference.comparing()
                || self.frames.get(self.playhead).is_some_and(Option::is_some))
        {
            paint.image(tex.id(), r, uv(), Color32::WHITE);
        }
        self.reference.overlay(&paint, r, self.playhead, &self.p);
        self.wireframe(&paint, r);
        if self.ground && dim > 190. {
            let side = crate::ground::game_side(self.p.size);
            let note = Rect::from_min_size(r.left_bottom() + vec2(9., -31.), vec2(175., 22.));
            paint.rect_filled(note, 4, BASE);
            paint.text(
                note.center(),
                Align2::CENTER_CENTER,
                format!("地格 60×30   ·   画布 {side}×{side}"),
                FontId::proportional(12.),
                Color32::from_rgb(112, 215, 192),
            );
        }
        let edge = if self.clip { HOT } else { CARD };
        paint.rect_stroke(r, 4, Stroke::new(1., edge), StrokeKind::Inside);
        let count = self.frames.iter().filter(|f| f.is_some()).count();
        let status = if self.dead {
            "预览暂停".into()
        } else if !self.p.visible() {
            "空图层".into()
        } else if count < self.p.frames {
            format!(
                "{}   {count} / {total}",
                if self.p.stage.as_ref().is_some_and(|s| s.visual()) {
                    "预览"
                } else if self.reused == self.p.frames {
                    "重绘"
                } else {
                    "模拟"
                },
                total = self.p.frames
            )
        } else if self.clip {
            "画面触边，请缩小构图".into()
        } else {
            if self.reused == self.p.frames {
                "已复用体积缓存".into()
            } else {
                format!("预览就绪   {}²", self.p.preview_size())
            }
        };
        let badge = Rect::from_min_size(
            r.min + Vec2::splat(10.),
            vec2(if self.clip { 165. } else { 138. }, 26.),
        );
        paint.rect_filled(badge, 5, BASE);
        paint.text(
            badge.center(),
            Align2::CENTER_CENTER,
            status,
            FontId::proportional(12.),
            if self.clip { HOT } else { MUTED },
        );
    }
    fn timeline(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if ui.button("上帧").clicked() {
                self.playing = false;
                self.seek(self.playhead.saturating_sub(1));
            }
            if ui
                .add(action(if self.playing { "暂停" } else { "播放" }))
                .clicked()
            {
                self.toggle();
            }
            if ui.button("下帧").clicked() {
                self.playing = false;
                self.seek(self.playhead + 1);
            }
            ui.checkbox(&mut self.repeat, "循环")
                .on_hover_text("仅控制预览。导出的 APNG 可在「导出 → 图像」设为循环播放。");
            if self.desk.detail {
                self.timeline_modes(ui)
            } else {
                ui.separator();
                ui.weak(format!(
                    "{} × {}    ·    {} fps",
                    self.p.size, self.p.size, self.p.fps
                ));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!(
                        "{:02}/{:02}  {:.2}s",
                        self.playhead,
                        self.p.last,
                        (self.playhead - self.p.first) as f32 / self.p.fps as f32
                    ))
                    .color(HOT)
                    .monospace(),
                );
            });
        });
        if self.desk.detail && self.studio.tracks && !self.curve.open {
            self.track_panel(ui);
            return;
        }
        if self.desk.detail && self.curve.open && ui.available_width() > 800. {
            self.with_local_time(ui, true);
            return;
        }
        let (r, resp) =
            ui.allocate_exact_size(vec2(ui.available_width(), 60.), Sense::click_and_drag());
        let paint = ui.painter_at(r);
        let (start, end) = if self.desk.detail {
            (0, self.p.frames)
        } else {
            (self.p.first, self.p.last + 1)
        };
        let total = (end - start).max(1);
        let slots = total.min(10);
        let w = r.width() / slots as f32;
        for j in 0..slots {
            let cell = Rect::from_min_size(r.min + vec2(w * j as f32, 0.), vec2(w - 2., 60.));
            paint.rect_filled(cell, 3, BASE);
            let index = start + ((2 * j + 1) * total / (2 * slots)).min(total - 1);
            if let Some(t) = self.frames.get(index).and_then(Option::as_ref) {
                let dim = cell.width().min(72.);
                ui.painter_at(cell).image(
                    t.id(),
                    Rect::from_center_size(cell.center() - vec2(0., 3.), Vec2::splat(dim)),
                    uv(),
                    Color32::WHITE,
                );
            }
            paint.text(
                cell.left_top() + vec2(4., 3.),
                Align2::LEFT_TOP,
                format!("{index:02}"),
                FontId::monospace(10.),
                MUTED,
            );
        }
        if (resp.dragged() || resp.clicked())
            && let Some(p) = resp.interact_pointer_pos()
        {
            self.playing = false;
            self.seek(
                start
                    + (((p.x - r.left()) * total as f32 / r.width()).floor() as usize)
                        .min(total - 1),
            );
        }
        let x = |n: usize| {
            r.left() + r.width() * n.saturating_sub(start).min(total) as f32 / total as f32
        };
        for (a, b) in [(0, self.p.first), (self.p.last + 1, self.p.frames)] {
            if b > a {
                paint.rect_filled(
                    Rect::from_min_max(pos2(x(a), r.top()), pos2(x(b), r.bottom())),
                    0,
                    Color32::from_black_alpha(170),
                );
            }
        }
        if let Some(c) = &self.p.scene.collider {
            for &n in c.keys.keys().filter(|&&n| (start..end).contains(&n)) {
                paint.circle_filled(
                    pos2(x(n) + r.width() / (2. * total as f32), r.bottom() - 5.),
                    3.5,
                    Color32::from_rgb(77, 215, 196),
                );
            }
        }
        if let Some(s) = &self.p.simulation {
            let hover = resp.hover_pos();
            let mut names = Vec::new();
            let mut seen = std::collections::BTreeSet::new();
            for e in s.emitters.iter().filter(|e| e.enabled && e.on.is_empty() && (start..end).contains(&e.start)) {
                let pos = x(e.start)+r.width()/(2.*total as f32);
                if seen.insert(e.start) {
                    paint.line_segment([pos2(pos,r.bottom()-3.),pos2(pos,r.bottom()-10.)],Stroke::new(2.,AQUA));
                }
                if hover.is_some_and(|v| (v.x-pos).abs()<=5.) && names.len()<12 {
                    names.push(format!("F{:02}   {}",e.start,e.name));
                }
            }
            if !names.is_empty() {resp.on_hover_text(names.join("\n"));}
        }
        let cursor = x(self.playhead) + r.width() / (2. * total as f32);
        paint.vline(cursor, r.y_range(), Stroke::new(2., HOT));
        paint.circle_filled(pos2(cursor, r.top() + 3.), 3., HOT);
    }
}
pub fn load_project(path: &std::path::Path) -> Result<Project, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let p: Project = serde_json::from_reader(std::io::BufReader::with_capacity(256 * 1024, file))
        .map_err(|e| format!("无法读取工程  {e}"))?;
    let p = p.upgrade();
    if p.valid() {
        p.check_bindings()?;
        Ok(p)
    } else {
        Err("工程版本或参数范围不受支持".into())
    }
}
impl Editor {
    fn interactive_close(&self, requested: bool) -> bool {
        requested && self.shot.is_none()
    }
    fn layout(&mut self, root: &mut Ui) {
        let ctx = root.ctx().clone();
        self.poll(&ctx);
        self.ai_update(&ctx);
        if self.interactive_close(ctx.input(|i| i.viewport().close_requested())) {
            if self.progress.is_some()
                || self.studio.importing()
                || self.batch.busy()
                || self.pack.as_ref().is_some_and(Pack::saving)
            {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.status = "任务进行中，请等待完成或在右上角「导出」中取消渲染后退出".into();
            } else if self.p != self.saved {
                use rfd::{MessageButtons, MessageDialog, MessageDialogResult};
                let answer = MessageDialog::new()
                    .set_title("Oreo 素材工作台")
                    .set_description(if self.session_path.is_some() {
                        "退出前保存工程文件吗？\n选择“否”仅保留本机草稿，下次启动可继续编辑。"
                    } else {
                        "退出前保存工程文件吗？\n本次草稿保存已暂停。选择“否”会丢弃本次未保存的修改，保留原草稿。"
                    })
                    .set_buttons(MessageButtons::YesNoCancel)
                    .show();
                if answer == MessageDialogResult::Yes {
                    self.save();
                }
                if answer != MessageDialogResult::No && self.p != self.saved {
                    ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                }
            }
        }
        let files = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_owned())
                .collect::<Vec<_>>()
        });
        let project_drop = files.iter().any(|p| {
            p.extension()
                .is_some_and(|v| v.eq_ignore_ascii_case("json"))
        });
        if files.len() == 1
            && let Some(role) = workbench::drag_kind(&files[0])
        {
            if ctx.input(|i| i.modifiers.shift) {
                let prior = self.p.clone();
                self.add_to_stage(&files[0], role, true);
                if prior != self.p {
                    self.pending.get_or_insert(prior);
                    self.refresh()
                }
            } else {
                self.open_path(files[0].clone());
            }
        } else if project_drop {
            if files.len() == 1 {
                self.open_path(files[0].clone());
            } else {
                self.status = "请单独拖入一个 JSON 工程文件".into();
            }
        } else if !files.is_empty() && !self.pack.as_ref().is_some_and(Pack::saving) {
            self.playing = false;
            if let Some(path) = files.iter().find(|p| {
                p.extension().is_some_and(|v| {
                    matches!(v.to_ascii_lowercase().to_str(), Some("obj" | "glb" | "abc"))
                })
            }) {
                self.import_mesh(&ctx, path.clone());
            } else if files
                .iter()
                .all(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("vdb")))
            {
                self.import_vdb(&ctx, files);
            } else if !self.reference.drop_files(&ctx, &files) {
                self.pack = Some(Pack::open(files, self.p.fps));
            }
        }
        let revision_before = self.revision;
        let before = self.p.clone();
        self.poll_mesh();
        let active = self.pack.is_none() && !self.review.open;
        let key = |k| active && ctx.input(|i| i.key_pressed(k));
        let ctrl = ctx.input(|i| i.modifiers.command);
        let mut undo = ctrl && key(Key::Z);
        let mut redo = ctrl && key(Key::Y);
        if ctrl && key(Key::S) {
            self.save();
        }
        if ctrl && key(Key::O) {
            self.open();
        }
        if !ctx.egui_wants_keyboard_input() {
            if ctrl && key(Key::D) {
                self.copy_active();
            }
            if key(Key::T) && !ctrl {
                self.desk.detail = true;
                self.studio.tracks = !self.studio.tracks;
                self.curve.open = false;
                self.studio.layers = true;
            }
            if key(Key::G) && !ctrl {
                self.ground = !self.ground;
            }
            if key(Key::C) && !ctrl {
                self.curve.open = !self.desk.detail || !self.curve.open;
                self.desk.detail = true;
            }
            if key(Key::Space) {
                self.toggle();
            }
            if key(Key::ArrowLeft) {
                self.playing = false;
                self.seek(self.playhead.saturating_sub(1));
            }
            if key(Key::ArrowRight) {
                self.playing = false;
                self.seek(self.playhead + 1);
            }
        }
        if self.playing {
            let step = Duration::from_secs_f64(1. / self.p.fps as f64);
            if self.tick.elapsed() >= step
                && self.desk.sheet_ready(&self.p, self.playhead)
                && self.frames.get(self.playhead).is_some_and(Option::is_some)
            {
                if self.playhead == self.p.last {
                    if self.repeat {
                        self.seek(self.p.first)
                    } else {
                        self.playing = false;
                    }
                } else if self
                    .frames
                    .get(self.playhead + 1)
                    .is_some_and(Option::is_some)
                {
                    self.playhead += 1;
                    self.tick += step;
                    if self.tick.elapsed() > step * 2 {
                        self.tick = Instant::now();
                    }
                }
            }
            ctx.request_repaint_after(Duration::from_millis(6));
        }
        Panel::top("top").frame(frame()).show(root, |ui| {
            ui.horizontal(|ui| {
                if !self.desk.detail && !self.review.open {
                    self.desk_header(ui, &mut undo, &mut redo);
                    return;
                }
                if ui.available_width() < 1180. {
                    ui.spacing_mut().button_padding.x = 6.;
                    ui.spacing_mut().item_spacing.x = 4.;
                }
                if ui.button("‹ 工作台").clicked() {
                    self.desk.detail = false;
                    self.curve.open = false;
                    self.studio.tracks = false
                }
                if ui.available_width() > 1000. {
                    ui.label(
                        RichText::new(concat!("STUDIO   /   ", env!("CARGO_PKG_VERSION")))
                            .size(13.)
                            .color(MUTED),
                    );
                    ui.add_space(18.);
                } else {
                    ui.label(
                        RichText::new(concat!(
                            env!("CARGO_PKG_VERSION_MAJOR"),
                            ".",
                            env!("CARGO_PKG_VERSION_MINOR")
                        ))
                        .size(13.)
                        .color(MUTED),
                    );
                    ui.add_space(4.);
                }
                if self.review.open {
                    self.review_toolbar(ui);
                } else {
                    if ui.button("打开工程").on_hover_text("Ctrl + O").clicked() {
                        self.open();
                    }
                    if ui
                        .add_enabled(
                            !self.pack.as_ref().is_some_and(Pack::saving),
                            Button::new("导入序列"),
                        )
                        .on_hover_text("也可以直接拖入一组连续编号的 PNG")
                        .clicked()
                    {
                        self.playing = false;
                        if let Some(files) = rfd::FileDialog::new()
                            .add_filter("PNG 序列", &["png"])
                            .pick_files()
                        {
                            self.pack = Some(Pack::open(files, self.p.fps));
                        }
                    }
                    if ui
                        .button(if self.p == self.saved {
                            "保存工程"
                        } else {
                            "保存工程 *"
                        })
                        .on_hover_text("Ctrl + S")
                        .clicked()
                    {
                        self.save();
                    }
                    ui.separator();
                    undo |= ui
                        .add_enabled(!self.history.is_empty(), Button::new("撤销"))
                        .clicked();
                    redo |= ui
                        .add_enabled(!self.redo.is_empty(), Button::new("重做"))
                        .clicked();
                }
                self.review_toggle(ui);
                if ui
                    .selectable_label(
                        self.ai.live.is_some(),
                        if self.ai.live.is_some() {
                            "AI 在线"
                        } else {
                            "AI / MCP"
                        },
                    )
                    .clicked()
                {
                    self.ai.open = !self.ai.open;
                }
                if !self.review.open {
                    self.reference.button(ui);
                    self.studio_menu(ui);
                    if ui.available_width() > 410. {
                        if ui
                            .selectable_label(self.batch.show_variants, "九宫格")
                            .clicked()
                        {
                            self.batch.show_variants = !self.batch.show_variants;
                        }
                        if ui.selectable_label(self.nodes.open, "节点").clicked() {
                            self.nodes.open = !self.nodes.open;
                        }
                    }
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    self.export_button(ui);
                });
            });
        });
        if undo && let Some(prior) = self.pending.take() {
            // An in-progress drag has not entered history yet. Cancelling it
            // must not consume the previous edit or re-apply the old pointer.
            self.p = prior;
            self.cancelling_drag = true;
            self.studio.cancel_drag();
            self.nodes.cancel_drag();
            self.curve.reset_selection();
            ctx.stop_dragging();
        } else if undo && !self.history.is_empty() {
            self.redo.push(self.p.clone());
            self.p = self.history.pop().unwrap();
            self.curve.reset_selection();
            self.pending = None;
        } else if redo && self.pending.is_none() && !self.redo.is_empty() {
            self.history.push(self.p.clone());
            self.p = self.redo.pop().unwrap();
            self.curve.reset_selection();
            self.pending = None;
        }
        if (undo || redo) && self.p != before {
            self.sync_project_ui(&before, false);
            self.forget_preview();
            if self.p.preset != before.preset && self.studio.active == 0 {
                self.tab = Self::effect_tab(&self.p);
                self.curve.focus = None;
            }
        }
        self.playhead = self.playhead.clamp(self.p.first, self.p.last);
        let restored = self.cancelling_drag.then(|| self.p.clone());
        Panel::bottom("status")
            .frame(Frame::new().fill(BASE).inner_margin(9))
            .show(root, |ui| {
                ui.horizontal(|ui| {
                    if self.dead && self.progress.is_none() && ui.small_button("重试预览").clicked()
                    {
                        self.refresh();
                    }
                    ui.label(RichText::new(&self.adapter).color(MUTED).size(12.));
                    ui.separator();
                    ui.add(
                        Label::new(
                            RichText::new(&self.status)
                                .color(if self.dead { HOT } else { TEXT })
                                .size(12.),
                        )
                        .truncate(),
                    )
                    .on_hover_text(&self.status);
                });
            });
        self.check_layers();
        if self.review.open {
            self.review_surface(root);
        } else if !self.desk.detail {
            self.desk_body(root);
        } else {
            let expanded = self.curve.open || self.studio.tracks;
            if expanded {
                Panel::bottom("curves")
                    .frame(Frame::new().fill(PANEL).inner_margin(10))
                    .show(root, |ui| self.timeline(ui));
            }
            Panel::left("presets")
                .exact_size(192.)
                .resizable(false)
                .frame(frame())
                .show(root, |ui| self.left_side(ui));
            Panel::right("properties")
                .exact_size(316.)
                .resizable(false)
                .frame(frame())
                .show(root, |ui| {
                    // Keep an oversized value or long asset name in one row
                    // from moving the entire inspector under the canvas.
                    let (area, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
                    let mut body = ui.new_child(
                        UiBuilder::new()
                            .max_rect(area)
                            .layout(Layout::top_down(Align::Min)),
                    );
                    ScrollArea::vertical()
                        .id_salt((
                            "props-scroll",
                            self.tab == 6,
                            self.studio.active,
                            self.studio.view,
                        ))
                        .show(&mut body, |ui| {
                            ui.push_id(("properties", self.studio.active), |ui| {
                                self.studio_properties(ui)
                            });
                        });
                });
            self.playhead = self.playhead.clamp(self.p.first, self.p.last);
            if !expanded {
                Panel::bottom("timeline")
                    .frame(frame())
                    .show(root, |ui| self.timeline(ui));
            }
            CentralPanel::default()
                .frame(frame().fill(BASE))
                .show(root, |ui| self.canvas(ui));
            self.reference_window(&ctx);
            self.graph_window(&ctx);
            self.studio_windows(&ctx);
        }
        // Queue dispatch and completion belong to the editor, including when
        // the export window is closed or the user changes pages mid-render.
        self.batch_windows(&ctx);
        self.task_window(&ctx);
        self.export_window(&ctx);
        self.playhead = self.playhead.clamp(self.p.first, self.p.last);
        if let Some(restored) = restored {
            if self.revision == revision_before {
                self.p = restored;
            }
            self.cancelling_drag = ctx.input(|i| i.pointer.any_down());
        }
        if self.revision == revision_before && self.p != before && !undo && !redo {
            self.pending.get_or_insert(before.clone());
        }
        if !ctx.input(|i| i.pointer.any_down())
            && let Some(p) = self.pending.take()
            && p != self.p
        {
            self.history.push(p);
            self.redo.clear();
            if self.history.len() > 100 {
                self.history.remove(0);
            }
        }
        if self.frames.is_empty()
            || (self.revision == revision_before && before.visual() != self.p.clone().visual())
        {
            self.refresh();
        }
        if let Some(pack) = &mut self.pack
            && !pack.ui(&ctx, BG[self.bg], self.exports.reserved(&ctx))
        {
            self.pack = None;
        }
        let hint = ctx.input(|i| {
            let files = &i.raw.hovered_files;
            if files.len() == 1
                && files[0]
                    .path
                    .as_ref()
                    .and_then(|p| p.extension())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("glb"))
            {
                return Some(if i.modifiers.shift {
                    "松开以与当前舞台合成"
                } else {
                    "松开以载入 GLB · Shift 保留特效"
                });
            }
            files
                .iter()
                .any(|f| {
                    f.path
                        .as_ref()
                        .and_then(|p| p.extension())
                        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
                })
                .then_some(if files.len() == 1 {
                    if files[0]
                        .path
                        .as_ref()
                        .and_then(|p| p.file_name())
                        .is_some_and(|s| s.eq_ignore_ascii_case(crate::review::FILE))
                    {
                        "松开以审阅候选"
                    } else {
                        "松开以打开工程"
                    }
                } else {
                    "请单独拖入一个 JSON 工程文件"
                })
        });
        if let Some(hint) = hint {
            let pen = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::new("drop-project")));
            let rect = ctx.content_rect();
            pen.rect_filled(rect, 0, Color32::from_black_alpha(124));
            pen.rect_filled(
                Rect::from_center_size(rect.center(), vec2(330., 62.)),
                10,
                PANEL,
            );
            pen.text(
                rect.center(),
                Align2::CENTER_CENTER,
                hint,
                FontId::proportional(18.),
                HOT,
            );
        }
        if let Some(shot) = &self.shot {
            let view = (!self.review.open).then_some((self.playhead, self.studio.active));
            if shot.timed_out() || !shot.check_view(view) {
                ctx.send_viewport_cmd(ViewportCommand::Close);
                return;
            }
            if !self.requested
                && self.frames.get(self.playhead).is_some_and(Option::is_some)
                && (self.frames.iter().all(Option::is_some)
                    || self.changed.elapsed()
                        > Duration::from_secs(
                            if self.p.stage.as_ref().is_some_and(|s| s.visual()) {
                                36
                            } else {
                                12
                            },
                        ))
                && self.desk.next.is_none()
                && self.changed.elapsed() > Duration::from_millis(900)
            {
                ctx.send_viewport_cmd(ViewportCommand::Screenshot(Default::default()));
                self.requested = true;
            }
            if let Some(img) = ctx.input(|i| {
                i.events.iter().find_map(|e| {
                    if let Event::Screenshot { image, .. } = e {
                        Some(image.clone())
                    } else {
                        None
                    }
                })
            }) {
                // Retain screenshot mode until the close event on the next UI tick.
                shot.save(&img, view);
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }
}

impl eframe::App for Editor {
    fn raw_input_hook(&mut self, _: &Context, input: &mut RawInput) {
        if self.shot.is_some() {
            // A user's keystrokes or drag over the background window must not
            // seek, rotate, open dialogs, or replace the project being captured.
            input.events.retain(|e| matches!(e, Event::Screenshot { .. }));
            input.hovered_files.clear();
            input.dropped_files.clear();
        }
    }

    fn on_exit(&mut self) {
        if let Some(path) = &self.session_path
            && let Err(error) = session::Session::capture(self).write(path)
        {
            rfd::MessageDialog::new()
                .set_title("Oreo 素材工作台")
                .set_description(format!("本机草稿保存失败  {error}"))
                .show();
        }
    }
    fn ui(&mut self, root: &mut Ui, _: &mut eframe::Frame) {
        self.layout(root)
    }
}
#[cfg(test)]
fn enter_detail(ctx: &Context, app: &mut Editor) {
    assert!(!app.desk.detail);
    review_ui::tests::click(ctx, app, vec2(980., 600.), "精调");
    assert!(app.desk.detail);
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires a GPU"]
    fn project_drops() {
        #[derive(Debug)]
        struct File(PathBuf);
        impl DroppedFile for File {
            fn path(&self) -> &std::path::Path {
                &self.0
            }
            fn bytes(&self) -> Result<Vec<u8>, String> {
                std::fs::read(&self.0).map_err(|err| err.to_string())
            }
        }
        let ctx = Context::default();
        let mut p = Project::default();
        p.grid = 128;
        let mut app = Editor::new(&ctx, None, p.clone(), None);
        let dir = std::env::temp_dir().join(format!("oreofx-drop-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let good = dir.join("闪电风暴.JSON");
        let bad = dir.join("bad.json");
        let mut incoming = p.clone();
        incoming.resize(39);
        incoming.electric.enabled = true;
        std::fs::write(&good, serde_json::to_vec(&incoming).unwrap()).unwrap();
        std::fs::write(&bad, b"not JSON").unwrap();
        let drop_files = |app: &mut Editor, paths: &[&PathBuf]| {
            let mut raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(980., 600.))),
                ..Default::default()
            };
            for path in paths {
                raw.dropped_files
                    .push(std::sync::Arc::new(File(path.to_path_buf())));
            }
            let _ = ctx.run_ui(raw, |ui| app.layout(ui));
        };
        drop_files(&mut app, &[&good, &bad]);
        assert_eq!(app.p, p);
        assert!(app.pack.is_none());
        app.playing = true;
        app.history.push(p.clone());
        let rev = app.revision;
        drop_files(&mut app, &[&good]);
        assert_eq!(app.file.as_ref(), Some(&good));
        assert_eq!(app.p, incoming);
        assert_eq!(app.saved, incoming);
        assert!(app.history.is_empty() && !app.playing);
        assert_eq!((app.tab, app.playhead, app.frames.len()), (5, 13, 39));
        assert!(app.revision > rev);
        let mut orb = Project::preset(6);
        orb.grid = 128;
        std::fs::write(&good, serde_json::to_vec(&orb).unwrap()).unwrap();
        drop_files(&mut app, &[&good]);
        assert_eq!(app.p, orb);
        assert_eq!((app.tab, app.playhead, app.frames.len()), (6, 28, 85));
        assert_eq!(app.curve.channel, 62);
        app.p.fire = 0.23;
        drop_files(&mut app, &[&bad]);
        assert_eq!(app.p.fire, 0.23);
        assert_eq!(app.file.as_ref(), Some(&good));
        assert!(app.pack.is_none());
    }
    #[test]
    #[ignore = "requires a GPU"]
    fn interaction() {
        let ctx = Context::default();
        let mut project = Project::default();
        project.grid = 128;
        let mut app = Editor::new(&ctx, None, project, None);
        enter_detail(&ctx, &mut app);
        let input = |app: &mut Editor, events: Vec<Event>, modifiers: Modifiers| {
            let raw = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(980., 600.))),
                events: std::iter::once(Event::ModifiersChanged(modifiers))
                    .chain(events)
                    .collect(),
                ..Default::default()
            };
            let _ = ctx.run_ui(raw, |ui| app.layout(ui));
        };
        for _ in 0..3 {
            input(&mut app, vec![], Modifiers::NONE);
        }
        let click = |app: &mut Editor, pos: Pos2| {
            for pressed in [true, false] {
                input(
                    app,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            button: PointerButton::Primary,
                            pressed,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                    Modifiers::NONE,
                );
            }
        };
        let key = |app: &mut Editor, key: Key, ctrl: bool| {
            let modifiers = Modifiers {
                command: ctrl,
                ctrl,
                ..Default::default()
            };
            for pressed in [true, false] {
                input(
                    app,
                    vec![Event::Key {
                        key,
                        pressed,
                        physical_key: None,
                        repeat: false,
                        modifiers,
                    }],
                    modifiers,
                );
            }
        };
        let original = app.p.clone();
        let mut c = crate::mesh::Mesh::load(std::path::Path::new("tests/wall.obj"), 30).unwrap();
        c.role = crate::mesh::Role::Emit;
        c.keys.insert(0, c.base);
        c.keys.insert(
            12,
            crate::mesh::Pose {
                power: 1.4,
                offset: [0.15, 0.45, 0.],
                ..c.base
            },
        );
        app.p.scene.collider = Some(c);
        app.tab = 4;
        let untouched = app.p.clone();
        for t in 0..12 {
            app.seek(t);
            input(&mut app, vec![], Modifiers::NONE);
            assert_eq!(
                app.p, untouched,
                "visiting a frame should not insert a pose key"
            );
        }
        app.p = original.clone();
        app.tab = 0;
        app.seek(10);
        input(&mut app, vec![], Modifiers::NONE);
        let initial = app.ground;
        key(&mut app, Key::G, false);
        assert_ne!(app.ground, initial);
        assert_eq!(app.p, original);
        assert!(app.history.is_empty());
        key(&mut app, Key::G, false);
        assert_eq!(app.ground, initial);
        click(&mut app, pos2(65., 241.));
        assert_eq!(app.p.preset, 1);
        assert_eq!(app.p.grid, 128);
        key(&mut app, Key::Z, true);
        assert_eq!(app.p.preset, 0);
        key(&mut app, Key::Y, true);
        assert_eq!(app.p.preset, 1);
        click(&mut app, pos2(462., 526.));
        assert!((50..=57).contains(&app.playhead));
        let old = app.playhead;
        key(&mut app, Key::ArrowRight, false);
        assert_eq!(app.playhead, old + 1);
        key(&mut app, Key::Space, false);
        assert!(app.playing);
        let start = Instant::now();
        while !app.frames.iter().all(Option::is_some) && start.elapsed().as_secs() < 10 {
            std::thread::sleep(Duration::from_millis(20));
            input(&mut app, vec![], Modifiers::NONE);
        }
        assert!(!app.dead);
        assert!(app.frames.iter().all(Option::is_some));
        std::thread::sleep(Duration::from_millis(80));
        input(&mut app, vec![], Modifiers::NONE);
        assert_ne!(app.playhead, old + 1);
        key(&mut app, Key::Space, false);
        click(&mut app, pos2(942., 88.));
        assert_eq!(app.tab, 6);
        click(&mut app, pos2(902., 88.));
        assert_eq!(app.tab, 5);
        click(&mut app, pos2(745., 88.));
        assert_eq!(app.tab, 1);
        click(&mut app, pos2(692., 126.));
        assert!(!app.p.shading.show_fire);
        let start = Instant::now();
        while app.reused != app.p.frames && start.elapsed().as_secs() < 4 {
            std::thread::sleep(Duration::from_millis(12));
            input(&mut app, vec![], Modifiers::NONE);
        }
        assert_eq!(app.reused, app.p.frames);
        click(&mut app, pos2(790., 88.));
        assert_eq!(app.tab, 2);
        assert_eq!(app.p.offset, Project::preset(1).offset);
        key(&mut app, Key::Z, true);
        assert!(app.p.shading.show_fire);
        let original = app.p.spread;
        click(&mut app, pos2(804., 228.));
        assert_ne!(app.p.spread, original);
        let changed = app.p.clone();
        click(&mut app, pos2(951., 228.));
        assert_eq!(app.p.spread, original);
        key(&mut app, Key::Z, true);
        assert_eq!(app.p, changed);
        key(&mut app, Key::Z, true);
        assert_eq!(app.p.spread, original);
        click(&mut app, pos2(835., 88.));
        assert_eq!(app.tab, 3);
        click(&mut app, pos2(690., 228.));
        assert!(app.curve.open);
        assert_eq!(app.curve.channel, 14);
        for _ in 0..4 {
            input(&mut app, vec![], Modifiers::NONE);
        }
        click(&mut app, pos2(711., 88.));
        assert_eq!(app.tab, 0);
        for _ in 0..4 {
            input(&mut app, vec![], Modifiers::NONE);
        }
        click(&mut app, pos2(690., 235.));
        assert_eq!(app.curve.channel, 0);
        assert!(app.curve.open);
        for _ in 0..40 {
            input(&mut app, vec![], Modifiers::NONE);
        }
        let graph = app.curve.graph.unwrap();
        let at = |f: f32, v: f32| {
            pos2(
                graph.left() + graph.width() * f / 95.,
                graph.bottom() - graph.height() * v / 200.,
            )
        };
        let pos = at(36., 150.);
        click(&mut app, pos);
        assert_eq!(app.playhead, 36);
        click(&mut app, pos);
        assert_eq!(app.p.curves[0].percent(36), 150);
        input(
            &mut app,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
            Modifiers::NONE,
        );
        let dest = at(39., 65.);
        input(&mut app, vec![Event::PointerMoved(dest)], Modifiers::NONE);
        input(
            &mut app,
            vec![Event::PointerButton {
                pos: dest,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
            Modifiers::NONE,
        );
        assert_eq!(app.p.curves[0].percent(39), 65);
        assert!(!app.p.curves[0].has(36));
        key(&mut app, Key::Z, true);
        assert_eq!(app.p.curves[0].percent(36), 150);
        key(&mut app, Key::Y, true);
        assert_eq!(app.p.curves[0].percent(39), 65);
        for pressed in [true, false] {
            input(
                &mut app,
                vec![
                    Event::PointerMoved(dest),
                    Event::PointerButton {
                        pos: dest,
                        button: PointerButton::Secondary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
                Modifiers::NONE,
            );
        }
        assert!(!app.p.curves[0].has(39));
        app.seek(80);
        app.curve.focus = Some(80);
        for _ in 0..40 {
            input(&mut app, vec![], Modifiers::NONE);
        }
        let late = at(24. * 95. / 48., 125.);
        click(&mut app, late);
        click(&mut app, late);
        assert_eq!(app.playhead, 71);
        assert_eq!(app.p.curves[0].percent(71), 125);
        app.p.curves[0].set(71, 125, crate::animation::Ease::Hold);
        let before = app.p.clone();
        let from = pos2(818., 235.);
        let to = pos2(859., 235.);
        input(
            &mut app,
            vec![
                Event::PointerMoved(from),
                Event::PointerButton {
                    pos: from,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Modifiers::NONE,
                },
            ],
            Modifiers::NONE,
        );
        input(&mut app, vec![Event::PointerMoved(to)], Modifiers::NONE);
        let value = app.p.curves[0].percent(71);
        assert!(value > 600, "dragged key is {value}%");
        input(
            &mut app,
            vec![Event::PointerButton {
                pos: to,
                button: PointerButton::Primary,
                pressed: false,
                modifiers: Modifiers::NONE,
            }],
            Modifiers::NONE,
        );
        assert!(
            app.curve.dragging_wide,
            "editing a high key should expand the graph"
        );
        let mut expected = before.clone();
        expected.curves[0].set(71, value, crate::animation::Ease::Hold);
        assert_eq!(
            app.p, expected,
            "slider changed a different key, easing, or base value"
        );
        key(&mut app, Key::Z, true);
        assert_eq!(app.p, before);
        key(&mut app, Key::Y, true);
        assert_eq!(app.p, expected);
        click(&mut app, pos2(951., 235.));
        let mut restored = expected.clone();
        let preset = Project::preset(app.p.preset);
        restored.curves[0].set(
            71,
            preset.curves[0].sample(71.).round() as u16,
            crate::animation::Ease::Hold,
        );
        assert_eq!(app.p, restored, "reset must affect only the selected key");
        key(&mut app, Key::Z, true);
        assert_eq!(app.p, expected);
        click(&mut app, pos2(690., 235.));
        assert!(!app.curve.open);
        assert!(app.p.valid());
        // Simulate changing precision and undoing a selection while the worker is active.
        for grid in [128, 192] {
            app.p.grid = grid;
            app.refresh();
            let start = Instant::now();
            while app.frames[71].is_none() && start.elapsed().as_secs() < 10 {
                std::thread::sleep(Duration::from_millis(12));
                input(&mut app, vec![], Modifiers::NONE);
            }
            assert!(!app.dead && app.frames[71].is_some());
            assert!(app.adapter.contains(&format!("{grid}³")));
        }
        // Exercise the real exit hook and next-launch path in an isolated directory.
        let dir = PathBuf::from("test-output").join(format!("resume-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("session.json");
        let file = dir.join("测试工程.json");
        app.file = Some(file.clone());
        app.session_path = Some(path.clone());
        let data = serde_json::to_vec_pretty(&app.saved).unwrap();
        std::fs::write(&file, &data).unwrap();
        app.ground = true;
        app.bg = 3;
        app.tab = 2;
        app.format = 1;
        app.curve.open = true;
        app.curve.channel = 19;
        app.curve.focus = Some(71);
        app.seek(71);
        let prior = app.p.clone();
        let saved = app.saved.clone();
        assert_ne!(prior, saved);
        eframe::App::on_exit(&mut app);
        drop(app);
        assert_eq!(std::fs::read(&file).unwrap(), data);
        let open =
            |explicit| Editor::start(&Context::default(), None, explicit, Some(path.clone()));
        let mut resumed = open(None);
        assert_eq!(resumed.p, prior);
        assert_eq!(resumed.saved, saved);
        assert_eq!(resumed.file, Some(file.clone()));
        assert_eq!(
            (resumed.playhead, resumed.bg, resumed.tab, resumed.format),
            (71, 3, 2, 1)
        );
        assert!(resumed.ground && resumed.curve.open && !resumed.playing);
        assert_eq!((resumed.curve.channel, resumed.curve.focus), (19, Some(71)));
        let other = Project::preset(3);
        let mut explicit = open(Some((file.clone(), other.clone())));
        assert_eq!(explicit.p, other);
        let preserved = std::fs::read_dir(session::backups(&path))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(load_project(&preserved).unwrap(), prior);
        eframe::App::on_exit(&mut explicit);
        drop(explicit);
        assert_eq!(load_project(&preserved).unwrap(), prior);
        assert_eq!(std::fs::read(&file).unwrap(), data);
        std::fs::write(&file, serde_json::to_vec(&prior).unwrap()).unwrap();
        resumed.saved = prior.clone();
        eframe::App::on_exit(&mut resumed);
        drop(resumed);
        let clean = open(None);
        assert_eq!(clean.p, prior);
        assert_eq!(clean.p, clean.saved);
        drop(clean);
        std::fs::write(&file, serde_json::to_vec(&other).unwrap()).unwrap();
        assert_eq!(open(None).p, other);
        std::fs::write(&path, b"corrupt").unwrap();
        let mut fallback = open(None);
        assert_eq!(fallback.p, Project::default());
        assert!(fallback.session_path.is_none());
        assert!(fallback.status.contains("Ctrl + S"));
        eframe::App::on_exit(&mut fallback);
        assert_eq!(std::fs::read(&path).unwrap(), b"corrupt");
    }
}
#[cfg(test)]
mod gallery_test {
    use super::*;
    fn changed(a: &serde_json::Value, b: &serde_json::Value, at: &str, edits: &mut Vec<String>) {
        if a == b {
            return;
        }
        match (a, b) {
            (serde_json::Value::Object(x), serde_json::Value::Object(y)) => {
                for (k, v) in x {
                    changed(v, &b[k], &format!("{at}/{k}"), edits);
                }
                for (k, v) in y {
                    if !x.contains_key(k) {
                        edits.push(format!("added {at}/{k}={v}"));
                    }
                }
            }
            (serde_json::Value::Array(x), serde_json::Value::Array(y)) if x.len() == y.len() => {
                for (i, (l, r)) in x.iter().zip(y).enumerate() {
                    changed(l, r, &format!("{at}/{i}"), edits);
                }
            }
            _ => edits.push(format!("{at}: {a} -> {b}")),
        }
    }
    #[test]
    #[ignore = "GPU"]
    fn screenshot_stays_noninteractive_through_exit() {
        let ctx = Context::default();
        let root = PathBuf::from("test-output");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join(format!("offscreen-{}.png", std::process::id()));
        let mut request = Capture::new(path.clone()).unwrap();
        request.frame = Some(40);
        let mut editor = Editor::launch(&ctx, Some(request.clone()), None);
        assert_eq!(editor.playhead, 40);
        assert!(editor.session_path.is_none());
        assert!(editor.open_launch_review(&root.join("missing-gallery-for-shot")).is_err());
        assert!(!path.exists());
        editor.p.seed = editor.p.seed.wrapping_add(1);
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(980., 600.))),
            ..Default::default()
        };
        input.events.push(Event::Screenshot {
            viewport_id: ViewportId::ROOT,
            user_data: Default::default(),
            image: std::sync::Arc::new(ColorImage::filled([4, 4], HOT)),
        });
        input.events.push(Event::PointerMoved(Pos2::new(123., 456.)));
        input.events.push(Event::Text("unrelated".into()));
        input.events.push(Event::ModifiersChanged(Modifiers::CTRL));
        input.hovered_files.push(HoveredFile::default());
        eframe::App::raw_input_hook(&mut editor, &ctx, &mut input);
        assert!(matches!(input.events.as_slice(), [Event::Screenshot { .. }]));
        assert!(input.dropped_files.is_empty() && input.hovered_files.is_empty());
        let _ = ctx.run_ui(input, |ui| editor.layout(ui));
        assert_eq!(editor.playhead, 40);
        request.result().unwrap();
        assert_eq!(::image::image_dimensions(&path).unwrap(), (4, 4));
        assert!(!editor.interactive_close(true));
        assert!(editor.session_path.is_none());
        eframe::App::on_exit(&mut editor);
        editor.shot = None;
        assert!(editor.interactive_close(true));
        assert!(!editor.interactive_close(false));
    }
    #[test]
    #[ignore = "GPU"]
    fn undo_in_flight_cancels_only_current_layer_drag() {
        let ctx = Context::default();
        let mut p = Project::preset(6);
        p.grid = 128;
        let id = p.add_layer("particles", 0).unwrap();
        let layer = p.stack.get_mut(id).unwrap();
        layer.start = 4;
        layer.end = Some(32);
        layer.name = "拖动测试".into();
        let first = p.clone();
        p.zoom *= 0.9;
        let mut editor = Editor::new(&ctx, None, p.clone(), None);
        enter_detail(&ctx, &mut editor);
        editor.history.push(first.clone());
        let tick = |app: &mut Editor, events: Vec<Event>| {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(980., 600.))),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| app.layout(ui))
        };
        for _ in 0..3 {
            let _ = tick(&mut editor, vec![]);
        }
        let pass = tick(&mut editor, vec![]);
        let y = pass
            .shapes
            .iter()
            .find_map(|item| {
                if let epaint::Shape::Text(t) = &item.shape
                    && t.galley.text() == "拖动测试"
                    && t.pos.y > 400.
                {
                    Some(t.pos.y + t.galley.size().y * 0.5)
                } else {
                    None
                }
            })
            .unwrap();
        let button = |x, pressed| Event::PointerButton {
            pos: pos2(x, y),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let undo = |pressed| {
            vec![
                Event::ModifiersChanged(Modifiers::CTRL | Modifiers::COMMAND),
                Event::Key {
                    key: Key::Z,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: Modifiers::CTRL | Modifiers::COMMAND,
                },
            ]
        };
        let _ = tick(
            &mut editor,
            vec![Event::PointerMoved(pos2(304., y)), button(304., true)],
        );
        let _ = tick(&mut editor, vec![Event::PointerMoved(pos2(355., y))]);
        let _ = tick(&mut editor, vec![Event::PointerMoved(pos2(389., y))]);
        assert!(editor.p.stack.get(id).unwrap().start > 4 && editor.pending.is_some());
        let _ = tick(&mut editor, undo(true));
        assert_eq!(editor.p, p);
        let _ = tick(&mut editor, undo(false));
        let _ = tick(
            &mut editor,
            vec![Event::PointerMoved(pos2(408., y)), button(408., false)],
        );
        assert!(editor.pending.is_none() && editor.history.len() == 1 && editor.redo.is_empty());
        assert_eq!(editor.p, p);
        let _ = tick(&mut editor, undo(true));
        assert_eq!(editor.p, first);
    }
    #[test]
    #[ignore = "GPU"]
    fn compact_lists_reveal_selected_layer() {
        let ctx = Context::default();
        let item = &crate::gallery::ITEMS[3];
        let mut editor = Editor::new(&ctx, None, item.project().unwrap(), None);
        enter_detail(&ctx, &mut editor);
        for id in [item.layer, 0, 8, 2, 6] {
            editor.focus_layer(id);
            let label = editor.p.stack.get(id).unwrap().name.clone();
            let mut visible = Vec::new();
            for _ in 0..3 {
                let raw = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(980., 600.))),
                    ..Default::default()
                };
                let pass = ctx.run_ui(raw, |ui| editor.layout(ui));
                visible.clear();
                for item in pass.shapes {
                    if let epaint::Shape::Text(t) = item.shape
                        && t.galley.text() == label
                    {
                        let r = Rect::from_min_size(t.pos, t.galley.size());
                        if item.clip_rect.contains(r.center()) {
                            visible.push(r);
                        }
                    }
                }
            }
            assert!(
                visible.iter().any(|r| r.center().x < 210.)
                    && visible.iter().any(|r| r.center().y > 385.),
                "layer {id} {label} missing from a compact list {visible:?}"
            );
        }
    }
    #[test]
    #[ignore = "GPU"]
    fn liquid_inspector_fits_both_sides_of_a_compact_window() {
        let ctx = Context::default();
        let mut editor = Editor::new(
            &ctx,
            None,
            crate::liquid::project("jet", 489).unwrap(),
            None,
        );
        enter_detail(&ctx, &mut editor);
        for name in ["splash", "underwater", "jet"] {
            let p = crate::liquid::project(name, 489).unwrap();
            editor.replace_project(p, None, 8, 1);
            editor.studio.layers = true;
            editor.focus_layer(1);
            for (w, h) in [(980., 600.), (1280., 850.)] {
                let mut text = Vec::new();
                for _ in 0..3 {
                    let raw = RawInput {
                        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w, h))),
                        ..Default::default()
                    };
                    let pass = ctx.run_ui(raw, |ui| editor.layout(ui));
                    text.clear();
                    for it in pass.shapes {
                        if let epaint::Shape::Text(t) = it.shape {
                            let r = Rect::from_min_size(t.pos, t.galley.size());
                            if it.clip_rect.contains(r.center()) {
                                text.push((t.galley.text().to_owned(), r));
                            }
                        }
                    }
                }
                for (key, lo, hi) in [
                    ("轨道", 0., 192.),
                    ("事件", 0., 192.),
                    ("内容", w - 316., w),
                    ("后期", w - 316., w),
                    ("复位", 192., w - 316.),
                ] {
                    let matches: Vec<_> = text.iter().filter(|(s, _)| s == key).collect();
                    assert!(
                        matches
                            .iter()
                            .any(|(_, r)| r.left() >= lo - 1. && r.right() <= hi + 1.),
                        "{name} at {w}: {key} {matches:?}"
                    );
                }
                if h > 700. {
                    assert!(
                        text.iter()
                            .any(|(s, r)| s == "喷出速度" && r.left() > w - 316.)
                    );
                    for (s, r) in &text {
                        if s == "↺" && r.center().x > w - 316. {
                            assert!(r.right() < w - 2., "{name}: {r:?}")
                        }
                    }
                }
            }
        }
    }
    #[test]
    #[ignore = "GPU"]
    fn viewing_controls_does_not_edit_the_project() {
        let ctx = Context::default();
        let mut editor = Editor::new(&ctx, None, Project::preset(6), None);
        let mut errors = Vec::new();
        for item in &crate::gallery::ITEMS {
            let project = item.project().unwrap();
            let before = serde_json::to_value(&project).unwrap();
            editor.replace_project(project.clone(), None, item.focus, item.layer);
            let ids = project.stack.iter().map(|s| s.id).collect::<Vec<_>>();
            for id in ids {
                editor.focus_layer(id);
                for view in 0..=3 {
                    editor.studio.view = view.min(2);
                    editor.studio.post = view == 3;
                    for _ in 0..2 {
                        let raw = RawInput {
                            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(980., 600.))),
                            ..Default::default()
                        };
                        let _ = ctx.run_ui(raw, |ui| editor.layout(ui));
                    }
                    if editor.p != project {
                        let after = serde_json::to_value(&editor.p).unwrap();
                        changed(
                            &before,
                            &after,
                            &format!("{} layer {id} view {view}", item.id),
                            &mut errors,
                        );
                        editor.p = project.clone();
                    }
                }
            }
            editor.studio.post = false;
        }
        assert!(
            errors.is_empty(),
            "{}",
            errors
                .iter()
                .take(22)
                .cloned()
                .collect::<Vec<_>>()
                .join("\n")
        );
    }
}
