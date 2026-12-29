// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use serde_json::{Value, json};

#[derive(Default, Serialize, Clone, Copy)]
struct Average {
    samples: usize,
    ms: f64,
}
impl Average {
    fn add(&mut self, ms: f64, n: usize) {
        if !(ms > 0. && ms.is_finite()) || n == 0 {
            return;
        }
        let ratio = n as f64 / (self.samples.min(64) + n) as f64;
        self.ms += (ms / n as f64 - self.ms) * ratio;
        self.samples += n;
    }
}

#[derive(Default, Serialize)]
pub(super) struct Timings {
    simulation: Average,
    playback_at_512: Average,
    mixed: Average,
    // Normalize combined work by pixel footprint and covered solver steps.
    // This remains useful when an animation never issued a simulation-only
    // readback or an isolated playback draw.
    #[serde(skip)]
    mixed_factor: f64,
}
fn baseline(grid: u32) -> (f64, f64) {
    let scale = grid as f64 / 128.;
    (3.2 * scale.powf(3.25), 8. * scale)
}
impl Gpu {
    pub(in crate::gpu) fn timed(
        &self,
        start: Instant,
        width: u32,
        advance: bool,
        waited: bool,
        hit: bool,
    ) {
        let mut a = self.cache.store.lock();
        if hit {
            a.stats.playback_hits += 1;
        }
        let times = a.timings.entry(self.grid).or_default();
        let (mut n, mut ms) = self.cache.pending.get();
        n += advance as usize;
        ms += start.elapsed().as_secs_f64() * 1000.;
        if !waited {
            self.cache.pending.set((n, ms));
            return;
        }
        self.cache.pending.set((0, 0.));
        if width == 0 {
            times.simulation.add(ms, n);
        } else if n == 0 {
            times
                .playback_at_512
                .add(ms * (512. / f64::from(width)).powi(2), 1);
        } else {
            let (sim, draw) = baseline(self.grid);
            let expected = n as f64 * sim + draw * (f64::from(width) / 512.).powi(2);
            let weight = n as f64 / (n + times.mixed.samples.min(64)) as f64;
            times.mixed_factor += (ms / expected - times.mixed_factor) * weight;
            times.mixed.add(ms, n);
        }
    }
}
impl Pool {
    fn probe_if_needed(&self) {
        if !self.store.lock().probed {
            let memory = budget::detect();
            let mut a = self.store.lock();
            a.memory = memory;
            a.probed = true;
        }
    }

    pub(crate) fn cache_status(
        &self,
        gpu: Option<&Gpu>,
        p: &Project,
        start: usize,
        count: usize,
        pinned: bool,
    ) -> Value {
        self.probe_if_needed();
        let a = self.store.lock();
        let mut items = std::collections::BTreeMap::new();
        let mut index = |tag: Tag, level: &str, pin: bool| {
            let item = items
                .entry((tag.grid, tag.frame, tag.key))
                .or_insert_with(|| {
                    json!({
                        "id":tag.name(),"grid":tag.grid,"frame":tag.frame,
                        "gpu":false,"ram":false,"disk":false,"pinned":false
                    })
                });
            item[level] = json!(true);
            if pin {
                item["pinned"] = json!(true);
            }
        };
        let mut live = Value::Null;
        let mut gpu_mib = 0;
        if let Some(g) = gpu {
            let mut account = |g: &Gpu, root: bool| {
                let v = g.cache.gpu.borrow();
                gpu_mib += budget::playback_mib(g.grid, root, g.capture.len())
                    + v.len() as u64 * state_mib(g.grid);
                for state in v.iter() {
                    index(state.tag, "gpu", false);
                }
            };
            account(g, true);
            for child in g.children.borrow().values() {
                account(child, false);
            }
            let matches = g.cached_frames(p);
            live = json!({
                "device":g.name,"grid":g.grid,"capacity":g.capture.len(),
                "advection":g.field.try_borrow().ok().map(|f|json!({
                    "grid":crate::field::RES,"frames":f.history_frames(),"capacity":crate::field::HISTORY,
                    "sample_bytes":f.history_frames() as u64 *crate::field::VELOCITY_BYTES
                })),
                "refinement":{"bricks":g.active_bricks.get(),"capacity":budget::fine_cap(g.grid),"effective_grid":g.grid*2,
                "allocated_bricks":g.selected_bricks.get(),"priority_limited":g.active_bricks.get()>g.selected_bricks.get(),
                "fallback":g.active_bricks.get()>0&&g.selected_bricks.get()==0,"allocated_bytes":budget::fine_bytes(g.grid)},
                "combustion_front":g.active_front.get().map(|(frame,n)|json!({
                    "source_frame":frame,"active_bricks":n,"total_bricks":(g.grid/4).pow(3),
                    "samples_per_voxel":8,"max_samples":n as u64*512
                })),
                "checkpoint_capacity":g.cache.gpu_slots.get(),
                "resident":(matches>0).then(||[g.cache.floor.get(),matches-1]),
                "can_continue":matches>0&&g.cache.live.get(),
                "children":g.children.borrow().len()
            });
        }
        for item in &a.ram {
            index(item.tag, "ram", item.pinned);
        }
        if let Some(d) = &a.disk {
            for (tag, lock) in d.tags() {
                index(tag, "disk", lock);
            }
            for tag in d.corrupt() {
                index(tag, "disk_corrupt", false);
            }
        }
        let list = items
            .into_values()
            .filter(|x| !pinned || x["pinned"] == true)
            .collect::<Vec<_>>();
        let total = list.len();
        let disk_used = a.disk.as_ref().map_or(0, Disk::used);
        let disk_pinned = a.disk.as_ref().map_or(0, Disk::locked);
        let cap = a.cap();
        json!({
            "ok":true,"config":a.config,"gpu":live,"memory_at_device_open":a.memory,
            "effective_vram_limit_mib":(cap!=budget::UNLIMITED).then_some(cap),
            "checkpoint_format":{"layout":"8x8x8 bricks","codec":"empty/sign-mask/channel-shuffle/deflate","lossless":true,
               "ram_unpacked_bytes":a.ram.iter().map(|e|e.tag.bytes()).sum::<u64>(),
               "disk_unpacked_bytes":a.disk.as_ref().map_or(0,|d|d.tags().map(|(t,_)|t.bytes()).sum::<u64>())},
            "usage":{"vram_estimate_mib":(gpu.is_some()||a.reserved==0).then_some(gpu_mib),"vram_planned_mib":a.reserved,
                "ram_bytes":a.ram_used(),"ram_pinned_bytes":a.ram_locked(),
                "disk_bytes":disk_used,"disk_pinned_bytes":disk_pinned},
            "disk_directory":a.disk.as_ref().map(|_|disk::DIR),
            "project_checkpoint_mib":state_mib(p.grid),
            "stats":a.stats,"timings_ms":a.timings,
            "total":total,"start":start,
            "checkpoints":list.into_iter().skip(start).take(count).collect::<Vec<_>>()
        })
    }
}

