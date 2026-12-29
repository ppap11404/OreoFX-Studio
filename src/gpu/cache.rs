// SPDX-License-Identifier: GPL-3.0-only
//! Three different representations are intentional:
//! * RGBA8 playback is only used to shade a frame.
//! * Exact RGBA16F checkpoints include velocity, dye and transported history.
//! * The CPU/disk archive belongs to the pool and survives a device/grid swap.
mod bricks;
pub(crate) mod budget;
mod disk;
mod identity;
mod report;
#[cfg(test)]
mod tests;
mod transfer;

use super::{Gpu, Pool, Project};
use budget::{MIB, Memory, Plan, state_mib};
use disk::Disk;
use identity::{Chain, Key};
use serde::Serialize;
use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, VecDeque},
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
    time::Instant,
};
use wgpu::Texture;

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
pub(crate) struct Config {
    pub interval: usize,
    pub vram_mib: u64,
    pub ram_mib: u64,
    pub disk_mib: u64,
    pub auto_ram: bool,
}
impl Default for Config {
    fn default() -> Self {
        // Avoid synchronizing GPU->CPU on an interactive preview. By default
        // the host tier is used only for explicitly warmed / pinned states.
        Self {
            interval: 16,
            vram_mib: 0,
            ram_mib: 512,
            disk_mib: 0,
            auto_ram: false,
        }
    }
}
impl Config {
    pub(crate) fn validate(self) -> Result<(), String> {
        if !(1..=crate::project::MAX_FRAMES).contains(&self.interval) {
            return Err("interval 取值范围为 1..20480 帧".into());
        }
        let min = budget::minimum_mib(128, true);
        if self.vram_mib != 0 && self.vram_mib < min {
            return Err(format!("vram_mib 请设为 0（自动）或至少 {min} MiB"));
        }
        if self.ram_mib > 32768 || self.vram_mib > 262144 || self.disk_mib > 262144 {
            return Err("内存预算最大 32768 MiB，显存和磁盘预算最大 262144 MiB".into());
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Tag {
    grid: u32,
    frame: usize,
    key: Key,
}
impl Tag {
    fn name(self) -> String {
        use std::fmt::Write;
        let mut result = String::with_capacity(64);
        for b in self.key {
            let _ = write!(result, "{b:02x}");
        }
        result
    }
    fn bytes(self) -> u64 {
        state_mib(self.grid) * MIB
    }
}
struct Checkpoint {
    tag: Tag,
    textures: [Texture; 3],
}
struct Saved {
    tag: Tag,
    data: Vec<u8>,
    pinned: bool,
}

#[derive(Default)]
pub(super) struct Store(Mutex<Archive>);
#[derive(Default)]
struct Archive {
    config: Config,
    ram: VecDeque<Saved>,
    disk: Option<Disk>,
    memory: Option<Memory>,
    probed: bool,
    reserved: u64,
    stats: Stats,
    timings: HashMap<u32, report::Timings>,
}
#[derive(Default, Serialize)]
struct Stats {
    solved: u64,
    playback_hits: u64,
    prefix_reuses: u64,
    gpu_restores: u64,
    ram_restores: u64,
    disk_restores: u64,
    gpu_writes: u64,
    ram_writes: u64,
    disk_writes: u64,
    evictions: u64,
    last_restore: Option<usize>,
    last_error: Option<String>,
}
impl Archive {
    fn ram_used(&self) -> u64 {
        self.ram.iter().map(|v| v.data.len() as u64).sum()
    }
    fn ram_locked(&self) -> u64 {
        self.ram
            .iter()
            .filter(|v| v.pinned)
            .map(|v| v.data.len() as u64)
            .sum()
    }
    fn trim_ram(&mut self, limit: u64, extra: u64) -> Result<(), String> {
        if self.ram_locked() + extra > limit {
            return Err("内存预算不足，请先解锁检查点或增大 ram_mib".into());
        }
        let mut used = self.ram_used() + extra;
        while used > limit {
            let pos = self
                .ram
                .iter()
                .position(|v| !v.pinned)
                .ok_or("检查点已锁定")?;
            let item = self.ram.remove(pos).unwrap();
            used -= item.data.len() as u64;
            self.stats.evictions += 1;
        }
        Ok(())
    }
    fn tags(&self) -> impl Iterator<Item = Tag> + '_ {
        self.ram
            .iter()
            .map(|s| s.tag)
            .chain(self.disk.iter().flat_map(Disk::available))
    }
    fn cap(&self) -> u64 {
        self.memory.unwrap_or_default().cap(self.config.vram_mib)
    }
}
impl Store {
    fn lock(&self) -> MutexGuard<'_, Archive> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub(super) fn device(&self, info: &wgpu::AdapterInfo) {
        let mut a = self.lock();
        a.memory = budget::probe(info);
        a.probed = true;
    }
    pub(super) fn plan(&self, grid: u32, root: bool, pending: usize) -> Result<Plan, String> {
        let a = self.lock();
        let available = a.cap().saturating_sub(a.reserved);
        let mut plan = Plan::shared(grid, root, available, pending)?;
        // DXGI's CurrentUsage is per process. The standalone AI host, the
        // editor and other render jobs may be on this adapter simultaneously.
        // Reserve room for another client before keeping optional 3 GiB
        // checkpoints. Never reduce the selected grid or the playback pair.
        if grid >= 512 && a.config.vram_mib == 0 {
            plan.limit_large_checkpoints(grid, root, available);
        }
        Ok(plan)
    }
}

impl Pool {
    pub(crate) fn config(&self) -> Config {
        self.store.lock().config
    }
    // The caller holds the same renderer guard used by preview and export.
    pub(crate) fn configure(
        &self,
        slot: &mut Option<Gpu>,
        root: &Path,
        new: Config,
    ) -> Result<(), String> {
        new.validate()?;
        let mut a = self.store.lock();
        if new.ram_mib * MIB < a.ram_locked() {
            return Err("新预算小于已锁定的内存，请先解锁检查点".into());
        }
        if new.disk_mib == 0 {
            a.disk = None;
        } else if let Some(disk) = a.disk.as_mut() {
            let evicted = disk.trim(new.disk_mib * MIB, 0, None)?;
            a.stats.evictions += evicted;
        } else {
            let mut disk = Disk::open(root)?;
            a.stats.evictions += disk.trim(new.disk_mib * MIB, 0, None)?;
            a.disk = Some(disk);
        }
        a.trim_ram(new.ram_mib * MIB, 0)?;
        let reset = a.config.vram_mib != new.vram_mib;
        a.config = new;
        a.stats.last_error = None;
        drop(a);
        if reset {
            drop(slot.take());
        }
        Ok(())
    }
    pub(crate) fn clear_checkpoints(&self, gpu: Option<&Gpu>, all: bool) -> Result<(), String> {
        let mut a = self.store.lock();
        if let Some(disk) = a.disk.as_mut() {
            disk.clear(all)?;
        }
        a.ram.retain(|e| !all && e.pinned);
        a.stats.last_error = None;
        drop(a);
        if let Some(gpu) = gpu {
            gpu.clear_cache();
            gpu.cache.force_cold.set(false);
        }
        Ok(())
    }
}

pub(super) struct Cache {
    pub(super) store: Arc<Store>,
    pub(super) basis: Key,
    plan: Plan,
    companions: usize,
    vel: Texture,
    ink: [Texture; 2],
    history: [Texture; 2],
    chain: RefCell<Chain>,
    gpu: RefCell<VecDeque<Checkpoint>>,
    // first valid playback image; after a restore ready-slots is NOT valid.
    pub(super) floor: Cell<usize>,
    // Prefix playback may outlive its physical state after a parameter edit.
    live: Cell<bool>,
    force_cold: Cell<bool>,
    pending: Cell<(usize, f64)>,
    gpu_slots: Cell<usize>,
}
impl Drop for Cache {
    fn drop(&mut self) {
        let mut a = self.store.lock();
        a.reserved = a.reserved.saturating_sub(self.plan.peak_mib);
    }
}
impl Cache {
    pub(super) fn fits(&self, children: usize, grid: u32) -> bool {
        if children <= self.companions {
            return true;
        }
        let child_max = Plan::new(grid, false, budget::UNLIMITED).unwrap().peak_mib;
        self.plan.peak_mib + children as u64 * child_max <= self.store.lock().cap()
    }
    pub(super) fn new(
        alloc: super::Allocation,
        plan: Plan,
        vel: Texture,
        ink: [Texture; 2],
        history: [Texture; 2],
    ) -> Self {
        alloc.store.lock().reserved += plan.peak_mib;
        Self {
            store: alloc.store,
            basis: alloc.basis,
            companions: alloc.pending,
            plan,
            vel,
            ink,
            history,
            chain: RefCell::default(),
            gpu: RefCell::default(),
            floor: Cell::new(0),
            live: Cell::new(false),
            force_cold: Cell::new(false),
            pending: Cell::new((0, 0.)),
            gpu_slots: Cell::new(plan.checkpoints),
        }
    }
    pub(super) fn signature(grid: u32, info: &wgpu::AdapterInfo) -> Key {
        identity::basis(
            grid,
            &format!(
                "{:?} {} {} {} {} {}",
                info.backend, info.vendor, info.device, info.name, info.driver, info.driver_info
            ),
        )
    }
    fn forget(&self) {
        self.chain.replace(Chain::default());
        self.floor.set(0);
        self.live.set(false);
        self.pending.set((0, 0.));
    }
    pub(super) fn clear(&self) {
        self.forget();
        self.gpu.borrow_mut().clear();
        self.force_cold.set(true);
    }
    fn fields(&self, i: usize) -> [&Texture; 3] {
        let n = 1 - i % 2;
        [&self.vel, &self.ink[n], &self.history[n]]
    }
    fn tags(&self) -> Vec<Tag> {
        let mut tags: Vec<_> = self.gpu.borrow().iter().map(|x| x.tag).collect();
        tags.extend(self.store.lock().tags());
        tags
    }
}
impl Gpu {
    pub(super) fn reset_live(&self) {
        self.cached.replace(None);
        self.ready.set(0);
        self.cache.forget();
    }

