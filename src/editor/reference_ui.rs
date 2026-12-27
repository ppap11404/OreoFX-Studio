// SPDX-License-Identifier: GPL-3.0-only
//! References are session-local. Only explicit fit operations touch the project.
use super::*;
use crate::reference::{
    Clip, Fit, Input, LoadOptions, Mode, Signal, Stats, Sync as Playback, Target, Timing,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize},
    mpsc,
};

const TEAL: Color32 = Color32::from_rgb(95, 218, 197);

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum DisplayMode {
    #[default]
    Pair,
    Overlay,
    Off,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Metric {
    #[default]
    Radius,
    Coverage,
    Brightness,
}
impl Metric {
    fn value(self, s: Stats) -> f32 {
        match self {
            Self::Radius => s.radius,
            Self::Coverage => s.coverage,
            Self::Brightness => s.brightness,
        }
    }
}

#[derive(Clone)]
struct Selection {
    paths: Vec<PathBuf>,
    siblings: bool,
}
#[derive(Default)]
struct Progress {
    stop: AtomicBool,
    count: AtomicUsize,
    total: AtomicUsize,
}
struct Loading {
    selection: Selection,
    progress: Arc<Progress>,
    result: mpsc::Receiver<Result<Clip, String>>,
}
impl Drop for Loading {
    fn drop(&mut self) {
        self.progress.stop.store(true, Relaxed);
    }
}

pub(super) struct Panel {
    pub(super) open: bool,
    view: DisplayMode,
    last_view: DisplayMode,
    opacity: f32,
    guides: bool,
    clip: Option<Clip>,
    selection: Option<Selection>,
    opts: LoadOptions,
    loading: Option<Loading>,
    texture: Option<(usize, TextureHandle)>,
    timing: Timing,
    fit: Fit,
    metric: Metric,
    revision: u64,
    observations: Vec<Option<Stats>>,
    note: String,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            open: false,
            view: DisplayMode::Pair,
            last_view: DisplayMode::Pair,
            opacity: 0.50,
            guides: false,
            clip: None,
            selection: None,
            opts: LoadOptions::default(),
            loading: None,
            texture: None,
            timing: Timing::default(),
            fit: Fit::default(),
            metric: Metric::default(),
            revision: 0,
            observations: vec![],
            note: String::new(),
        }
    }
}

fn extension(path: &std::path::Path, ext: &str) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

impl Panel {
    pub(super) fn export_ui(&mut self, ui: &mut Ui) {
        let Some(clip) = &self.clip else {
            ui.label("先在「参考匹配」中载入图片、序列或动画。");
            return;
        };
        let profile = &clip.profile;
        ui.add(Label::new(format!("{}   ·   {} 帧", profile.name, profile.frame_count)).truncate())
            .on_hover_text(&profile.name);
        ui.weak("保存整段参考素材的逐帧测量值与五段色带。");
        ui.horizontal(|ui| {
            for ext in ["json", "csv"] {
                if ui
                    .button(format!("保存为 {}", ext.to_uppercase()))
                    .on_hover_text("导出整段原始像素测量值和五段色带，需选择新文件。")
                    .clicked()
                    && let Some(dest) = rfd::FileDialog::new()
                        .add_filter("参考数据", &[ext])
                        .set_file_name(format!("Reference.{ext}"))
                        .save_file()
                {
                    self.note = match clip.export(&dest) {
                        Ok(()) => format!("已导出  {}", dest.display()),
                        Err(e) => format!("写入失败  {e}"),
                    }
                }
            }
        });
        ui.add(Label::new(&self.note).wrap());
    }
    pub(super) fn comparing(&self) -> bool {
        self.clip.is_some() && self.view != DisplayMode::Off
    }
    pub(super) fn button(&mut self, ui: &mut Ui) {
        let response = ui
            .selectable_label(self.open || self.comparing(), "参考匹配")
            .on_hover_text("打开或收起参考面板。右键快速显隐已加载的参考。");
        if response.clicked() {
            self.open = !self.open
        }
        if response.secondary_clicked() && self.clip.is_some() {
            self.view = if self.view == DisplayMode::Off {
                self.last_view
            } else {
                DisplayMode::Off
            }
        }
    }

