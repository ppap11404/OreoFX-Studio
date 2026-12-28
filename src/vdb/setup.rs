// SPDX-License-Identifier: GPL-3.0-only
//! Local Blender discovery for both Alembic and OpenVDB. An executable
//! preference is never part of an imported project, clip or MCP request.
use super::{Result, bridge};
use eframe::egui::{self, Color32, RichText};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Choice {
    blender: PathBuf,
}

fn location() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME"))
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|p| PathBuf::from(p).join(".config")))?;
    base.is_absolute()
        .then(|| base.join("OreoFX-Studio").join("blender.json"))
}
fn blender_file(p: &Path) -> bool {
    p.is_absolute()
        && p.file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("blender.exe"))
}
fn read_choice(path: &Path) -> Option<PathBuf> {
    if fs::metadata(path).ok()?.len() > 32_768 {
        return None;
    }
    let choice: Choice = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    blender_file(&choice.blender).then_some(choice.blender)
}
fn write_choice(path: &Path, blender: Option<PathBuf>) -> Result<()> {
    let error = |e: std::io::Error| format!("无法保存 Blender 设置  {e}");
    let Some(blender) = blender else {
        return match fs::remove_file(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other.map_err(error),
        };
    };
    if !blender_file(&blender) || !blender.is_file() {
        return Err("请选择 blender.exe".into());
    }
    let bytes = serde_json::to_vec(&Choice { blender }).map_err(|e| e.to_string())?;
    fs::create_dir_all(path.parent().ok_or("找不到配置目录")?).map_err(error)?;
    let mut tag = [0u8; 8];
    getrandom::fill(&mut tag).map_err(|e| e.to_string())?;
    let temp = path.with_extension(format!("{:016x}.tmp", u64::from_le_bytes(tag)));
    let mut handle = fs::File::create_new(&temp).map_err(error)?;
    let result = handle.write_all(&bytes);
    drop(handle);
    if let Err(e) = result.and_then(|_| fs::rename(&temp, path)) {
        let _ = fs::remove_file(temp);
        return Err(error(e));
    }
    Ok(())
}

fn local_paths(exe: &Path) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(dir) = exe.parent() {
        paths.push(dir.join("blender/blender.exe"));
    }
    // Both cargo builds and the versioned dist/ packages can use the
    // existing Blender installation next to the checkout.
    // Cargo may add an inner "build/oreofx-studio" ancestor for tests.
    for ancestor in exe.ancestors() {
        if ancestor
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("OreoFX-Studio"))
            && let Some(workspace) = ancestor.parent()
        {
            paths.push(workspace.join("blender5.3/blender.exe"));
        }
    }
    paths
}

fn candidates() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(custom) = std::env::var_os("OREOFX_BLENDER") {
        let p = PathBuf::from(custom);
        if p.is_absolute() {
            paths.push(if p.is_dir() { p.join("blender.exe") } else { p });
        }
    }
    if let Some(path) = location().and_then(|p| read_choice(&p)) {
        paths.push(path);
    }
    if let Ok(exe) = std::env::current_exe() {
        paths.extend(local_paths(&exe));
    }
    let system = std::env::var_os("ProgramFiles")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files"));
    if let Ok(entries) = fs::read_dir(system.join("Blender Foundation")) {
        let mut installed = entries
            .flatten()
            .map(|d| d.path().join("blender.exe"))
            .collect::<Vec<_>>();
        installed.sort();
        paths.extend(installed.into_iter().rev());
    }
    if let Some(env) = std::env::var_os("PATH") {
        paths.extend(
            std::env::split_paths(&env)
                .filter(|d| d.is_absolute())
                .map(|d| d.join("blender.exe")),
        );
    }
    paths
}

pub(crate) fn blender() -> Result<PathBuf> {
    candidates()
        .into_iter()
        .find(|p| p.is_file())
        .ok_or_else(|| {
            "ABC 导入需要 Blender，请在体积工具中选择 blender.exe 或设置 OREOFX_BLENDER".into()
        })
}

