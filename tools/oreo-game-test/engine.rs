// SPDX-License-Identifier: GPL-3.0-only
//! The trust boundary is the Studio installation or its launching environment.
//! Workspace data can only choose an APNG and bounded test options.
use super::*;
use std::{
    env,
    io::Read,
    process::{Command, Stdio},
    time::Instant,
};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    exe: PathBuf,
    ra2_dir: PathBuf,
    sha256: String,
}

pub(super) struct Game {
    exe: PathBuf,
    data: PathBuf,
    pub(super) hash: String,
    pub(super) source: &'static str,
}

fn path_eq(a: &Path, b: &Path) -> bool {
    a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
}
fn inside(p: &Path, base: &Path) -> bool {
    p.ancestors().any(|a| path_eq(a, base))
}
fn regular(path: &Path) -> Res<fs::Metadata> {
    let m = path.symlink_metadata().map_err(err)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return Err("Reparse points are not allowed in the engine setup".into());
        }
    }
    if m.is_symlink() {
        return Err("Links are not allowed in the engine setup".into());
    }
    Ok(m)
}

fn local(path: &Path) -> Res<PathBuf> {
    use std::path::Component;
    if !path.is_absolute()
        || path
            .to_str()
            .is_none_or(|s| s.contains(['\r', '\n', '\0', '"']) || s.starts_with(['\\', '/']))
        || path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
    {
        return Err("Configure absolute local drive paths without links or UNC shares".into());
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use std::path::Prefix;
        if !matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
        {
            return Err("Only local drive paths can be used".into());
        }
        let root = path.ancestors().last().ok_or("Missing local drive")?;
        let drive: Vec<u16> = root.as_os_str().encode_wide().chain([0]).collect();
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetDriveTypeW(dir: *const u16) -> u32;
        }
        // SAFETY: drive owns the nul-terminated drive root through this call.
        if !matches!(unsafe { GetDriveTypeW(drive.as_ptr()) }, 2 | 3 | 6) {
            return Err("The engine and data must be on local drives".into());
        }
    }
    for part in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        regular(part)?;
    }
    path.canonicalize().map_err(err)
}

fn read_config(workspace: &Path) -> Res<(Config, &'static str)> {
    match (
        env::var_os("OREOFX_OREO_EXE"),
        env::var_os("OREOFX_RA2_DIR"),
    ) {
        (Some(exe), Some(data)) => {
            return Ok((
                Config {
                    exe: exe.into(),
                    ra2_dir: data.into(),
                    sha256: env::var("OREOFX_OREO_SHA256").unwrap_or_default(),
                },
                "environment",
            ));
        }
        (None, None) => {}
        _ => {
            return Err(
                "Set both OREOFX_OREO_EXE and OREOFX_RA2_DIR before starting Studio".into(),
            );
        }
    }
    let host = env::current_exe()
        .map_err(err)?
        .canonicalize()
        .map_err(err)?;
    let path = host.with_file_name("OreoFX-Game.local.json");
    if inside(&path, workspace) || !path.try_exists().map_err(err)? {
        return Err("Configure the offline Solo installation outside the workspace. Set OREOFX_OREO_EXE and OREOFX_RA2_DIR, or see docs/GAME_TEST.md".into());
    }
    let m = regular(&path)?;
    if !m.is_file() || m.len() > 8192 {
        return Err("Invalid OreoFX-Game.local.json".into());
    }
    let text = fs::read_to_string(&path).map_err(err)?;
    let setup: Config = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|_| "Invalid OreoFX-Game.local.json. Expected exe, ra2_dir and sha256.")?;
    if setup.sha256.len() != 64 {
        return Err("Pin the approved Oreo.exe SHA-256 in OreoFX-Game.local.json".into());
    }
    Ok((setup, "installation"))
}

