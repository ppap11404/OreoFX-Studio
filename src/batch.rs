// SPDX-License-Identifier: GPL-3.0-only
//! Render batches and deterministic contact sheets. The UI and MCP share
//! these functions, each using the device already owned by its host.
use crate::{
    gpu::Gpu,
    layers::Content,
    output::{self, Format},
    project::Project,
};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
        mpsc::{self, Receiver, Sender},
    },
};

const COUNT: usize = 9;
const MODULUS: u32 = 1_000_000;
const CANCELLED: &str = "已取消";
type Result<T> = std::result::Result<T, String>;

/// A locked base leaves the first unlocked procedural layer as the anchor.
pub fn anchor(p: &Project) -> Option<u32> {
    if !p.stack.base.locked {
        return Some(p.seed);
    }
    p.stack.layers.iter().find_map(|layer| {
        (!layer.strip.locked
            && matches!(
                layer.content,
                Content::Particles(_) | Content::Effect(_) | Content::Liquid(_)
            ))
        .then_some(layer.strip.seed)
    })
}

/// Keep the first tile as a reference. For the others use a permutation of
/// 0..10^6 that fixes zero: f(a)-f(b) has the factor 1+10(a+b), coprime
/// to 10^6. The first 999,999 alternatives are distinct across rounds.
pub fn seeds(seed: u32, round: u32) -> [u32; COUNT] {
    let m = u64::from(MODULUS);
    std::array::from_fn(|i| {
        if i == 0 {
            return seed % MODULUS;
        }
        let n = (u64::from(round) * 8 + i as u64 - 1) % (m - 1) + 1;
        let shift = (n * (1 + 10 * n) % m) * 48_271;
        ((u64::from(seed) + shift) % m) as u32
    })
}

/// The same shift preserves relative layer seeds and leaves all locks intact.
pub fn seeded(p: &Project, seed: u32) -> Project {
    let mut q = p.clone();
    let Some(base) = anchor(p) else { return q };
    let delta = seed % MODULUS + MODULUS - base;
    let shift = |value: &mut u32| *value = (*value + delta) % MODULUS;
    if !q.stack.base.locked {
        shift(&mut q.seed);
    }
    for layer in &mut q.stack.layers {
        if layer.strip.locked {
            continue;
        }
        match &mut layer.content {
            Content::Effect(effect) => shift(&mut effect.seed),
            Content::Particles(_) | Content::Liquid(_) => {}
            Content::Jet(_) | Content::Vdb(_) => continue,
        }
        shift(&mut layer.strip.seed);
    }
    q
}

/// Straight RGBA8 tiles in reading order. Pass a device at p.preview_grid().
pub fn variants(
    gpu: &Gpu,
    p: &Project,
    frame: usize,
    side: u32,
    round: u32,
    mut progress: impl FnMut(usize, usize) -> bool,
) -> Result<Vec<(u32, Vec<u8>)>> {
    let mut out = Vec::with_capacity(COUNT);
    stream(gpu, p, frame, side, round, |i, n, tile| {
        if let Some(tile) = tile {
            out.push(tile);
        }
        progress(i, n)
    })?;
    Ok(out)
}

fn stream(
    gpu: &Gpu,
    p: &Project,
    frame: usize,
    side: u32,
    round: u32,
    mut update: impl FnMut(usize, usize, Option<(u32, Vec<u8>)>) -> bool,
) -> Result<()> {
    if !p.valid() || frame >= p.frames || !(64..=1024).contains(&side) || side % 8 != 0 {
        return Err("请检查工程和帧号，变体分辨率须为 64 至 1024 间的 8 的倍数".into());
    }
    if gpu.grid != p.preview_grid() {
        return Err("变体需要使用当前预览精度".into());
    }
    let base = anchor(p).ok_or("请先解锁主效果或一个可更换种子的图层")?;
    let total = COUNT * (frame + 1);
    for (i, seed) in seeds(base, round).into_iter().enumerate() {
        let mut sample = seeded(p, seed);
        sample.grid = p.preview_grid();
        gpu.prepare(&sample, frame);
        let start = i * (frame + 1);
        for t in gpu.cached_frames(&sample).min(frame)..=frame {
            if !update(start + t, total, None) {
                return Err(CANCELLED.into());
            }
            let rgba = gpu.frame_checked(&sample, t, if t == frame { side } else { 0 }, || {
                update(start + t, total, None)
            })?;
            if t == frame && !update(start + t + 1, total, Some((seed, rgba))) {
                return Err(CANCELLED.into());
            }
        }
    }
    Ok(())
}