fn bundled_python(blender: &Path) -> Option<PathBuf> {
    if !blender.is_file() {
        return None;
    }
    let mut versions = fs::read_dir(blender.parent()?)
        .ok()?
        .flatten()
        .map(|v| v.path())
        .collect::<Vec<_>>();
    versions.sort();
    for path in versions.into_iter().rev() {
        let root = path.join("python");
        let exe = root.join("bin/python.exe");
        if !exe.is_file() {
            continue;
        }
        let Ok(packages) = fs::read_dir(root.join("Lib/site-packages")) else {
            continue;
        };
        let mut vdb = false;
        let mut numpy = false;
        for item in packages.flatten() {
            let n = item.file_name().to_string_lossy().to_lowercase();
            numpy |= n == "numpy";
            vdb |= n.starts_with("openvdb.")
                || n.starts_with("pyopenvdb.")
                || n == "openvdb"
                || n == "pyopenvdb";
        }
        if vdb && numpy {
            return Some(exe);
        }
    }
    None
}

pub(super) fn interpreter() -> Result<PathBuf> {
    if let Some(custom) = std::env::var_os("OREOFX_VDB_PYTHON") {
        let path = PathBuf::from(custom);
        return if path.is_absolute() && path.is_file() {
            Ok(path)
        } else {
            Err("OREOFX_VDB_PYTHON 应指向 Python 可执行文件的完整路径".into())
        };
    }
    candidates()
        .iter()
        .find_map(|p| bundled_python(p))
        .ok_or_else(|| {
            "未找到带 OpenVDB 和 NumPy 的 Blender，请选择安装目录中的 blender.exe".into()
        })
}

// Keep the resolved paths and test result in the UI, avoiding filesystem
// scans on every redraw. Explicit transfers still resolve the current paths.
type Probe = Arc<Mutex<mpsc::Receiver<Result<String>>>>;
#[derive(Clone)]
struct Status {
    blender: Option<PathBuf>,
    python: Result<PathBuf>,
    choice: Option<PathBuf>,
    pending: Option<Probe>,
    result: Option<Result<String>>,
}
impl Status {
    fn discover() -> Self {
        Self {
            blender: blender().ok(),
            python: interpreter(),
            choice: location().and_then(|p| read_choice(&p)),
            pending: None,
            result: None,
        }
    }
    fn choose(&mut self, exe: Option<PathBuf>) {
        let result = (|| {
            let file = location().ok_or("找不到本机用户配置目录")?;
            if let Some(ref exe) = exe
                && bundled_python(exe).is_none()
            {
                return Err("此安装缺少 OpenVDB 或 NumPy，请选择带有两者的 Blender".into());
            }
            write_choice(&file, exe)?;
            *self = Self::discover();
            Ok(if self.choice.is_some() {
                "已保存本机 Blender 设置"
            } else {
                "已恢复自动查找"
            }
            .into())
        })();
        self.result = Some(result);
    }
    fn start(&mut self, ctx: egui::Context) {
        let Ok(path) = self.python.clone() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        self.result = None;
        match std::thread::Builder::new()
            .name("OpenVDB probe".into())
            .spawn(move || {
                let _ = tx.send(bridge::Worker::probe(&path));
                ctx.request_repaint();
            }) {
            Ok(_) => self.pending = Some(Arc::new(Mutex::new(rx))),
            Err(e) => self.result = Some(Err(e.to_string())),
        }
    }
    fn poll(&mut self) {
        let Some(active) = &self.pending else { return };
        let result = active.lock().ok().map(|rx| rx.try_recv());
        self.result = Some(match result {
            Some(Err(mpsc::TryRecvError::Empty)) => return,
            Some(Ok(result)) => result,
            _ => Err("OpenVDB 检测线程中断".into()),
        });
        self.pending = None;
    }
}

