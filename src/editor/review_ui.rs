// SPDX-License-Identifier: GPL-3.0-only
//! The review surface plays the actual candidate frames. It does not seek,
//! replace or dirty the user's editable project until an explicit adoption.
use super::*;
use crate::review::{self, Card, Gallery};
use std::{collections::HashMap, path::Path};

mod display;
const GREEN: Color32 = Color32::from_rgb(98, 211, 179);
const DIM: Color32 = Color32::from_rgb(110, 124, 141);
const ACCENT: Color32 = Color32::from_rgb(255, 181, 106);

#[derive(Default)]
pub(super) struct Review {
    pub open: bool,
    pub last_dir: Option<PathBuf>,
    page: Option<Page>,
    error: String,
}
struct Page {
    dir: PathBuf,
    g: Gallery,
    a: String,
    b: String,
    dual: bool,
    follow: bool,
    picks_only: bool,
    drafts: HashMap<String, Note>,
    votes: Vec<review::Feedback>,
    playback: bool,
    cursor: f32,
    speed: f32,
    tick: Instant,
    next_poll: Instant,
    cards: HashMap<String, TextureHandle>,
    movies: HashMap<String, Clip>,
    error: String,
}
#[derive(Default)]
struct Note {
    body: String,
    tags: Vec<String>,
}
struct Clip {
    frames: Vec<(usize, image::RgbaImage)>,
    current: Option<(usize, TextureHandle)>,
}
fn texture(ctx: &Context, id: &str, im: &image::RgbaImage) -> TextureHandle {
    ctx.load_texture(
        id,
        ColorImage::from_rgba_unmultiplied(
            [im.width() as usize, im.height() as usize],
            im.as_raw(),
        ),
        TextureOptions::LINEAR,
    )
}