    /// Select a matching continuation. This deliberately does not advance the
    /// simulation: both the GUI and the batch renderer own cancellable prerolls.
    pub(super) fn seek(
        &self,
        p: &Project,
        first: usize,
        full: bool,
        active: &mut dyn FnMut() -> bool,
    ) -> Result<(), String> {
        let c = &self.cache;
        let ready = self.ready.get();
        let same = self.cached_frames(p) > 0;
        if same
            && ((first + 1 == ready && c.live.get())
                || (!full && first >= c.floor.get() && first < ready)
                || (c.live.get() && first == ready))
        {
            return Ok(());
        }
        if c.force_cold.get() {
            self.reset_live();
            return Ok(());
        }
        let mut candidates = c.tags();
        candidates.retain(|t| t.grid == self.grid && t.frame <= first);
        candidates.sort_unstable_by_key(|t| std::cmp::Reverse(t.frame));
        candidates.dedup();
        let need = candidates.first().map_or(0, |t| t.frame + 1);
        if same && c.live.get() && first >= ready && need <= ready {
            return Ok(());
        }
        if ready == 0 && need == 0 {
            return Ok(());
        }

        // For an edited project, locate the longest identical prefix. Never
        // assume the edit starts at the key itself: cubic tangents reach back.
        let mut chain = if same {
            c.chain.borrow().clone()
        } else {
            Chain::default()
        };
        chain.rebind();
        if !same {
            let old = c.chain.borrow();
            for i in 0..ready.min(p.frames) {
                if i % 64 == 63 && !active() {
                    return Err("已取消模拟".into());
                }
                let key = chain.step(c.basis, p, i, &p.evaluated(i).uniforms(i, 0));
                if key != old.steps[i] {
                    break;
                }
            }
        }
        chain.through(c.basis, p, need, active)?;
        let common = if same {
            ready
        } else {
            c.chain
                .borrow()
                .steps
                .iter()
                .zip(&chain.steps)
                .take_while(|(a, b)| a == b)
                .count()
        };
        let direct = common == ready && ready > 0 && c.live.get();
        if (direct && first + 1 == ready) || (!full && first >= c.floor.get() && first < common) {
            if !same {
                self.ready.set(common);
                c.live.set(direct);
                self.bind_chain(p, chain, common);
                c.store.lock().stats.prefix_reuses += 1;
            }
            return Ok(());
        }

        let mut keep = if direct && first >= ready { ready } else { 0 };
        for tag in candidates {
            if tag.frame < keep || chain.steps[tag.frame] != tag.key {
                continue;
            }
            if !active() {
                return Err("已取消模拟".into());
            }
            // A cancelled disk read may already have uploaded partial slabs.
            // Clear physical validity *before* the first write. No stale state
            // can be used after a failed checksum, a panic or cancellation.
            self.reset_live();
            keep = 0;
            match self.restore(tag, active) {
                Ok(()) => {
                    self.bind_chain(p, chain, tag.frame + 1);
                    self.ready.set(tag.frame + 1);
                    c.live.set(true);
                    c.floor.set(tag.frame);
                    c.store.lock().stats.last_restore = Some(tag.frame);
                    return Ok(());
                }
                Err(e) => {
                    if !active() {
                        return Err("已取消模拟".into());
                    }
                    c.store.lock().stats.last_error = Some(e);
                }
            }
        }
        if keep > 0 {
            if !same {
                self.bind_chain(p, chain, keep);
                c.store.lock().stats.prefix_reuses += 1;
            }
        } else {
            self.reset_live();
        }
        Ok(())
    }
    fn bind_chain(&self, p: &Project, mut chain: Chain, len: usize) {
        chain.steps.truncate(len);
        self.cache.chain.replace(chain);
        self.cached.replace(Some(p.clone()));
    }