impl Game {
    pub(super) fn open(workspace: &Path) -> Res<Self> {
        if !cfg!(windows) {
            return Err("The Oreo.exe adapter is for Windows".into());
        }
        let (c, source) = read_config(workspace)?;
        if !c
            .exe
            .file_name()
            .is_some_and(|name| name.eq_ignore_ascii_case("Oreo.exe"))
        {
            return Err("Use only the approved Solo Oreo.exe".into());
        }
        let exe = local(&c.exe)?;
        let root = exe.parent().ok_or("Invalid Oreo.exe location")?;
        let data = local(&c.ra2_dir)?;
        if inside(root, workspace)
            || inside(workspace, root)
            || inside(&data, workspace)
            || inside(workspace, &data)
            || inside(root, &data)
            || inside(&data, root)
        {
            return Err("Oreo, data and the workspace must be separate folders".into());
        }
        for name in ["ra2.mix", "ra2md.mix"] {
            if !regular(&data.join(name)).is_ok_and(|m| m.is_file() && m.len() > 0) {
                return Err(format!("Missing local game data: {name}"));
            }
        }
        let hash = exe_hash(&exe)?;
        if !c.sha256.is_empty() && !hash.eq_ignore_ascii_case(&c.sha256) {
            return Err("Oreo.exe is different from the approved executable".into());
        }
        Ok(Self {
            exe,
            data,
            hash,
            source,
        })
    }

    pub(super) fn busy(&self) -> Res<bool> {
        in_use(&self.exe)
    }

    pub(super) fn lock(&self) -> Res<SoloLock> {
        let lock = SoloLock::acquire(&self.exe)?;
        let root = self.output()?;
        if !root.try_exists().map_err(err)? {
            fs::create_dir(&root).map_err(err)?;
        }
        if !regular(&root)?.is_dir() {
            return Err("StudioOutput is not a normal directory".into());
        }
        if self.busy()? {
            return Err("The approved Solo executable is already in use".into());
        }
        Ok(lock)
    }

    fn output(&self) -> Res<PathBuf> {
        Ok(self
            .exe
            .parent()
            .ok_or("Missing engine folder")?
            .join("StudioOutput"))
    }

    pub(super) fn trial(
        &self,
        h: &Host,
        input: &Clip,
        opt: &Options,
        ticks: &[usize],
        end: usize,
        archive: &Path,
    ) -> Res<Trial> {
        if !queue::active(h) {
            return Err("Cancelled".into());
        }
        let root = self.output()?;
        if !regular(&root)?.is_dir() || self.busy()? {
            return Err("Solo is busy or unavailable".into());
        }
        let work = root.join(storage::fresh_id("Play-OreoFX"));
        fs::create_dir(&work).map_err(err)?;
        let session = Trial(work);
        let work = &session.0;
        fixture::stage(work, &self.data, input, opt, ticks, end)?;
        // Pin bytes for the duration of this launch on Windows. Refuse a
        // swapped executable even if the environment was used without a pin.
        let pinned = open_engine(&self.exe)?;
        if hash_open(&pinned)? != self.hash {
            return Err("The approved engine changed during the job".into());
        }
        let mut cmd = Command::new(&self.exe);
        cmd.env_clear();
        for key in [
            "SYSTEMROOT",
            "WINDIR",
            "USERPROFILE",
            "LOCALAPPDATA",
            "APPDATA",
            "PROGRAMDATA",
            "SystemDrive",
            "ProgramFiles",
            "ProgramFiles(x86)",
            "ProgramW6432",
            "NUMBER_OF_PROCESSORS",
            "PROCESSOR_ARCHITECTURE",
        ] {
            if let Some(v) = env::var_os(key) {
                cmd.env(key, v);
            }
        }
        if let Some(root) = env::var_os("SYSTEMROOT") {
            cmd.env("PATH", Path::new(&root).join("System32"));
        }
        cmd.current_dir(work)
            .env("TMP", work)
            .env("TEMP", work)
            .env("RUST_LOG", "info,gameplay=info,ext_module=info")
            .env("OREO_STUDIO_PREVIEW", "1")
            .env("OREO_STUDIO_PROBE", "1")
            .env("VERA20K_SPAWN_HIDDEN_WINDOW", "1")
            .env("VERA20K_SPAWN_LEAVE_AT_FRAME", end.to_string())
            .args(["--mod", "OreoFX", "-WIN", "-SPAWN"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if ticks.is_empty() {
            cmd.env("VERA20K_SPAWN_FRAME_COST", "16");
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW in addition to hidden winit.
        }
        if !queue::active(h) {
            return Err("Cancelled".into());
        }
        let started = Instant::now();
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Starting the private Solo executable: {e}"))?;
        let result = loop {
            let reason = match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) => stop_reason(queue::active(h), started.elapsed()).map(str::to_owned),
                Err(e) => Some(err(e)),
            };
            if let Some(why) = reason {
                // Only the child for this private trial is ever stopped.
                let _ = child.kill();
                let _ = child.wait();
                break Err(why);
            }
            std::thread::sleep(Duration::from_millis(70));
        };
        drop(pinned);
        for (name, out) in [
            ("logs/ra2.log", "engine.log"),
            ("studio-probe.json", "request.json"),
            ("spawn_result.json", "spawn_result.json"),
            ("studio-result.json", "studio-result.json"),
        ] {
            let source = work.join(name);
            if let Ok(meta) = regular(&source)
                && meta.is_file()
                && meta.len() <= 16 << 20
            {
                let raw = bounded(&source, 16 << 20)?;
                let archived = if out == "engine.log" {
                    scrub_log(&String::from_utf8_lossy(&raw)).into_bytes()
                } else {
                    scrub_receipt(raw)
                };
                new_bytes(&archive.join(out), &archived)?;
            }
        }
        if !result?.success() {
            return Err(
                "Oreo Solo failed. Inspect the archived engine.log and spawn_result.json".into(),
            );
        }
        Ok(session)
    }
}

