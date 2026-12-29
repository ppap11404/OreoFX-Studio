// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use crate::{layers::Content, vdb};
use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

const CANCELLED: &str = "已取消 VDB 烘焙";

fn require_unused(target: &Path) -> Result<(), String> {
    // A dangling link also occupies the destination.
    match fs::symlink_metadata(target) {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("无法检查 VDB 输出位置  {e}")),
        Ok(_) => Err("VDB 输出位置已存在，请换用新目录名".into()),
    }
}

struct Staging {
    dir: PathBuf,
    written: Vec<PathBuf>,
    published: bool,
}

impl Staging {
    fn new(target: &Path) -> Result<Self, String> {
        require_unused(target)?;
        let parent = target.parent().ok_or("VDB 输出目录无效")?;
        let mut token = [0u8; 16];
        getrandom::fill(&mut token).map_err(|e| e.to_string())?;
        let dir = parent.join(format!(
            ".oreofx-vdb-{:032x}.tmp",
            u128::from_le_bytes(token)
        ));
        fs::create_dir(&dir).map_err(|e| format!("无法创建 VDB 临时目录  {e}"))?;
        Ok(Self {
            dir,
            written: Vec::new(),
            published: false,
        })
    }

    fn publish(mut self, target: &Path) -> Result<(), String> {
        // A different job or an external program may have claimed this name
        // while the solver was running. Never merge into its directory.
        require_unused(target)?;
        fs::rename(&self.dir, target).map_err(|e| format!("无法发布 VDB 序列  {e}"))?;
        self.published = true;
        Ok(())
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if self.published || !fs::symlink_metadata(&self.dir).is_ok_and(|m| m.is_dir()) {
            return;
        }
        // Only remove files that the create_new writer successfully closed.
        // Keep unexpected entries, even if that leaves a staging directory.
        for path in &self.written {
            let _ = fs::remove_file(path);
        }
        let _ = fs::remove_dir(&self.dir);
    }
}

fn write_sequence(
    target: &Path,
    first: usize,
    last: usize,
    mut progress: impl FnMut(usize, usize) -> bool,
    mut write: impl FnMut(usize, &Path, &mut dyn FnMut() -> bool) -> Result<(), String>,
) -> Result<(), String> {
    let mut stage = Staging::new(target)?;
    let total = last - first + 1;
    for i in first..=last {
        let mut active = || progress(i - first, total);
        if !active() {
            return Err(CANCELLED.into());
        }
        let path = stage.dir.join(format!("volume_{i:05}.vdb"));
        write(i, &path, &mut active)?;
        stage.written.push(path);
    }
    // Cancellation may arrive during the final blocking OpenVDB write.
    if !progress(total, total) {
        return Err(CANCELLED.into());
    }
    stage.publish(target)
}