// One new directory per task also protects single-file exports. create_dir
// reserves the destination atomically when two clients use the same label.
fn reserve(root: &Path, label: &str) -> Result<PathBuf> {
    let stem: String = label
        .trim()
        .chars()
        .take(64)
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let stem = if stem.is_empty() {
        "FX".into()
    } else {
        format!("FX_{stem}")
    };
    for n in 1..=100_000 {
        let dir = if n == 1 {
            root.join(&stem)
        } else {
            root.join(format!("{stem}_{n:02}"))
        };
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("无法创建 {}  {e}", dir.display())),
        }
    }
    Err("同名任务过多，请换一个输出名称".into())
}

/// Returns the actual output file or directory plus the usual border warning.
pub fn render(
    gpu: &Gpu,
    p: &Project,
    folder: &Path,
    label: &str,
    format: Format,
    progress: impl FnMut(usize, usize) -> bool,
) -> Result<(PathBuf, bool)> {
    render_with(
        gpu,
        p,
        folder,
        label,
        format,
        progress,
        &mut |q, i, w, active| gpu.frame_checked(q, i, w, active),
    )
}

pub(crate) fn render_with(
    gpu: &Gpu,
    p: &Project,
    folder: &Path,
    label: &str,
    format: Format,
    progress: impl FnMut(usize, usize) -> bool,
    frame: &mut output::FrameReader<'_>,
) -> Result<(PathBuf, bool)> {
    if !p.valid() || !p.visible() {
        return Err("请检查工程参数，并开启至少一个可见图层".into());
    }
    if gpu.grid != p.grid {
        return Err("排队导出需要使用工程的正式精度".into());
    }
    let root = reserve(folder, label)?;
    let dest = root.join(if p.scene.faces > 1 {
        "directions".to_owned()
    } else {
        match format {
            Format::Sequence => "sequence".to_owned(),
            Format::Still(i) => format!("frame_{i:04}.png"),
            Format::Animation => "animation.png".to_owned(),
        }
    });
    match output::render_with(gpu, p, &dest, format, progress, frame) {
        Ok(clipped) => Ok((dest, clipped)),
        Err(e) => {
            // output::render cleans up its own partial files. Remove the
            // reserved directory only if it remains entirely empty.
            let _ = fs::remove_dir(root);
            Err(e)
        }
    }
}