    pub(super) fn drop_files(&mut self, ctx: &Context, files: &[PathBuf]) -> bool {
        let accepted = match files {
            [p] => {
                p.is_dir()
                    || ["png", "apng", "gif", "shp"]
                        .iter()
                        .any(|e| extension(p, e))
            }
            [a, b]
                if extension(a, "shp") && extension(b, "pal")
                    || extension(b, "shp") && extension(a, "pal") =>
            {
                true
            }
            [_, _, ..] => {
                files.iter().all(|p| extension(p, "png"))
                    && (self.open || ctx.input(|i| i.modifiers.shift))
            }
            _ => false,
        };
        if accepted {
            self.select(ctx, files.to_vec(), false)
        }
        accepted
    }

    fn select(&mut self, ctx: &Context, mut paths: Vec<PathBuf>, siblings: bool) {
        self.open = true;
        if let [shp] = paths.as_slice()
            && extension(shp, "shp")
            && !shp.with_extension("pal").is_file()
        {
            let Some(pal) = rfd::FileDialog::new()
                .set_title("请选择这份 SHP 使用的色盘")
                .add_filter("红警色盘", &["pal"])
                .set_directory(shp.parent().unwrap_or(std::path::Path::new(".")))
                .pick_file()
            else {
                self.note = "已取消。也可以将 SHP 和 PAL 一起拖入。".into();
                return;
            };
            paths.push(pal);
        }
        self.begin(ctx, Selection { paths, siblings });
    }

    fn begin(&mut self, ctx: &Context, selection: Selection) {
        self.loading = None;
        self.note.clear();
        let progress = Arc::new(Progress::default());
        let status = Arc::clone(&progress);
        let ctx = ctx.clone();
        let (tx, result) = mpsc::channel();
        let request = selection.clone();
        let options = self.opts;
        match std::thread::Builder::new()
            .name("OreoFX-reference".into())
            .spawn(move || {
                let loaded =
                    Input::select(request.paths, None, request.siblings).and_then(|source| {
                        Clip::load(source, options, |i, n| {
                            status.count.store(i, Relaxed);
                            status.total.store(n, Relaxed);
                            !status.stop.load(Relaxed)
                        })
                    });
                if tx.send(loaded).is_ok() {
                    ctx.request_repaint()
                }
            }) {
            Ok(_) => {
                self.loading = Some(Loading {
                    selection,
                    progress,
                    result,
                })
            }
            Err(e) => self.note = e.to_string(),
        }
    }

    fn poll(&mut self, ctx: &Context) {
        let Some(task) = &self.loading else { return };
        match task.result.try_recv() {
            Ok(Ok(clip)) => {
                if self.view == DisplayMode::Off {
                    self.view = self.last_view
                }
                self.texture = None;
                self.selection = Some(task.selection.clone());
                self.loading = None;
                self.note = if clip.profile.peak_frame.is_none() {
                    "此参考没有可见像素。请检查去底色选项或原图的透明通道。".into()
                } else {
                    String::new()
                };
                self.clip = Some(clip);
                ctx.request_repaint();
            }
            Err(mpsc::TryRecvError::Empty) => ctx.request_repaint_after(Duration::from_millis(60)),
            outcome => {
                self.note = match outcome {
                    Ok(Err(e)) => format!("读取失败   {e}"),
                    _ => "参考读取中断".into(),
                };
                self.loading = None;
                self.open = true;
            }
        }
    }

    // Keep only the statistics. Completed previews can be matched immediately,
    // without a second round of GPU rendering when the panel opens.
    pub(super) fn capture(&mut self, revision: u64, i: usize, img: &ColorImage) {
        if self.revision != revision {
            self.revision = revision;
            self.observations.clear()
        }
        if self.observations.len() <= i {
            self.observations.resize(i + 1, None)
        }
        self.observations[i] = Some(Stats::preview(img).square(img.size.map(|v| v as u32)));
    }

