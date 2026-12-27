// SPDX-License-Identifier: GPL-3.0-only

use super::{Clip, Geometry};
use crate::vdb::blender;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
pub(super) fn decode(path: &Path, fps: u16) -> Result<Vec<Clip>, String> {
    let blender = blender()?;
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    let scratch = format!(
        "OreoFX-abc-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    );
    let folder = [
        Some(std::env::temp_dir()),
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from),
        path.parent().map(Path::to_owned),
    ]
    .into_iter()
    .flatten()
    .map(|base| base.join(&scratch))
    .find(|dir| fs::create_dir(dir).is_ok())
    .ok_or("找不到可写的 ABC 临时目录")?;
    let tmp = folder.join("geometry.bin");
    let mut cmd = Command::new(blender);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let output = cmd
        .args([
            "--background",
            "--factory-startup",
            "--disable-autoexec",
            "--python-exit-code",
            "1",
            "--python-expr",
            include_str!("alembic.py"),
            "--",
        ])
        .arg(path)
        .arg(&tmp)
        .arg(fps.to_string())
        .output();
    let data = fs::read(&tmp);
    let _ = fs::remove_file(&tmp);
    let _ = fs::remove_dir(&folder);
    let output = output.map_err(|e| e.to_string())?;
    if !output.status.success() {
        let msg = format!(
            "{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        let detail = msg
            .lines()
            .find(|s| s.contains("Error:") && !s.contains("script failed"))
            .unwrap_or("请检查网格、帧段和 Blender 的 Alembic 支持");
        return Err(format!("ABC 转换失败 {detail}"));
    }
    let data = data.map_err(|e| e.to_string())?;
    let mut b = &data[..];
    let mut frames = vec![];
    while !b.is_empty() {
        let header = b.get(..8).ok_or("ABC 数据截断")?;
        let v = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
        let f = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
        let end = 8 + 12 * (v + f);
        let buf = b.get(8..end).ok_or("ABC 网格不完整")?;
        frames.push(Geometry {
            vertices: buf[..12 * v]
                .chunks_exact(12)
                .map(bytemuck::pod_read_unaligned)
                .collect(),
            faces: buf[12 * v..]
                .chunks_exact(12)
                .map(bytemuck::pod_read_unaligned)
                .collect(),
        });
        b = &b[end..];
    }
    Ok(vec![Clip {
        name: "Alembic".into(),
        frames,
    }])
}