fn open_engine(path: &Path) -> Res<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1); // FILE_SHARE_READ, no writes/deletes during creation.
    }
    options.open(path).map_err(err)
}
fn hash_open(mut f: &fs::File) -> Res<String> {
    use sha2::{Digest, Sha256};
    let meta = f.metadata().map_err(err)?;
    if !meta.is_file() || !(1 << 20..=512 << 20).contains(&meta.len()) {
        return Err("Invalid engine file".into());
    }
    let mut state = Sha256::new();
    let mut bytes = vec![0; 128 << 10];
    loop {
        let n = f.read(&mut bytes).map_err(err)?;
        if n == 0 {
            break;
        }
        state.update(&bytes[..n]);
    }
    Ok(hex(&state.finalize()))
}
fn exe_hash(path: &Path) -> Res<String> {
    hash_open(&open_engine(path)?)
}

pub(super) struct Trial(pub(super) PathBuf);
impl Drop for Trial {
    fn drop(&mut self) {
        // This path was obtained from a successful create_dir, never an
        // argument to the MCP tool. Do not follow a substituted directory.
        let work = &self.0;
        if work
            .file_name()
            .and_then(|v| v.to_str())
            .is_some_and(|s| s.starts_with("Play-OreoFX-"))
            && work
                .parent()
                .and_then(Path::file_name)
                .is_some_and(|s| s == "StudioOutput")
            && regular(work).is_ok_and(|m| m.is_dir())
            && work.canonicalize().is_ok_and(|p| path_eq(&p, work))
        {
            let _ = fs::remove_dir_all(work);
        }
    }
}

#[cfg(not(windows))]
fn in_use(_: &Path) -> Res<bool> {
    Err("Windows required".into())
}