    pub(super) fn region(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        frame: usize,
        p: &Project,
        bg: usize,
    ) -> Rect {
        let full =
            Rect::from_center_size(area.center(), Vec2::splat(area.size().min_elem().max(40.)));
        let Some(clip) = &self.clip else { return full };
        if self.view == DisplayMode::Off {
            return full;
        }
        self.last_view = self.view;
        let index = self.timing.index(clip, p, frame);
        if self.texture.as_ref().is_none_or(|(old, _)| *old != index) {
            let pixels = &clip.pixels[index];
            let image = ColorImage::from_rgba_unmultiplied(
                [pixels.width() as usize, pixels.height() as usize],
                pixels.as_raw(),
            );
            match &mut self.texture {
                Some((prev, texture)) => {
                    texture.set(image, TextureOptions::LINEAR);
                    *prev = index
                }
                None => {
                    self.texture = Some((
                        index,
                        ui.ctx()
                            .load_texture("reference", image, TextureOptions::LINEAR),
                    ))
                }
            }
        }
        if self.view != DisplayMode::Pair {
            return full;
        }
        let dim = ((area.width() - 8.) * 0.5).min(area.height()).max(16.);
        let shift = vec2(dim * 0.5 + 4., 0.);
        let left = Rect::from_center_size(area.center() - shift, Vec2::splat(dim));
        let paint = ui.painter_at(area);
        paint.rect_filled(left, 4, BG[bg]);
        if bg == 4 {
            let step = dim / 32.;
            for i in 0..32 {
                for j in (i % 2..32).step_by(2) {
                    paint.rect_filled(
                        Rect::from_min_size(
                            left.min + vec2(i as f32, j as f32) * step,
                            Vec2::splat(step),
                        ),
                        0,
                        Color32::from_gray(90),
                    );
                }
            }
        }
        self.paint(&paint, left, index, 1.);
        paint.rect_stroke(left, 4, Stroke::new(1., TEAL), StrokeKind::Inside);
        if dim > 140. {
            let badge = Rect::from_min_size(left.min + Vec2::splat(10.), vec2(115., 26.));
            paint.rect_filled(badge, 5, BASE);
            paint.text(
                badge.center(),
                Align2::CENTER_CENTER,
                format!("参考   F{}", clip.samples[index].source_number),
                FontId::proportional(13.),
                TEAL,
            );
        }
        Rect::from_center_size(area.center() + shift, Vec2::splat(dim))
    }

    pub(super) fn overlay(&self, paint: &Painter, r: Rect, frame: usize, p: &Project) {
        if self.view == DisplayMode::Overlay
            && let Some(clip) = &self.clip
        {
            self.paint(paint, r, self.timing.index(clip, p, frame), self.opacity);
        }
    }

