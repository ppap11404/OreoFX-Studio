// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::mesh::{Collider, Mesh, Pose, Role};
pub(super) type Loading = std::sync::mpsc::Receiver<Result<Collider, String>>;
impl Editor {
    pub(super) fn import_mesh(&mut self, ctx: &Context, path: PathBuf) {
        if let Err(e) = self.p.stack.unlocked(0) {
            self.status = e;
            return;
        }
        if self.loading.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.loading = Some(rx);
        self.tab = 4;
        self.playing = false;
        let ctx = ctx.clone();
        let fps = self.p.fps;
        self.status = format!("正在读取网格  {}", path.display());
        std::thread::spawn(move || {
            let result = std::panic::catch_unwind(|| Mesh::load(&path, fps))
                .unwrap_or_else(|_| Err("模型读取失败".into()));
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
    pub(super) fn poll_mesh(&mut self) {
        if let Some(Ok(result)) = self.loading.as_ref().map(|rx| rx.try_recv()) {
            self.loading = None;
            match result {
                Ok(c) => {
                    if let Err(e) = self.p.stack.unlocked(0) {
                        self.status = e;
                        return;
                    }
                    self.status = format!("已导入 {} · 拖动参数对齐网格与发射点", c.mesh.name);
                    if let Err(e) = self.p.insert_mesh(c, true) {
                        self.status = e;
                    }
                    self.p.scene.wire = true;
                    self.tab = 4;
                    self.playing = false;
                }
                Err(e) => self.status = format!("导入失败  {e}"),
            }
        }
    }
    pub(super) fn directions(&mut self, ui: &mut Ui, scene_frame: usize) {
        let scene = &mut self.p.scene;
        ui.horizontal(|ui| {
            ui.label("方向");
            for (n, label) in [(1, "单面"), (8, "8 面"), (16, "16 面"), (32, "32 面")] {
                if ui.selectable_value(&mut scene.faces, n, label).clicked() {
                    scene.view = 0;
                }
            }
            if scene.faces > 1 {
                ui.checkbox(&mut scene.reverse, "逆时针");
            }
        });
        self.direction_preview(ui, scene_frame);
    }
    fn direction_preview(&mut self, ui: &mut Ui, scene_frame: usize) {
        let scene = &mut self.p.scene;
        if scene.faces > 1 {
            ui.horizontal(|ui| {
                let d = scene.faces;
                if ui.button("◀").clicked() {
                    scene.view = (scene.view + d - 1) % d;
                }
                ui.add(
                    DragValue::new(&mut scene.view)
                        .prefix("预览 D")
                        .range(0..=d - 1),
                );
                if ui.button("▶").clicked() {
                    scene.view = (scene.view + 1) % d;
                }
            });
            ui.label(
                RichText::new(format!(
                    "每面 {:.2}°   ·   当前 {:.2}°   ·   光源固定",
                    360. / scene.faces as f32,
                    self.p.evaluated(scene_frame).yaw.rem_euclid(360.)
                ))
                .color(MUTED)
                .size(12.),
            );
        }
    }
    pub(super) fn scene_controls(&mut self, ui: &mut Ui, scene_frame: usize) {
        title(ui, "特效旋转");
        self.direction_preview(ui, scene_frame);
        fn param(
            ui: &mut Ui,
            label: &str,
            v: &mut f32,
            range: std::ops::RangeInclusive<f32>,
            default: f32,
        ) {
            ui.horizontal(|ui| {
                ui.add_sized([60., 20.], Label::new(label));
                ui.spacing_mut().slider_width = 116.;
                let shown = (*v * 100.).round() / 100.;
                let mut edit = shown;
                if ui
                    .add(
                        Slider::new(&mut edit, range)
                            .clamping(SliderClamping::Edits)
                            .fixed_decimals(2),
                    )
                    .changed()
                    && edit != shown
                {
                    *v = edit;
                }
                if Controls::reset_button(ui, *v != default, format!("还原至 {default}")) {
                    *v = default
                }
            });
        }
        param(ui, "起始角", &mut self.p.yaw, -360.0..=360., 0.);
        param(ui, "定向聚拢", &mut self.p.scene.focus, 0.0..=1., 0.);
        param(ui, "喷发仰角", &mut self.p.scene.pitch, -30.0..=90., 0.);
        ui.horizontal(|ui| {
            if ui
                .button("定向闪焰")
                .on_hover_text("设置朝前的短促喷发，关闭地面波环，可撤销")
                .clicked()
            {
                self.p.scene.focus = 0.92;
                self.p.scene.pitch = 6.;
                self.p.fx.wave = false;
                self.p.spread = 0.82;
                self.p.lift = 0.32;
                self.p.offset = (-0.31 * self.p.zoom).max(-2.5);
                self.p.fx.enabled = [false; 2];
                self.p.scene.faces = self.p.scene.faces.max(8);
                self.playing = false;
                self.seek(6);
            }
            ui.label(RichText::new("0° 向上，90° 向右").size(12.).color(MUTED));
        });
        ui.separator();
        ui.horizontal(|ui| {
            if ui
                .add_enabled(self.loading.is_none(), Button::new("导入网格"))
                .clicked()
                && let Some(p) = rfd::FileDialog::new()
                    .add_filter("网格与动画", &["obj", "glb", "abc"])
                    .pick_file()
            {
                self.import_mesh(ui.ctx(), p)
            }
            if let Err(e) = self.p.stack.unlocked(0) {
                self.status = e;
                return;
            }
            if self.loading.is_some() {
                ui.spinner();
                ui.label("转换中");
            } else if self.p.scene.collider.is_some() {
                ui.checkbox(&mut self.p.scene.wire, "线框");
                if ui.button("移除").clicked() {
                    if let Err(e)=self.p.remove_mesh(){self.status=e;}
                }
            } else {
                ui.label("OBJ  /  GLB  /  ABC");
            }
        });
        if !self.p.scene.others.is_empty() {
            let mut choice = 0;
            ComboBox::from_label("当前网格")
                .selected_text(&self.p.scene.collider.as_ref().unwrap().mesh.name)
                .show_ui(ui, |ui| {
                    for (i, m) in self.p.scene.all().enumerate() {
                        ui.selectable_value(
                            &mut choice,
                            i,
                            format!("{}  {}  {:?}", i + 1, m.mesh.name, m.role),
                        );
                    }
                });
            if choice != 0 {
                if let Err(e)=self.p.select_mesh(choice){self.status=e;}
            }
        }
        let Some(c) = self.p.scene.collider.as_mut() else {
            ui.label(
                RichText::new("拖入模型即可导入。网格随特效一起旋转，辅助线不参与导出。")
                    .size(12.)
                    .color(MUTED),
            );
            return;
        };
        ui.horizontal(|ui| {
            ui.checkbox(&mut c.enabled, "启用");
            ui.add(Label::new(&c.mesh.name).truncate())
                .on_hover_text(&c.mesh.name);
        });
        ui.horizontal(|ui| {
            for (r, n) in [
                (Role::Solid, "刚体"),
                (Role::Emit, "发射源"),
                (Role::Both, "刚体 + 发射"),
            ] {
                ui.selectable_value(&mut c.role, r, n);
            }
        });
        ui.horizontal(|ui| {
            if c.role != Role::Emit {
                ui.checkbox(&mut c.fill, "填充封闭体")
                    .on_hover_text("薄片或有意留空的模型可关闭");
            }
            if c.role != Role::Solid {
                ui.checkbox(&mut c.replace, "替换原喷发")
                    .on_hover_text("关闭时保留原有喷发，波环始终单独控制");
            }
        });
        if c.mesh.clips[c.clip].frames.len() > 1 || c.mesh.clips.len() > 1 {
            ui.horizontal(|ui| {
                ComboBox::from_id_salt("clip")
                    .width(137.)
                    .selected_text(&c.mesh.clips[c.clip].name)
                    .show_ui(ui, |ui| {
                        for (i, clip) in c.mesh.clips.iter().enumerate() {
                            ui.selectable_value(&mut c.clip, i, &clip.name);
                        }
                    });
                ui.label(format!("{} 帧", c.mesh.clips[c.clip].frames.len()));
            });
            ui.horizontal(|ui| {
                ui.add(
                    DragValue::new(&mut c.start)
                        .clamp_existing_to_range(false)
                        .range(0..=self.p.frames - 1)
                        .prefix("起始 "),
                );
                ui.add(
                    DragValue::new(&mut c.speed)
                        .speed(0.02)
                        .range(0.0..=8.)
                        .suffix(" ×"),
                );
                ui.checkbox(&mut c.looping, "循环");
            });
        }
        let t = self.playhead;
        let mut pose = c.pose(t);
        let mut jump = None;
        ui.horizontal(|ui| {
            if ui.button("前键").clicked() {
                jump = c.keys.range(..t).next_back().map(|(i, _)| *i)
            }
            if ui.button("加关键帧").clicked() {
                c.keys.insert(t, pose);
                self.playing = false;
            }
            if ui
                .add_enabled(c.keys.contains_key(&t), Button::new("删键"))
                .clicked()
            {
                c.keys.remove(&t);
                if c.keys.is_empty() {
                    c.base = pose;
                }
            }
            if ui.button("后键").clicked() {
                jump = c.keys.range(t + 1..).next().map(|(i, _)| *i)
            }
        });
        let initial = pose;
        let d = Pose::default();
        ui.horizontal(|ui| {
            ui.label("位移");
            for (i, name) in ["X ", "Y ", "Z "].iter().enumerate() {
                let shown = (pose.offset[i] * 1000.).round() / 1000.;
                let mut x = shown;
                if ui
                    .add(
                        DragValue::new(&mut x)
                            .prefix(*name)
                            .speed(0.005)
                            .range(-2.0..=2.)
                            .fixed_decimals(3),
                    )
                    .changed()
                    && x != shown
                {
                    pose.offset[i] = x;
                }
            }
            if Controls::reset_button(ui, pose.offset != d.offset, "还原位移".into()) {
                pose.offset = d.offset;
            }
        });
        ui.horizontal(|ui| {
            ui.label("旋转");
            for (i, name) in ["X ", "Y ", "Z "].iter().enumerate() {
                let shown = (pose.rotation[i] * 10.).round() / 10.;
                let mut x = shown;
                if ui
                    .add(
                        DragValue::new(&mut x)
                            .prefix(*name)
                            .speed(0.5)
                            .range(-3600.0..=3600.)
                            .suffix("°")
                            .fixed_decimals(1),
                    )
                    .changed()
                    && x != shown
                {
                    pose.rotation[i] = x;
                }
            }
            if Controls::reset_button(ui, pose.rotation != d.rotation, "还原旋转".into()) {
                pose.rotation = d.rotation;
            }
        });
        param(ui, "缩放", &mut pose.scale, 0.01..=4., d.scale);
        if c.role != Role::Solid {
            param(ui, "发射强度", &mut pose.power, 0.0..=10., d.power);
        }
        if pose != initial {
            self.playing = false;
            if c.keys.is_empty() {
                c.base = pose
            } else {
                c.keys.insert(t, pose);
            }
        }
        ui.label(
            RichText::new(format!(
                "{} 三角面  ·  {} 个键  ·  {}",
                c.geometry(t, self.p.fps).faces.len(),
                c.keys.len(),
                if c.keys.is_empty() {
                    "整体调整"
                } else {
                    "改动自动落键"
                }
            ))
            .color(MUTED)
            .size(12.),
        );
        if let Some(i) = jump {
            self.playing = false;
            self.seek(i);
        }
    }
    pub(super) fn wireframe(&self, paint: &Painter, r: Rect) {
        if !self.p.scene.wire || self.p.scene.collider.is_none() {
            return;
        }
        let scene = self.p.source_head(self.playhead);
        let strip = &self.p.stack.base;
        if !strip.covers(scene, self.p.frames) {
            return;
        }
        let source = strip.source_time(scene, self.p.frames);
        let camera = self.p.evaluated(scene);
        let model = strip.sample(scene, self.p.frames).model();
        let (sa, ca) = camera.yaw.to_radians().sin_cos();
        let (se, ce) = camera.elevation.to_radians().sin_cos();
        let project = |p: glam::Vec3| {
            let p = model.transform_point3(p);
            r.center()
                + vec2(
                    camera.pan + (p.x * ca - p.z * sa) * camera.zoom,
                    camera.offset - (p.y * ce - (p.z * ca + p.x * sa) * se) * camera.zoom,
                ) * r.width()
                    * 0.5
        };
        let pen = paint.with_clip_rect(r);
        for (index, c) in self.p.scene.all().enumerate() {
            let transform = c.pose(source).transform();
            let mesh = c.geometry(source, self.p.fps);
            let stroke = Stroke::new(
                1.,
                if c.enabled && index > 0 {
                    Color32::from_rgba_unmultiplied(241, 176, 89, 100)
                } else if c.enabled {
                    Color32::from_rgba_unmultiplied(83, 232, 219, 155)
                } else {
                    MUTED
                },
            );
            let pen = paint.with_clip_rect(r);
            for face in mesh
                .faces
                .iter()
                .step_by(mesh.faces.len().div_ceil(2400).max(1))
            {
                let [a, b, d] = face.map(|j| project(transform(mesh.vertices[j as usize])));
                for pair in [[a, b], [a, d], [b, d]] {
                    pen.line_segment(pair, stroke);
                }
            }
        }
        pen.circle_stroke(
            project(crate::mesh::ORIGIN.into()),
            4.,
            Stroke::new(2., HOT),
        );
    }
}
