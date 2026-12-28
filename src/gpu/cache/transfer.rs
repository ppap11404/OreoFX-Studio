// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use std::io::{Cursor, Read};
use wgpu::*;

impl Gpu {
    fn copy_fields(src: [&Texture; 3], dst: [&Texture; 3], e: &mut CommandEncoder) {
        for (a, b) in src.into_iter().zip(dst) {
            e.copy_texture_to_texture(a.as_image_copy(), b.as_image_copy(), a.size());
        }
    }
    fn gpu_checkpoint(&self, tag: Tag) -> bool {
        let c = &self.cache;
        if c.gpu_slots.get() == 0 {
            return false;
        }
        let mut entries = c.gpu.borrow_mut();
        if entries.iter().any(|e| e.tag == tag) {
            return true;
        }
        let textures = if entries.len() == c.gpu_slots.get() {
            c.store.lock().stats.evictions += 1;
            entries.pop_front().unwrap().textures
        } else {
            let scope = self.device.push_error_scope(ErrorFilter::OutOfMemory);
            let textures = std::array::from_fn(|_| {
                self.device.create_texture(&TextureDescriptor {
                    label: Some("Full-precision solver checkpoint"),
                    size: c.vel.size(),
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: TextureDimension::D3,
                    format: TextureFormat::Rgba16Float,
                    usage: TextureUsages::COPY_SRC | TextureUsages::COPY_DST,
                    view_formats: &[],
                })
            });
            if pollster::block_on(scope.pop()).is_some() {
                drop(textures);
                c.gpu_slots.set(entries.len());
                c.store.lock().stats.last_error =
                    Some(format!("显存紧张，检查点容量已调整为 {}", entries.len()));
                if entries.is_empty() {
                    return false;
                }
                c.store.lock().stats.evictions += 1;
                entries.pop_front().unwrap().textures
            } else {
                textures
            }
        };
        let mut e = self.device.create_command_encoder(&Default::default());
        Self::copy_fields(c.fields(tag.frame), textures.each_ref(), &mut e);
        self.queue.submit([e.finish()]);
        entries.push_back(Checkpoint { tag, textures });
        c.store.lock().stats.gpu_writes += 1;
        true
    }

