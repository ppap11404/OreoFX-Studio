// SPDX-License-Identifier: GPL-3.0-only
//! An opt-in, single-writer, workspace-local store for exact solver states.
//! A private random directory stamp, type, size, name and header must match
//! before a file is eligible for cleanup. No recursive removal or clobbering.
use super::{Tag, budget::MIB};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

pub(super) const DIR: &str = ".oreofx-cache-v6";
const MAGIC: &[u8; 16] = b"OREOFX-STATE-V6\0";
const HEADER: usize = 72;
const FOOTER: u64 = 32;
type Res<T> = Result<T, String>;
fn msg(e: impl std::fmt::Display) -> String {
    format!("模拟磁盘缓存错误：{e}")
}

fn regular(path: &Path, is_dir: bool) -> bool {
    let Ok(m) = path.symlink_metadata() else {
        return false;
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !m.is_symlink()
        && (if is_dir { m.is_dir() } else { m.is_file() })
        && path.canonicalize().is_ok_and(|p| p == path)
}

#[derive(Clone, Copy)]
struct Entry {
    tag: Tag,
    pinned: bool,
    corrupt: bool,
    bytes: u64,
}
impl Tag {
    fn header(self, stamp: [u8; 16]) -> [u8; HEADER] {
        let mut h = [0; HEADER];
        h[..16].copy_from_slice(MAGIC);
        h[16..32].copy_from_slice(&stamp);
        h[32..36].copy_from_slice(&self.grid.to_le_bytes());
        h[36..40].copy_from_slice(&(self.frame as u32).to_le_bytes());
        h[40..].copy_from_slice(&self.key);
        h
    }
    fn decode(h: [u8; HEADER], stamp: [u8; 16]) -> Option<Self> {
        let tag = Self {
            grid: u32::from_le_bytes(h[32..36].try_into().ok()?),
            frame: u32::from_le_bytes(h[36..40].try_into().ok()?) as usize,
            key: h[40..].try_into().ok()?,
        };
        (crate::project::GRIDS.contains(&tag.grid)
            && tag.frame < crate::project::MAX_FRAMES
            && h == tag.header(stamp))
        .then_some(tag)
    }
    pub(super) fn disk_bytes(self, locked: bool) -> u64 {
        self.bytes() + HEADER as u64 * (1 + u64::from(locked)) + FOOTER
    }
}

pub(super) struct Disk {
    _lock: File,
    dir: PathBuf,
    stamp: [u8; 16],
    entries: VecDeque<Entry>,
}
impl Disk {
    pub(super) fn open(root: &Path) -> Res<Self> {
        let dir = root.canonicalize().map_err(msg)?.join(DIR);
        let owner = dir.join("owner.ofx");
        match fs::create_dir(&dir) {
            Ok(()) => {
                let mut stamp = [0; 16];
                getrandom::fill(&mut stamp).map_err(msg)?;
                let mut f = File::create_new(&owner).map_err(msg)?;
                f.write_all(MAGIC)
                    .and_then(|_| f.write_all(&stamp))
                    .map_err(msg)?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(msg(e)),
        }
        if !regular(&dir, true) || !regular(&owner, false) {
            return Err(msg("请选择普通工作区。缓存目录或归属标记无效"));
        }
        let mut lock = File::options()
            .read(true)
            .write(true)
            .open(&owner)
            .map_err(msg)?;
        lock.try_lock()
            .map_err(|_| msg("另一个进程正在使用此缓存，请先退出该进程"))?;
        let mut marker = [0; 32];
        lock.read_exact(&mut marker).map_err(msg)?;
        if &marker[..16] != MAGIC || lock.metadata().map_err(msg)?.len() != 32 {
            return Err(msg("目录不属于 Oreo FX Studio，未更改目录内容"));
        }
        let mut disk = Self {
            _lock: lock,
            dir,
            stamp: marker[16..].try_into().unwrap(),
            entries: VecDeque::new(),
        };
        let mut index = Vec::new();
        for item in fs::read_dir(&disk.dir).map_err(msg)? {
            let path = item.map_err(msg)?.path();
            if path.extension().is_none_or(|ext| ext != "ofc") || !regular(&path, false) {
                continue;
            }
            let Ok(mut file) = File::open(&path) else {
                continue;
            };
            let mut h = [0; HEADER];
            if file.read_exact(&mut h).is_err() {
                continue;
            }
            let Some(tag) = Tag::decode(h, disk.stamp) else {
                continue;
            };
            let meta = file.metadata().map_err(msg)?;
            if path != disk.path(tag, false)
                || meta.len() <= HEADER as u64 + FOOTER
                || meta.len() > tag.disk_bytes(false) + tag.grid as u64 * 2
            {
                continue;
            }
            let pinned = disk.checked(tag, true).is_ok();
            index.push((
                meta.modified().ok(),
                Entry {
                    tag,
                    pinned,
                    corrupt: false,
                    bytes: meta.len(),
                },
            ));
            if index.len() > 8192 {
                return Err(msg("检查点数量异常，已停止扫描"));
            }
        }
        index.sort_by_key(|(time, _)| *time);
        disk.entries = index.into_iter().map(|(_, e)| e).collect();
        Ok(disk)
    }
    fn path(&self, tag: Tag, pin: bool) -> PathBuf {
        self.dir.join(format!(
            "{}.{}",
            tag.name(),
            if pin { "pin" } else { "ofc" }
        ))
    }

    fn checked(&self, tag: Tag, pin: bool) -> Res<File> {
        let path = self.path(tag, pin);
        if !regular(&self.dir, true) || !regular(&path, false) {
            return Err(msg("缓存已移走或路径含有链接"));
        }
        let mut f = File::open(&path).map_err(msg)?;
        let mut h = [0; HEADER];
        f.read_exact(&mut h).map_err(msg)?;
        let len = if pin {
            HEADER as u64
        } else {
            self.entries
                .iter()
                .find(|v| v.tag == tag)
                .ok_or_else(|| msg("未知检查点"))?
                .bytes
        };
        if h != tag.header(self.stamp) || f.metadata().map_err(msg)?.len() != len {
            return Err(msg("检查点归属标记或大小不符"));
        }
        Ok(f)
    }
    pub(super) fn tags(&self) -> impl Iterator<Item = (Tag, bool)> + '_ {
        self.entries.iter().map(|e| (e.tag, e.pinned))
    }
    pub(super) fn available(&self) -> impl Iterator<Item = Tag> + '_ {
        self.entries.iter().filter(|e| !e.corrupt).map(|e| e.tag)
    }
    pub(super) fn corrupt(&self) -> impl Iterator<Item = Tag> + '_ {
        self.entries.iter().filter(|e| e.corrupt).map(|e| e.tag)
    }
    pub(super) fn used(&self) -> u64 {
        self.entries
            .iter()
            .map(|v| v.bytes + if v.pinned { HEADER as u64 } else { 0 })
            .sum()
    }
    pub(super) fn locked(&self) -> u64 {
        self.entries
            .iter()
            .filter(|v| v.pinned)
            .map(|v| v.bytes + HEADER as u64)
            .sum()
    }
    pub(super) fn contains(&self, tag: Tag) -> bool {
        self.entries.iter().any(|e| e.tag == tag && !e.corrupt)
    }
    pub(super) fn remove(&mut self, tag: Tag) -> Res<bool> {
        let Some(i) = self.entries.iter().position(|e| e.tag == tag) else {
            return Ok(false);
        };
        self.checked(tag, false)?;
        if self.entries[i].pinned {
            self.pin(tag, false)?;
        }
        fs::remove_file(self.path(tag, false)).map_err(msg)?;
        self.entries.remove(i);
        Ok(true)
    }
    pub(super) fn clear(&mut self, all: bool) -> Res<()> {
        for item in self.entries.clone() {
            if all || !item.pinned {
                self.remove(item.tag)?;
            }
        }
        Ok(())
    }
    pub(super) fn trim(&mut self, limit: u64, extra: u64, keep: Option<Tag>) -> Res<u64> {
        let mut total = self.used() + extra;
        let mut evicted = 0;
        let candidates = self
            .entries
            .iter()
            .filter(|e| !e.pinned && Some(e.tag) != keep)
            .copied()
            .collect::<Vec<_>>();
        if total > limit + candidates.iter().map(|e| e.bytes).sum::<u64>() {
            return Err(msg("磁盘预算不足，请增大 disk_mib 或先解锁检查点"));
        }
        for e in candidates {
            if total <= limit {
                break;
            }
            self.remove(e.tag)?;
            evicted += 1;
            total -= e.bytes;
        }
        Ok(evicted)
    }
    pub(super) fn pin(&mut self, tag: Tag, on: bool) -> Res<()> {
        let Some(i) = self.entries.iter().position(|e| e.tag == tag) else {
            return Err(msg("找不到检查点"));
        };
        if self.entries[i].pinned == on {
            return Ok(());
        }
        self.checked(tag, false)?;
        let path = self.path(tag, true);
        if on {
            File::create_new(path)
                .and_then(|mut f| f.write_all(&tag.header(self.stamp)))
                .map_err(msg)?;
        } else {
            self.checked(tag, true)?;
            fs::remove_file(path).map_err(msg)?;
        }
        self.entries[i].pinned = on;
        Ok(())
    }
    pub(super) fn write(
        &mut self,
        tag: Tag,
        pin: bool,
        limit_mib: u64,
        download: impl FnOnce(&mut dyn FnMut(&[u8]) -> Res<()>) -> Res<()>,
    ) -> Res<u64> {
        let limit = limit_mib * MIB;
        if let Some(entry) = self.entries.iter().find(|e| e.tag == tag && e.corrupt) {
            if entry.pinned {
                return Err(msg("已锁定的检查点损坏，请先解锁再重新计算"));
            }
            self.remove(tag)?;
        }
        if let Some(entry) = self.entries.iter().find(|e| e.tag == tag) {
            if pin && !entry.pinned {
                let n = self.trim(limit, HEADER as u64, Some(tag))?;
                self.pin(tag, true)?;
                return Ok(n);
            }
            return Ok(0);
        }
        if !regular(&self.dir, true) {
            return Err(msg("目录已移动或是链接"));
        }
        let path = self.path(tag, false);
        if path.try_exists().map_err(msg)? {
            return Err(msg("目标位置已存在未知文件，未写入"));
        }
        let mut evicted = 0;
        let mut bytes = 0;
        let mut file = File::create_new(&path).map_err(msg)?;
        let h = tag.header(self.stamp);
        let result = (|| {
            file.write_all(&h).map_err(msg)?;
            let mut hash = Sha256::new();
            hash.update(h);
            let mut written = 0;
            download(&mut |chunk| {
                file.write_all(chunk).map_err(msg)?;
                hash.update(chunk);
                written += chunk.len() as u64;
                Ok(())
            })?;
            if written == 0 || written > tag.bytes() + tag.grid as u64 * 2 {
                return Err(msg("检查点长度异常"));
            }
            bytes = written + HEADER as u64 + FOOTER;
            evicted = self.trim(limit, bytes + if pin { HEADER as u64 } else { 0 }, None)?;
            let checksum = hash.finalize();
            file.write_all(&checksum)
                .and_then(|_| file.flush())
                .map_err(msg)
        })();
        drop(file);
        if let Err(e) = result {
            let mut recorded = [0; HEADER];
            if regular(&self.dir, true)
                && regular(&path, false)
                && File::open(&path)
                    .and_then(|mut f| f.read_exact(&mut recorded))
                    .is_ok()
                && recorded == h
            {
                let _ = fs::remove_file(&path);
            }
            return Err(e);
        }
        self.entries.push_back(Entry {
            tag,
            pinned: false,
            corrupt: false,
            bytes,
        });
        if pin {
            self.pin(tag, true)?;
        }
        Ok(evicted)
    }
    pub(super) fn read(
        &mut self,
        tag: Tag,
        load: impl FnOnce(&mut dyn Read) -> Res<()>,
    ) -> Res<()> {
        // Verify the packed file before any bytes are used to alter the GPU.
        let mut file = self.checked(tag, false)?;
        let length = file.metadata().map_err(msg)?.len() - HEADER as u64 - FOOTER;
        let mut hash = Sha256::new();
        hash.update(tag.header(self.stamp));
        let mut buf = vec![0u8; 256 * 1024];
        let mut remaining = length;
        while remaining > 0 {
            let count = (remaining as usize).min(buf.len());
            file.read_exact(&mut buf[..count]).map_err(msg)?;
            hash.update(&buf[..count]);
            remaining -= count as u64;
        }
        let actual: [u8; 32] = hash.finalize().into();
        let mut expected = [0; 32];
        file.read_exact(&mut expected).map_err(msg)?;
        if expected != actual {
            if let Some(entry) = self.entries.iter_mut().find(|e| e.tag == tag) {
                entry.corrupt = true;
            }
            return Err(msg("检查点校验失败，已改用重新求解"));
        }
        file.seek(SeekFrom::Start(HEADER as u64)).map_err(msg)?;
        let mut source = file.take(length);
        load(&mut source)?;
        if source.limit() != 0 {
            return Err(msg("缓存页数量不符"));
        }
        if let Some(i) = self.entries.iter().position(|e| e.tag == tag) {
            let entry = self.entries.remove(i).unwrap();
            self.entries.push_back(entry);
        }
        Ok(())
    }
}