#[derive(Clone)]
pub(crate) enum Source {
    Snapshot(Arc<Project>, u32, Option<u32>),
    Component(Arc<Project>, u32, &'static str),
    File(PathBuf),
}
impl Source {
    pub fn snapshot(p: &Project, only: Option<u32>) -> Self {
        Self::Snapshot(Arc::new(p.clone()), anchor(p).unwrap_or(p.seed), only)
    }
    fn load(&self) -> Result<Project> {
        match self {
            Self::Snapshot(p, seed, only) => {
                let q = seeded(p, *seed);
                if let Some(id) = only {
                    q.solo_export(*id)
                } else {
                    Ok(q)
                }
            }
            Self::Component(p, id, label) => {
                let mut q = p.solo_export(*id)?;
                crate::control::isolate_component(&mut q, *id, label)?;
                Ok(q)
            }
            Self::File(path) => {
                let info = fs::metadata(path).map_err(|e| format!("{}  {e}", path.display()))?;
                if !info.is_file() || info.len() > 1024 * 1024 * 1024 {
                    return Err("请选择不超过 1 GiB 的工程文件".into());
                }
                crate::editor::load_project(path)
            }
        }
    }
}

pub(crate) enum Work {
    Sheet {
        frame: usize,
        side: u32,
        round: u32,
    },
    Render {
        folder: PathBuf,
        label: String,
        format: Format,
    },
}

pub(crate) enum Event {
    Tile(u32, Vec<u8>),
    Ready,
    Rendered(PathBuf, bool, String),
    Error(String),
}

#[derive(Default)]
struct Progress {
    cancelled: AtomicBool,
    done: AtomicUsize,
    total: AtomicUsize,
}

pub(crate) struct Active {
    pub events: Receiver<Event>,
    progress: Arc<Progress>,
}
impl Active {
    pub fn progress(&self) -> (usize, usize) {
        (
            self.progress.done.load(Relaxed),
            self.progress.total.load(Relaxed),
        )
    }
    pub fn cancel(&self) {
        self.progress.cancelled.store(true, Relaxed);
    }
    pub fn cancelled(&self) -> bool {
        self.progress.cancelled.load(Relaxed)
    }
}
impl Drop for Active {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub(crate) struct Task {
    source: Source,
    work: Work,
    progress: Arc<Progress>,
    tx: Sender<Event>,
}
impl Task {
    pub fn new(source: Source, work: Work) -> (Self, Active) {
        let (tx, events) = mpsc::channel();
        let progress = Arc::new(Progress::default());
        (
            Self {
                source,
                work,
                progress: progress.clone(),
                tx,
            },
            Active { events, progress },
        )
    }
    pub fn load(&self) -> Result<(Project, u32)> {
        if self.progress.cancelled.load(Relaxed) {
            return Err(CANCELLED.into());
        }
        let p = std::panic::catch_unwind(|| self.source.load())
            .map_err(|_| "无法载入此任务的工程文件".to_owned())??;
        if self.progress.cancelled.load(Relaxed) {
            return Err(CANCELLED.into());
        }
        if !p.valid() || !p.visible() {
            return Err("请检查工程参数和可见图层".into());
        }
        let grid = match self.work {
            Work::Sheet { .. } => p.preview_grid(),
            Work::Render { .. } => p.grid,
        };
        Ok((p, grid))
    }
    pub fn fail(&self, message: String) {
        let _ = self.tx.send(Event::Error(message));
    }
    pub fn run(&self, gpu: &Gpu, p: &Project) -> Result<()> {
        let report = |done, total| {
            self.progress.total.store(total, Relaxed);
            self.progress.done.store(done, Relaxed);
            !self.progress.cancelled.load(Relaxed)
        };
        let result = match &self.work {
            Work::Sheet { frame, side, round } => {
                stream(gpu, p, *frame, *side, *round, |i, n, tile| {
                    if let Some((seed, pixels)) = tile
                        && self.tx.send(Event::Tile(seed, pixels)).is_err()
                    {
                        return false;
                    }
                    report(i, n)
                })?;
                Event::Ready
            }
            Work::Render {
                folder,
                label,
                format,
            } => {
                let fmt = match *format {
                    Format::Still(i) => Format::Still(i.clamp(p.first, p.last)),
                    other => other,
                };
                let first = if let Format::Still(i) = fmt {
                    i
                } else {
                    p.first
                };
                let mut steps = 0;
                let audit = output::audit::Observe::begin();
                let (path, clip) = render(gpu, p, folder, label, fmt, |i, total| {
                    // The exporter calls progress(0, total) for each warm-up
                    // frame. Make long frame ranges show that work, too.
                    let loaded = steps.min(first) + i;
                    steps += 1;
                    report(loaded, first + total)
                })?;
                Event::Rendered(path, clip, audit.report().message())
            }
        };
        let _ = self.tx.send(result);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_stable_seeds_even_when_wrapping() {
        let seed = 999_999;
        let mut seen = std::collections::HashSet::from([seed]);
        for round in 0..128 {
            let batch = seeds(seed, round);
            assert_eq!(batch[0], seed);
            assert_eq!(batch, seeds(seed, round));
            for &v in &batch[1..] {
                assert!(v < MODULUS && seen.insert(v));
            }
        }
        assert_eq!(seeds(0, u32::MAX)[0], 0);
    }

    #[test]
    fn snapshots_apply_reversible_offsets_and_respect_locks() {
        let mut p = Project::preset(0);
        p.add_layer("particles", 0).unwrap();
        p.add_layer("electric", 0).unwrap();
        p.stack.layers[0].strip.locked = true;
        let snap = Source::snapshot(&p, None);
        let q = seeded(&p, 42);
        assert_eq!(q.seed, 42);
        assert_eq!(q.stack.layers[0], p.stack.layers[0]);
        assert_ne!(q.stack.layers[1], p.stack.layers[1]);
        assert_eq!(seeded(&q, p.seed), p);
        let original = p.clone();
        p.stack.base.locked = true;
        let q = seeded(&p, 99);
        assert_eq!(q.seed, p.seed);
        assert_eq!(anchor(&q), Some(99));
        assert_eq!(snap.load().unwrap(), original);
        p.stack.layers[1].strip.locked = true;
        assert_eq!(anchor(&p), None);
        assert_eq!(seeded(&p, 33), p);
    }

    #[test]
    fn cancelled_task_skips_io_and_preview_uses_draft() {
        let mut p = Project::preset(0);
        p.grid = 256;
        p.stack.draft = 128;
        let (sheet, active) = Task::new(
            Source::snapshot(&p, None),
            Work::Sheet {
                frame: 0,
                side: 128,
                round: 0,
            },
        );
        assert_eq!(sheet.load().unwrap().1, 128);
        active.cancel();
        assert!(sheet.load().is_err());
        let (export, active) = Task::new(
            Source::snapshot(&p, None),
            Work::Render {
                folder: PathBuf::new(),
                label: String::new(),
                format: Format::Animation,
            },
        );
        assert_eq!(export.load().unwrap().1, 256);
        drop(active);
        assert!(export.load().is_err());
    }

    #[test]
    fn destination_is_new_and_stays_under_its_folder() {
        let root = std::env::temp_dir().join(format!(
            "oreofx-batch-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&root).unwrap();
        let a = reserve(&root, "../CON/测试").unwrap();
        let b = reserve(&root, "../CON/测试").unwrap();
        assert_ne!(a, b);
        for dir in [a, b] {
            assert_eq!(dir.parent().unwrap(), root);
            fs::remove_dir(dir).unwrap();
        }
        fs::remove_dir(root).unwrap();
    }

    #[test]
    #[ignore = "requires a GPU"]
    fn gpu_tiles_reproduce_and_queue_exports_all_formats() -> Result<()> {
        let gpu = Gpu::new(128)?;
        let mut p = Project::preset(0);
        p.grid = 256;
        p.stack.draft = 128;
        p.size = 256;
        p.first = 2;
        p.last = 6;
        let mut count = 0;
        let tiles = variants(&gpu, &p, 6, 128, 3, |i, n| {
            assert!(i >= count && i <= n);
            count = i;
            true
        })?;
        assert_eq!(tiles.len(), 9);
        assert_eq!(count, 63);
        assert!(tiles[0].1 != tiles[1].1);
        assert!(
            tiles
                .iter()
                .all(|(_, b)| b.len() == 128 * 128 * 4 && b.chunks_exact(4).any(|px| px[3] > 0))
        );
        let mut q = seeded(&p, tiles[3].0);
        q.grid = 128;
        gpu.prepare(&q, 6);
        for i in 0..6 {
            gpu.frame(&q, i, 0)?;
        }
        assert!(gpu.frame(&q, 6, 128)? == tiles[3].1);
        assert!(variants(&gpu, &p, 6, 128, 0, |_, _| false).is_err());

        let root = std::env::temp_dir().join(format!(
            "oreofx-queue-gpu-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        fs::create_dir(&root).unwrap();
        assert!(render(&gpu, &p, &root, "draft", Format::Still(3), |_, _| true).is_err());
        assert!(render(&gpu, &q, &root, "cancel", Format::Sequence, |i, _| i < 2).is_err());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        let (apng, _) = render(&gpu, &q, &root, "成品", Format::Animation, |_, _| true)?;
        assert!(fs::read(&apng).unwrap().windows(4).any(|b| b == b"acTL"));
        let (seq, _) = render(&gpu, &q, &root, "成品", Format::Sequence, |_, _| true)?;
        assert_eq!(fs::read_dir(&seq).unwrap().count(), 5);
        q.scene.faces = 8;
        let (views, _) = render(&gpu, &q, &root, "成品", Format::Still(6), |_, _| true)?;
        assert!(views.join("directions.json").is_file() && views.join("D07.png").is_file());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 3);
        for dir in [&seq, &views] {
            for file in fs::read_dir(dir).unwrap() {
                fs::remove_file(file.unwrap().path()).unwrap();
            }
            fs::remove_dir(dir).unwrap();
        }
        fs::remove_file(&apng).unwrap();
        for path in [apng, seq, views] {
            fs::remove_dir(path.parent().unwrap()).unwrap();
        }
        fs::remove_dir(root).unwrap();
        Ok(())
    }
}