    fn paint(&self, paint: &Painter, r: Rect, index: usize, opacity: f32) {
        let (Some(clip), Some((i, texture))) = (&self.clip, &self.texture) else {
            return;
        };
        if *i != index {
            return;
        }
        let [w, h] = clip.profile.size;
        let scale = r.width() / w.max(h) as f32;
        let dest = Rect::from_center_size(r.center(), vec2(w as f32, h as f32) * scale);
        paint.image(
            texture.id(),
            dest,
            uv(),
            Color32::WHITE.gamma_multiply(opacity),
        );
        let stats = clip.samples[index].stats;
        if self.guides
            && let (Some([x, y, w, h]), Some([cx, cy])) = (stats.bounds, stats.center)
        {
            let bounds = Rect::from_min_size(
                dest.min + vec2(x as f32, y as f32) * scale,
                vec2(w as f32, h as f32) * scale,
            );
            paint.rect_stroke(bounds, 0, Stroke::new(1., TEAL), StrokeKind::Inside);
            let center = dest.min + vec2(cx, cy) * scale;
            paint.circle_stroke(center, 4., Stroke::new(1., TEAL));
            for d in [vec2(9., 0.), vec2(0., 9.)] {
                paint.line_segment([center - d, center + d], Stroke::new(1., TEAL));
            }
        }
    }
}
impl Editor {
    pub(super) fn reference_window(&mut self, ctx: &Context) {
        let previous = self.reference.note.clone();
        self.reference.poll(ctx);
        let mut open = self.reference.open;
        if !open {
            return;
        }
        let screen = ctx.content_rect();
        let height = (screen.height() - 115.).clamp(240., 675.);
        let mut jump = None;
        Window::new("参考匹配")
            .default_pos(pos2((screen.right() - 338.).max(0.), screen.top() + 50.))
            .default_size(vec2(302., height))
            .min_width(282.)
            .max_height((screen.height() - 65.).max(180.))
            .vscroll(true)
            .open(&mut open)
            .show(ctx, |ui| {
                jump = self
                    .reference
                    .controls(ui, &mut self.p, self.revision, self.playhead);
            });
        self.reference.open = open;
        if self.reference.note != previous && !self.reference.note.is_empty() {
            self.status = format!("参考匹配   {}", self.reference.note);
            ctx.request_repaint();
        }
        if let Some(f) = jump {
            self.playing = false;
            self.seek(f);
        }
    }
}