    // Reuse the normal readback buffer slab by slab. A 384³ state is 1296 MiB,
    // larger than a single legal buffer on many devices. Every row is aligned.
    fn slabs(
        &self,
        tag: Tag,
        mut active: impl FnMut() -> bool,
        mut visit: impl FnMut(
            TexelCopyTextureInfo<'_>,
            TexelCopyBufferLayout,
            Extent3d,
            u64,
        ) -> Result<(), String>,
    ) -> Result<(), String> {
        let layer = u64::from(self.grid).pow(2) * 8;
        let depth = (self.staging.size() / layer).max(1) as u32;
        let layout = TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(self.grid * 8),
            rows_per_image: Some(self.grid),
        };
        for t in self.cache.fields(tag.frame) {
            for z in (0..self.grid).step_by(depth as usize) {
                if !active() {
                    return Err("已取消模拟".into());
                }
                let mut target = t.as_image_copy();
                target.origin.z = z;
                let mut size = t.size();
                size.depth_or_array_layers = depth.min(self.grid - z);
                visit(
                    target,
                    layout,
                    size,
                    layer * u64::from(size.depth_or_array_layers),
                )?;
            }
        }
        Ok(())
    }
    fn download(
        &self,
        tag: Tag,
        active: &mut dyn FnMut() -> bool,
        mut sink: impl FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        self.slabs(tag, active, |tex, layout, size, bytes| {
            let mut e = self.device.create_command_encoder(&Default::default());
            e.copy_texture_to_buffer(
                tex,
                TexelCopyBufferInfo {
                    buffer: &self.staging,
                    layout,
                },
                size,
            );
            self.queue.submit([e.finish()]);
            sink(&self.read_map(&self.staging, bytes)?)
        })
    }
    fn compact(
        &self,
        tag: Tag,
        active: &mut dyn FnMut() -> bool,
        sink: &mut dyn FnMut(&[u8]) -> Result<(), String>,
    ) -> Result<(), String> {
        let mut encoder = bricks::Encoder::new(tag.grid);
        self.download(tag, active, |bytes| encoder.push(bytes, sink))?;
        encoder.finish()
    }
    fn upload_state(
        &self,
        tag: Tag,
        active: &mut dyn FnMut() -> bool,
        source: &mut dyn Read,
    ) -> Result<(), String> {
        let mut source = bricks::Decoder::new(tag.grid, source);
        let mut slab = Vec::new();
        self.slabs(tag, active, |tex, layout, size, bytes| {
            slab.resize(bytes as usize, 0);
            source.read_exact(&mut slab).map_err(|e| e.to_string())?;
            self.queue.write_texture(tex, &slab, layout, size);
            // Commit the pending upload and bound wgpu's staging memory. In
            // particular cancellation must not leave a multi-GB staging queue.
            self.queue.submit([]);
            self.device
                .poll(PollType::wait_indefinitely())
                .map_err(|e| e.to_string())?;
            Ok(())
        })
    }

    pub(super) fn save(
        &self,
        tag: Tag,
        manual: bool,
        pin: bool,
        active: &mut dyn FnMut() -> bool,
    ) -> Result<(), String> {
        let gpu = self.gpu_checkpoint(tag);
        let mut a = self.cache.store.lock();
        let config = a.config;
        let to_ram = (manual || config.auto_ram) && config.ram_mib * MIB >= tag.bytes();
        let to_disk = config.disk_mib * MIB >= tag.disk_bytes(pin);
        if !to_ram && !to_disk {
            if pin || (manual && !gpu) {
                return Err("当前预算没有可用的检查点空间，请提高 ram_mib 或 disk_mib".into());
            }
            if config.disk_mib > 0 {
                return Err(format!(
                    "此精度的磁盘检查点需要至少 {} MiB",
                    tag.bytes() / MIB + 1
                ));
            }
            return Ok(());
        }
        // When both are enabled keep one host readback. A durable pin need
        // not block eviction of the fast host copy as well.
        let mut in_ram = a.ram.iter().position(|e| e.tag == tag);
        if to_ram && in_ram.is_none() {
            match a.trim_ram(config.ram_mib * MIB, tag.bytes()) {
                Ok(()) => {
                    let mut data = Vec::new();
                    self.compact(tag, active, &mut |chunk| {
                        data.try_reserve(chunk.len()).map_err(|e| e.to_string())?;
                        data.extend_from_slice(chunk);
                        Ok(())
                    })?;
                    data.shrink_to_fit();
                    a.trim_ram(config.ram_mib * MIB, data.len() as u64)?;
                    a.ram.push_back(Saved {
                        tag,
                        data,
                        pinned: false,
                    });
                    a.stats.ram_writes += 1;
                    in_ram = Some(a.ram.len() - 1);
                }
                Err(e) if !to_disk => return Err(e),
                Err(_) => {}
            }
        }
        if to_disk {
            let Archive {
                ram, disk, stats, ..
            } = &mut *a;
            let disk = disk.as_mut().ok_or("磁盘缓存未启用")?;
            let new = !disk.contains(tag);
            stats.evictions += disk.write(tag, pin, config.disk_mib, |sink| {
                if let Some(i) = in_ram {
                    for chunk in ram[i].data.chunks(8 * MIB as usize) {
                        if !active() {
                            return Err("已取消模拟".into());
                        }
                        sink(chunk)?;
                    }
                    Ok(())
                } else {
                    self.compact(tag, active, sink)
                }
            })?;
            if new {
                stats.disk_writes += 1;
            }
        } else if pin && let Some(i) = in_ram {
            a.ram[i].pinned = true;
        }
        Ok(())
    }
    pub(super) fn restore(&self, tag: Tag, active: &mut dyn FnMut() -> bool) -> Result<(), String> {
        let cache = &self.cache;
        let mut e = self.device.create_command_encoder(&Default::default());
        let mut entries = cache.gpu.borrow_mut();
        let mut a = cache.store.lock();
        if let Some(i) = entries.iter().position(|s| s.tag == tag) {
            let hot = entries.remove(i).unwrap();
            Self::copy_fields(hot.textures.each_ref(), cache.fields(tag.frame), &mut e);
            entries.push_back(hot);
            a.stats.gpu_restores += 1;
        } else if let Some(i) = a.ram.iter().position(|s| s.tag == tag) {
            self.upload_state(tag, active, &mut Cursor::new(a.ram[i].data.as_slice()))?;
            let s = a.ram.remove(i).unwrap();
            a.ram.push_back(s);
            a.stats.ram_restores += 1;
        } else {
            let disk = a.disk.as_mut().ok_or("未找到匹配的检查点")?;
            disk.read(tag, |file| self.upload_state(tag, active, file))?;
            a.stats.disk_restores += 1;
        }
        // Restore the exact ping-pong side, then regenerate the quantized frame
        // with the original shader. Scratch fields are wholly overwritten by
        // predict, divergence and the Jacobi iterations at the following step.
        let g = self.grid / 4;
        self.capture[tag.frame % self.capture.len()].dispatch(&mut e, g, g);
        self.queue.submit([e.finish()]);
        Ok(())
    }
}