impl Gpu {
    fn layout(&self) -> TexelCopyBufferLayout {
        TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(self.grid * 4),
            rows_per_image: Some(self.grid),
        }
    }
    // A packed 512³ pair is 1 GiB. Never keep an extra pair of staging
    // allocations resident alongside the solver and hot checkpoints.
    fn vdb_slabs(&self) -> impl Iterator<Item = (u32, Extent3d, usize)> {
        let layer = self.grid as usize * self.grid as usize * 4;
        let count = (self.staging.size() as usize / layer).max(1);
        (0..self.grid).step_by(count).map(move |z| {
            let depth = (self.grid - z).min(count as u32);
            let size = Extent3d {
                width: self.grid,
                height: self.grid,
                depth_or_array_layers: depth,
            };
            (z, size, depth as usize * layer)
        })
    }
    pub(super) fn upload(&self, frame: &vdb::Frame) -> Result<(), String> {
        // Invalidate before the first write. A failed second slab or channel
        // leaves the previous clip only partially resident.
        self.uploaded.replace(None);
        for (tex, data) in self
            .snapshots
            .last()
            .unwrap()
            .iter()
            .zip([&frame.packed, &frame.history])
        {
            let mut offset = 0;
            for (z, size, bytes) in self.vdb_slabs() {
                let slab = data.get(offset..offset + bytes).ok_or("VDB 通道长度不足")?;
                self.stage_upload("VDB 体积", || {
                    let mut dst = tex.as_image_copy();
                    dst.origin.z = z;
                    self.queue.write_texture(dst, slab, self.layout(), size);
                })?;
                offset += bytes;
                if size.depth_or_array_layers < self.grid {
                    self.queue.submit([]);
                    self.device
                        .poll(PollType::wait_indefinitely())
                        .map_err(|e| e.to_string())?;
                }
            }
        }
        Ok(())
    }
    fn read_volume(
        &self,
        tex: &Texture,
        active: &mut dyn FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        let mut data = Vec::new();
        data.try_reserve_exact((self.grid as usize).pow(3) * 4)
            .map_err(|e| e.to_string())?;
        for (z, size, bytes) in self.vdb_slabs() {
            if !active() {
                return Err(CANCELLED.into());
            }
            let mut src = tex.as_image_copy();
            src.origin.z = z;
            let mut e = self.device.create_command_encoder(&Default::default());
            e.copy_texture_to_buffer(
                src,
                TexelCopyBufferInfo {
                    buffer: &self.staging,
                    layout: self.layout(),
                },
                size,
            );
            self.queue.submit([e.finish()]);
            data.extend_from_slice(&self.read_map(&self.staging, bytes as u64)?);
        }
        Ok(data)
    }
    pub(super) fn snapshot(
        &self,
        p: &Project,
        i: usize,
        mut active: impl FnMut() -> bool,
    ) -> Result<vdb::Frame, String> {
        if self.grid != p.grid {
            return Err("导出精度与当前模拟器不一致".into());
        }
        if !p.solver() {
            return Err(
                "请选用包含烟或火的流体模拟层。球壳、电弧、解析蘑菇云和波环请导出图像序列".into(),
            );
        }
        // A snapshot indexes the local solver, never the composited clock.
        if self.cached_frames(p) == 0 {
            self.field.borrow_mut().clear();
        }
        self.seek(p, i, false, &mut active)?;
        if self.cached_frames(p) <= i {
            self.field.borrow_mut().clear();
        }
        for t in self.cached_frames(p)..=i {
            if !active() {
                return Err(CANCELLED.into());
            }
            self.raw(
                p,
                t,
                0,
                &p.evaluated(t),
                Mode::Solver,
                &mut Field::default(),
                1.,
                false,
                &mut active,
            )?;
        }
        let pair = &self.snapshots[i % self.capture.len()];
        Ok(vdb::Frame {
            packed: self.read_volume(&pair[0], &mut active)?,
            history: self.read_volume(&pair[1], &mut active)?,
        })
    }
    /// Write the selected solver in its own local space. An exported VDB is a
    /// field cache, so it intentionally excludes the camera and grading effects.
    pub fn export_vdb(
        &self,
        p: &Project,
        id: u32,
        first: usize,
        last: usize,
        folder: &Path,
        progress: impl FnMut(usize, usize) -> bool,
    ) -> Result<(), String> {
        if first > last || last >= p.frames || p.grid != self.grid {
            return Err("烘焙区间或精度不正确".into());
        }
        let mut sub;
        let (solver, clip, strip) = if id == 0 {
            (p, None, &p.stack.base)
        } else {
            let layer = p.stack.layer(id).ok_or("找不到体积层")?;
            match &layer.content {
                Content::Effect(e) => {
                    sub = e.as_ref().clone();
                    sub.grid = p.grid;
                    sub.seed = layer.strip.seed;
                    (&sub, None, &layer.strip)
                }
                Content::Vdb(v) => (p, Some(v), &layer.strip),
                _ => {
                    return Err(
                        "只可导出主流体、独立流体或已导入的 VDB 层。共享发射源与主流体一同导出"
                            .into(),
                    );
                }
            }
        };
        if clip.is_none() && !solver.solver() {
            return Err("选中的层没有可烘焙的三维流体场".into());
        }
        let mut writer = None;
        let mut blank = None;
        write_sequence(folder, first, last, progress, |i, path, active| {
            // Start one interpreter only after the destination and the first
            // cancellation check have succeeded.
            if writer.is_none() {
                writer = Some(vdb::Writer::new(self.grid)?);
                if !active() {
                    return Err(CANCELLED.into());
                }
            }
            let writer = writer.as_mut().unwrap();
            let t = p.source_head(i);
            if !strip.covers(t, p.frames) {
                let zero = blank.get_or_insert_with(|| vec![0; (self.grid as usize).pow(3) * 4]);
                return writer.write(path, zero, None);
            }
            let local = strip.source_time(t, clip.map_or(solver.frames, |c| c.len()));
            let frame = if let Some(v) = clip {
                v.frame(local, p.grid)?
            } else {
                self.snapshot(solver, local, &mut *active)?
            };
            if !active() {
                return Err(CANCELLED.into());
            }
            writer.write(path, &frame.packed, Some(&frame.history))
        })
    }
}

#[cfg(test)]
mod transaction_tests {
    use super::{CANCELLED, write_sequence};
    use std::{
        fs,
        io::Write,
        path::{Path, PathBuf},
    };

    fn workspace() -> PathBuf {
        let mut token = [0u8; 16];
        getrandom::fill(&mut token).unwrap();
        let root = std::env::temp_dir().join(format!(
            "oreofx-vdb-stage-test-{:032x}",
            u128::from_le_bytes(token)
        ));
        fs::create_dir(&root).unwrap();
        root
    }

    fn frame(i: usize, path: &Path) -> Result<(), String> {
        fs::File::create_new(path)
            .and_then(|mut out| out.write_all(&[i as u8]))
            .map_err(|e| e.to_string())
    }

    #[test]
    fn retry_same_path_after_frame_error_and_final_cancel() {
        let root = workspace();
        let target = root.join("体积");
        let error = write_sequence(
            &target,
            5,
            6,
            |_, _| true,
            |i, path, _| {
                if i == 6 {
                    return Err("write failed".into());
                }
                frame(i, path)
            },
        );
        assert_eq!(error.unwrap_err(), "write failed");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 0);