fn demand(p: &Project, first: usize, last: usize) -> (usize, usize, usize, usize, usize) {
    let mut active = vec![false; p.frames];
    for frame in first..=last {
        for t in Gpu::exposures(p, frame).into_keys() {
            active[t] = true;
        }
    }
    let mut layers = vec![0; p.frames];
    let mut images = 0;
    let mut steps = 0;
    let mut base_end = 0;
    let mut base_start = p.frames;
    let mut count = |strip: &crate::layers::Strip, frames: usize, solver: bool, base: bool| {
        let local = strip.source_times(p.frames, frames);
        let mut end = 0;
        for (t, &visible) in active.iter().enumerate() {
            if visible && strip.covers(t, p.frames) {
                images += 1;
                if solver {
                    end = end.max(local[t] + 1);
                    if !base {
                        layers[t] += 1;
                    } else {
                        base_start = base_start.min(local[t]);
                    }
                }
            }
        }
        steps += end;
        if base {
            base_end = end;
        }
    };
    if p.stack.base_active() {
        count(&p.stack.base, p.frames, p.solver(), true);
    }
    for layer in &p.stack.layers {
        if !p.stack.active(&layer.strip) {
            continue;
        }
        match &layer.content {
            crate::layers::Content::Effect(q) => count(&layer.strip, q.frames, q.solver(), false),
            crate::layers::Content::Jet(_) => {}
            _ => count(&layer.strip, p.frames, false, false),
        }
    }
    (
        steps,
        images,
        layers.into_iter().max().unwrap_or_default(),
        base_start,
        base_end,
    )
}
fn plans(grid: u32, children: usize, cap: u64) -> Option<(Plan, u64)> {
    let root = Plan::shared(grid, true, cap, children).ok()?;
    let mut peak = root.peak_mib;
    for left in (0..children).rev() {
        peak += Plan::shared(grid, false, cap.saturating_sub(peak), left)
            .ok()?
            .peak_mib;
    }
    Some((root, peak))
}
impl Pool {
    pub(crate) fn render_estimate(
        &self,
        gpu: Option<&Gpu>,
        p: &Project,
        first: usize,
        last: usize,
    ) -> Value {
        self.probe_if_needed();
        let a = self.store.lock();
        let cap = a.cap();
        let grid = p.grid;
        let (cold, images, active_children, base_first, base_end) = demand(p, first, last);
        // create_for reserves the maximum overlap across the whole project.
        // A short output range can touch fewer layers, but it still opens
        // the same device and must fit the same working set.
        let children = super::super::peak_children(p);
        let optimal = plans(grid, children, budget::UNLIMITED).unwrap();
        let selected = plans(grid, children, cap);
        let suggested = crate::project::GRIDS
            .into_iter()
            .rev()
            .find(|&g| g <= grid && plans(g, children, cap).is_some());
        let minimum =
            budget::minimum_mib(grid, true) + budget::minimum_mib(grid, false) * children as u64;
        let mut reused = 0;
        if let Some(g) = gpu
            && g.grid == grid
            && base_end > 0
        {
            let ready = g.cached_frames(p);
            if ready > 0
                && base_first >= g.cache.floor.get()
                && (g.cache.live.get() || ready >= base_end)
            {
                reused = ready.min(base_end);
            }
            let mut candidates = a
                .tags()
                .filter(|t| t.grid == grid && t.frame <= base_first)
                .collect::<Vec<_>>();
            candidates.extend(
                g.cache
                    .gpu
                    .borrow()
                    .iter()
                    .map(|s| s.tag)
                    .filter(|t| t.frame <= base_first),
            );
            let mut chain = Chain::default();
            if let Some(limit) = candidates.iter().map(|t| t.frame + 1).max()
                && limit > reused
                && chain.through(g.cache.basis, p, limit, &mut || true).is_ok()
            {
                reused = reused.max(
                    candidates
                        .into_iter()
                        .filter(|t| chain.steps[t.frame] == t.key)
                        .map(|t| t.frame + 1)
                        .max()
                        .unwrap_or(0),
                );
            }
        }
        let steps = cold.saturating_sub(reused);
        let count = (last + 1 - first) * p.scene.faces;
        let renders = images.max(last + 1 - first) * p.scene.faces;
        let empty = Timings::default();
        let t = a.timings.get(&grid).unwrap_or(&empty);
        let (sim, draw) = baseline(grid);
        let factor = if t.mixed.samples > 0 {
            t.mixed_factor
        } else {
            1.
        };
        let ms_sim = if t.simulation.samples > 0 {
            t.simulation.ms
        } else {
            sim * factor
        };
        let ms_draw = if t.playback_at_512.samples > 0 {
            t.playback_at_512.ms
        } else {
            draw * factor
        };
        let calibrated = (steps == 0 || t.simulation.samples > 0) && t.playback_at_512.samples > 0;
        let source_px = p.size * p.finish.supersample.min(1024 / p.size).max(1);
        let exposures = if p.finish.temporal > 0. { 3 } else { 1 };
        let liquid = p
            .stack
            .layers
            .iter()
            .filter(|l| p.stack.active(&l.strip))
            .filter_map(|l| match &l.content {
                crate::layers::Content::Liquid(q)
                    if q.hydro.engine != crate::liquid::Engine::Sph =>
                {
                    Some((52 * (q.hydro.grid as u64).pow(3) + 2 * 56000 * 80 + 64).div_ceil(MIB))
                }
                _ => None,
            })
            .max()
            .unwrap_or(0);
        let seconds = (ms_sim * steps as f64
            + ms_draw * (renders * exposures) as f64 * (source_px as f64 / 512.).powi(2))
            / 1000.;
        let quality = if calibrated {
            "sampled"
        } else if t.simulation.samples > 0 || t.playback_at_512.samples > 0 {
            "partial"
        } else if t.mixed.samples > 0 {
            "mixed"
        } else {
            "heuristic"
        };
        json!({
            "ok":true,"grid":grid,"size":p.size,"faces":p.scene.faces,"range":[first,last],
            "output_images":count,"rgba_output_mib":(4*count as u64*(p.size as u64).pow(2)).div_ceil(MIB),
            "layer_samples":renders,"source_px":source_px,"max_exposures":exposures,"liquid_buffers_mib":liquid,
            "total_planned_mib":selected.map(|s|s.1+liquid),"solver_steps_cold":cold,"solver_steps":steps,"reused_steps":reused,
            "peak_independent_solvers":children,"active_independent_solvers":active_children,
            "checkpoint_mib":state_mib(grid),
            "vram_mib":{"minimum":minimum,"unrestricted":optimal.1,"planned":selected.map(|s|s.1),
                "budget":(cap!=budget::UNLIMITED).then_some(cap)},
            "fits":(cap!=budget::UNLIMITED).then_some(selected.is_some_and(|s|s.1+liquid<=cap)),
            "suggested_grid":suggested,"base_plan":selected.map(|s|s.0),
            "estimated_seconds":(seconds*1000.).ceil()/1000.,
            "calibration":quality,"timings_ms":t,
            "notes":"方向共享基础模拟。显存含液体缓冲，额外驱动开销不计。时长估算不含流体输运、角色光栅化、体素、缓存传输和编码。"
        })
    }
}
