// SPDX-License-Identifier: GPL-3.0-only

//! A local working copy, kept separate from explicit project saves.
use super::*;
use serde::{Deserialize, Serialize};
use std::{fs, io, path::Path};

#[derive(Serialize, Deserialize)]
pub(super) struct Session {
    pub project: Project,
    saved: Project,
    file: Option<PathBuf>,
    #[serde(default)]
    last_review: Option<PathBuf>,
    playhead: usize,
    repeat: bool,
    bg: usize,
    ground: bool,
    tab: usize,
    format: usize,
    #[serde(default)]
    layer_id: u32,
    #[serde(default)]
    show_layers: bool,
    #[serde(default)]
    show_tracks: bool,
    curve_open: bool,
    channel: usize,
    wide: bool,
    focus: Option<usize>,
}

pub(super) fn location() -> PathBuf {
    let dir = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    dir.join("OreoFX-Studio").join("session.json")
}

pub(crate) fn write_json(path: &Path, data: &impl Serialize, pretty: bool) -> io::Result<()> {
    write_atomic(path, |out| {
        if pretty {
            serde_json::to_writer_pretty(out, data)?;
        } else {
            serde_json::to_writer(out, data)?;
        }
        Ok(())
    })
}

pub(super) fn write_atomic(
    path: &Path,
    write: impl FnOnce(&mut io::BufWriter<fs::File>) -> io::Result<()>,
) -> io::Result<()> {
    use std::io::Write;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp = path.with_extension(format!("{}.{}.tmp", std::process::id(), stamp));
    let file = fs::File::create_new(&tmp)?;
    let result = (|| {
        let mut out = io::BufWriter::with_capacity(256 * 1024, file);
        write(&mut out)?;
        out.flush()?;
        out.get_ref().sync_all()?;
        drop(out);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}
pub(super) fn backups(path: &Path) -> PathBuf {
    path.with_file_name("Drafts")
}

/// Launching an explicit file bypasses session restore. Preserve an unseen,
/// modified draft as an ordinary project before replacing its only local copy.
fn protect_draft(path: &Path) -> io::Result<Option<PathBuf>> {
    if !path.try_exists()? {
        return Ok(None);
    }
    let raw = fs::File::open(path)?;
    let prior: Session = serde_json::from_reader(io::BufReader::with_capacity(256 * 1024, raw))?;
    if prior.project == prior.saved {
        return Ok(None);
    }
    backup_project(path, &prior.project).map(Some)
}

pub(super) fn backup_project(path: &Path, project: &Project) -> io::Result<PathBuf> {
    let dir = backups(path);
    fs::create_dir_all(&dir)?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let file = dir.join(format!("Draft-{stamp}-{}.json", std::process::id()));
    write_json(&file, project, false)?;
    Ok(file)
}
impl Session {
    pub fn capture(e: &Editor) -> Self {
        Self {
            project: e.p.clone(),
            saved: e.saved.clone(),
            file: e.file.clone(),
            last_review: e.review.last_dir.clone(),
            playhead: e.playhead,
            repeat: e.repeat,
            bg: e.bg,
            ground: e.ground,
            tab: e.tab,
            format: e.format,
            layer_id: e.studio.active,
            show_layers: e.studio.layers,
            show_tracks: e.studio.tracks,
            curve_open: e.curve.open,
            channel: e.curve.channel,
            wide: e.curve.wide,
            focus: e.curve.focus,
        }
    }
    pub fn write(&self, path: &Path) -> io::Result<()> {
        fs::create_dir_all(path.parent().unwrap())?;
        write_json(path, self, false)
    }
    pub fn read(path: &Path) -> io::Result<Self> {
        let mut state: Self = serde_json::from_reader(io::BufReader::new(fs::File::open(path)?))?;
        state.project = state.project.upgrade();
        state.saved = state.saved.upgrade();
        if !state.project.valid() || !state.saved.valid() {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "工程数据无效"));
        }
        // Prefer external file updates only when there is no local draft.
        if let Some(file) = &state.file
            && state.project == state.saved
            && let Ok(p) = load_project(file)
        {
            state.project = p.clone();
            state.saved = p;
        }
        Ok(state)
    }
    pub fn apply(self, e: &mut Editor) {
        e.saved = self.saved;
        e.file = self.file;
        e.review.last_dir = self.last_review;
        e.seek(self.playhead);
        e.repeat = self.repeat;
        e.bg = self.bg.min(BG.len() - 1);
        e.ground = self.ground;
        e.focus_layer(self.layer_id);
        e.studio.layers = self.show_layers || e.studio.active != 0;
        e.studio.tracks = self.show_tracks;
        e.tab = self.tab.min(6);
        e.format = self.format.min(2);
        e.curve.open = self.curve_open;
        e.curve.channel = self.channel.min(crate::animation::NAMES.len() - 1);
        e.curve.wide = self.wide;
        e.curve.focus = self.focus.map(|v| v.min(e.p.frames - 1));
        e.status = if e.p != e.saved {
            "已继续上次的本机草稿 · Ctrl + S 保存工程".into()
        } else if let Some(path) = &e.file {
            format!("已恢复上次工程  {}", path.display())
        } else {
            "已恢复上次工作状态".into()
        };
    }
}

impl Editor {
    pub fn launch(
        ctx: &Context,
        shot: Option<Capture>,
        explicit: Option<(PathBuf, Project)>,
    ) -> Self {
        let location = shot.is_none().then(location);
        Self::start(ctx, shot, explicit, location)
    }

    pub(super) fn start(
        ctx: &Context,
        shot: Option<Capture>,
        explicit: Option<(PathBuf, Project)>,
        location: Option<PathBuf>,
    ) -> Self {
        let mut message = None;
        let mut location = if shot.is_some() { None } else { location };
        if explicit.is_some()
            && let Some(path) = location.as_deref()
        {
            match protect_draft(path) {
                Ok(Some(file)) => {
                    message = Some(format!(
                        "已保留未保存工程  {}  ·  制作 → 打开草稿备份",
                        file.display()
                    ))
                }
                Ok(None) => {}
                Err(e) => {
                    // Keep the original session untouched; do not discard it
                    // if the disk is full or the previous file cannot be read.
                    location = None;
                    message = Some(format!(
                        "未能保留原草稿  {e}  ·  本次请用 Ctrl + S 保存工程"
                    ));
                }
            }
        }
        let session = if let (None, Some(path)) = (&explicit, &location) {
            match Session::read(path) {
                Ok(state) => Some(state),
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                Err(e) => {
                    // A lock or an invalid document must never turn an automatic
                    // fallback into permission to replace the only draft on exit.
                    location = None;
                    message = Some(format!("无法读取原草稿，已暂停本次草稿保存，请用 Ctrl + S 另存工程  {e}"));
                    None
                }
            }
        } else {
            None
        };
        let (file, project) = match explicit {
            Some((file, project)) => (Some(file), project),
            None => (
                None,
                session
                    .as_ref()
                    .map(|s| s.project.clone())
                    .unwrap_or_default(),
            ),
        };
        let mut app = Self::new(ctx, shot, project, session);
        app.session_path = location;
        if file
            .as_ref()
            .is_some_and(|path| super::workbench::drag_kind(path).is_none())
        {
            app.file = file;
        }
        if let Some(m) = message {
            app.status = m;
        }
        app
    }
}