#[cfg(windows)]
fn in_use(exe: &Path) -> Res<bool> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStringExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn K32EnumProcesses(ids: *mut u32, capacity: u32, bytes: *mut u32) -> i32;
        fn OpenProcess(access: u32, inherit: i32, pid: u32) -> *mut c_void;
        fn QueryFullProcessImageNameW(
            process: *mut c_void,
            flags: u32,
            buf: *mut u16,
            len: *mut u32,
        ) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }
    let mut ids = vec![0; 16384];
    let cap = std::mem::size_of_val(&ids[..]) as u32;
    let mut used = 0;
    // SAFETY: fixed capacity buffers remain owned across each system call.
    // Handles are query-only, closed exactly once, and never exposed.
    if unsafe { K32EnumProcesses(ids.as_mut_ptr(), cap, &mut used) } == 0 || used >= cap {
        return Err("Unable to check the Solo process".into());
    }
    let mut path = vec![0u16; 32768];
    let expected = exe.to_string_lossy();
    let expected = expected.trim_start_matches(r"\\?\");
    for pid in ids.into_iter().take((used / 4) as usize) {
        let handle = unsafe { OpenProcess(0x1000, 0, pid) }; // PROCESS_QUERY_LIMITED_INFORMATION
        if handle.is_null() {
            continue;
        }
        let mut n = path.len() as u32;
        let ok = unsafe { QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut n) };
        unsafe { CloseHandle(handle) };
        if ok != 0 && (n as usize) <= path.len() {
            let name = std::ffi::OsString::from_wide(&path[..n as usize]);
            let name = name.to_string_lossy();
            if name
                .trim_start_matches(r"\\?\")
                .eq_ignore_ascii_case(expected)
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

// A named kernel object coordinates different Studio processes, including
// the intervals between captures. It disappears with the last process handle.
pub(super) struct SoloLock {
    #[cfg(windows)]
    handle: *mut std::ffi::c_void,
}
impl SoloLock {
    #[cfg(not(windows))]
    pub(super) fn acquire(_: &Path) -> Res<Self> {
        Err("Windows required".into())
    }
    #[cfg(windows)]
    pub(super) fn acquire(exe: &Path) -> Res<Self> {
        use std::ffi::c_void;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn CreateMutexW(attr: *const c_void, owner: i32, name: *const u16) -> *mut c_void;
            fn GetLastError() -> u32;
        }
        let key = digest(exe.to_string_lossy().to_lowercase().as_bytes());
        let name: Vec<u16> = format!(r"Local\OreoFX-Solo-{key}")
            .encode_utf16()
            .chain([0])
            .collect();
        // SAFETY: a nul-terminated name and default security, no inherited
        // handle. Only existence matters, so no wait or ownership is needed.
        let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
        let code = unsafe { GetLastError() };
        if handle.is_null() {
            return Err(format!("Could not reserve the Solo test session ({code})"));
        }
        let guard = Self { handle };
        if code == 183 {
            return Err("Another Oreo FX Solo session is active".into());
        }
        Ok(guard)
    }
}
#[cfg(windows)]
impl Drop for SoloLock {
    fn drop(&mut self) {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn CloseHandle(handle: *mut std::ffi::c_void) -> i32;
        }
        // SAFETY: SoloLock exclusively owns this non-null handle.
        unsafe { CloseHandle(self.handle) };
    }
}

pub(super) fn stop_reason(active: bool, elapsed: Duration) -> Option<&'static str> {
    if !active {
        Some("Cancelled")
    } else if elapsed >= Duration::from_secs(150) {
        Some("Oreo Solo timed out")
    } else {
        None
    }
}

// Configuration and engine logs are not user assets. A workspace archive may
// be shared later, so omit local paths (including escaped Windows forms).
fn scrub_line(line: &str) -> String {
    let path = line.as_bytes().windows(3).position(|w| {
        w[0].is_ascii_alphabetic() && w[1] == b':' && matches!(w[2], b'/' | b'\\')
            || w[0] == b'\\' && w[1] == b'\\'
    });
    path.map_or_else(
        || line.to_owned(),
        |i| format!("{}<local path omitted>", &line[..i]),
    )
}
pub(super) fn scrub_log(text: &str) -> String {
    text.lines().map(scrub_line).collect::<Vec<_>>().join("\n")
}
fn scrub_value(value: &mut Value) {
    match value {
        Value::String(s) => *s = scrub_log(s),
        Value::Array(array) => array.iter_mut().for_each(scrub_value),
        Value::Object(obj) => obj.values_mut().for_each(scrub_value),
        _ => {}
    }
}
pub(super) fn scrub_receipt(raw: Vec<u8>) -> Vec<u8> {
    if !raw.windows(3).any(|w| {
        w[0].is_ascii_alphabetic() && w[1] == b':' && matches!(w[2], b'/' | b'\\')
            || w[0] == b'\\' && w[1] == b'\\'
    }) {
        return raw;
    }
    if let Ok(mut value) = serde_json::from_slice::<Value>(&raw) {
        scrub_value(&mut value);
        return value.to_string().into_bytes();
    }
    b"{\"error\":\"invalid game receipt\"}".to_vec()
}
