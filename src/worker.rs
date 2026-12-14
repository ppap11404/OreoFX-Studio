// SPDX-License-Identifier: GPL-3.0-only

use crate::{
    gpu::Gpu,
    output::{self, Format},
    project::*,
};
use eframe::egui::{self, ColorImage};
use std::{
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
        mpsc::{Receiver, Sender, channel},
    },
};

pub enum Job {
    Preview(u64, Project, usize, bool),
    Export(Project, Format, PathBuf),
}
pub enum Reply {
    Draft(ColorImage),
    Cache(u64, usize),
    Adapter(String),
    Card(usize, ColorImage),
    Frame(u64, usize, ColorImage, bool),
    Progress(usize, usize),
    Done(Result<bool, String>),
    Error(String),
    GridError(String),
}
pub struct Worker {
    pub tx: Sender<Job>,
    pub rx: Receiver<Reply>,
    pub cancel: Arc<AtomicBool>,
    pub revision: Arc<AtomicU64>,
}
fn image(w: u32, data: &[u8]) -> ColorImage {
    ColorImage::from_rgba_unmultiplied([w as usize; 2], data)
}
impl Worker {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, requests) = channel();
        let (responses, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let revision = Arc::new(AtomicU64::new(0));
        let worker = Self {
            tx,
            rx,
            cancel: cancel.clone(),
            revision: revision.clone(),
        };
        std::thread::spawn(move || {
            let send = |event| {
                let _ = responses.send(event);
                ctx.request_repaint();
            };
            let work = || -> Result<(), String> {
                let mut engine: Option<Gpu> = None;
                let mut make_cards = true;
                'jobs: for job in requests {
                    let grid = match &job {
                        Job::Preview(rev, p, _, _) => {
                            if *rev != revision.load(Relaxed) {
                                continue;
                            }
                            p.grid
                        }
                        Job::Export(p, ..) => p.grid,
                    };
                    if engine.as_ref().is_none_or(|g| g.grid != grid) {
                        // Release the previous grid before allocating the next one.
                        drop(engine.take());
                        send(Reply::Adapter(format!("正在初始化 {grid}³ 模拟")));
                        let created = std::panic::catch_unwind(|| Gpu::new(grid));
                        match created {
                            Ok(Ok(g)) => {
                                send(Reply::Adapter(format!("{} · {grid}³", g.name)));
                                engine = Some(g);
                            }
                            other => {
                                let detail = match other {
                                    Ok(Err(reason)) => reason,
                                    _ => "请检查显存和显卡驱动".into(),
                                };
                                let message =
                                    format!("{grid}³ 初始化失败，请尝试较低精度。{detail}");
                                if matches!(job, Job::Export(..)) {
                                    send(Reply::Done(Err(message)));
                                } else {
                                    send(Reply::GridError(message));
                                }
                                continue;
                            }
                        }
                    }
                    let gpu = engine.as_ref().unwrap();
                    match job {
                        Job::Preview(rev, p, key, reset) => {
                            if reset {
                                gpu.clear_cache();
                            }
                            if rev != revision.load(Relaxed) {
                                continue;
                            }
                            let side = p.preview_size();
                            // Resolve the exact playhead first, even for keys beyond the ring.
                            gpu.prepare(&p, key);
                            let ready = gpu.cached_frames(&p);
                            send(Reply::Cache(rev, ready.min(crate::gpu::cache_slots(grid))));
                            for i in ready..key {
                                if rev != revision.load(Relaxed) {
                                    continue 'jobs;
                                }
                                gpu.frame(&p, i, 0)?;
                            }
                            let bytes = gpu.frame(&p, key, side)?;
                            if rev != revision.load(Relaxed) {
                                send(Reply::Draft(image(side, &bytes)));
                                continue;
                            }
                            send(Reply::Frame(
                                rev,
                                key,
                                image(side, &bytes),
                                output::border(&bytes, side),
                            ));
                            if make_cards && revision.load(Relaxed) == rev {
                                for n in 0..PRESETS.len() {
                                    let mut preset = Project::preset(n);
                                    preset.grid = grid;
                                    for i in 0..=10 {
                                        let data =
                                            gpu.frame(&preset, i, if i == 10 { 128 } else { 0 })?;
                                        if i == 10 {
                                            send(Reply::Card(n, image(128, &data)));
                                        }
                                    }
                                }
                                make_cards = false;
                            }
                            gpu.prepare(&p, 0);
                            for i in 0..p.frames {
                                if revision.load(Relaxed) != rev {
                                    break;
                                }
                                let data = gpu.frame(&p, i, if i == key { 0 } else { side })?;
                                if i != key {
                                    send(Reply::Frame(
                                        rev,
                                        i,
                                        image(side, &data),
                                        output::border(&data, side),
                                    ));
                                }
                            }
                        }
                        Job::Export(p, fmt, path) => {
                            let result = output::render(gpu, &p, &path, fmt, |i, n| {
                                send(Reply::Progress(i, n));
                                !cancel.load(Relaxed)
                            });
                            send(Reply::Done(result));
                        }
                    }
                }
                Ok(())
            };
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)) {
                Ok(Ok(())) => {}
                Ok(Err(e)) => send(Reply::Error(e)),
                Err(_) => send(Reply::Error(
                    "显卡任务中断，请查看运行日志并更新显卡驱动".into(),
                )),
            }
        });
        worker
    }
}
