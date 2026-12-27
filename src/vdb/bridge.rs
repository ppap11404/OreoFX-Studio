// SPDX-License-Identifier: GPL-3.0-only
//! Isolated stdio bridge to Blender's official OpenVDB Python bindings.
//! Paths from the project or the MCP client never select an interpreter
//! or get interpolated into commands. Native file IO sees only ASCII names.

use super::{Frame, Result, bytes};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

const SCRIPT: &str = include_str!("bridge.py");
const MAX_FILE: u64 = 1024 * 1024 * 1024;
const ERROR: &str = "OpenVDB 转换进程异常退出，检查输入文件与 Blender 的 OpenVDB 支持";

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

// A private directory avoids non-ASCII filenames in OpenVDB's narrow Windows
// path API. Never recursively remove or follow paths supplied by an asset.
struct Scratch(PathBuf);
impl Scratch {
    fn create() -> Result<Self> {
        let mut tag = [0u8; 16];
        getrandom::fill(&mut tag).map_err(err)?;
        let name = format!("OreoFX-VDB-{:032x}", u128::from_le_bytes(tag));
        let dir = std::env::temp_dir().join(name);
        fs::create_dir(&dir).map_err(|e| format!("无法创建 VDB 临时目录 {e}"))?;
        Ok(Self(dir))
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        for file in ["source.vdb", "output.vdb"] {
            let _ = fs::remove_file(self.0.join(file));
        }
        let _ = fs::remove_dir(&self.0);
    }
}

fn check_extension(path: &Path) -> Result<()> {
    if !path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("vdb"))
    {
        return Err("请选择 .vdb 文件".into());
    }
    Ok(())
}

fn copy_volume(src: &Path, dst: &Path) -> Result<()> {
    let mut source = File::open(src).map_err(err)?;
    let meta = source.metadata().map_err(err)?;
    if !meta.is_file() || !(8..=MAX_FILE).contains(&meta.len()) {
        return Err("VDB 文件无效或超过 1 GiB".into());
    }
    let mut signature = [0u8; 8];
    source.read_exact(&mut signature).map_err(err)?;
    if &signature != b" BDV\0\0\0\0" {
        return Err("文件没有 OpenVDB 标头".into());
    }
    let mut output = File::create_new(dst).map_err(err)?;
    let result = (|| -> io::Result<()> {
        output.write_all(&signature)?;
        let len = io::copy(&mut source.take(meta.len() - 8), &mut output)?;
        if len != meta.len() - 8 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        output.flush()
    })();
    if let Err(e) = result {
        drop(output);
        let _ = fs::remove_file(dst);
        return Err(err(e));
    }
    Ok(())
}

#[derive(Deserialize)]
pub(super) struct Info {
    pub native: bool,
    pub bounds: Option<[f64; 6]>,
}

pub(super) struct Worker {
    child: Arc<Mutex<Child>>,
    alarm: mpsc::Sender<bool>,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    scratch: Scratch,
    staged: Option<PathBuf>,
}

impl Worker {
    pub(super) fn new() -> Result<Self> {
        Self::start(&super::setup::interpreter()?).map(|(worker, _)| worker)
    }

    pub(super) fn probe(python: &Path) -> Result<String> {
        let (mut worker, version) = Self::start(python)?;
        let scratch = Scratch::create()?;
        let path = scratch.0.join("source.vdb");
        let mut packed = vec![0u8; bytes(4)?];
        let mut history = vec![128u8; packed.len()];
        history[3..].iter_mut().step_by(4).for_each(|a| *a = 0);
        packed[28..32].copy_from_slice(&[91, 146, 17, 226]);
        history[28..32].copy_from_slice(&[30, 210, 105, 161]);
        worker.write(&path, 4, &packed, Some(&history))?;
        let native = worker.inspect(&path)?.native;
        let read = worker.read(&path, 4, [-0.75, -0.75, -0.75, 0.5], false)?;
        if !native || packed != read.packed || history != read.history {
            return Err("OpenVDB 读回内容与原数据不符".into());
        }
        Ok(format!("OpenVDB {version} 六通道读写通过"))
    }