pub(crate) fn settings(ui: &mut egui::Ui) {
    let key = egui::Id::new("oreofx.blender.setup");
    let mut state = ui
        .data(|d| d.get_temp::<Status>(key))
        .unwrap_or_else(Status::discover);
    state.poll();
    let line = |ui: &mut egui::Ui, name: &str, path: &Path| {
        let s = format!("{name}   {}", path.display());
        ui.add(egui::Label::new(RichText::new(&s).small()).truncate())
            .on_hover_text(&s);
    };
    if let Some(path) = &state.blender {
        line(ui, "Blender", path);
    }
    match &state.python {
        Ok(path) => line(ui, "OpenVDB", path),
        Err(e) => {
            ui.colored_label(Color32::from_rgb(255, 162, 88), e);
        }
    }
    if let Some(saved) = &state.choice
        && state.blender.as_ref() != Some(saved)
    {
        line(ui, "已保存的路径未启用", saved);
    }
    if std::env::var_os("OREOFX_VDB_PYTHON").is_some()
        || std::env::var_os("OREOFX_BLENDER").is_some()
    {
        ui.small("当前环境变量优先于本机设置");
    }
    ui.add_enabled_ui(state.pending.is_none(), |ui| {
        ui.horizontal_wrapped(|ui| {
            if ui
                .button("选择 Blender…")
                .on_hover_text("保存到本机，供 ABC 和 VDB 转换使用")
                .clicked()
            {
                let mut dialog = rfd::FileDialog::new()
                    .set_title("选择 Blender 安装目录中的 blender.exe")
                    .add_filter("Blender", &["exe"]);
                if let Some(dir) = state.blender.as_deref().and_then(Path::parent) {
                    dialog = dialog.set_directory(dir);
                }
                if let Some(path) = dialog.pick_file() {
                    state.choose(Some(path));
                }
            }
            if ui
                .add_enabled(state.python.is_ok(), egui::Button::new("检测读写"))
                .on_hover_text("在独立临时目录写入并回读一份微型六通道 VDB")
                .clicked()
            {
                state.start(ui.ctx().clone());
            }
            if state.choice.is_some() {
                if ui.button("恢复自动").clicked() {
                    state.choose(None);
                }
            } else if ui.button("重新查找").clicked() {
                state = Status::discover();
            }
        });
    });
    if state.pending.is_some() {
        ui.small("正在验证六通道 OpenVDB 读写…");
        ui.ctx().request_repaint_after(Duration::from_millis(100));
    }
    if let Some(result) = &state.result {
        let (msg, color) = match result {
            Ok(v) => (v, Color32::from_rgb(107, 213, 181)),
            Err(e) => (e, Color32::from_rgb(255, 162, 88)),
        };
        ui.colored_label(color, msg);
    }
    ui.data_mut(|d| d.insert_temp(key, state));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dist_and_private_blender_override() -> Result<()> {
        let root = std::env::temp_dir().join(format!(
            "oreofx-setup-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let app = root.join("OreoFX-Studio/dist/OreoFX-Studio-v2.0-win64/Studio.exe");
        let paths = local_paths(&app);
        assert_eq!(paths[0], app.parent().unwrap().join("blender/blender.exe"));
        assert_eq!(paths[1], root.join("blender5.3/blender.exe"));
        let test = root.join("OreoFX-Studio/target/release/build/oreofx-studio/out/test.exe");
        assert!(local_paths(&test).contains(&paths[1]));
        fs::create_dir(&root).unwrap();
        let exe = root.join("blender.exe");
        let pref = root.join("blender.json");
        fs::write(&exe, []).unwrap();
        assert!(write_choice(&pref, Some(PathBuf::from("blender.exe"))).is_err());
        write_choice(&pref, Some(exe.clone()))?;
        assert_eq!(read_choice(&pref), Some(exe.clone()));
        write_choice(&pref, None)?;
        assert!(!pref.exists());
        fs::remove_file(exe).unwrap();
        fs::remove_dir(root).unwrap();
        Ok(())
    }

    #[test]
    #[ignore = "requires Blender Python with OpenVDB and numpy"]
    fn native_probe() -> Result<()> {
        let path = interpreter()?;
        let status = bridge::Worker::probe(&path)?;
        eprintln!("{}   {status}", path.display());
        assert!(status.contains("六通道读写通过"));
        Ok(())
    }

    #[test]
    #[ignore = "requires Blender"]
    fn alembic_uses_shared_blender() -> Result<()> {
        crate::scene_test::motion_fixtures()?;
        let collider = crate::mesh::Mesh::load(Path::new("test-output/deform.abc"), 30)?;
        let frames = &collider.mesh.clips[0].frames;
        assert!(frames.len() >= 12 && frames[0] != frames[6]);
        Ok(())
    }
}
