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
    playhead: usize,
    repeat: bool,
    bg: usize,
    ground: bool,
    tab: usize,
    format: usize,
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

impl Session {
    pub fn capture(e: &Editor) -> Self {
        Self {
            project: e.p.clone(),
            saved: e.saved.clone(),
            file: e.file.clone(),
            playhead: e.playhead,
            repeat: e.repeat,
            bg: e.bg,
            ground: e.ground,
            tab: e.tab,
            format: e.format,
            curve_open: e.curve.open,
            channel: e.curve.channel,
            wide: e.curve.wide,
            focus: e.curve.focus,
        }
    }
    pub fn write(&self, path: &Path) -> io::Result<()> {
        fs::create_dir_all(path.parent().unwrap())?;
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        let bytes = serde_json::to_vec(self)?;
        fs::write(&tmp, bytes)?;
        fs::rename(tmp, path)
    }
    pub fn read(path: &Path) -> io::Result<Self> {
        let mut state: Self = serde_json::from_slice(&fs::read(path)?)?;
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
        e.seek(self.playhead);
        e.repeat = self.repeat;
        e.bg = self.bg.min(BG.len() - 1);
        e.ground = self.ground;
        e.tab = self.tab.min(5);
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
        shot: Option<PathBuf>,
        explicit: Option<(PathBuf, Project)>,
    ) -> Self {
        let location = shot.is_none().then(location);
        Self::start(ctx, shot, explicit, location)
    }

    pub(super) fn start(
        ctx: &Context,
        shot: Option<PathBuf>,
        explicit: Option<(PathBuf, Project)>,
        location: Option<PathBuf>,
    ) -> Self {
        let mut message = None;
        let session = if let (None, Some(path)) = (&explicit, &location) {
            match Session::read(path) {
                Ok(state) => Some(state),
                Err(e) if e.kind() == io::ErrorKind::NotFound => None,
                Err(e) => {
                    message = Some(format!("未能恢复上次工作，已打开默认预设  {e}"));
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
        if file.is_some() {
            app.file = file;
        }
        if let Some(m) = message {
            app.status = m;
        }
        app
    }
}