impl Page {
    fn load(path: &Path) -> Result<Self, String> {
        let raw = if path.is_file() {
            if path
                .file_name()
                .is_none_or(|s| !s.eq_ignore_ascii_case(review::FILE))
            {
                return Err("请选择 AI 候选文件夹中的 gallery.json".into());
            }
            path.parent().ok_or("找不到候选目录")?
        } else {
            path
        };
        let dir = raw.canonicalize().map_err(|e| e.to_string())?;
        let g = Gallery::load(&dir)?;
        let votes = g.feedback(&dir)?;
        let b = g.pick(&dir).map(|c| c.id.clone()).unwrap_or_default();
        let a = g.cards.first().map(|c| c.id.clone()).unwrap_or_default();
        let cursor = g.find(&b).map(|c| c.poster).unwrap_or(g.first) as f32;
        let dual = !a.is_empty() && a != b;
        Ok(Self {
            dir,
            g,
            a,
            b,
            dual,
            follow: true,
            picks_only: false,
            drafts: Default::default(),
            votes,
            playback: true,
            cursor,
            speed: 1.,
            tick: Instant::now(),
            next_poll: Instant::now() + Duration::from_millis(400),
            cards: Default::default(),
            movies: Default::default(),
            error: String::new(),
        })
    }
    fn update(&mut self, ctx: &Context) {
        let now = Instant::now();
        if now >= self.next_poll {
            self.next_poll =
                now + Duration::from_millis(if self.g.state == "running" { 400 } else { 1800 });
            if self.g.state == "running" {
                match Gallery::load(&self.dir) {
                    Ok(g) if g.run == self.g.run => {
                        if self.a.is_empty()
                            && let Some(c) = g.cards.first()
                        {
                            self.a = c.id.clone()
                        }
                        if (self.b.is_empty() || self.follow)
                            && let Some(id) = g.top.first()
                        {
                            self.b = id.clone();
                            self.dual = self.a != self.b;
                        }
                        self.g = g;
                    }
                    Ok(_) => self.error = "候选批次发生变化，请重新打开".into(),
                    Err(e) => self.error = e,
                }
            }
            if let Ok(votes) = self.g.feedback(&self.dir) {
                self.votes = votes
            }
        }
        let step = now.duration_since(self.tick).as_secs_f32();
        self.tick = now;
        if self.playback && !self.b.is_empty() {
            self.cursor = self.g.first as f32
                + (self.cursor - self.g.first as f32 + step * self.g.fps as f32 * self.speed)
                    .rem_euclid((self.g.last + 1 - self.g.first) as f32);
            ctx.request_repaint_after(Duration::from_millis(20))
        }
        ctx.request_repaint_after(self.next_poll.saturating_duration_since(now));
        self.movies.retain(|k, _| k == &self.b || k == &self.a);
    }
    fn sample(&self) -> usize {
        let at = self.cursor as usize;
        let n = self.g.frames.partition_point(|f| *f <= at);
        self.g.frames[n.saturating_sub(1)]
    }
    fn step(&mut self, delta: isize) {
        let f = self.sample();
        let index = self.g.frames.binary_search(&f).unwrap_or_default();
        self.cursor = self.g.frames[index
            .saturating_add_signed(delta)
            .min(self.g.frames.len() - 1)] as f32;
        self.playback = false;
    }
    fn choose(&mut self, id: &str, as_a: bool) {
        self.follow = false;
        if as_a {
            self.a = id.to_owned();
            self.dual = self.a != self.b
        } else {
            self.b = id.to_owned()
        }
        if self.a == self.b {
            self.dual = false
        }
        self.error.clear();
    }
    fn vote(&mut self, action: &str) -> Result<String, String> {
        let note = self.drafts.entry(self.b.clone()).or_default();
        let against = (self.dual && self.a != self.b).then(|| self.a.clone());
        let response = self.g.submit(
            &self.dir,
            &self.b,
            action,
            &note.body,
            note.tags.clone(),
            against,
        )?;
        self.votes.insert(0, response);
        self.drafts.remove(&self.b);
        Ok(format!(
            "{} 的反馈已保存到候选目录 · AI 可通过 review_get 读取",
            self.b
        ))
    }
    fn image(&mut self, ctx: &Context, id: &str, frame: usize) -> Result<TextureHandle, String> {
        let clip = if let Some(c) = self.movies.get_mut(id) {
            c
        } else {
            let frames = self.g.find(id)?.movie(&self.dir, &self.g)?;
            self.movies.entry(id.to_owned()).or_insert(Clip {
                frames,
                current: None,
            })
        };
        if let Some((last, handle)) = &clip.current
            && *last == frame
        {
            return Ok(handle.clone());
        }
        let img = &clip
            .frames
            .iter()
            .find(|f| f.0 == frame)
            .ok_or("缺少候选预览帧")?
            .1;
        let handle = texture(ctx, &format!("review-{}-{id}-{frame}", self.g.run), img);
        clip.current = Some((frame, handle.clone()));
        Ok(handle)
    }
}

