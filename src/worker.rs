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
pub const SIDE: u32 = 512;
pub enum Job {
    Preview(u64, Project, usize),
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
                let gpu = Gpu::new()?;
                send(Reply::Adapter(gpu.name.clone()));
                let mut make_cards = true;
                for job in requests {
                    match job {
                        Job::Preview(rev, p, key) => {
                            if rev != revision.load(Relaxed) {
                                continue;
                            }
                            send(Reply::Cache(rev, gpu.cached_frames(&p)));
                            // A short pass gives immediate feedback at the playhead before filling the timeline.
                            for i in 0..=key {
                                let bytes = gpu.frame(&p, i, if i == key { SIDE } else { 0 })?;
                                if i == key {
                                    if rev == revision.load(Relaxed) {
                                        send(Reply::Frame(
                                            rev,
                                            i,
                                            image(SIDE, &bytes),
                                            output::border(&bytes, SIDE),
                                        ));
                                    } else {
                                        send(Reply::Draft(image(SIDE, &bytes)));
                                    }
                                }
                            }
                            if make_cards && revision.load(Relaxed) == rev {
                                for n in 0..PRESETS.len() {
                                    let preset = Project::preset(n);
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
                            for i in 0..FRAMES {
                                if revision.load(Relaxed) != rev {
                                    break;
                                }
                                let data = gpu.frame(&p, i, if i == key { 0 } else { SIDE })?;
                                if i != key {
                                    send(Reply::Frame(
                                        rev,
                                        i,
                                        image(SIDE, &data),
                                        output::border(&data, SIDE),
                                    ));
                                }
                            }
                        }
                        Job::Export(p, fmt, path) => {
                            let result = output::render(&gpu, &p, &path, fmt, |i, n| {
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