impl Panel {
    fn controls(
        &mut self,
        ui: &mut Ui,
        p: &mut Project,
        revision: u64,
        frame: usize,
    ) -> Option<usize> {
        let ctx = ui.ctx().clone();
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("打开素材…")
                .on_hover_text("PNG / GIF / APNG / SHP。可多选编号 PNG 或配对的 SHP 和 PAL。")
                .clicked()
                && let Some(files) = rfd::FileDialog::new()
                    .add_filter("参考素材", &["png", "apng", "gif", "shp", "pal"])
                    .pick_files()
            {
                self.select(&ctx, files, false);
            }
            if ui.button("序列目录…").clicked()
                && let Some(dir) = rfd::FileDialog::new().pick_folder()
            {
                self.select(&ctx, vec![dir], false);
            }
            if ui
                .button("同组 PNG…")
                .on_hover_text("任选一帧，加载同目录下相同前缀的全部编号 PNG。")
                .clicked()
                && let Some(file) = rfd::FileDialog::new()
                    .add_filter("编号 PNG", &["png"])
                    .pick_file()
            {
                self.select(&ctx, vec![file], true);
            }
            if self.clip.is_some() && ui.button("移除").clicked() {
                self.loading = None;
                self.clip = None;
                self.selection = None;
                self.texture = None;
                self.note.clear();
                self.timing = Timing::default()
            }
        });
        if let Some(job) = &self.loading {
            let done = job.progress.count.load(Relaxed);
            let total = job.progress.total.load(Relaxed);
            let mut cancel = false;
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(if total > done {
                    format!("分析中   {done} / {total}")
                } else {
                    format!("分析中   {done} 帧")
                });
                cancel = ui.button("取消").clicked();
            });
            if cancel {
                self.loading = None;
                self.note = "已取消读取，原参考保持不变。".into()
            }
            return None;
        }
        if !self.note.is_empty() {
            ui.colored_label(HOT, &self.note);
        }
        ui.collapsing("读取选项", |ui| {
            ui.horizontal_wrapped(|ui| {
                let mut enabled = self.opts.matte.is_some();
                if ui
                    .checkbox(&mut enabled, "去底色")
                    .on_hover_text("为纯色底素材估计透明度。透明 PNG 保持关闭。")
                    .changed()
                {
                    self.opts.matte = enabled.then_some([0; 3]);
                }
                if let Some(rgb) = &mut self.opts.matte {
                    ui.color_edit_button_srgb(rgb);
                    if ui.button("黑底").clicked() {
                        *rgb = [0; 3]
                    }
                }
                if let Some(bg) = self.clip.as_ref().and_then(|c| c.profile.corner_matte)
                    && ui
                        .small_button("取首帧底色")
                        .on_hover_text("首帧四角颜色相近。使用左上角底色，点重读后生效。")
                        .clicked()
                {
                    self.opts.matte = Some(bg)
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.label("缺省帧率");
                ui.add(DragValue::new(&mut self.opts.fps).range(1..=300));
                if let Some(source) = &self.selection
                    && ui.button("重读").clicked()
                {
                    self.begin(&ctx, source.clone())
                }
            });
            ui.weak("选项在下次打开或重读时生效。动图优先按原始帧延迟播放。");
        });
        let Some(clip) = &self.clip else {
            ui.separator();
            ui.label("拖入 PNG、GIF、APNG、SHP 与色盘，或一组编号 PNG 所在的目录。");
            ui.weak("本面板打开时，多张 PNG 会作为参考。收起后按住 Shift 拖入也可以。");
            ui.weak("参考只在当前会话中显示。工程仅保存你主动应用的参数和曲线。");
            return None;
        };
        let profile = &clip.profile;
        ui.add(
            Label::new(
                RichText::new(format!("{}   ·   {}", profile.format, profile.name)).color(TEAL),
            )
            .truncate(),
        )
        .on_hover_text(&profile.name);
        let [w, h] = profile.size;
        ui.label(format!(
            "{w} × {h}     {} 帧     {:.2} 秒{}",
            profile.frame_count,
            profile.duration_ms / 1000.,
            if profile.matte.is_some() {
                "    已去底色"
            } else {
                ""
            }
        ));
        if profile.matte.is_none()
            && profile.corner_matte.is_some()
            && clip.samples[0].stats.coverage > 0.999
        {
            ui.colored_label(HOT, "首帧全幅不透明。可在读取选项取首帧底色并重读。");
        }
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.view, DisplayMode::Pair, "左右对照");
            ui.selectable_value(&mut self.view, DisplayMode::Overlay, "叠加");
            ui.selectable_value(&mut self.view, DisplayMode::Off, "隐藏");
            ui.checkbox(&mut self.guides, "边界与重心");
        });
        if self.view == DisplayMode::Overlay {
            ui.add(
                Slider::new(&mut self.opacity, 0.0..=1.0)
                    .text("叠加强度")
                    .fixed_decimals(2),
            );
        }
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.timing.sync, Playback::Stretch, "铺满区间")
                .on_hover_text("将参考首尾对齐工程的播放起止帧。");
            ui.selectable_value(&mut self.timing.sync, Playback::Index, "逐帧")
                .on_hover_text("工程起点对应参考第 0 帧。");
            ui.selectable_value(&mut self.timing.sync, Playback::Time, "按时间")
                .on_hover_text("按工程帧率和原始帧延迟同步。");
            ui.checkbox(&mut self.timing.looping, "循环");
        });
        let mut jump = None;
        ui.horizontal_wrapped(|ui| {
            let n = profile.frame_count as i32;
            ui.label("偏移");
            ui.add(
                DragValue::new(&mut self.timing.offset)
                    .range(-n..=n)
                    .suffix(" 帧"),
            )
            .on_hover_text("正数让参考提前，负数让参考延后。");
            if ui.small_button("归零").clicked() {
                self.timing.offset = 0
            }
            if ui
                .add_enabled(!p.stack.base.locked && n >= 8, Button::new("同步帧数"))
                .on_hover_text(
                    "将工程总长与播放区间设为参考帧数，保留原帧率及范围外的关键帧。最少 8 帧。",
                )
                .clicked()
            {
                p.resize(profile.frame_count);
                p.first = 0;
                p.last = p.frames - 1;
                self.timing = Timing::default();
                jump = Some(frame.min(p.last));
            }
        });
        let frame = frame.clamp(p.first, p.last);
        let sample = clip.samples[self.timing.index(clip, p, frame)];
        let current = sample.stats;
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(TEAL, format!("参考 F{}", sample.source_number));
            ui.colored_label(HOT, format!("工程 F{frame}"));
            if let Some(i) = profile.peak_frame
                && ui
                    .small_button("覆盖峰值")
                    .on_hover_text("跳到播放区间内最接近最大覆盖帧的位置。")
                    .clicked()
            {
                jump =
                    (p.first..=p.last).min_by_key(|&f| self.timing.index(clip, p, f).abs_diff(i));
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.metric, Metric::Radius, "半径");
            ui.selectable_value(&mut self.metric, Metric::Coverage, "覆盖率");
            ui.selectable_value(&mut self.metric, Metric::Brightness, "亮度");
            ui.weak("拖动定位");
        });
        let observations = if self.revision == revision {
            self.observations.as_slice()
        } else {
            &[]
        };
        if let Some(i) = plot(ui, clip, p, self.timing, self.metric, observations, frame) {
            jump = Some(i)
        }
        if let (Some([x, y, bw, bh]), Some([cx, cy])) = (current.bounds, current.center) {
            ui.label(format!(
                "边界   {x}, {y}    {bw} × {bh}    半径 {:.1}",
                current.radius
            ));
            ui.label(format!(
                "重心   {cx:.1}, {cy:.1}    覆盖 {:.1}%    亮度 {:.1}%",
                current.coverage * 100.,
                current.brightness * 100.
            ));
        } else {
            ui.weak("该参考帧全透明");
        }
        ui.horizontal(|ui| {
            for [r, g, b] in profile.gradient {
                let code = format!("#{r:02X}{g:02X}{b:02X}");
                let (rect, event) = ui.allocate_exact_size(vec2(29., 18.), Sense::click());
                ui.painter()
                    .rect_filled(rect, 3, Color32::from_rgb(r, g, b));
                if event
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(format!("复制 {code}"))
                    .clicked()
                {
                    ctx.copy_text(code.clone());
                    self.note = format!("已复制 {code}")
                }
            }
        });
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.strong("拟合主效果");
            ui.checkbox(&mut self.fit.scale, "缩放");
            ui.checkbox(&mut self.fit.center, "位置");
            ui.checkbox(&mut self.fit.colors, "颜色");
            ui.checkbox(&mut self.fit.intensity, "强度");
        });
        if self.fit.intensity || self.fit.colors {
            ui.horizontal_wrapped(|ui| {
                ComboBox::from_id_salt("reference-target")
                    .width(125.)
                    .selected_text(if self.fit.target == Target::Auto {
                        format!("自动 · {}", target_name(Target::Auto.resolve(p)))
                    } else {
                        target_name(self.fit.target).to_string()
                    })
                    .show_ui(ui, |ui| {
                        for kind in [
                            Target::Auto,
                            Target::Fire,
                            Target::Smoke,
                            Target::Orb,
                            Target::Electric,
                            Target::Wave,
                        ] {
                            ui.selectable_value(&mut self.fit.target, kind, target_name(kind));
                        }
                    });
                if self.fit.intensity {
                    ui.selectable_value(&mut self.fit.signal, Signal::Energy, "总光量")
                        .on_hover_text("亮度乘以覆盖率");
                    ui.selectable_value(&mut self.fit.signal, Signal::Brightness, "亮度");
                    ui.selectable_value(&mut self.fit.signal, Signal::Coverage, "覆盖");
                }
            });
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("混合");
            ui.add(
                DragValue::new(&mut self.fit.strength)
                    .range(0.0..=1.0)
                    .speed(0.01)
                    .fixed_decimals(2),
            );
            ui.label("每轨最多");
            ui.add(
                DragValue::new(&mut self.fit.keys)
                    .range(2..=128)
                    .suffix(" 键"),
            );
        });
        let camera = self.fit.scale || self.fit.center;
        let ready = |f: usize| observations.get(f).is_some_and(Option::is_some);
        let mut apply = None;
        let (start, end) = (p.first, p.last);
        let count = (start..=end).filter(|&f| ready(f)).count();
        let total = end - start + 1;
        let active = !p.stack.base.locked
            && self.fit.strength > 0.
            && profile.peak_frame.is_some()
            && jump.is_none();
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    active && (camera || self.fit.colors) && (!camera || ready(frame)),
                    Button::new("按当前帧对齐"),
                )
                .on_hover_text("仅调整基础镜头及勾选的颜色，保留曲线。")
                .clicked()
            {
                apply = Some(Mode::Frame)
            }
            if ui
                .add_enabled(
                    active
                        && (camera || self.fit.colors || self.fit.intensity)
                        && (!camera || count == total),
                    action("应用整段"),
                )
                .on_hover_text("仅替换播放区间内勾选的轨道。颜色属于全局设置。")
                .clicked()
            {
                apply = Some(Mode::Clip)
            }
            if camera {
                ui.weak(format!("{count} / {total}"));
            }
        });
        if p.stack.base.locked {
            ui.colored_label(HOT, "主效果已锁定");
        } else if camera && count < total {
            ui.weak("整段构图需等待预览完成。仅调整颜色或强度时可以直接应用。");
        } else {
            ui.weak("整段拟合会替换区间内选中轨道的关键帧。颜色作用于全段。可用 Ctrl+Z 撤销。");
        }
        if let Some(mode) = apply {
            let mut fit = self.fit;
            let range = if mode == Mode::Frame {
                fit.intensity = false;
                frame..=frame
            } else {
                start..=end
            };
            let observations = if camera {
                range
                    .filter_map(|f| observations.get(f)?.map(|v| (f, v)))
                    .collect::<Vec<_>>()
            } else {
                vec![]
            };
            self.note = match fit.apply(p, clip, self.timing, mode, &observations) {
                Ok(report) => {
                    jump = Some(frame);
                    let mut message = match mode {
                        Mode::Frame => "已调整基础参数，已有曲线保留".into(),
                        Mode::Clip if report.keys == 0 => "已应用色带".into(),
                        Mode::Clip => format!("已写入 {} 个关键帧", report.keys),
                    };
                    if report.skipped > 0 {
                        message.push_str(&format!("   略过 {} 帧空画面", report.skipped))
                    }
                    if report.clipped > 0 {
                        message.push_str(&format!("   {} 帧触边", report.clipped))
                    }
                    if report.limited > 0 {
                        message.push_str(&format!("   {} 处限幅", report.limited))
                    }
                    message
                }
                Err(e) => e,
            }
        }
        jump
    }
}