        // A stop at 2 arrives only after the last frame has been written.
        for stop in 0..=2 {
            let mut writes = 0;
            let result = write_sequence(
                &target,
                5,
                6,
                |done, _| done < stop,
                |i, path, _| {
                    assert!(!target.exists());
                    assert_eq!(path.parent().unwrap().parent(), Some(root.as_path()));
                    writes += 1;
                    frame(i, path)
                },
            );
            assert_eq!(result.unwrap_err(), CANCELLED);
            assert_eq!(writes, stop);
            assert_eq!(fs::read_dir(&root).unwrap().count(), 0);
        }
        write_sequence(
            &target,
            5,
            6,
            |_, _| {
                assert!(!target.exists());
                true
            },
            |i, path, _| frame(i, path),
        )
        .unwrap();
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        for i in 5..=6 {
            let path = target.join(format!("volume_{i:05}.vdb"));
            assert_eq!(fs::read(&path).unwrap(), vec![i as u8]);
            fs::remove_file(path).unwrap();
        }
        fs::remove_dir(&target).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn refuse_existing_or_concurrently_claimed_destinations() {
        let root = workspace();
        let target = root.join("cache");
        let refuse = || {
            assert!(
                write_sequence(
                    &target,
                    0,
                    0,
                    |_, _| true,
                    |_, _, _| panic!("occupied destination must be rejected before writing"),
                )
                .is_err()
            );
        };
        fs::create_dir(&target).unwrap();
        refuse();
        fs::remove_dir(&target).unwrap();
        fs::write(&target, b"keep").unwrap();
        refuse();
        assert_eq!(fs::read(&target).unwrap().as_slice(), b"keep");
        fs::remove_file(&target).unwrap();

        let other = target.join("volume_00000.vdb");
        let result = write_sequence(
            &target,
            0,
            0,
            |_, _| true,
            |i, path, _| {
                frame(i, path)?;
                fs::create_dir(&target).unwrap();
                fs::write(&other, b"someone else").unwrap();
                Ok(())
            },
        );
        assert!(result.is_err());
        assert_eq!(fs::read_dir(&root).unwrap().count(), 1);
        assert_eq!(fs::read(&other).unwrap().as_slice(), b"someone else");
        fs::remove_file(other).unwrap();
        fs::remove_dir(target).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn rollback_keeps_unrelated_entries_and_retries_in_a_fresh_directory() {
        let root = workspace();
        let target = root.join("retry");
        let mut stage = PathBuf::new();
        let result = write_sequence(
            &target,
            0,
            1,
            |_, _| true,
            |i, path, _| {
                if i == 1 {
                    stage = path.parent().unwrap().to_owned();
                    fs::write(path, b"unrelated").unwrap();
                }
                frame(i, path)
            },
        );
        assert!(result.is_err());
        assert!(!target.exists());
        assert!(!stage.join("volume_00000.vdb").exists());
        let other = stage.join("volume_00001.vdb");
        assert_eq!(fs::read(&other).unwrap().as_slice(), b"unrelated");
        write_sequence(
            &target,
            0,
            0,
            |_, _| true,
            |i, path, _| {
                assert_ne!(path.parent(), Some(stage.as_path()));
                frame(i, path)
            },
        )
        .unwrap();
        fs::remove_file(other).unwrap();
        fs::remove_dir(stage).unwrap();
        fs::remove_file(target.join("volume_00000.vdb")).unwrap();
        fs::remove_dir(target).unwrap();
        fs::remove_dir(root).unwrap();
    }
}

#[cfg(test)]
#[test]
#[ignore = "GPU"]
fn vdb_nonuniform_last_slab_roundtrips_both_channels() -> Result<(), String> {
    let gpu = Gpu::new(192)?;
    let n = gpu.grid as usize;
    let layer = 4 * n * n;
    let slabs = gpu.vdb_slabs().collect::<Vec<_>>();
    assert!(slabs.len() >= 2);
    assert_ne!(slabs[0].2, slabs.last().unwrap().2);
    let mut frame = vdb::Frame {
        packed: vec![0; layer * n],
        history: vec![0; layer * n],
    };
    for z in 0..n {
        frame.packed[z * layer..(z + 1) * layer].fill(z as u8);
        frame.history[z * layer..(z + 1) * layer].fill(255 - z as u8);
    }
    gpu.upload(&frame)?;
    let pair = gpu.snapshots.last().unwrap();
    assert!(gpu.read_volume(&pair[0], &mut || true)? == frame.packed);
    assert!(gpu.read_volume(&pair[1], &mut || true)? == frame.history);
    let mut step = 0;
    let err = gpu
        .read_volume(&pair[0], &mut || {
            step += 1;
            step == 1
        })
        .unwrap_err();
    assert_eq!(err, CANCELLED);
    Ok(())
}
