// SPDX-License-Identifier: GPL-3.0-only
//! Resource estimates include all solver fields, pressure, masks, VDB pair,
//! readback and fixed-size lighting buffers. Driver overhead varies by backend.
use super::super::{cache_slots, child_slots};
use serde::Serialize;

pub(crate) const MIB: u64 = 1 << 20;
pub(crate) const UNLIMITED: u64 = u64::MAX;

#[derive(Clone, Copy, Default, Debug, Serialize)]
pub(crate) struct Memory {
    pub budget_mib: u64,
    pub used_mib: u64,
    pub dedicated_mib: u64,
}
impl Memory {
    pub(crate) fn cap(self, user: u64) -> u64 {
        let auto = if self.budget_mib == 0 {
            UNLIMITED
        } else {
            (self.budget_mib * 86 / 100).saturating_sub(self.used_mib)
        };
        if user == 0 { auto } else { auto.min(user) }
    }
}

#[cfg(windows)]
pub(crate) fn probe(info: &wgpu::AdapterInfo) -> Option<Memory> {
    use windows::{Win32::Graphics::Dxgi::*, core::Interface};
    // SAFETY: DXGI factory and adapter lifetimes are managed by windows-rs.
    // Never use an unrelated adapter's budget on a multi-GPU machine.
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut result: Option<Memory> = None;
        for n in 0..32 {
            let Ok(adapter) = factory.EnumAdapters1(n) else {
                break;
            };
            let Ok(desc) = adapter.GetDesc1() else {
                continue;
            };
            if desc.VendorId != info.vendor || desc.DeviceId != info.device {
                continue;
            }
            let Ok(adapter) = adapter.cast::<IDXGIAdapter3>() else {
                continue;
            };
            let mut stat = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            if adapter
                .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut stat)
                .is_err()
                || stat.Budget < 256 * MIB
            {
                continue;
            }
            let memory = Memory {
                budget_mib: stat.Budget / MIB,
                used_mib: stat.CurrentUsage / MIB,
                dedicated_mib: desc.DedicatedVideoMemory as u64 / MIB,
            };
            if result.is_none_or(|r| r.cap(0) > memory.cap(0)) {
                result = Some(memory);
            }
        }
        result
    }
}
#[cfg(not(windows))]
pub(crate) fn probe(_: &wgpu::AdapterInfo) -> Option<Memory> {
    None
}

pub(crate) fn detect() -> Option<Memory> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::PRIMARY,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .ok()?;
    probe(&adapter.get_info())
}

pub(crate) fn pair_mib(grid: u32) -> u64 {
    8 * u64::from(grid).pow(3) / MIB
}
pub(crate) fn state_mib(grid: u32) -> u64 {
    3 * pair_mib(grid)
}
pub(crate) fn fine_cap(grid: u32) -> u32 {
    match grid {
        128 => 8192,
        192 => 16384,
        256 => 24576,
        320 => 32768,
        _ => 48000,
    }
}
pub(crate) fn fine_bytes(grid: u32) -> u64 {
    4 * (1 + (grid as u64 / 4).pow(3) + 513 * fine_cap(grid) as u64)
}
fn fixed_mib(grid: u32, root: bool) -> u64 {
    let fields = if root { 86 } else { 78 };
    160 + (fields * u64::from(grid).pow(3) + fine_bytes(grid)).div_ceil(MIB)
}
pub(crate) fn minimum_mib(grid: u32, root: bool) -> u64 {
    fixed_mib(grid, root) + pair_mib(grid) * 2
}
pub(crate) fn playback_mib(grid: u32, root: bool, slots: usize) -> u64 {
    fixed_mib(grid, root) + pair_mib(grid) * slots as u64
}

#[derive(Clone, Copy, Debug, Serialize)]
pub(crate) struct Plan {
    pub(crate) frames: usize,
    pub(crate) checkpoints: usize,
    pub(crate) peak_mib: u64,
}
impl Plan {
    pub(crate) fn new(grid: u32, root: bool, cap: u64) -> Result<Self, String> {
        let fixed = fixed_mib(grid, root);
        let slots = if root {
            cache_slots(grid)
        } else {
            child_slots(grid)
        };
        let desired = if root {
            match grid {
                128 => 8,
                192 => 6,
                256 => 4,
                320 => 3,
                _ => 2,
            }
        } else {
            1
        };
        let units = cap.saturating_sub(fixed) / pair_mib(grid);
        if units < 2 {
            return Err(format!(
                "{grid}³ 至少需要约 {} MiB 可用显存，当前预算 {cap} MiB，请降低精度或减少独立模拟层",
                minimum_mib(grid, root)
            ));
        }
        // When constrained, keep most of the ring for immediate playback but
        // leave enough space to resume at least one segment when possible.
        let checkpoints = desired.min(
            (units / 12)
                .max(units.saturating_sub(slots as u64) / 3)
                .max(u64::from(units >= 7)),
        );
        let frames = slots.min((units - checkpoints * 3) as usize) & !1;
        let peak_mib = fixed + (frames as u64 + 3 * checkpoints) * pair_mib(grid);
        Ok(Self {
            frames,
            checkpoints: checkpoints as usize,
            peak_mib,
        })
    }
}
impl Plan {
    pub(crate) fn limit_large_checkpoints(&mut self, grid: u32, root: bool, available: u64) {
        let playback = playback_mib(grid, root, self.frames);
        let extra = (available / 2).saturating_sub(playback);
        self.checkpoints = self.checkpoints.min((extra / state_mib(grid)) as usize);
        self.peak_mib = playback + self.checkpoints as u64 * state_mib(grid);
    }
    /// Share discretionary memory proportionally. Keep two playback frames
    /// per concurrent solver even when a single unrestricted ring would fit.
    pub(crate) fn shared(grid: u32, root: bool, cap: u64, pending: usize) -> Result<Self, String> {
        if pending == 0 {
            return Self::new(grid, root, cap);
        }
        let own = minimum_mib(grid, root);
        let child = minimum_mib(grid, false);
        let all = own + pending as u64 * child;
        if cap < all {
            return Err(format!(
                "{grid}³ 的 {} 个并发模拟至少需要约 {all} MiB 可用显存，当前预算 {cap} MiB，请降低精度或隐藏部分流体层",
                pending + 1
            ));
        }
        let need = Self::new(grid, root, UNLIMITED)?.peak_mib - own;
        let others = (Self::new(grid, false, UNLIMITED)?.peak_mib - child) * pending as u64;
        let share = (cap - all).min(need + others) * need / (need + others).max(1);
        Self::new(grid, root, own + share)
    }
}