    fn start(python: &Path) -> Result<(Self, String)> {
        let scratch = Scratch::create()?;
        let mut command = Command::new(python);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        let mut child = command
            .current_dir(&scratch.0)
            .args(["-I", "-B", "-X", "utf8", "-c", SCRIPT])
            .env("OPENBLAS_NUM_THREADS", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("无法启动 OpenVDB {e}"))?;
        let input = child.stdin.take().unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let child = Arc::new(Mutex::new(child));
        // Bound each native command, not the time between exported frames.
        // A stuck or malformed native file cannot hang a render indefinitely.
        let (tx, rx) = mpsc::channel::<bool>();
        let handle = Arc::downgrade(&child);
        let mut worker = Self {
            child,
            alarm: tx,
            input,
            output,
            scratch,
            staged: None,
        };
        thread::Builder::new()
            .name("OpenVDB timeout".into())
            .spawn(move || {
                while let Ok(armed) = rx.recv() {
                    if armed
                        && matches!(
                            rx.recv_timeout(Duration::from_secs(240)),
                            Err(mpsc::RecvTimeoutError::Timeout)
                        )
                    {
                        if let Some(proc) = handle.upgrade()
                            && let Ok(mut p) = proc.lock()
                        {
                            let _ = p.kill();
                        }
                        break;
                    }
                }
            })
            .map_err(err)?;
        let status = worker.send(json!({"op":"init"}), &[], &mut [])?;
        let version = status["version"].as_str().unwrap_or_default().to_owned();
        Ok((worker, version))
    }

    fn send(&mut self, cmd: Value, buffers: &[&[u8]], replies: &mut [&mut [u8]]) -> Result<Value> {
        self.alarm.send(true).map_err(|_| ERROR.to_owned())?;
        let result = (|| {
            writeln!(self.input, "{cmd}").map_err(err)?;
            for block in buffers {
                self.input.write_all(block).map_err(err)?;
            }
            self.input.flush().map_err(err)?;
            let mut line = String::new();
            (&mut self.output)
                .take(16 * 1024)
                .read_line(&mut line)
                .map_err(err)?;
            if !line.ends_with('\n') {
                return Err(ERROR.into());
            }
            let msg: Value = serde_json::from_str(&line).map_err(|_| ERROR.to_owned())?;
            if let Some(detail) = msg["error"].as_str() {
                return Err(format!("OpenVDB 转换失败  {detail}"));
            }
            for reply in replies {
                self.output
                    .read_exact(reply)
                    .map_err(|_| ERROR.to_owned())?;
            }
            Ok(msg)
        })();
        let _ = self.alarm.send(false);
        result
    }

    fn stage(&mut self, path: &Path) -> Result<()> {
        if self.staged.as_deref() == Some(path) {
            return Ok(());
        }
        check_extension(path)?;
        let dest = self.scratch.0.join("source.vdb");
        if self.staged.take().is_some() {
            fs::remove_file(&dest).map_err(err)?;
        }
        copy_volume(path, &dest)?;
        self.staged = Some(path.to_owned());
        Ok(())
    }

    pub(super) fn inspect(&mut self, path: &Path) -> Result<Info> {
        self.stage(path)?;
        serde_json::from_value(self.send(json!({"op":"inspect"}), &[], &mut [])?).map_err(err)
    }
    pub(super) fn read(
        &mut self,
        path: &Path,
        grid: u32,
        domain: [f64; 4],
        y_up: bool,
    ) -> Result<Frame> {
        self.stage(path)?;
        let len = bytes(grid)?;
        let mut packed = vec![0u8; len];
        let mut history = vec![0u8; len];
        let cmd = json!({"op":"read","grid":grid,"domain":domain,"y_up":y_up});
        self.send(cmd, &[], &mut [&mut packed, &mut history])?;
        Ok(Frame { packed, history })
    }

    pub(super) fn write(
        &mut self,
        path: &Path,
        grid: u32,
        packed: &[u8],
        history: Option<&[u8]>,
    ) -> Result<()> {
        check_extension(path)?;
        if path.symlink_metadata().is_ok() {
            return Err("VDB 文件已存在，请更换名称".into());
        }
        let output = self.scratch.0.join("output.vdb");
        let cmd = json!({"op":"write","grid":grid,"history":history.is_some()});
        self.send(cmd, &[packed, history.unwrap_or_default()], &mut [])?;
        let result = copy_volume(&output, path);
        let _ = fs::remove_file(output);
        result
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        if let Ok(mut child) = self.child.lock() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}
