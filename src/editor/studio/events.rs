// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use crate::cues::{Cue, Recipe, Trigger};

#[derive(Default)]
pub(super) struct Panel {
    edit: Option<Recipe>,
    job: Option<Job>,
    selection: usize,
    pub open: bool,
    warning: Option<String>,
    overwrite: bool,
}
struct Job {
    original: Project,
    rx: Receiver<Result<Project, String>>,
    cancel: Arc<AtomicBool>,
}
impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.store(true, Relaxed)
    }
}
fn title(kind: &str) -> &'static str {
    match kind {
        "burst" => "爆燃",
        "flash" => "瞬闪",
        "smoke" => "烟雾",
        "fire" => "火焰",
        "dust" => "落尘",
        "debris" => "碎屑",
        "sparks" => "火星",
        "arc" => "电弧",
        "wave" => "冲击波",
        "vapor" => "白雾",
        "splash" => "水面爆炸",
        "underwater" => "水下爆炸",
        "stream" => "喷射",
        "swirl" => "旋涡",
        "orb" => "球体",
        _ => "未知",
    }
}
const WHEN: &[(Trigger, &str)] = &[
    (Trigger::Start, "开始"),
    (Trigger::End, "结束"),
    (Trigger::Breakout, "气泡破面"),
    (Trigger::Contact, "落水 / 出水"),
    (Trigger::Collision, "撞击刚体"),
    (Trigger::Apex, "水柱最高点"),
    (Trigger::Ground, "碎屑落地"),
];
fn source(p: &Project, id: u32) -> Option<u32> {
    p.stack
        .layers
        .iter()
        .filter(|l| matches!(&l.content, Content::Liquid(_)))
        .min_by_key(|l| l.strip.id != id)
        .map(|l| l.strip.id)
}
impl Editor {
    pub(super) fn events_window(&mut self, ctx: &Context) {
        let mut panel = std::mem::take(&mut self.studio.events);
        if let Some(job) = &panel.job {
            match job.rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(50))
                }
                received => {
                    match received {
                        Ok(Ok(p)) if self.p == job.original => {
                            self.p = p;
                            self.playing = false;
                            let scene = self.p.stack.events.as_ref().unwrap();
                            let i = scene.generated.first().map_or(0, |v| v.at);
                            panel.edit = Some((**scene).clone());
                            panel.warning = None;
                            panel.overwrite = false;
                            self.studio.tracks = true;
                            self.curve.open = false;
                            self.status =
                                format!("已联动 {} 个事件 · Ctrl + Z 撤销", scene.generated.len());
                            self.seek(i);
                            self.check_layers();
                        }
                        Ok(Err(msg)) => panel.warning = Some(msg),
                        Ok(Ok(_)) => {
                            panel.warning =
                                Some("计算过程中工程已改变，结果没有写入。请重新计算。".into())
                        }
                        Err(_) => panel.warning = Some("事件任务中断".into()),
                    }
                    panel.job = None;
                }
            }
        }
        if !panel.open {
            panel.edit = None;
            panel.warning = None;
            panel.overwrite = false;
            self.studio.events = panel;
            return;
        }
        let mut open = true;
        let mut start = false;
        let mut detach = false;
        let mut jump = None;
        Window::new("事件联动")
            .open(&mut open)
            .default_width(565.)
            .min_width(426.)
            .resizable(true)
            .show(ctx, |ui| {
                if let Some(job) = &panel.job {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("计算触发时刻和落点…");
                        if ui.button("取消计算").clicked() {
                            job.cancel.store(true, Relaxed);
                        }
                    });
                    return;
                }
                let layer = source(&self.p, self.studio.active);
                let plan = panel.edit.get_or_insert_with(|| {
                    self.p
                        .stack
                        .events
                        .as_deref()
                        .cloned()
                        .unwrap_or_else(|| Recipe::new(self.p.seed))
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label("快速编排");
                    for (label, name) in [
                        ("爆燃与碎屑", "detonation"),
                        ("破面与余浪", "breach"),
                        ("落水溅起", "impact"),
                    ] {
                        if ui
                            .add_enabled(
                                layer.is_some() || name == "detonation",
                                Button::new(label),
                            )
                            .clicked()
                        {
                            plan.events = Recipe::template(name, layer.unwrap_or(0), plan.seed)
                                .unwrap()
                                .events;
                            panel.selection = 0;
                            panel.warning = None;
                        }
                    }
                    if ui.button("＋ 事件").clicked() && plan.events.len() < 24 {
                        let n = (1..=25)
                            .find(|i| !plan.events.iter().any(|e| e.id == format!("事件{i}")))
                            .unwrap();
                        let next = Cue {
                            id: format!("事件{n}"),
                            layer: layer.or(Some(self.studio.active)),
                            ..Default::default()
                        };
                        panel.selection = plan.events.len();
                        plan.events.push(next);
                    }
                });
                note(
                    ui,
                    "可连接前一个事件，延迟可为负值。源层变化后点「计算并应用」重算。",
                );
                if let Some(id) = layer {
                    ui.label(format!(
                        "当前液体源   #{id}  {}",
                        self.p.stack.get(id).unwrap().name
                    ));
                }
                ui.separator();
                if !plan.events.is_empty() {
                    ui.horizontal(|ui| {
                        ui.label("总强度");
                        ui.add(Slider::new(&mut plan.power, 0.05..=4.).max_decimals(2));
                        if ui.small_button("↺").clicked() {
                            plan.power = 1.
                        }
                        ui.label("种子");
                        ui.add(DragValue::new(&mut plan.seed).range(0..=999999));
                    });
                    panel.selection = panel.selection.min(plan.events.len() - 1);
                    let mut remove = false;
                    ui.columns(2, |cols| {
                        ScrollArea::vertical()
                            .max_height(304.)
                            .id_salt("links-list")
                            .show(&mut cols[0], |ui| {
                                for (i, e) in plan.events.iter().enumerate() {
                                    let fired = plan.generated.iter().find(|f| f.id == e.id);
                                    let caption = if let Some(c) = fired {
                                        format!("F{}–{}  ", c.at, c.end)
                                    } else {
                                        "＋  ".into()
                                    };
                                    if ui
                                        .selectable_label(
                                            i == panel.selection,
                                            format!("{caption}{} · {}", e.id, title(&e.kind)),
                                        )
                                        .clicked()
                                    {
                                        panel.selection = i;
                                        jump = fired.map(|f| (f.layer, f.at));
                                    }
                                }
                            });
                        let i = panel.selection;
                        let previous: Vec<_> = plan
                            .events
                            .iter()
                            .filter(|e| e.id != plan.events[i].id)
                            .map(|e| e.id.clone())
                            .collect();
                        let cue = &mut plan.events[i];
                        let ui = &mut cols[1];
                        ui.horizontal(|ui| {
                            ui.label("效果");
                            ComboBox::from_id_salt("effect-kind")
                                .selected_text(title(&cue.kind))
                                .show_ui(ui, |ui| {
                                    for &k in crate::cues::KINDS {
                                        if ui
                                            .selectable_value(&mut cue.kind, k.to_owned(), title(k))
                                            .changed()
                                        {
                                            cue.liquid = None;
                                        }
                                    }
                                });
                        });
                        let selected = cue
                            .after
                            .clone()
                            .or_else(|| cue.layer.map(|id| format!("图层 #{id}")))
                            .unwrap_or_else(|| "起始帧".into());
                        ui.horizontal(|ui| {
                            ui.label("来源");
                            ComboBox::from_id_salt("event-source")
                                .selected_text(selected)
                                .show_ui(ui, |ui| {
                                    if ui
                                        .selectable_label(
                                            cue.layer.is_none() && cue.after.is_none(),
                                            "起始帧",
                                        )
                                        .clicked()
                                    {
                                        cue.layer = None;
                                        cue.after = None;
                                        cue.trigger = Trigger::Start;
                                    }
                                    for s in
                                        self.p.stack.iter().filter(|s| {
                                            !plan.generated.iter().any(|g| g.layer == s.id)
                                        })
                                    {
                                        if ui
                                            .selectable_label(
                                                cue.layer == Some(s.id),
                                                format!("#{} {}", s.id, s.name),
                                            )
                                            .clicked()
                                        {
                                            cue.layer = Some(s.id);
                                            cue.after = None;
                                        }
                                    }
                                    for item in previous {
                                        if ui
                                            .selectable_label(
                                                cue.after.as_ref() == Some(&item),
                                                &item,
                                            )
                                            .clicked()
                                        {
                                            cue.after = Some(item);
                                            cue.layer = None;
                                        }
                                    }
                                });
                        });
                        let current = WHEN.iter().find(|e| e.0 == cue.trigger).unwrap().1;
                        ui.horizontal(|ui| {
                            ui.label("条件");
                            ComboBox::from_id_salt("when")
                                .selected_text(current)
                                .show_ui(ui, |ui| {
                                    for &(t, n) in WHEN {
                                        ui.selectable_value(&mut cue.trigger, t, n);
                                    }
                                });
                        });
                        ui.horizontal_wrapped(|ui| {
                            ui.label("延迟");
                            ui.add(DragValue::new(&mut cue.delay).range(-20479..=20479));
                            ui.label("时长");
                            ui.add(DragValue::new(&mut cue.duration).range(1..=MAX_FRAMES));
                        });
                        scalar(ui, "强度", &mut cue.energy, 0.01, 6., 1.);
                        scalar(ui, "缩放", &mut cue.scale, 0.01, 16., 1.);
                        scalar(ui, "透明", &mut cue.opacity, 0., 1., 1.);
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut cue.follow, "跟随落点");
                            ui.color_edit_button_srgb(&mut cue.tint);
                        });
                        ui.collapsing("偏移、旋转和漂移", |ui| {
                            vector(ui, "位置", &mut cue.position, 8., [0.; 3]);
                            vector(ui, "旋转", &mut cue.rotation, 360., [0.; 3]);
                            vector(ui, "漂移", &mut cue.drift, 8., [0.; 3]);
                        });
                        remove = ui.small_button("移除这个事件").clicked();
                    });
                    if remove {
                        plan.events.remove(panel.selection);
                    }
                }
                ui.separator();
                let changed = plan.modified(&self.p);
                if !changed.is_empty() {
                    ui.colored_label(HOT, format!("图层 {:?} 已经手动修改", changed));
                    ui.checkbox(&mut panel.overwrite, "允许重建这些图层，覆盖手动更改");
                } else {
                    panel.overwrite = false;
                }
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(
                            !plan.events.is_empty() && (changed.is_empty() || panel.overwrite),
                            Button::new("计算并应用"),
                        )
                        .clicked()
                    {
                        start = true;
                    }
                    if ui.button("还原编排").clicked() {
                        *plan = self
                            .p
                            .stack
                            .events
                            .as_deref()
                            .cloned()
                            .unwrap_or_else(|| Recipe::new(self.p.seed));
                        panel.warning = None;
                    }
                    if self.p.stack.events.is_some() && ui.button("解除联动，保留图层").clicked()
                    {
                        detach = true;
                    }
                });
                if let Some(text) = &panel.warning {
                    ui.colored_label(HOT, text);
                }
            });
        if let Some((id, at)) = jump
            && self.p.stack.get(id).is_some()
        {
            self.focus_layer(id);
            self.seek(at.min(self.p.frames - 1));
        }
        if detach {
            self.p.stack.events = None;
            panel.edit = None;
            open = false;
        }
        if start {
            let (tx, rx) = mpsc::channel();
            let cancel = Arc::new(AtomicBool::new(false));
            let stop = cancel.clone();
            let mut work = self.p.clone();
            let mut plan = panel.edit.clone().unwrap();
            let overwrite = panel.overwrite;
            let alive = ctx.clone();
            panel.job = Some(Job {
                original: work.clone(),
                rx,
                cancel,
            });
            std::thread::spawn(move || {
                let res = plan
                    .bake(&mut work, true, overwrite, &mut || !stop.load(Relaxed))
                    .map(|_| work);
                let _ = tx.send(res);
                alive.request_repaint();
            });
        }
        if !open {
            panel.job = None;
            panel.edit = None;
        }
        panel.open = open;
        self.studio.events = panel;
    }
}