    pub(super) fn recorded(
        &self,
        p: &Project,
        i: usize,
        uniforms: &[[f32; 4]],
        active: &mut dyn FnMut() -> bool,
    ) -> Result<(), String> {
        let c = &self.cache;
        if i == 0 {
            c.forget();
            self.cached.replace(Some(p.clone()));
        }
        let key =
            c.chain
                .borrow_mut()
                .step(c.basis, self.cached.borrow().as_ref().unwrap(), i, uniforms);
        self.ready.set(i + 1);
        c.live.set(true);
        c.floor.set(
            c.floor
                .get()
                .max((i + 1).saturating_sub(self.capture.len())),
        );
        c.force_cold.set(false);
        let config = {
            let mut a = c.store.lock();
            a.stats.solved += 1;
            a.config
        };
        if (i + 1).is_multiple_of(config.interval) {
            let tag = Tag {
                frame: i,
                grid: self.grid,
                key,
            };
            if let Err(e) = self.save(tag, false, false, active) {
                if !active() {
                    return Err("已取消模拟".into());
                }
                c.store.lock().stats.last_error = Some(e);
            }
        }
        Ok(())
    }

    /// Explicit snapshots refer to the base solver's local clock, like VDB
    /// export. Packed playback is never treated as a valid continuation.
    pub(crate) fn warm(
        &self,
        p: &Project,
        i: usize,
        pin: bool,
        mut active: impl FnMut() -> bool,
    ) -> Result<String, String> {
        if self.grid != p.grid || i >= p.frames || !p.solver() {
            return Err("请选择有效的基础烟火模拟层及本地帧".into());
        }
        if !active() {
            return Err("已取消模拟".into());
        }
        let config = self.cache.store.lock().config;
        if pin && config.ram_mib < state_mib(p.grid) && config.disk_mib <= state_mib(p.grid) {
            return Err(format!(
                "锁定 {0}³ 检查点需要 ram_mib 至少 {1} 或 disk_mib 至少 {2}",
                p.grid,
                state_mib(p.grid),
                state_mib(p.grid) + 1
            ));
        }
        self.field.borrow_mut().clear();
        self.seek(p, i, true, &mut active)?;
        for t in self.cached_frames(p)..=i {
            if !active() {
                return Err("已取消模拟".into());
            }
            self.raw(
                p,
                t,
                0,
                &p.evaluated(t),
                super::Mode::Solver,
                &mut crate::field::Field::default(),
                1.,
                false,
                &mut active,
            )?;
        }
        if !active() {
            return Err("已取消模拟".into());
        }
        let tag = Tag {
            grid: p.grid,
            frame: i,
            key: self.cache.chain.borrow().steps[i],
        };
        self.save(tag, true, pin, &mut active)?;
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| e.to_string())?;
        Ok(tag.name())
    }
    pub(crate) fn unpin(&self, p: &Project, i: usize) -> Result<String, String> {
        if i >= p.frames || p.grid != self.grid {
            return Err("无效的帧或网格".into());
        }
        let mut chain = Chain::default();
        chain.through(self.cache.basis, p, i + 1, &mut || true)?;
        let tag = Tag {
            grid: p.grid,
            frame: i,
            key: chain.steps[i],
        };
        self.cache.store.unpin(&tag.name())?;
        Ok(tag.name())
    }
}
impl Store {
    fn unpin(&self, name: &str) -> Result<(), String> {
        let mut a = self.lock();
        let mut changed = false;
        if let Some(disk) = a.disk.as_mut() {
            let found = disk.tags().find(|(t, locked)| *locked && t.name() == name);
            if let Some((tag, _)) = found {
                disk.pin(tag, false)?;
                changed = true;
            }
        }
        for entry in &mut a.ram {
            if entry.pinned && entry.tag.name() == name {
                entry.pinned = false;
                changed = true;
            }
        }
        if changed {
            Ok(())
        } else {
            Err("未找到锁定的检查点".into())
        }
    }
}
impl Pool {
    pub(crate) fn unpin(&self, name: &str) -> Result<(), String> {
        self.store.unpin(name)
    }
}

/// Same chain as checkpoint admission. A queue may use similarity for ordering,
/// never as authorization to restore an incomplete or mismatched frame.
pub(crate) fn lineage(p: &Project) -> Result<Vec<[u8; 32]>, String> {
    if !p.stack.base_active() || !p.solver() {
        return Ok(vec![]);
    }
    let mut c = Chain::default();
    let times = p.stack.base.source_times(p.frames, p.frames);
    let end = times[..=p.last]
        .iter()
        .max()
        .copied()
        .unwrap_or_default()
        .saturating_add(1)
        .min(p.frames);
    c.through([0; 32], p, end, &mut || true)?;
    Ok(c.steps)
}
