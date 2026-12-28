// SPDX-License-Identifier: GPL-3.0-only
//! Workspace data shared by the AI tools. Only typed library entries may be
//! replaced. User-supplied destinations stay create-only.
use super::*;
use std::io::{self, BufWriter, Write};
use std::path::Component;

pub(super) const LIB: &str = "OreoFX-Library";
pub(super) const MAX_FILE: u64 = 256 * 1024 * 1024;
pub(crate) fn stamp() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
}

pub(crate) fn text(value: &str, max: usize) -> Res<String> {
    let value = value.trim();
    if value.is_empty() || value.chars().count() > max || value.contains('\0') {
        return Err(format!("Expected non-empty text up to {max} characters"));
    }
    Ok(value.to_owned())
}

pub(super) fn key(id: &str) -> Res<&str> {
    if id.is_empty()
        || id.len() > 72
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err("Use a short identifier of letters, digits, - or _".into());
    }
    Ok(id)
}

pub(crate) fn fresh_id(prefix: &str) -> String {
    format!("{prefix}-{:x}-{}", stamp(), std::process::id())
}

// Hash the serialized stream without materializing a second copy of
// a scene's embedded meshes, textures and volume fields.
pub(crate) fn fingerprint<T: serde::Serialize>(data: &T) -> Res<String> {
    use sha2::{Digest, Sha256};
    struct Stream(Sha256);
    impl Write for Stream {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.update(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut stream = Stream(Sha256::new());
    {
        let mut out = BufWriter::new(&mut stream);
        serde_json::to_writer(&mut out, data).map_err(err)?;
        out.flush().map_err(err)?;
    }
    Ok(stream
        .0
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

pub(crate) fn load<T: serde::de::DeserializeOwned>(path: &Path, limit: u64) -> Res<T> {
    let file = fs::File::open(path).map_err(err)?;
    let meta = file.metadata().map_err(err)?;
    if !meta.is_file() || meta.len() > limit {
        return Err(format!("Expected a file up to {limit} bytes"));
    }
    serde_json::from_reader(std::io::BufReader::with_capacity(262144, file)).map_err(err)
}

pub(crate) fn new_json<T: serde::Serialize>(path: &Path, value: &T) -> Res<u64> {
    write_file(path, |file| serde_json::to_writer(file, value).map_err(err))
}

pub(super) fn write_file(
    path: &Path,
    write: impl FnOnce(&mut BufWriter<fs::File>) -> Res<()>,
) -> Res<u64> {
    let file = fs::File::create_new(path).map_err(err)?;
    let result = (|| {
        let mut out = BufWriter::with_capacity(262144, file);
        write(&mut out)?;
        out.flush().map_err(err)?;
        let len = out.get_ref().metadata().map_err(err)?.len();
        if len > MAX_FILE {
            return Err("Output exceeds 256 MiB".to_owned());
        }
        out.get_ref().sync_all().map_err(err)?;
        Ok(len)
    })();
    if result.is_err() {
        let _ = fs::remove_file(path);
    }
    result
}

pub(super) fn relative(h: &Host, path: &Path) -> Res<String> {
    path.strip_prefix(&h.0.root)
        .map_err(err)
        .map(|s| s.to_string_lossy().replace('\\', "/"))
}

pub(super) fn directory(h: &Host, name: &str, create: bool) -> Res<PathBuf> {
    if create && h.0.ro {
        return Err("Read-only session".into());
    }
    if name.is_empty() || name.contains([':', '\0']) {
        return Err("Expected a workspace directory".into());
    }
    let mut base = h.0.root.clone();
    for part in Path::new(name).components() {
        if part == Component::CurDir {
            continue;
        }
        let Component::Normal(name) = part else {
            return Err("Expected a relative workspace directory".into());
        };
        if name.to_string_lossy().ends_with([' ', '.']) {
            return Err("Invalid directory".into());
        }
        base.push(name);
        if create && base.symlink_metadata().is_err() {
            match fs::create_dir(&base) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(err(e)),
            }
        }
        let real = base.canonicalize().map_err(err)?;
        if !real.is_dir() || real != base || !real.starts_with(&h.0.root) {
            return Err("Expected a regular workspace directory without links".into());
        }
    }
    Ok(base)
}

pub(super) fn shelf(h: &Host, kind: &str, create: bool) -> Res<Option<PathBuf>> {
    let name = format!("{LIB}/{kind}");
    if !create && !h.0.root.join(&name).try_exists().map_err(err)? {
        return Ok(None);
    }
    directory(h, &name, create).map(Some)
}

pub(crate) fn child(root: &Path, name: &str) -> Res<PathBuf> {
    if name.contains([':', '\0'])
        || !Path::new(name)
            .components()
            .all(|p| matches!(p, Component::Normal(_)))
    {
        return Err("Invalid entry path".into());
    }
    let path = root.join(name);
    let real = path.canonicalize().map_err(err)?;
    if !real.starts_with(root) || !real.is_file() || real.metadata().map_err(err)?.len() > MAX_FILE
    {
        return Err("Missing, oversized or external asset".into());
    }
    Ok(real)
}

pub(crate) fn listed(dir: &Path, extension: &str) -> Res<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for e in fs::read_dir(dir).map_err(err)?.flatten() {
        if e.file_type().is_ok_and(|t| t.is_file())
            && e.path().extension().is_some_and(|s| s == extension)
        {
            paths.push(e.path());
            if paths.len() > 8192 {
                return Err("Too many library entries in this folder".into());
            }
        }
    }
    paths.sort_unstable();
    Ok(paths)
}

pub(super) fn workspace_list(h: &Host, a: &Value) -> Res<Response> {
    let dir = directory(h, a["directory"].as_str().unwrap_or("."), false)?;
    let count = int(a, "count", 100);
    let start = int(a, "start", 0);
    if !(1..=500).contains(&count) {
        return Err("Use count 1..500".into());
    }
    let query = a["query"].as_str().unwrap_or_default().to_lowercase();
    let mut items = Vec::new();
    for entry in fs::read_dir(&dir).map_err(err)?.flatten() {
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.to_lowercase().contains(&query) {
            continue;
        }
        if kind.is_dir() {
            if name.starts_with(".oreofx-cache-v")
                || entry.path().canonicalize().ok().as_ref() != Some(&entry.path())
            {
                continue;
            }
        } else if kind.is_file() {
            let ext = entry
                .path()
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_ascii_lowercase();
            if !matches!(
                ext.as_str(),
                "json"
                    | "obj"
                    | "glb"
                    | "hdr"
                    | "bvh"
                    | "abc"
                    | "png"
                    | "webp"
                    | "jpg"
                    | "jpeg"
                    | "gif"
                    | "pal"
                    | "shp"
                    | "apng"
                    | "vdb"
            ) {
                continue;
            }
        } else {
            continue;
        }
        items.push((!kind.is_dir(), relative(h, &entry.path())?));
        if items.len() > 200_000 {
            return Err("Too many files. Narrow the query.".into());
        }
    }
    let total = items.len();
    items.sort_unstable();
    let mut files = vec![];
    let mut folders = vec![];
    for (file, name) in items.into_iter().skip(start).take(count) {
        if file {
            files.push(name)
        } else {
            folders.push(name)
        }
    }
    reply(
        json!({"directory":relative(h,&dir)?,"folders":folders,"files":files,"start":start,"total":total,"truncated":start+count<total}),
    )
}
