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

const STOPPING: u64 = u64::MAX - 1;
pub enum Render {
    Image(Format),
    Sprite(crate::control::shp::Settings),
    BattleFx,
}
pub enum Job {
    Stop,
    Preview(u64, Project, usize, bool),
    Export(Project, Render, PathBuf),
    Batch(crate::batch::Task),
    Bake(Project, u32, PathBuf),
}
pub enum Reply {
    Draft(u64, usize, ColorImage),
    Cache(u64, usize),
    Adapter(String),
    Card(usize, ColorImage),
    Frame(u64, usize, ColorImage, bool),
    Progress(usize, usize),
    Done(Result<(bool,String), String>),
    Error(String),
    GridError(u64, String),
    PreviewError(u64, String),
}
pub struct Worker {
    thread: Option<std::thread::JoinHandle<()>>,
    pub tx: Sender<Job>,
    pub rx: Receiver<Reply>,
    pub cancel: Arc<AtomicBool>,
    pub revision: Arc<AtomicU64>,
    pub pool: crate::gpu::Shared,
    pub focus: Arc<std::sync::atomic::AtomicUsize>,
}
fn image(w: u32, data: &[u8]) -> ColorImage {
    ColorImage::from_rgba_unmultiplied([w as usize; 2], data)
}
fn guarded<T>(job: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(job))
        .unwrap_or_else(|_| Err("显卡任务中断，可重试或降低模拟精度".into()))
}
impl Drop for Worker {
    fn drop(&mut self) {
        // Wait for this session's allocations to be released before another
        // editor opens. Wake an idle receiver and abort in-flight prerolls.
        self.revision.store(STOPPING, Relaxed);
        self.cancel.store(true, Relaxed);
        let _ = self.tx.send(Job::Stop);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}
impl Worker {
    pub fn new(ctx: egui::Context) -> Self {
        let (tx, requests) = channel();
        let (responses, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let revision = Arc::new(AtomicU64::new(0));
        let pool = crate::gpu::Shared::default();
        let focus = Arc::new(std::sync::atomic::AtomicUsize::new(usize::MAX));
        let mut worker = Self {
            thread: None,
            pool: pool.clone(),
            focus: focus.clone(),
            tx,
            rx,
            cancel: cancel.clone(),
            revision: revision.clone(),
        };
        worker.thread = Some(std::thread::spawn(move || {
            let send = |event| {
                let _ = responses.send(event);
                ctx.request_repaint();
            };
            let work = || -> Result<(), String> {
                let cards: [&[u8]; PRESETS.len()] = [
                    include_bytes!("cards/0.png"),
                    include_bytes!("cards/1.png"),
                    include_bytes!("cards/2.png"),
                    include_bytes!("cards/3.png"),
                    include_bytes!("cards/4.png"),
                    include_bytes!("cards/5.png"),
                    include_bytes!("cards/6.png"),
                ];
                for (i, data) in cards
                    .iter()
                    .copied()
                    .chain(crate::gallery::ITEMS.iter().map(|e| e.card))
                    .enumerate()
                {
                    if let Ok(png) = ::image::load_from_memory(data) {
                        send(Reply::Card(i, image(128, &png.to_rgba8())));
                    }
                }
                let mut resume: Option<(u64, Project, usize, usize)> = None;
                let mut queued_job = None;
                'jobs: loop {
                    let mut resumed = None;
                    let mut job = if let Some(job) = queued_job.take() {
                        job
                    } else if let Ok(job) = requests.try_recv() {
                        job
                    } else if let Some((rev, p, key, i)) = resume.take() {
                        resumed = Some(i);
                        Job::Preview(rev, p, key, false)
                    } else if let Ok(job) = requests.recv() {
                        job
                    } else {
                        break;
                    };
                    if revision.load(Relaxed) == STOPPING {
                        break;
                    }
                    if let Job::Preview(_, p, ..) = &mut job {
                        p.grid = p.preview_grid();
                    }
                    // Queue and contact-sheet work share the preview device. Load one
                    // file here, on the worker, to keep the UI and memory use steady.
                    let mut queued = None;
                    let project = match &job {
                        Job::Stop => break,
                        Job::Preview(rev, p, _, _) => {
                            if *rev != revision.load(Relaxed) {
                                continue;
                            }
                            p
                        }
                        Job::Export(p, ..) | Job::Bake(p, ..) => p,
                        Job::Batch(task) => match task.load() {
                            Ok((mut p, grid)) => {
                                p.grid = grid;
                                queued = Some(p);
                                queued.as_ref().unwrap()
                            }
                            Err(e) => {
                                task.fail(e);
                                continue;
                            }
                        },
                    };
                    let grid = project.grid;
                    let mut engine = pool.acquire();
                    if engine.as_ref().is_none_or(|g| !g.suitable(project)) {
                        // Release the previous grid before allocating the next one.
                        drop(engine.take());
                        send(Reply::Adapter(format!("正在初始化 {grid}³ 模拟")));
                        let created =
                            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                pool.create_for(project)
                            }));
                        match created {
                            Ok(Ok(g)) => {
                                send(Reply::Adapter(format!("{} · {grid}³", g.name)));
                                *engine = Some(g);
                            }
                            other => {
                                let detail = match other {
                                    Ok(Err(reason)) => reason,
                                    _ => "请检查显存和显卡驱动".into(),
                                };
                                let message =
                                    format!("{grid}³ 初始化失败，请尝试较低精度。{detail}");
                                match job {
                                    Job::Batch(task) => task.fail(message),
                                    Job::Export(..) | Job::Bake(..) => {
                                        send(Reply::Done(Err(message)))
                                    }
                                    Job::Preview(rev, ..) => send(Reply::GridError(rev, message)),
                                    Job::Stop => break,
                                }
                                continue;
                            }
                        }
                    }
                    let gpu = engine.as_ref().unwrap();
                    match job {
                        Job::Stop => break,
                        Job::Batch(task) => {
                            let result =
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                                    task.run(gpu, queued.as_ref().unwrap())
                                }));
                            match result {
                                Ok(Ok(())) => {}
                                Ok(Err(e)) => task.fail(e),
                                Err(_) => {
                                    drop(engine.take());
                                    task.fail("批量显卡任务中断，请尝试降低精度".into());
                                }
                            }
                            ctx.request_repaint();
                        }
                        Job::Preview(rev, p, key, reset) => {
                            if reset {
                                gpu.clear_cache();
                            }
                            if rev != revision.load(Relaxed) {
                                continue;
                            }
                            let side = p.preview_size();
                            let present =
                                |engine: &mut Option<Gpu>, i: usize, send_draft: bool| -> bool {
                                    let result = guarded(|| {
                                        let g = engine.as_ref().ok_or("渲染器不可用")?;
                                        if i >= p.frames {
                                            return Err("预览帧不在工程范围内".into());
                                        }
                                        g.prepare(&p, i);
                                        if p.solver() && p.stack.simple() {
                                            for t in g.cached_frames(&p)..i {
                                                if revision.load(Relaxed) != rev {
                                                    return Ok(());
                                                }
                                                g.frame(&p, t, 0)?;
                                            }
                                        }
                                        let result = g.frame_checked(&p, i, side, || {
                                            revision.load(Relaxed) == rev
                                        });
                                        if result.is_err() && revision.load(Relaxed) != rev {
                                            return Ok(());
                                        }
                                        let data = result?;
                                        if revision.load(Relaxed) == rev {
                                            send(Reply::Frame(
                                                rev,
                                                i,
                                                image(side, &data),
                                                output::border(&data, side),
                                            ));
                                        } else if send_draft {
                                            send(Reply::Draft(rev, i, image(side, &data)));
                                        }
                                        Ok(())
                                    });
                                    match result {
                                        Ok(()) => true,
                                        Err(detail) => {
                                            drop(engine.take());
                                            send(Reply::PreviewError(
                                                rev,
                                                format!("F{i} 预览失败  {detail}"),
                                            ));
                                            false
                                        }
                                    }
                                };
                            if resumed.is_none() {
                                gpu.prepare(&p, key);
                                let ready = gpu.cached_frames(&p);
                                send(Reply::Cache(rev, ready.min(gpu.resident_capacity())));
                                if !present(&mut engine, key, true) {
                                    continue;
                                }
                            }
                            // Give foreground exports and live MCP calls a chance
                            // between frames. Resume at the same index afterwards.
                            let mut shown = key;
                            for i in resumed.unwrap_or(0)..p.frames {
                                if revision.load(Relaxed) != rev {
                                    continue 'jobs;
                                }
                                if pool.wanted() {
                                    drop(engine);
                                    while pool.wanted() {
                                        if revision.load(Relaxed) == STOPPING {
                                            break 'jobs;
                                        }
                                        std::thread::yield_now();
                                    }
                                    engine = pool.acquire();
                                    if engine.as_ref().is_none_or(|g| !g.suitable(&p)) {
                                        resume = Some((rev, p, key, i));
                                        continue 'jobs;
                                    }
                                }
                                if let Ok(next) = requests.try_recv() {
                                    if !matches!(next, Job::Preview(..)) {
                                        resume = Some((rev, p, key, i));
                                    }
                                    queued_job = Some(next);
                                    continue 'jobs;
                                }
                                let target = focus.swap(usize::MAX, Relaxed);
                                if target < p.frames
                                    && target > i + 2
                                    && target != key
                                    && target != shown
                                {
                                    if !present(&mut engine, target, true) {
                                        continue 'jobs;
                                    }
                                    shown = target;
                                }
                                if i == key || i == shown {
                                    continue;
                                }
                                if !present(&mut engine, i, false) {
                                    continue 'jobs;
                                }
                            }
                        }
                        Job::Bake(p, id, path) => {
                            let result = guarded(|| {
                                gpu.export_vdb(&p, id, p.first, p.last, &path, |done, total| {
                                    send(Reply::Progress(done, total));
                                    !cancel.load(Relaxed)
                                })
                            });
                            if result.is_err() {
                                drop(engine.take());
                            }
                            send(Reply::Done(result.map(|()| (false,String::new()))));
                        }
                        Job::Export(p, render, path) => {
                            let tick = |i, n| {
                                send(Reply::Progress(i, n));
                                !cancel.load(Relaxed)
                            };
                            let observation=output::audit::Observe::begin();
                            let result = guarded(|| match render {
                                Render::BattleFx => crate::control::battlefx::editor_bake(gpu,&p,&path,&tick),
                                Render::Image(fmt) => output::render(gpu, &p, &path, fmt, tick)
                                    .map(|clip|(clip,observation.report().message())),
                                Render::Sprite(settings) => crate::control::shp::render(
                                    gpu,
                                    &p,
                                    &path,
                                    settings.palette,
                                    settings.half,
                                    settings.diffusion as f32,
                                    tick,
                                ).map(|clip|(clip,observation.report().message())),
                            });
                            if result.is_err() && !cancel.load(Relaxed) {
                                drop(engine.take());
                            }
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
        }));
        worker
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "GPU"]
    fn failed_preview_can_retry_on_same_worker() {
        let worker = Worker::new(egui::Context::default());
        let mut p = Project::preset(6);
        p.grid = 128;
        p.resize(8);
        for (rev, frame) in [(1, 99), (2, 2)] {
            worker.revision.store(rev, Relaxed);
            worker
                .tx
                .send(Job::Preview(rev, p.clone(), frame, false))
                .unwrap();
            loop {
                match worker
                    .rx
                    .recv_timeout(std::time::Duration::from_secs(20))
                    .unwrap()
                {
                    Reply::PreviewError(r, e) => {
                        assert_eq!((rev, r), (1, 1), "{e}");
                        break;
                    }
                    Reply::Frame(r, i, ..) => {
                        assert_eq!((rev, r, i), (2, 2, 2));
                        break;
                    }
                    Reply::GridError(_, e) | Reply::Error(e) => panic!("{e}"),
                    _ => {}
                }
            }
        }
        let pool = worker.pool.clone();
        drop(worker);
        assert_eq!(Arc::strong_count(&pool), 1);
    }
}