impl Editor {
    pub(crate) fn open_launch_review(&mut self, path: &Path) -> Result<(), String> {
        if !self.open_review(path) && self.shot.is_some() {
            return Err(format!("{}  {}", self.status, path.display()));
        }
        Ok(())
    }
    pub(crate) fn open_review(&mut self, path: &Path) -> bool {
        match Page::load(path) {
            Ok(page) => {
                self.playing = false;
                self.review.last_dir = Some(page.dir.clone());
                self.status = format!("正在审阅  {}  ·  选定前不会改动工程", page.g.title);
                self.review.page = Some(page);
                self.review.open = true;
                self.review.error.clear();
                true
            }
            Err(e) => {
                self.status = format!("无法打开候选  {e}");
                self.review.error = e;
                false
            }
        }
    }
    fn choose_gallery(&mut self) {
        let mut dialog = rfd::FileDialog::new().add_filter("AI 候选 · gallery.json", &["json"]);
        if let Some(dir) = &self.review.last_dir {
            dialog = dialog.set_directory(dir)
        }
        if let Some(path) = dialog.pick_file() {
            self.open_review(&path);
        }
    }
    fn live_gallery(&self) -> Option<PathBuf> {
        self.ai.live.as_ref()?.0.gallery_dir()
    }
    pub(super) fn review_toggle(&mut self, ui: &mut Ui) {
        let label = if self.review.open {
            "返回编辑"
        } else {
            "AI 审阅"
        };
        if ui
            .selectable_label(self.review.open, label)
            .on_hover_text("对比 AI 候选、同步播放并记录选择 · 也可拖入 gallery.json")
            .clicked()
        {
            self.review.open = !self.review.open;
            if self.review.open {
                self.playing = false;
                if let Some(path) = self.live_gallery()
                    && self
                        .review
                        .page
                        .as_ref()
                        .is_none_or(|page| page.dir != path)
                {
                    self.open_review(&path);
                } else if self.review.page.is_none()
                    && let Some(path) = self.review.last_dir.clone()
                {
                    self.open_review(&path);
                }
            }
        }
    }
    pub(super) fn review_toolbar(&mut self, ui: &mut Ui) {
        if ui
            .button("打开候选")
            .on_hover_text("选择 AI 输出的 gallery.json")
            .clicked()
        {
            self.choose_gallery()
        }
        if let Some(dir) = self.live_gallery()
            && self.review.page.as_ref().is_none_or(|p| p.dir != dir)
            && ui.button("查看最新任务").clicked()
        {
            self.open_review(&dir);
        }
        if let Some(page) = &self.review.page {
            ui.separator();
            let title = format!(
                "{}    {} / {}",
                page.g.title,
                page.g.cards.len(),
                page.g.planned
            );
            let w = (ui.available_width() - 278.).clamp(40., 315.);
            ui.add_sized(
                [w, 24.],
                Label::new(RichText::new(title).strong()).truncate(),
            )
            .on_hover_text(page.dir.display().to_string());
        }
    }
    pub(super) fn review_export(&mut self, ui: &mut Ui) -> bool {
        if !self.review.open
            || self.progress.is_some()
            || self.batch.exporting()
            || self.pack.is_some()
        {
            return false;
        }
        let Some(page) = &self.review.page else {
            return false;
        };
        let id = page.b.clone();
        ui.add_space(10.);
        if id.is_empty() {
            ui.weak("等待首个候选完成");
            return true;
        }
        ui.label(
            RichText::new(format!("选中候选  ·  {id}"))
                .strong()
                .color(ACCENT),
        );
        ui.label("采用此方案后，可以按工程精度输出。当前编辑内容可用 Ctrl + Z 恢复。");
        if ui.add(action("采用方案并继续")).clicked() {
            self.adopt_review()
        }
        if ui.button("返回原工程").clicked() {
            self.review.open = false
        }
        true
    }
    fn adopt_review(&mut self) {
        if self.progress.is_some()
            || self.studio.importing()
            || self.loading.is_some()
            || self.pack.as_ref().is_some_and(Pack::saving)
        {
            self.status = "请在当前任务完成后再采用候选".into();
            return;
        }
        let Some(page) = &mut self.review.page else {
            return;
        };
        let (p, peak) = match page
            .g
            .find(&page.b)
            .and_then(|c| c.project(&page.dir).map(|p| (p, c.poster)))
        {
            Ok(pair) => pair,
            Err(e) => {
                self.status = e;
                return;
            }
        };
        let note = if let Err(e) = page.vote("select") {
            format!("  ·  无法写入反馈  {e}")
        } else {
            String::new()
        };
        self.status = format!("已采用 {}  ·  Ctrl + Z 撤销{note}", page.b);
        self.review.open = false;
        self.playing = false;
        self.file = None;
        self.output = None;
        self.config.clear();
        self.curve = Default::default();
        self.studio = studio::Tools::for_project(&p);
        self.nodes = Default::default();
        self.tab = Self::effect_tab(&p);
        self.forget_preview();
        self.p = p;
        self.playhead = peak;
        self.pending = None;
        self.cancelling_drag = false;
    }
}

#[cfg(test)]
pub(super) mod tests;
