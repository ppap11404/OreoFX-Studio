// SPDX-License-Identifier: GPL-3.0-only
//! Review-first workbench. Manual parameter panels are opt-in.
use super::*;
use crate::bench::{
    self, Output,
    motion::{Actor, Clip, LIB},
};
use std::path::Path;

const LABELS: [&str; 35] = [
    "舞蹈",
    "互动",
    "拾取物品",
    "坐下",
    "起身",
    "持剑格挡",
    "向后倒地",
    "翻滚",
    "击退",
    "胸部受击",
    "头部受击",
    "抱臂等待",
    "蹲伏",
    "放松站立",
    "坐姿",
    "交谈",
    "持剑站立",
    "僵尸待机",
    "空中",
    "落地",
    "起跳",
    "攀爬",
    "倒地起身",
    "右直拳",
    "右勾拳",
    "左刺拳",
    "慢跑",
    "冲刺",
    "僵尸攻击",
    "挥剑",
    "负重行走",
    "蹲行",
    "正步",
    "向前走",
    "僵尸步",
];
#[derive(Default)]
pub(super) struct Desk {
    pub detail: bool,
    pub page: usize,
    pub query: String,
    pub compare: usize,
    image: Option<(Project, usize, usize, TextureHandle)>,
    pub brief: bool,
    pub note: String,
    pub loaded: Option<String>,
    pub(super) next:
        Option<std::sync::mpsc::Receiver<(Project, usize, usize, Result<ColorImage, String>)>>,
}
// Keep the same render path for the editor, automation and export. The shared
// device is borrowed only for composite frames. Material checks are unlit / lit
// views of the model itself and do not need to start a simulation.
fn render_sheet(
    p: &Project,
    i: usize,
    kind: usize,
    side: usize,
    pool: &crate::gpu::Shared,
    active: impl Fn() -> bool,
) -> Result<ColorImage, String> {
    let directions = kind == 1;
    let (cols, rows) = if directions { (4, 2) } else { (2, 1) };
    let mut img = ColorImage::filled([cols * side, rows * side], Color32::TRANSPARENT);
    let mut q = p.clone();
    q.grid = q.preview_grid();
    let output = q.stage.as_ref().ok_or("当前没有模型")?.output;
    let needs_fx = directions
        && output != Output::Models
        && (q.stack.base.enabled || !q.stack.layers.is_empty());
    let mut lock = if needs_fx {
        Some(pool.request()?)
    } else {
        None
    };
    if !active() {
        return Err("更新当前视角".into());
    }
    if let Some(g) = &mut lock
        && g.as_ref().is_none_or(|gpu| !gpu.suitable(&q))
    {
        drop(g.take());
        **g = Some(pool.create_for(&q)?);
    }
    for j in 0..cols * rows {
        if !active() {
            return Err("更新当前视角".into());
        }
        if directions {
            q.scene.faces = 8;
            q.scene.view = j;
        } else {
            let stage = q.stage_mut();
            stage.output = Output::Models;
            stage.mount = None;
            if let Some(v) = &mut stage.model {
                v.settings.mode = if j == 0 {
                    bench::model::Mode::Albedo
                } else {
                    bench::model::Mode::Lit
                };
            }
        }
        let rgba = if let Some(gpu) = lock.as_ref().and_then(|g| g.as_ref()) {
            gpu.frame_checked(&q, i, side as u32, &active)?
        } else {
            q.stage
                .as_ref()
                .unwrap()
                .render(&q, i, side as u32, vec![])?
        };
        let im = ColorImage::from_rgba_unmultiplied([side, side], &rgba);
        for y in 0..side {
            let at = (j / cols * side + y) * cols * side + j % cols * side;
            img.pixels[at..at + side].copy_from_slice(&im.pixels[y * side..(y + 1) * side]);
        }
    }
    Ok(img)
}
impl Desk {
    pub fn sheet_ready(&self, p: &Project, f: usize) -> bool {
        self.detail
            || self.compare == 0
            || p.stage.as_ref().is_none_or(|s| !s.visual())
            || self
                .image
                .as_ref()
                .is_some_and(|(q, i, k, _)| *k == self.compare && *i == f && q == p)
    }
    pub fn page_for(p: &Project) -> usize {
        if p.simulation.is_some() { return 0; }
        if let Some(s) = &p.stage {
            if s.model.is_some() {
                return 2;
            }
            if s.actor.is_some() {
                return 1;
            }
        }
        0
    }
    pub fn new(p: &Project) -> Self {
        let detail = std::env::args().any(|p| {
            matches!(
                p.as_str(),
                "--detail" | "--scene" | "--curves" | "--electric" | "--layer" | "--tracks"
            )
        });
        let compare = if std::env::args().any(|p| p == "--sheets") {
            1
        } else if std::env::args().any(|p| p == "--surfaces") {
            2
        } else {
            0
        };
        Self {
            detail,
            page: Self::page_for(p),
            compare,
            ..Default::default()
        }
    }
}
pub(crate) fn drag_kind(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if ext == "glb" {
        use std::io::Read;
        let mut file = std::fs::File::open(path).ok()?;
        let mut h = [0u8; 20];
        file.read_exact(&mut h).ok()?;
        if &h[..4] != b"glTF" {
            return None;
        }
        let size = u32::from_le_bytes(h[12..16].try_into().ok()?) as usize;
        if size > 16 << 20 {
            return None;
        }
        let mut b = vec![0; size];
        file.read_exact(&mut b).ok()?;
        let d: serde_json::Value = serde_json::from_slice(&b).ok()?;
        return bench::glb_role(&d);
    }
    if ext == "json" {
        use std::io::Read;
        let mut b = vec![];
        std::fs::File::open(path)
            .ok()?
            .take(4096)
            .read_to_end(&mut b)
            .ok()?;
        let s = String::from_utf8_lossy(&b);
        if s.contains("MotionDesk/") {
            #[derive(serde::Deserialize)]
            struct Header {
                format: String,
            }
            let head: Header = serde_json::from_reader(std::io::BufReader::new(
                std::fs::File::open(path).ok()?.take(90 << 20),
            ))
            .ok()?;
            match head.format.as_str() {
                "MotionDesk/commands1" => return Some("commands"),
                "MotionDesk/1" => return Some("desk"),
                _ => {}
            }
        }
    }
    None
}
pub(crate) fn from_path(path: &Path) -> Result<Project, String> {
    let role = drag_kind(path).ok_or("无法识别素材类型")?;
    let mut p = Project::preset(0);
    p.stage_only();
    bench::add_asset(&mut p, path, role, None, |_| Ok(()))?;
    bench::match_length(&mut p)?;
    if !p.valid() {
        return Err("无效素材或挂点".into());
    }
    Ok(p)
}
impl Editor {
    pub(super) fn use_asset(&mut self, path: &Path, role: &str) {
        self.add_to_stage(path, role, false)
    }
    pub(super) fn add_to_stage(&mut self, path: &Path, role: &str, keep: bool) {
        if self.loading.is_some()
            || self.studio.importing()
            || self.progress.is_some()
            || self.pack.as_ref().is_some_and(Pack::saving)
        {
            self.status = "请等转换或导出结束后再导入素材".into();
            return;
        }
        self.playing = false;
        let mut p = self.p.clone();
        let single = !keep && p.stage.as_ref().is_none_or(|s| !s.visual());
        if single && role != "commands" {
            p = Project::preset(0);
            p.stage_only()
        }
        let result = bench::add_asset(&mut p, path, role, None, |_| Ok(())).and_then(|_| {
            if !keep
                && (single
                    || role == "motion"
                    || role == "desk"
                    || (p.stage.as_ref().is_some_and(|s| s.actor.is_none())
                        && !p.stack.base.enabled
                        && p.stack.layers.is_empty()))
            {
                bench::match_length(&mut p)?;
            }
            if !p.valid() {
                return Err("新素材与现有挂点不匹配，请先解除绑定".into());
            }
            p.check_bindings()
        });
        if let Err(e) = result {
            self.status = e;
            return;
        }
        self.review.open = false;
        self.desk.detail = false;
        self.desk.page = if role == "model" { 2 } else { 1 };
        self.desk.compare = 0;
        if single {
            self.file = None
        }
        self.p = p;
        self.studio = studio::Tools::for_project(&self.p);
        self.curve.open = false;
        self.forget_preview();
        self.playhead = self.p.first;
        self.status = format!("已载入 {}   ·   Ctrl + Z 可恢复", bench::file(path));
    }
    fn choose_motion(&mut self, k: &str) {
        let mut p = self.p.clone();
        let fresh = p.stage.as_ref().is_none_or(|s| !s.visual());
        if fresh {
            p = Project::preset(0);
            p.stage_only()
        }
        let actor = p.stage_mut().actor.get_or_insert_with(Actor::default);
        let result = actor
            .play(Clip::Library(k.into()))
            .and_then(|_| bench::match_length(&mut p));
        if let Err(e) = result {
            self.status = e;
            return;
        }
        if !p.valid() {
            self.status = "未识别完整人形链，请检查模型的四肢和头部".into();
            return;
        }
        self.playing = false;
        if fresh {
            self.file = None;
            self.curve.open = false;
        }
        self.p = p;
        self.playhead = self.p.first;
        self.forget_preview();
        self.desk.compare = 0;
        self.studio = studio::Tools::for_project(&self.p);
        self.status = format!("已套用 {k}   ·   Ctrl + Z 可恢复")
    }
    pub(super) fn desk_header(&mut self, ui: &mut Ui, undo: &mut bool, redo: &mut bool) {
        let compact = ui.available_width() < 1120.;
        if compact {
            ui.spacing_mut().item_spacing.x = 6.;
            ui.spacing_mut().button_padding.x = 7.
        }
        ui.label(RichText::new("OREO").size(21.).strong());
        ui.label(RichText::new("素材工作台").color(AQUA).size(17.).strong());
        ui.label(RichText::new("10.0").size(12.).monospace().color(MUTED));
        ui.add_space(if compact { 4. } else { 19. });
        if ui
            .button("打开")
            .on_hover_text("Ctrl + O    工程、GLB 模型或动作")
            .clicked()
        {
            self.open()
        }
        if ui
            .button(if self.p == self.saved {
                "保存"
            } else {
                "保存 *"
            })
            .on_hover_text("Ctrl + S")
            .clicked()
        {
            self.save()
        }
        {
            *undo |= ui
                .add_enabled(!self.history.is_empty(), Button::new("撤销"))
                .clicked();
            *redo |= ui
                .add_enabled(!self.redo.is_empty(), Button::new("重做"))
                .clicked();
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            self.export_button(ui);
            ui.separator();
            if ui
                .button("精调")
                .on_hover_text("显示图层、参数曲线和模拟设置")
                .clicked()
            {
                self.desk.detail = true;
                self.desk.compare = 0;
            }
            self.review_toggle(ui);
            if ui
                .selectable_label(
                    self.ai.live.is_some(),
                    if self.ai.live.is_some() {
                        "AI 在线"
                    } else {
                        "AI 连接"
                    },
                )
                .clicked()
            {
                self.ai.open = !self.ai.open
            }
            if ui
                .selectable_label(self.desk.brief, "任务单")
                .on_hover_text("给 AI 的制作要求，存入工程")
                .clicked()
            {
                self.desk.brief = !self.desk.brief
            }
        });
    }
    pub(super) fn desk_body(&mut self, root: &mut Ui) {
        Panel::bottom("timeline")
            .frame(frame())
            .show(root, |ui| self.timeline(ui));
        Panel::left("workbench_library")
            .exact_size(if root.available_width() < 1100. {
                213.
            } else {
                246.
            })
            .resizable(false)
            .frame(frame())
            .show(root, |ui| {
                ui.spacing_mut().item_spacing = vec2(6., 7.);
                ui.horizontal(|ui| {
                    ui.spacing_mut().button_padding.x = 9.;
                    for (k, t) in ["特效", "动作", "GLB"].iter().enumerate() {
                        if ui.selectable_value(&mut self.desk.page, k, *t).clicked() {
                            self.desk.query.clear()
                        }
                    }
                });
                ui.separator();
                ScrollArea::vertical()
                    .id_salt(("assets", self.desk.page, self.studio.examples, self.studio.water, self.studio.systems))
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_max_width(ui.available_width());
                        if let Some(s) = self.p.stage.as_ref()
                            && s.visual()
                        {
                            let mut output = s.output;
                            ui.horizontal(|ui| {
                                ui.spacing_mut().button_padding.x = 5.;
                                ui.spacing_mut().item_spacing.x = 4.;
                                for (k, v) in [
                                    (Output::Composite, "合成"),
                                    (Output::Models, "仅模型"),
                                    (Output::Effects, "仅特效"),
                                ] {
                                    ui.selectable_value(&mut output, k, v);
                                }
                            });
                            if output != s.output {
                                if self.desk.compare == 2 {
                                    self.desk.compare = 0
                                }
                                self.p.stage_mut().output = output
                            }
                            ui.separator();
                        }
                        match self.desk.page {
                            1 => self.motion_panel(ui),
                            2 => self.model_panel(ui),
                            _ => {
                                self.preset_header(ui);
                                self.presets(ui);
                            }
                        }
                    });
            });
        CentralPanel::default()
            .frame(frame().fill(BASE))
            .show(root, |ui| {
                if self.p.stage.as_ref().is_some_and(|s| s.visual()) {
                    let veh = self.p.stage.as_ref().is_some_and(|s| s.model.is_some());
                    if !veh && self.desk.compare == 2 {
                        self.desk.compare = 0
                    }
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut self.desk.compare, 0, "舞台");
                        ui.selectable_value(&mut self.desk.compare, 1, "八向预览");
                        if veh {
                            ui.selectable_value(&mut self.desk.compare, 2, "材质对照");
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let stage = self.p.stage.as_ref().unwrap();
                            let current = stage
                                .mount
                                .as_ref()
                                .map(|m| m.target.clone())
                                .unwrap_or_else(|| {
                                    if veh {
                                        "GLB 模型".to_string()
                                    } else {
                                        "Motion Desk".to_string()
                                    }
                                });
                            ui.add(Label::new(RichText::new(current).color(AQUA)).truncate());
                        });
                    });
                    ui.add_space(4.);
                    if self.desk.compare > 0 {
                        self.stage_sheet(ui);
                        return;
                    }
                }
                self.canvas(ui)
            });
    }
    fn motion_panel(&mut self, ui: &mut Ui) {
        if ui
            .add_sized([ui.available_width(), 31.], Button::new("载入角色或动作"))
            .clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("角色与动作", &["glb", "json"])
                .pick_file()
        {
            self.use_asset(&path, drag_kind(&path).unwrap_or("actor"))
        }
        if let Some(a) = self.p.stage.as_ref().and_then(|s| s.actor.as_ref()) {
            let info = a.info();
            ui.add(
                Label::new(RichText::new(info["name"].as_str().unwrap_or("角色")).strong())
                    .truncate(),
            );
            ui.label(
                RichText::new(format!(
                    "{} 骨   ·   {} 帧   ·   {} fps",
                    info["bones"], info["frames"], info["fps"]
                ))
                .size(12.)
                .color(MUTED),
            );
            if let Some(clip) = info["clip"].as_str() {
                let title = LIB
                    .iter()
                    .position(|(name, _)| *name == clip)
                    .map(|i| LABELS[i])
                    .unwrap_or(clip);
                ui.add(Label::new(RichText::new(title).color(AQUA)).truncate())
                    .on_hover_text(clip);
            }
            let actor = self.p.stage_mut().actor.as_mut().unwrap();
            ui.horizontal(|ui| {
                ui.checkbox(&mut actor.settings.in_place, "原地");
                ui.checkbox(&mut actor.settings.skeleton, "骨架");
            });
            ui.separator();
        }
        ui.add(
            TextEdit::singleline(&mut self.desk.query)
                .desired_width(ui.available_width())
                .hint_text("搜索 35 个动作"),
        );
        let q = self.desk.query.trim().to_lowercase();
        let active = self
            .p
            .stage
            .as_ref()
            .and_then(|s| s.actor.as_ref())
            .map(|a| a.info()["clip"].as_str().unwrap_or("").to_owned());
        for (i, (name, _)) in LIB.iter().enumerate() {
            if !q.is_empty() && !name.to_lowercase().contains(&q) && !LABELS[i].contains(&q) {
                continue;
            }
            let is = active.as_deref() == Some(*name);
            let (r, response) =
                ui.allocate_exact_size(vec2(ui.available_width(), 34.), Sense::click());
            let c = ui.painter_at(r);
            if is || response.hovered() {
                c.rect_filled(
                    r,
                    5,
                    if is {
                        Color32::from_rgb(35, 64, 67)
                    } else {
                        CARD
                    },
                );
            }
            c.text(
                r.left_center() + vec2(9., 0.),
                Align2::LEFT_CENTER,
                format!("{:02}", i + 1),
                FontId::monospace(11.),
                if is { AQUA } else { MUTED },
            );
            c.text(
                r.left_center() + vec2(39., 0.),
                Align2::LEFT_CENTER,
                LABELS[i],
                FontId::proportional(14.),
                if is { AQUA } else { TEXT },
            );
            if response.on_hover_text(*name).clicked() {
                self.choose_motion(name)
            }
        }
    }
    fn model_panel(&mut self, ui: &mut Ui) {
        use bench::model::Mode;
        if ui
            .add_sized([ui.available_width(), 31.], Button::new("载入 GLB 模型"))
            .clicked()
            && let Some(path) = rfd::FileDialog::new()
                .add_filter("GLB", &["glb"])
                .pick_file()
        {
            self.use_asset(&path, "model")
        }
        let Some(model) = self.p.stage.as_ref().and_then(|s| s.model.as_ref()) else {
            ui.add_space(9.);
            ui.label("拖入 GLB 查看模型和动画。按住 Shift 拖入可与当前特效合成。自动读取同名 .mask.png 阵营色蒙版。");
            return;
        };
        let info = model.info();
        ui.add_space(9.);
        ui.add(
            Label::new(
                RichText::new(info["name"].as_str().unwrap_or("GLB 模型"))
                    .color(AQUA)
                    .strong(),
            )
            .truncate(),
        );
        ui.weak(format!(
            "{} 节点   ·   {} 材质",
            info["nodes"], info["materials"]
        ));
        ui.weak(format!("{} 三角面", info["triangles"]));
        ui.separator();
        let stage = self.p.stage_mut();
        let v = &mut stage.model.as_mut().unwrap().settings;
        let prev = v.clip;
        if let Some(clips) = info["clips"].as_array()
            && !clips.is_empty()
        {
            title(ui, "模型动画");
            ui.selectable_value(&mut v.clip, None, "静止姿态");
            for (i, q) in clips.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut v.clip, Some(i), q["name"].as_str().unwrap_or("片段"));
                    ui.weak(format!("{:.2} s", q["seconds"].as_f64().unwrap_or(0.)));
                });
            }
            ui.separator();
        }
        title(ui, "检查模型");
        ui.horizontal_wrapped(|ui| {
            for (mode, label) in [
                (Mode::Lit, "光照"),
                (Mode::Albedo, "原色"),
                (Mode::Wire, "线框"),
                (Mode::Normals, "法线"),
                (Mode::Material, "材质"),
                (Mode::Emission, "发光"),
            ] {
                ui.selectable_value(&mut v.mode, mode, label);
            }
        });
        if info["mask"].is_string() {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut v.mode, Mode::Mask, "阵营蒙版");
                let mut col = v.team.unwrap_or([217, 71, 47]);
                if ui.color_edit_button_srgb(&mut col).changed() {
                    v.team = Some(col);
                    v.ramp = None
                }
                if ui.small_button("清除").clicked() {
                    v.team = None;
                    v.ramp = None
                }
            });
            ui.add(
                Label::new(
                    RichText::new(info["mask"].as_str().unwrap_or(""))
                        .size(12.)
                        .color(MUTED),
                )
                .truncate(),
            );
        }
        ui.add_space(7.);
        ui.checkbox(&mut stage.shadow, "地面投影");
        ui.weak("右键平移 · 双击复位 · 固定光向");
        if prev != v.clip {
            if self.p.stage.as_ref().is_some_and(|s| s.actor.is_none())
                && !self.p.stack.base.enabled
                && self.p.stack.layers.is_empty()
            {
                let _ = bench::match_length(&mut self.p);
            }
            self.playhead = self.p.first;
            self.playing = false;
            self.forget_preview();
        }
    }
}
impl Editor {
    fn stage_sheet(&mut self, ui: &mut Ui) {
        let kind = self.desk.compare;
        let actor = kind == 1;
        let (cols, rows, side) = if actor { (4, 2, 232usize) } else { (2, 1, 448) };
        let size = ui.available_size();
        let (area, _) = ui.allocate_exact_size(size, Sense::hover());
        let pen = ui.painter_at(area);
        if let Some(rx) = &self.desk.next {
            match rx.try_recv() {
                Ok((p, i, k, Ok(img))) => {
                    self.desk.image = Some((
                        p,
                        i,
                        k,
                        ui.ctx()
                            .load_texture("stage-sheet", img, TextureOptions::LINEAR),
                    ));
                    self.desk.next = None;
                }
                Ok((p, i, k, Err(_))) if p != self.p || i != self.playhead || k != kind => {
                    self.desk.next = None;
                }
                Ok((_, _, _, Err(s))) if s == "更新当前视角" => {
                    self.desk.next = None;
                }
                Ok((_, _, _, Err(s))) => {
                    self.status = s;
                    self.desk.next = None;
                    self.desk.compare = 0;
                    return;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.desk.next = None;
                    self.desk.compare = 0;
                    return;
                }
                _ => {}
            }
        }
        let stale = self
            .desk
            .image
            .as_ref()
            .is_none_or(|(p, f, k, _)| *k != kind || *p != self.p || *f != self.playhead);
        if stale && self.desk.next.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            self.desk.next = Some(rx);
            let p = self.p.clone();
            let i = self.playhead;
            let ctx = ui.ctx().clone();
            let pool = self.worker.pool.clone();
            let revision = self.worker.revision.clone();
            let rev = self.revision;
            std::thread::spawn(move || {
                let active = || revision.load(Relaxed) == rev;
                let result = render_sheet(&p, i, kind, side, &pool, active);
                let _ = tx.send((p, i, kind, result));
                ctx.request_repaint()
            });
        }
        let mut yaw = self.p.evaluated(self.playhead).yaw - self.p.scene.angle();
        let step = if self.p.scene.reverse { -45. } else { 45. };
        let dim = (area.width() / cols as f32).min(area.height() / rows as f32);
        let rect = Rect::from_center_size(area.center(), vec2(cols as f32, rows as f32) * dim);
        for j in 0..cols * rows {
            let b = Rect::from_min_size(
                rect.min + vec2((j % cols) as f32, (j / cols) as f32) * dim,
                Vec2::splat(dim),
            )
            .shrink(2.);
            pen.rect_filled(b, 5, BG[self.bg]);
            let label = if actor {
                let angle = yaw.round().rem_euclid(360.) as usize;
                yaw += step;
                format!("{:03}°", angle)
            } else if j == 0 {
                "基础色".into()
            } else {
                "场景光照".into()
            };
            pen.text(
                b.min + vec2(10., 10.),
                Align2::LEFT_TOP,
                label,
                FontId::proportional(13.),
                MUTED,
            );
        }
        if let Some((_, _, k, tex)) = &self.desk.image
            && *k == kind
        {
            pen.image(tex.id(), rect, uv(), Color32::WHITE);
        }
        if stale {
            pen.text(
                area.right_top() + vec2(-8., 6.),
                Align2::RIGHT_TOP,
                "更新中",
                FontId::proportional(12.),
                AQUA,
            );
        }
    }
    pub(super) fn task_window(&mut self, ctx: &Context) {
        if !self.desk.brief {
            return;
        }
        let mut open = true;
        Window::new("制作任务单")
            .default_width(420.)
            .resizable(true)
            .collapsible(false)
            .open(&mut open)
            .show(ctx, |ui| {
                let current = self.p.brief.clone();
                if self.desk.loaded.as_ref() != Some(&current) {
                    self.desk.loaded = Some(current.clone());
                    self.desk.note = current.clone()
                }
                ui.weak("写下要保留和要修改的部分，AI 可从当前工程读取。");
                ui.add(
                    TextEdit::multiline(&mut self.desk.note)
                        .hint_text("例如  喷口固定在炮管前端，白烟保留 7 帧。")
                        .char_limit(2048)
                        .desired_rows(6)
                        .desired_width(f32::INFINITY),
                );
                ui.horizontal(|ui| {
                    if ui.add(action("写入工程")).clicked() {
                        self.p.brief = self.desk.note.trim().to_string();
                        self.status = "任务已写入工程，交由连接的 AI 读取".into()
                    }
                    if ui.button("复制任务").clicked() {
                        ctx.copy_text(self.desk.note.clone())
                    }
                    if ui.button("AI 连接").clicked() {
                        self.ai.open = true
                    }
                });
                ui.weak("写入后请保存工程，或通过实时 MCP 连接。工作台不会自行调用云端模型。");
            });
        self.desk.brief = open;
    }
    pub(super) fn motion_export_ui(&mut self, ui: &mut Ui, free: bool) {
        if let Some(model) = self.p.stage.as_ref().and_then(|s| s.model.as_ref()) {
            ui.label("模型动画");
            ui.weak("导出选定帧段、节点动作和挂点。特效请在图像页单独导出。");
            for (mode, label) in [
                ("model", "模型与动画 GLB"),
                ("assembly", "角色和道具合并 GLB"),
            ] {
                if mode == "assembly" && self.p.stage.as_ref().is_none_or(|s| s.actor.is_none()) {
                    continue;
                }
                if ui.add_enabled(free, Button::new(label)).clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .set_file_name(format!("{mode}.glb"))
                        .add_filter(label, &["glb"])
                        .save_file()
                {
                    self.status = match model
                        .glb(&self.p, mode)
                        .and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string()))
                    {
                        Ok(()) => format!("已保存 {}", path.display()),
                        Err(e) => e,
                    };
                }
            }
            ui.separator();
        }
        let Some(a) = self.p.stage.as_ref().and_then(|s| s.actor.clone()) else {
            return;
        };
        ui.label("烘焙角色动作");
        ui.weak("包含骨骼关键帧、重定向和锁脚效果。使用动作片段的源帧率。");
        for (label, ext) in [
            ("角色与动画 GLB", "glb"),
            ("Motion Desk 工程", "json"),
            ("动作 BVH", "bvh"),
        ] {
            if ui.add_enabled(free, Button::new(label)).clicked() {
                let Some(path) = rfd::FileDialog::new()
                    .set_file_name(format!("Motion.{ext}"))
                    .add_filter(label, &[ext])
                    .save_file()
                else {
                    continue;
                };
                let data = match ext {
                    "glb" => a.glb(),
                    "json" => a.desk(),
                    _ => a.bvh().map(String::into_bytes),
                };
                self.status =
                    match data.and_then(|b| std::fs::write(&path, b).map_err(|e| e.to_string())) {
                        Ok(()) => format!("已保存 {}", path.display()),
                        Err(e) => e,
                    };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::editor::review_ui::tests::{click, run};
    #[test]
    fn compact_workbench_accepts_motion_then_model_and_has_one_export() {
        let ctx = Context::default();
        let orig = Project::preset(0);
        let mut e = Editor::new(&ctx, None, orig.clone(), None);
        let small = vec2(980., 600.);
        let wide = vec2(1420., 900.);
        assert!(!e.desk.detail);
        click(&ctx, &mut e, small, "动作");
        click(&ctx, &mut e, small, "互动");
        assert!(
            e.p.stage.as_ref().is_some_and(|s| s.actor.is_some()),
            "{}",
            e.status
        );
        assert!(!e.p.stack.base.enabled);
        let moved = e.p.clone();
        click(&ctx, &mut e, small, "撤销");
        assert_eq!(e.p, orig);
        click(&ctx, &mut e, small, "重做");
        assert_eq!(e.p, moved);
        let glb = Path::new("assets/motion/model.glb");
        assert_eq!(drag_kind(glb), Some("actor"));
        assert!(from_path(glb).unwrap().valid());
        click(&ctx, &mut e, small, "GLB");
        e.use_asset(glb, "model");
        assert!(
            e.p.stage
                .as_ref()
                .is_some_and(|s| s.actor.is_some() && s.model.is_some()),
            "{}",
            e.status
        );
        click(&ctx, &mut e, wide, "线框");
        assert_eq!(
            e.p.stage
                .as_ref()
                .unwrap()
                .model
                .as_ref()
                .unwrap()
                .settings
                .mode,
            bench::model::Mode::Wire
        );
        click(&ctx, &mut e, wide, "光照");
        click(&ctx, &mut e, small, "材质对照");
        assert_eq!(e.desk.compare, 2);
        click(&ctx, &mut e, wide, "八向预览");
        assert_eq!(e.desk.compare, 1);
        click(&ctx, &mut e, small, "舞台");
        assert_eq!(e.desk.compare, 0);
        for size in [small, wide] {
            let list = run(&ctx, &mut e, vec![], size);
            assert_eq!(list.iter().filter(|(name, _)| name == "导出").count(), 1);
            for label in ["任务单", "撤销", "AI 连接", "导出", "精调"] {
                assert!(
                    list.iter()
                        .any(|(name, rect)| name == label && rect.right() <= size.x),
                    "{label} at {size:?}"
                );
            }
        }
    }
    #[test]
    #[ignore = "GPU comparison with the final material composite"]
    fn eight_views_render_all_three_passes_at_the_correct_facing() {
        let mut p = load_project(std::path::Path::new("examples/Workbench/Pulse.json")).unwrap();
        p.scene.reverse = true;
        let pool = crate::gpu::Shared::default();
        let mut results = vec![];
        for output in [Output::Composite, Output::Effects, Output::Models] {
            p.stage_mut().output = output;
            let sheet = render_sheet(&p, 8, 1, 128, &pool, || true).unwrap();
            let guard = pool.acquire();
            let gpu = guard.as_ref().unwrap();
            for j in 0..8 {
                let mut q = p.clone();
                q.scene.faces = 8;
                q.scene.view = j;
                let data = gpu.frame(&q, 8, 128).unwrap();
                assert!(data.chunks_exact(4).any(|c| c[3] > 120));
                let expected = ColorImage::from_rgba_unmultiplied([128; 2], &data);
                for y in 0..128 {
                    let at = (j / 4 * 128 + y) * 512 + j % 4 * 128;
                    assert_eq!(
                        &sheet.pixels[at..at + 128],
                        &expected.pixels[y * 128..(y + 1) * 128]
                    );
                }
            }
            for prev in &results {
                assert!(prev != &sheet.pixels);
            }
            results.push(sheet.pixels);
        }
    }

    #[test]
    fn keep_effect_when_adding_a_glb_and_reject_bad_input_atomically() {
        let ctx = Context::default();
        let initial = Project::preset(1);
        let mut e = Editor::new(&ctx, None, initial.clone(), None);
        e.add_to_stage(Path::new("assets/motion/model.glb"), "model", true);
        let after = e.p.clone();
        assert!(after.stage.as_ref().is_some_and(|s| s.model.is_some()));
        assert_eq!(after.stack, initial.stack);
        assert_eq!(after.frames, initial.frames);
        e.add_to_stage(Path::new("assets/absent.glb"), "model", false);
        assert_eq!(after, e.p);
    }
}