fn target_name(t: Target) -> &'static str {
    match t {
        Target::Auto => "自动",
        Target::Fire => "火焰",
        Target::Smoke => "烟雾",
        Target::Orb => "穹顶",
        Target::Wave => "冲击波",
        Target::Electric => "电流",
    }
}
fn plot(
    ui: &mut Ui,
    clip: &Clip,
    p: &Project,
    timing: Timing,
    metric: Metric,
    observations: &[Option<Stats>],
    frame: usize,
) -> Option<usize> {
    let (r, response) = ui.allocate_exact_size(
        vec2(ui.available_width().max(100.), 57.),
        Sense::click_and_drag(),
    );
    let response = response
        .on_hover_cursor(CursorIcon::Crosshair)
        .on_hover_text("青色为参考，橙色为工程。构图比较按长边等比缩放后居中。");
    let paint = ui.painter_at(r);
    paint.rect_filled(r, 4, BASE);
    let chart = r.shrink(4.);
    let span = (p.last - p.first).max(1);
    let steps = span.min(chart.width() as usize * 2).max(1);
    let samples = (0..=steps)
        .map(|i| {
            let f = p.first + (i * span + steps / 2) / steps;
            let index = timing.index(clip, p, f);
            let source = metric.value(clip.samples[index].stats.square(clip.profile.size));
            let value = observations
                .get(f)
                .copied()
                .flatten()
                .map(|v| metric.value(v));
            (source, value)
        })
        .collect::<Vec<_>>();
    let peak = samples
        .iter()
        .map(|&(a, b)| a.max(b.unwrap_or_default()))
        .fold(0.0001, f32::max);
    let pos = |t: f32, y: f32| {
        pos2(
            chart.left() + t * chart.width(),
            chart.bottom() - chart.height() * y / peak,
        )
    };
    for j in 0..=4 {
        let x = j as f32 / 4.;
        paint.line_segment([pos(x, 0.), pos(x, peak)], Stroke::new(1., CARD));
    }
    for (track, color) in [(0, TEAL), (1, HOT)] {
        let mut prev = None;
        for (i, &(a, b)) in samples.iter().enumerate() {
            let value = if track == 0 { Some(a) } else { b };
            let point = value.map(|v| pos(i as f32 / steps as f32, v));
            if let (Some(v), Some(w)) = (prev, point) {
                paint.line_segment([v, w], Stroke::new(1.5, color));
            }
            prev = point;
        }
    }
    let t = (frame - p.first) as f32 / span as f32;
    paint.line_segment([pos(t, 0.), pos(t, peak)], Stroke::new(1.5, TEXT));
    if (response.clicked() || response.dragged())
        && let Some(cursor) = response.interact_pointer_pos()
    {
        let t = ((cursor.x - chart.left()) / chart.width()).clamp(0., 1.);
        return Some(p.first + (t * span as f32).round() as usize);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reference::Temp;
    use image::{Rgba, RgbaImage};

    #[test]
    fn drops_preserve_pack_mode_and_failed_reads_keep_last_good_clip() {
        let dir = Temp::new();
        let mut panel = Panel::default();
        let ctx = Context::default();
        let files = [dir.path("气10.png"), dir.path("气9.png")];
        for file in &files {
            RgbaImage::from_pixel(16, 12, Rgba([10, 20, 30, 100]))
                .save(file)
                .unwrap();
        }
        assert!(!panel.drop_files(&ctx, &files));
        assert!(!panel.drop_files(&ctx, &[dir.path("其他.json")]));
        panel.open = true;
        assert!(panel.drop_files(&ctx, &files));
        let finish = |panel: &mut Panel| {
            let start = Instant::now();
            while panel.loading.is_some() {
                panel.poll(&ctx);
                assert!(start.elapsed() < Duration::from_secs(4));
                std::thread::yield_now();
            }
        };
        finish(&mut panel);
        assert_eq!(panel.clip.as_ref().unwrap().samples[0].source_number, 9);
        assert!(panel.drop_files(&ctx, &[dir.path("损坏.gif")]));
        finish(&mut panel);
        assert!(panel.note.contains("失败"));
        assert_eq!(panel.clip.as_ref().unwrap().samples.len(), 2);
        let mut p = Project::default();
        p.resize(8);
        let image = ColorImage::from_rgba_unmultiplied([4, 4], &[255; 64]);
        panel.capture(1, 7, &image);
        panel.capture(2, 0, &image);
        assert_eq!(panel.observations.len(), 1);
        for display in [DisplayMode::Pair, DisplayMode::Overlay, DisplayMode::Off] {
            panel.view = display;
            let before = p.clone();
            let _ = ctx.run_ui(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1366., 768.))),
                    ..Default::default()
                },
                |ui| {
                    let area = Rect::from_min_size(Pos2::ZERO, vec2(720., 420.));
                    let rect = panel.region(ui, area, 0, &p, 4);
                    assert_eq!(
                        rect.width(),
                        if display == DisplayMode::Pair {
                            356.
                        } else {
                            420.
                        }
                    );
                    panel.overlay(ui.painter(), rect, 0, &p);
                    Window::new("参考匹配")
                        .default_width(302.)
                        .show(ui.ctx(), |ui| {
                            assert!(panel.controls(ui, &mut p, 2, 0).is_none());
                            assert!(ui.min_rect().width() < 340.);
                        });
                },
            );
            assert!(before == p);
        }
    }
}
