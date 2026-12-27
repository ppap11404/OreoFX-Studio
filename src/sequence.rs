// SPDX-License-Identifier: GPL-3.0-only

use eframe::egui::*;
use std::{
    fs::File,
    io::BufReader,
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{Receiver, channel},
    },
    time::{Duration, Instant},
};

pub struct Sequence {
    pub frames: Vec<Vec<u8>>,
    pub size: [usize; 2],
    pub start: u32,
    files: Vec<PathBuf>,
}
pub(crate) fn numbered(path: &Path) -> Result<(String, u32), String> {
    let name = path.file_stem().unwrap_or_default().to_string_lossy();
    let prefix = name.trim_end_matches(|c: char| c.is_ascii_digit());
    let number = name[prefix.len()..]
        .parse::<u32>()
        .map_err(|_| format!("文件名应以帧号结尾  {name}"))?;
    Ok((prefix.to_owned(), number))
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
impl Sequence {
    pub fn load(files: Vec<PathBuf>) -> Result<Self, String> {
        if !(2..=4096).contains(&files.len()) {
            return Err("请一次选择同一组的 2 至 4096 张 PNG".into());
        }
        let mut items = files
            .into_iter()
            .map(|p| numbered(&p).map(|key| (key, p)))
            .collect::<Result<Vec<_>, _>>()?;
        items.sort_by_key(|t| t.0.1);
        let (prefix, start) = items[0].0.clone();
        let mut frames = Vec::new();
        let mut size = [0, 0];
        let mut paths = Vec::new();
        for (j, ((name, n), path)) in items.iter().enumerate() {
            if *name != prefix || start.checked_add(j as u32) != Some(*n) {
                return Err(format!(
                    "序列名称不同、帧号重复或有缺帧  {}",
                    path.display()
                ));
            }
            let mut decoder = png::Decoder::new(BufReader::new(File::open(path).map_err(err)?));
            decoder.set_transformations(png::Transformations::EXPAND);
            let mut reader = decoder.read_info().map_err(err)?;
            let info = reader.info();
            let [w, h] = [info.width as usize, info.height as usize];
            if info.animation_control.is_some() || info.bit_depth != png::BitDepth::Eight {
                return Err("请使用 8 位静态 RGB 或 RGBA PNG 序列".into());
            }
            if w > 8192 || h > 8192 || w * h * 4 * items.len() > 512 * 1024 * 1024 {
                return Err("单边上限 8192 像素，展开后总量上限 512 MiB，请分段选择".into());
            }
            if j > 0 && size != [w, h] {
                return Err(format!("第 {n} 帧画布尺寸不同"));
            }
            size = [w, h];
            let mut data = vec![0; w * h * 4];
            let frame = reader.next_frame(&mut data).map_err(err)?;
            match frame.color_type {
                png::ColorType::Rgba => {}
                png::ColorType::Rgb => {
                    for k in (0..w * h).rev() {
                        data.copy_within(k * 3..k * 3 + 3, k * 4);
                        data[k * 4 + 3] = 255;
                    }
                }
                _ => return Err("仅支持 RGB 或 RGBA 序列".into()),
            }
            frames.push(data);
            paths.push(path.clone());
        }
        Ok(Self {
            frames,
            size,
            start,
            files: paths,
        })
    }
    pub fn export(&self, path: &Path, fps: u16) -> Result<(), String> {
        if let Ok(dest) = path.canonicalize()
            && self
                .files
                .iter()
                .any(|p| p.canonicalize().is_ok_and(|v| v == dest))
        {
            return Err("请选择新文件，避免覆盖原始序列".into());
        }
        let tmp = path.with_extension(format!("{}.sequence.tmp", std::process::id()));
        let result = (|| {
            let mut out = crate::output::writer(
                &tmp,
                self.size[0] as u32,
                self.size[1] as u32,
                Some((self.frames.len(), fps, false)),
            )?;
            for data in &self.frames {
                out.write_image_data(data).map_err(err)?;
            }
            out.finish().map_err(err)?;
            std::fs::rename(&tmp, path).map_err(err)
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(tmp);
        }
        result
    }
}

enum State {
    Loading(Receiver<Result<Sequence, String>>),
    Ready(Arc<Sequence>),
    Failed(String),
}
pub struct Pack {
    state: State,
    idx: usize,
    playing: bool,
    tick: Instant,
    tex: Option<(usize, TextureHandle, u8)>,
    fps: u16,
    save: Option<Receiver<Result<PathBuf, String>>>,
    message: String,
    config: String,
    scale: usize,
    ground: bool,
}
impl Pack {
    pub fn open(files: Vec<PathBuf>, fps: u16) -> Self {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(Sequence::load(files));
        });
        Self {
            state: State::Loading(rx),
            idx: 0,
            playing: false,
            tick: Instant::now(),
            tex: None,
            fps,
            save: None,
            message: String::new(),
            config: String::new(),
            scale: 1,
            ground: false,
        }
    }
    pub fn saving(&self) -> bool {
        self.save.is_some()
    }
    pub(crate) fn export_ui(&mut self, ui: &mut Ui, free: bool) {
        let seq = match &self.state {
            State::Ready(seq) => seq,
            State::Failed(e) => {
                ui.label(e);
                return;
            }
            State::Loading(_) => {
                ui.label("正在读取序列…");
                return;
            }
        };
        let [w, h] = seq.size;
        ui.label(format!(
            "PNG 序列   ·   {w} × {h}   ·   {} 帧",
            seq.frames.len()
        ));
        ui.horizontal(|ui| {
            ui.label("游戏画布");
            ComboBox::from_id_salt("sc")
                .selected_text(format!("{} × {}", w / self.scale, h / self.scale))
                .show_ui(ui, |ui| {
                    for k in 1..=8 {
                        if w % k == 0 && h % k == 0 {
                            ui.selectable_value(
                                &mut self.scale,
                                k,
                                format!("{} × {}", w / k, h / k),
                            );
                        }
                    }
                });

            ui.add(DragValue::new(&mut self.fps).range(1..=300).suffix(" fps"));
        });
        ui.weak("画布只影响 Oreo 配置，原始像素尺寸保持不变。");
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(free && self.save.is_none(), Button::new("封装为 APNG…"))
                .clicked()
            {
                self.playing = false;
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("PNG", &["png"])
                    .set_file_name("FX_Sequence.png")
                    .save_file()
                {
                    let fps = self.fps;
                    let seq = seq.clone();
                    let (tx, rx) = channel();
                    std::thread::spawn(move || {
                        let _ = tx.send(seq.export(&path, fps).map(|_| path));
                    });
                    self.save = Some(rx);
                    self.message = "正在封装…".into();
                    self.config.clear();
                }
            }
            if ui
                .add_enabled(!self.config.is_empty(), Button::new("复制 Oreo 配置"))
                .clicked()
            {
                ui.ctx().copy_text(format!(
                    "Picture={}\nPictureSize={},{}",
                    self.config,
                    w / self.scale,
                    h / self.scale
                ));
                self.message = "已复制配置".into();
            }
        });
        ui.add(Label::new(&self.message).wrap());
    }
    pub fn ui(&mut self, ctx: &Context, bg: Color32, reserved: f32) -> bool {
        if let Some(rx) = &self.save {
            let result = match rx.try_recv() {
                Ok(r) => Some(r),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Some(Err("封装线程已停止".into()))
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            };
            if let Some(r) = result {
                self.save = None;
                self.message = match r {
                    Ok(path) => {
                        self.config = path
                            .file_name()
                            .unwrap_or_default()
                            .to_string_lossy()
                            .to_string();
                        format!("已导出 {}", path.display())
                    }
                    Err(e) => e,
                };
            } else {
                ctx.request_repaint_after(Duration::from_millis(40));
            }
        }

        let mut open = true;
        if let State::Loading(rx) = &self.state {
            if let Ok(r) = rx.try_recv() {
                self.state = match r {
                    Ok(seq) => {
                        self.idx = seq.frames.len() / 5;
                        State::Ready(Arc::new(seq))
                    }
                    Err(e) => State::Failed(e),
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(50));
            }
        }
        let mut window = Window::new("PNG 序列工作台")
            .collapsible(false)
            .resizable(false)
            .default_width(470.)
            .anchor(Align2::CENTER_CENTER, vec2(-reserved * 0.5, 0.));
        if !self.saving() {
            window = window.open(&mut open);
        }
        window.show(ctx, |ui| match &self.state {
            State::Loading(_) => {
                ui.spinner();
                ui.label("正在检查帧号并读取原图…");
            }
            State::Failed(e) => {
                ui.label(e);
            }
            State::Ready(seq) => {
                let [w, h] = seq.size;
                let len = seq.frames.len();
                if self.playing {
                    let step = Duration::from_secs_f64(1. / self.fps as f64);
                    if self.tick.elapsed() >= step {
                        self.tick = Instant::now();
                        self.idx = (self.idx + 1) % len;
                    }
                    ctx.request_repaint_after(Duration::from_millis(8));
                }
                if self.tex.as_ref().is_none_or(|(i, _, _)| *i != self.idx) {
                    let data = &seq.frames[self.idx];
                    let img = ColorImage::from_rgba_unmultiplied(seq.size, data);
                    self.tex = Some((
                        self.idx,
                        ctx.load_texture("src", img, TextureOptions::LINEAR),
                        data.iter().skip(3).step_by(4).copied().max().unwrap_or(0),
                    ));
                }
                let (_, tex, alpha) = self.tex.as_ref().unwrap();
                ui.label(format!(
                    "{w} × {h}   ·   {len} 帧   ·   源帧号 {}   ·   峰值 α {alpha} / 255",
                    seq.start as usize + self.idx
                ));
                let height = (ctx.content_rect().height() - 300.).clamp(160., 420.);
                let (r, _) = ui.allocate_exact_size(vec2(470., height), Sense::hover());
                ui.painter().rect_filled(r, 4, bg);
                let dim =
                    vec2(w as f32, h as f32) * (r.width() / w as f32).min(r.height() / h as f32);
                if self.ground {
                    crate::ground::draw(
                        ui.painter(),
                        Rect::from_center_size(r.center(), dim),
                        vec2(w as f32, h as f32) / self.scale as f32,
                        bg,
                    );
                }
                ui.painter().image(
                    tex.id(),
                    Rect::from_center_size(r.center(), dim),
                    Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                    Color32::WHITE,
                );
                ui.horizontal(|ui| {
                    if ui
                        .button(if self.playing { "暂停" } else { "播放" })
                        .clicked()
                    {
                        self.playing = !self.playing;
                    }
                    ui.toggle_value(&mut self.ground, "地格")
                        .on_hover_text("按导出游戏画布对比 60 × 30 地格，仅用于预览");
                    ui.spacing_mut().slider_width = 174.;
                    if ui.add(Slider::new(&mut self.idx, 0..=len - 1)).changed() {
                        self.playing = false;
                    }
                    ui.add(DragValue::new(&mut self.fps).range(1..=300).suffix(" fps"));
                });
                ui.weak("点右上角「导出 → 序列封装」设置游戏画布并生成 APNG。");
                if !self.message.is_empty() {
                    ui.add(Label::new(&self.message).truncate())
                        .on_hover_text(&self.message);
                }
            }
        });
        open
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse_name() {
        assert_eq!(
            numbered(Path::new("爆炸_003.png")).unwrap(),
            ("爆炸_".into(), 3)
        );
        assert!(numbered(Path::new("a.png")).is_err());
    }
}
