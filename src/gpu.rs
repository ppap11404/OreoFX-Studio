// SPDX-License-Identifier: GPL-3.0-only

pub(crate) mod cache;
mod compose;
mod exchange;
mod solver;
mod probe;
#[cfg(test)]
mod tests;
use crate::{
    field::{Field, VELOCITY_BYTES},
    project::GRIDS,
};
use std::collections::{HashMap, VecDeque};
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Solver,
    Analytic,
    Volume,
}

use crate::project::Project;
use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::time::Instant;
use wgpu::*;
// Even size preserves the solver's ping-pong parity on wrap.
pub fn cache_slots(grid: u32) -> usize {
    match grid {
        512 => 2,
        384 => 6,
        320 => 12,
        256 => 32,
        192 => 48,
        _ => 96,
    }
}
pub fn memory_gib(grid: u32) -> f32 {
    cache::budget::Plan::new(grid, true, u64::MAX)
        .unwrap()
        .peak_mib as f32
        / 1024.
}
fn child_slots(grid: u32) -> usize {
    cache_slots(grid).min(match grid {
        384 => 2,
        320 => 4,
        _ => 12,
    })
}
fn peak_children(p: &Project) -> usize {
    let active = |s: &&crate::layers::Layer| {
        s.solver() && p.stack.active(&s.strip) && s.strip.start < p.frames
    };
    let spans = p
        .stack
        .layers
        .iter()
        .filter(active)
        .map(|s| (s.strip.start, s.strip.last(p.frames)))
        .collect::<Vec<_>>();
    let local = spans
        .iter()
        .map(|(t, _)| spans.iter().filter(|(a, b)| a <= t && t <= b).count())
        .max()
        .unwrap_or(0);
    p.stack
        .hold
        .as_ref()
        .map_or(local, |h| local.max(peak_children(&h.baseline)))
}
pub fn estimate(p: &Project, grid: u32) -> f32 {
    let peak = peak_children(p);
    let child = cache::budget::Plan::new(grid, false, u64::MAX)
        .unwrap()
        .peak_mib as f32
        / 1024.;
    memory_gib(grid) + child * peak as f32
}
const MAX: u64 = 1024 * 1024 * 4;

struct Kernel {
    pipe: ComputePipeline,
    group: BindGroup,
}
impl Kernel {
    fn dispatch(&self, e: &mut CommandEncoder, x: u32, z: u32) {
        let mut pass = e.begin_compute_pass(&ComputePassDescriptor::default());
        pass.set_pipeline(&self.pipe);
        pass.set_bind_group(0, &self.group, &[]);
        pass.dispatch_workgroups(x, x, z);
    }
}
#[derive(Default)]
pub struct Pool {
    store: Arc<cache::Store>,
    inner: std::sync::Mutex<Option<Gpu>>,
    waiting: std::sync::atomic::AtomicUsize,
}
pub type Shared = std::sync::Arc<Pool>;
impl std::ops::Deref for Pool {
    type Target = std::sync::Mutex<Option<Gpu>>;
    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}
impl Pool {
    pub fn create(&self, grid: u32) -> Result<Gpu, String> {
        Gpu::build(grid, self.store.clone(), 0)
    }
    pub fn create_for(&self, p: &Project) -> Result<Gpu, String> {
        let children = peak_children(p);
        if children == 0 {
            self.create(p.grid)
        } else {
            Gpu::build(p.grid, self.store.clone(), children)
        }
    }
    pub fn acquire(&self) -> std::sync::MutexGuard<'_, Option<Gpu>> {
        match self.inner.lock() {
            Ok(mut g) => {
                // A failed readback or a lost device also invalidates child
                // solvers. Never pass it on to another AI request.
                if g.as_ref().is_some_and(|gpu| gpu.failed.load(std::sync::atomic::Ordering::Acquire)) {
                    drop(g.take());
                }
                g
            },
            Err(poisoned) => {
                // A plugin or renderer may have unwound while borrowing the
                // shared device. Discard it before allowing the next job.
                let mut guard = poisoned.into_inner();
                drop(guard.take());
                self.inner.clear_poison();
                guard
            }
        }
    }
    pub fn wanted(&self) -> bool {
        self.waiting.load(std::sync::atomic::Ordering::Relaxed) > 0
    }
    pub fn request(&self) -> Result<std::sync::MutexGuard<'_, Option<Gpu>>, String> {
        use std::sync::atomic::Ordering::Relaxed;
        self.waiting.fetch_add(1, Relaxed);
        let result = Ok(self.acquire());
        self.waiting.fetch_sub(1, Relaxed);
        result
    }
}
#[derive(Clone)]
struct Allocation {
    store: Arc<cache::Store>,
    failed: Arc<std::sync::atomic::AtomicBool>,
    basis: [u8; 32],
    root: bool,
    pending: usize,
}
pub struct Gpu {
    pub name: String,
    pub grid: u32,
    device: Device,
    failed: Arc<std::sync::atomic::AtomicBool>,
    queue: Queue,
    uniform: Buffer,
    obstacles: Buffer,
    mask: RefCell<crate::mesh::Mask>,
    mask_key: RefCell<Option<(Vec<crate::mesh::Collider>, usize, u16, Option<[u8;32]>)>>,
    output: Buffer,
    strands: Buffer,
    discharge: Texture,
    staging: Buffer,
    snapshots: Vec<[Texture; 2]>,
    uploaded: RefCell<Option<(crate::vdb::Clip, usize)>>,
    profiles: Buffer,
    coarse: Buffer,
    coarse_pass: [Kernel; 2],
    wet: Buffer,
    probe: probe::Probe,
    auto_exchange: RefCell<Option<probe::AutoExchange>>,
    lattice: Buffer,
    channel_inputs: Buffer,
    field: RefCell<Field>,
    liquids: RefCell<crate::liquid::Pool>,
    children: RefCell<HashMap<u32, Box<Gpu>>>,
    recent: RefCell<Recent>,
    predict: [Kernel; 2],
    rk_predict: [Kernel; 2],
    correct: [Kernel; 2],
    adv: [[Kernel; 2]; 2],
    div: Kernel,
    jac: [Kernel; 2],
    project: Kernel,
    capture: Vec<Kernel>,
    gather: Vec<Kernel>,
    fine_page: Buffer,
    fine_work: Buffer,
    launch_fine: Kernel,
    fine_ranks:Buffer,
    compact_fine:Kernel,
    selected_bricks:Cell<u32>,
    scan_front:[Kernel;2],
    launch_front:Kernel,
    resolve_front:[Kernel;2],
    active_front:Cell<Option<(usize,u32)>>,
    refine: Vec<Kernel>,
    pub(crate) active_bricks: Cell<u32>,
    incident: Kernel,
    diffuse: Kernel,
    scatter_extra:[Kernel;2],
    scatter_pair:[Texture;2],
    render: Vec<[Kernel; 2]>,
    blur: Kernel,
    composite: Kernel,
    cache: cache::Cache,
    cached: RefCell<Option<Project>>,
    ready: Cell<usize>,
}
#[derive(Default)]
struct Recent {
    project: Option<Project>,
    width: u32,
    images: VecDeque<(usize, Vec<u8>)>,
}
impl Drop for Gpu {
    fn drop(&mut self) {
        // Before releasing the root pool, drain queued work that may still own
        // textures (e.g. after cancelling a seek before the first readback).
        if self.snapshots.len() > self.capture.len() && !std::thread::panicking() {
            let _ = self.device.poll(PollType::wait_indefinitely());
        }
    }
}
fn smaller_cache(n: usize) -> Option<usize> {
    (n > 2).then(|| ((n / 2) & !1).max(2))
}
impl Gpu {
    pub fn resident_capacity(&self) -> usize {
        self.capture.len()
    }
    pub fn new(grid: u32) -> Result<Self, String> {
        Self::build(grid, Default::default(), 0)
    }
    pub fn suitable(&self, p: &Project) -> bool {
        !self.failed.load(std::sync::atomic::Ordering::Acquire)
            && self.grid == p.grid && self.cache.fits(peak_children(p), self.grid)
    }
    fn build(grid: u32, store: Arc<cache::Store>, pending: usize) -> Result<Self, String> {
        if !GRIDS.contains(&grid) {
            return Err("模拟精度不受支持".into());
        }
        let instance = Instance::new(InstanceDescriptor {
            backends: Backends::PRIMARY,
            memory_budget_thresholds: MemoryBudgetThresholds {
                for_resource_creation: Some(93),
                ..Default::default()
            },
            ..InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&RequestAdapterOptions {
            power_preference: PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        let info = adapter.get_info();
        let name = format!("{} · {:?}", info.name, info.backend);
        let (device, queue) = {
            let limits = solver::limits(grid, &adapter.limits())?;
            if grid >= 512 {
                solver::large_grid(grid, pending, cache::budget::probe(&info))?;
            }
            pollster::block_on(adapter.request_device(&DeviceDescriptor {
                required_limits: limits,
                ..Default::default()
            }))
        }
        .map_err(|e| e.to_string())?;
        let failed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let on_lost = failed.clone();
        device.set_device_lost_callback(move |_, _| {
            on_lost.store(true, std::sync::atomic::Ordering::Release);
        });
        store.device(&info);
        let basis = cache::Cache::signature(grid, &info);
        Self::create(
            grid,
            name,
            device,
            queue,
            Allocation {
                store,
                failed,
                basis,
                root: true,
                pending,
            },
        )
    }
    fn create(
        grid: u32,
        name: String,
        device: Device,
        queue: Queue,
        alloc: Allocation,
    ) -> Result<Self, String> {
        let reserve_vdb = alloc.root;
        let mut plan = alloc.store.plan(grid, reserve_vdb, alloc.pending)?;
        let mut slots = plan.frames;
        let initial = if reserve_vdb {
            cache_slots(grid)
        } else {
            child_slots(grid)
        };
        loop {
            // An invalid texture created after an allocation failure can also
            // produce validation errors on dependent bindings. Keep validation
            // errors visible whenever memory was not the underlying cause.
            let errors = device.push_error_scope(ErrorFilter::Validation);
            let memory = device.push_error_scope(ErrorFilter::OutOfMemory);
            let result = Self::allocate(
                grid,
                name.clone(),
                device.clone(),
                queue.clone(),
                alloc.clone(),
                plan,
            );
            let shortage = pollster::block_on(memory.pop());
            let validation = pollster::block_on(errors.pop());
            if shortage.is_none() {
                if let Some(error) = validation {
                    return Err(error.to_string());
                }
                let mut gpu = result?;
                if slots < initial {
                    gpu.name.push_str(&format!(" · 已缩减缓存至 {slots} 帧"));
                }
                return Ok(gpu);
            }
            drop(result);
            let _ = device.poll(PollType::wait_indefinitely());
            slots = smaller_cache(slots).ok_or_else(|| {
                format!("{grid}³ 显存不足，请降低预览或输出精度，或减少同时运行的独立流体层")
            })?;
            plan.frames = slots;
            plan.checkpoints = 0;
            plan.peak_mib = cache::budget::playback_mib(grid, reserve_vdb, slots);
        }
    }
    fn allocate(
        grid: u32,
        name: String,
        device: Device,
        queue: Queue,
        alloc: Allocation,
        plan: cache::budget::Plan,
    ) -> Result<Self, String> {
        let reserve_vdb = alloc.root;
        let slots = plan.frames;
        let module = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Volume"),
            source: ShaderSource::Wgsl(
                include_str!("volume.wgsl")
                    .replace("// SOLVER_VOLUME", include_str!("gpu/solver.wgsl"))
                    .replace("// CROWN_VOLUME", include_str!("crown.wgsl"))
                    .replace("// VAPOR_VOLUME", include_str!("vapor.wgsl"))
                    .replace("// PROCEDURAL_VOLUME", include_str!("procedural.wgsl"))
                    .replace("PROC_WORDS", &crate::procedural::WORDS.to_string())
                    .replace("FLOW_RES", &crate::field::RES.to_string())
                    .replace("GRID_SIZE", &grid.to_string())
                    .replace("STAGE_WORDS", &crate::project::STAGE_WORDS.to_string())
                    .into(),
            ),
        });
        let buf = |size, usage| {
            device.create_buffer(&BufferDescriptor {
                label: None,
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let uniform = buf(
            crate::project::UNIFORM_WORDS as u64 * 16,
            BufferUsages::UNIFORM | BufferUsages::COPY_DST,
        );
        let obstacles = buf(
            4 + u64::from(grid).pow(3) * 9 / 8,
            BufferUsages::STORAGE | BufferUsages::COPY_DST,
        );
        let output = buf(2 * MAX, BufferUsages::STORAGE | BufferUsages::COPY_SRC);
        let profiles = buf(
            4 * MAX,
            BufferUsages::STORAGE | BufferUsages::COPY_SRC | BufferUsages::COPY_DST,
        );
        let wet = buf(
            VELOCITY_BYTES + 16,
            BufferUsages::STORAGE | BufferUsages::COPY_DST,
        );
        let lattice=buf(crate::procedural::BUFFER_BYTES, BufferUsages::STORAGE|BufferUsages::COPY_DST);
        let channel_inputs=buf(crate::field::INJECTION_BYTES, BufferUsages::STORAGE|BufferUsages::COPY_DST);
        let coarse = buf(
            VELOCITY_BYTES,
            BufferUsages::STORAGE | BufferUsages::COPY_SRC,
        );
        let staging = buf(
            6 * MAX + VELOCITY_BYTES + 16,
            BufferUsages::COPY_DST | BufferUsages::MAP_READ,
        );
        let strands = buf(4 * MAX, BufferUsages::STORAGE | BufferUsages::COPY_DST);
        let dim = crate::electric::LIGHT_SIZE;
        let discharge = device.create_texture(&TextureDescriptor {
            label: Some("Arc radiance"),
            size: Extent3d {
                width: dim,
                height: dim,
                depth_or_array_layers: dim,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D3,
            format: TextureFormat::R8Unorm,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let glow_volume = discharge.create_view(&Default::default());
        let scalar = || buf(u64::from(grid).pow(3) * 4, BufferUsages::STORAGE);
        let pressures = [scalar(), scalar()];
        let divergence = scalar();
        let sampler = device.create_sampler(&SamplerDescriptor {
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            ..Default::default()
        });
        let lighting = buf(4 * MAX, BufferUsages::STORAGE);
        let blurred = buf(4 * MAX, BufferUsages::STORAGE);
        let repeat = device.create_sampler(&SamplerDescriptor {
            mag_filter: FilterMode::Linear,
            min_filter: FilterMode::Linear,
            address_mode_u: AddressMode::Repeat,
            address_mode_v: AddressMode::Repeat,
            address_mode_w: AddressMode::Repeat,
            ..Default::default()
        });
        let texture = |dim: u32, format: TextureFormat| {
            device.create_texture(&TextureDescriptor {
                label: None,
                size: Extent3d {
                    width: dim,
                    height: dim,
                    depth_or_array_layers: dim,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: TextureDimension::D3,
                format,
                usage: TextureUsages::TEXTURE_BINDING
                    | TextureUsages::STORAGE_BINDING
                    | TextureUsages::COPY_SRC
                    | TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let tex = |dim, format| texture(dim, format).create_view(&Default::default());
        let flow = || tex(grid, TextureFormat::Rgba16Float);
        let vel = flow();
        let tmp = flow();
        let inks = [flow(), flow()];
        let history = [flow(), flow()];
        let predicted = flow();
        let transported = flow();
        let volume_noise = tex(128, TextureFormat::Rgba8Unorm);
        // These three quarter-resolution fields together cost 3/8 byte per
        // source voxel. With the pressure, velocity, dye, trajectory and mask
        // this totals 77.5 B/voxel (78 reserved by cache::budget).
        let medium = tex(grid / 4, TextureFormat::Rgba16Float);
        let rays = tex(grid / 4, TextureFormat::Rgba16Float);
        let irradiance = tex(grid / 4, TextureFormat::Rgba16Float);
        // Every cached slot binds a different pair of textures but executes
        // identical code. Reuse the pipeline and its inferred group layout.
        let pipelines = RefCell::new(HashMap::new());
        let variant = |name: &'static str, advanced: bool, entries: &[(u32, BindingResource)]| {
            let pipe = pipelines
                .borrow_mut()
                .entry((name, advanced))
                .or_insert_with(|| {
                    device.create_compute_pipeline(&ComputePipelineDescriptor {
                        label: Some(name),
                        layout: None,
                        module: &module,
                        entry_point: Some(name),
                        compilation_options: PipelineCompilationOptions {
                            constants: if advanced { &[("HIGH_ORDER", 1.)] } else { &[] },
                            ..Default::default()
                        },
                        cache: None,
                    })
                })
                .clone();
            let group = device.create_bind_group(&BindGroupDescriptor {
                label: Some(name),
                layout: &pipe.get_bind_group_layout(0),
                entries: &entries
                    .iter()
                    .map(|(binding, r)| BindGroupEntry {
                        binding: *binding,
                        resource: r.clone(),
                    })
                    .collect::<Vec<_>>(),
            });
            Kernel { pipe, group }
        };
        let kernel =
            |name: &'static str, entries: &[(u32, BindingResource)]| variant(name, false, entries);
        use BindingResource::{Sampler as S, TextureView as T};
        let init = kernel("bake", &[(9, T(&volume_noise))]);
        let mut init_cmd = device.create_command_encoder(&Default::default());
        init.dispatch(&mut init_cmd, 32, 32);
        queue.submit([init_cmd.finish()]);
        let predict = [0, 1].map(|i| {
            kernel(
                "predict",
                &[
                    (20, obstacles.as_entire_binding()),
                    (1, S(&sampler)),
                    (2, T(&vel)),
                    (3, T(&inks[i])),
                    (5, T(&predicted)),
                    (4, T(&transported)),
                ],
            )
        });
        // Use the next history and temporary velocity textures before they
        // become outputs. This BFECC leg needs no new dense 3D allocations.
        let rk_predict = [0, 1].map(|i| {
            kernel(
                "rkPredict",
                &[
                    (0,uniform.as_entire_binding()),
                    (20, obstacles.as_entire_binding()),
                    (1, S(&sampler)),
                    (2, T(&vel)),
                    (3, T(&inks[i])),
                    (5, T(&history[1 - i])),
                    (4, T(&tmp)),
                ],
            )
        });
        let correct = [0, 1].map(|i| {
            kernel(
                "correct",
                &[
                    (0, uniform.as_entire_binding()),
                    (20, obstacles.as_entire_binding()),
                    (1, S(&sampler)),
                    (2, T(&vel)),
                    (3, T(&inks[i])),
                    (14, T(&history[1 - i])),
                    (16, T(&tmp)),
                    (5, T(&predicted)),
                    (4, T(&transported)),
                ],
            )
        });
        let adv = [0, 1].map(|i| {
            [false, true].map(|high| {
                variant(
                    "advect",
                    high,
                    &[
                        (28, wet.as_entire_binding()),
                        (31, lattice.as_entire_binding()),
                        (32, channel_inputs.as_entire_binding()),
                        (15,divergence.as_entire_binding()),
                        (20, obstacles.as_entire_binding()),
                        (0, uniform.as_entire_binding()),
                        (1, S(&sampler)),
                        (2, T(&vel)),
                        (3, T(&inks[i])),
                        (4, T(&tmp)),
                        (5, T(&inks[1 - i])),
                        (14, T(&predicted)),
                        (16, T(&transported)),
                        (17, T(&history[i])),
                        (18, T(&history[1 - i])),
                        (10, T(&volume_noise)),
                        (11, S(&repeat)),
                    ],
                )
            })
        });
        let div = kernel(
            "divergence",
            &[
                (20, obstacles.as_entire_binding()),
                (2, T(&tmp)),
                (7, pressures[0].as_entire_binding()),
                (15, divergence.as_entire_binding()),
            ],
        );
        let jac = [0, 1].map(|i| {
            kernel(
                "jacobi",
                &[
                    (20, obstacles.as_entire_binding()),
                    (6, pressures[i].as_entire_binding()),
                    (7, pressures[1 - i].as_entire_binding()),
                    (15, divergence.as_entire_binding()),
                ],
            )
        });
        let project = kernel(
            "project",
            &[
                (20, obstacles.as_entire_binding()),
                (2, T(&tmp)),
                (4, T(&vel)),
                (6, pressures[0].as_entire_binding()),
            ],
        );
        // Capture density, heat and advected tracers once. Render-only edits reuse these fields.
        let coarse_pass = [0, 1].map(|i| {
            kernel(
                "sampleFlow",
                &[
                    (1, S(&sampler)),
                    (2, T(&vel)),
                    (24, coarse.as_entire_binding()),
                    (3, T(&inks[1 - i])),
                ],
            )
        });
        let mut snapshots = Vec::new();
        let probe={
            let buffer=buf(probe::BYTES,BufferUsages::STORAGE|BufferUsages::COPY_SRC|BufferUsages::COPY_DST);
            let passes=[0usize,1].map(|i|kernel("probeGas",&[
                (0,uniform.as_entire_binding()),(1,S(&sampler)),(2,T(&vel)),(3,T(&inks[1-i])),
                (6,pressures[0].as_entire_binding()),(17,T(&history[1-i])),(33,buffer.as_entire_binding())
            ]));
            probe::Probe {samples:buffer,passes}
        };
        let mut capture = Vec::new();
        let fine_page = buf(
            cache::budget::fine_bytes(grid),
            BufferUsages::STORAGE | BufferUsages::COPY_DST | BufferUsages::COPY_SRC,
        );
        let fine_work = buf(12, BufferUsages::STORAGE | BufferUsages::INDIRECT | BufferUsages::COPY_SRC);
        let fine_ranks=buf((4096+2)*4,BufferUsages::STORAGE|BufferUsages::COPY_DST);
        let scan_front=[0usize,1].map(|i|kernel("scanFront",&[
            (3,T(&inks[i])),(17,T(&history[i])),
            (15,divergence.as_entire_binding()),(29,fine_page.as_entire_binding())
        ]));
        let launch_front=kernel("launchFront",&[
            (29,fine_page.as_entire_binding()),(30,fine_work.as_entire_binding())
        ]);
        let resolve_front=[0usize,1].map(|i|kernel("resolveFront",&[
            (0,uniform.as_entire_binding()),(1,S(&sampler)),(2,T(&vel)),(3,T(&inks[i])),
            (15,divergence.as_entire_binding()),(17,T(&history[i])),
            (20,obstacles.as_entire_binding()),(29,fine_page.as_entire_binding())
        ]));
        let launch_fine = kernel(
            "launchFine",
            &[
                (29, fine_page.as_entire_binding()),
                (30, fine_work.as_entire_binding()),
                (35, fine_ranks.as_entire_binding()),
            ],
        );
        let compact_fine=kernel("compactFine",&[
            (29,fine_page.as_entire_binding()),(35,fine_ranks.as_entire_binding())
        ]);
        let mut refine = Vec::new();
        let mut gather = Vec::new();
        let incident = kernel(
            "incident",
            &[
                (0, uniform.as_entire_binding()),
                (1, S(&sampler)),
                (25, T(&medium)),
                (22, T(&glow_volume)),
                (4, T(&rays)),
            ],
        );
        let diffuse = kernel(
            "diffuse",
            &[
                (0, uniform.as_entire_binding()),
                (1, S(&sampler)),
                (25, T(&medium)),
                (26, T(&rays)),
                (4, T(&irradiance)),
            ],
        );
        let scatter_extra=[(&irradiance,&rays),(&rays,&irradiance)].map(|(read,write)|kernel(
            "diffuseFar",&[(0,uniform.as_entire_binding()),(1,S(&sampler)),(25,T(&medium)),(26,T(read)),(4,T(write))]
        ));
        let scatter_pair=[rays.texture().clone(),irradiance.texture().clone()];
        let mut render = Vec::new();
        for i in 0..slots + usize::from(reserve_vdb) {
            let pair = [
                texture(grid, TextureFormat::Rgba8Unorm),
                texture(grid, TextureFormat::Rgba8Unorm),
            ];
            let [sample, motion] = pair.each_ref().map(|t| t.create_view(&Default::default()));
            snapshots.push(pair);
            // Reserve the last pair for externally baked volumes. Never overwrite solver history.
            if i < slots {
                capture.push(kernel(
                    "snapshot",
                    &[
                        (3, T(&inks[1 - i % 2])),
                        (9, T(&sample)),
                        (17, T(&history[1 - i % 2])),
                        (19, T(&motion)),
                    ],
                ));
            }
            refine.push(kernel(
                "resolveFine",
                &[
                    (1, S(&sampler)),
                    (3, T(&sample)),
                    (17, T(&motion)),
                    (10, T(&volume_noise)),
                    (11, S(&repeat)),
                    (29, fine_page.as_entire_binding()),
                ],
            ));
            gather.push(kernel(
                "gather",
                &[
                    (0, uniform.as_entire_binding()),
                    (29, fine_page.as_entire_binding()),
                    (35, fine_ranks.as_entire_binding()),
                    (1, S(&sampler)),
                    (3, T(&sample)),
                    (17, T(&motion)),
                    (4, T(&medium)),
                ],
            ));
            render.push([false, true].map(|high| {
                variant(
                    "render",
                    high,
                    &[
                        (0, uniform.as_entire_binding()),
                        (1, S(&sampler)),
                        (3, T(&sample)),
                        (17, T(&motion)),
                        (10, T(&volume_noise)),
                        (11, S(&repeat)),
                        (12, lighting.as_entire_binding()),
                        (8, output.as_entire_binding()),
                        (21, strands.as_entire_binding()),
                        (22, T(&glow_volume)),
                        (23, profiles.as_entire_binding()),
                        (27, T(&irradiance)),
                        (29, fine_page.as_entire_binding()),
                    ],
                )
            }));
        }
        let blur = kernel(
            "blur_x",
            &[
                (0, uniform.as_entire_binding()),
                (12, lighting.as_entire_binding()),
                (13, blurred.as_entire_binding()),
            ],
        );
        let composite = kernel(
            "composite",
            &[
                (0, uniform.as_entire_binding()),
                (12, lighting.as_entire_binding()),
                (13, blurred.as_entire_binding()),
                (8, output.as_entire_binding()),
            ],
        );
        Ok(Self {
            name,
            grid,
            device,
            failed: alloc.failed.clone(),
            queue,
            uniform,
            obstacles,
            mask: RefCell::new(crate::mesh::Mask::bake(None, grid as usize, 0, 30)),
            mask_key: RefCell::new(None),
            output,
            strands,
            discharge,
            staging,
            snapshots,
            profiles,
            coarse,
            coarse_pass,
            wet,
            probe,
            auto_exchange:RefCell::default(),
            lattice,
            channel_inputs,
            uploaded: RefCell::default(),
            field: RefCell::default(),
            liquids: RefCell::default(),
            children: RefCell::default(),
            recent: RefCell::default(),
            predict,
            rk_predict,
            correct,
            adv,
            div,
            jac,
            project,
            capture,
            gather,
            fine_page,
            fine_work,
            launch_fine,
            fine_ranks,
            compact_fine,
            selected_bricks:Cell::new(0),
            scan_front,
            launch_front,
            resolve_front,
            active_front:Cell::new(None),
            refine,
            active_bricks: Cell::new(0),
            incident,
            diffuse,
            scatter_extra,
            scatter_pair,
            render,
            blur,
            composite,
            cache: cache::Cache::new(
                alloc,
                plan,
                vel.texture().clone(),
                inks.map(|t| t.texture().clone()),
                history.map(|t| t.texture().clone()),
            ),
            ready: Cell::new(0),
            cached: RefCell::new(None),
        })
    }
    pub fn cached_frames(&self, p: &Project) -> usize {
        if self
            .cached
            .borrow()
            .as_ref()
            .is_some_and(|x| x.same_simulation(p))
        {
            self.ready.get()
        } else {
            0
        }
    }
    pub fn clear_cache(&self) {
        self.reset_live();
        self.auto_exchange.replace(None);
        self.active_front.set(None);
        self.active_bricks.set(0);
        self.selected_bricks.set(0);
        self.cache.clear();
        self.recent.replace(Recent::default());
        self.uploaded.replace(None);
        self.field.borrow_mut().clear();
        self.children.borrow_mut().clear();
    }
    // Select a source-local start before callers iterate skipped output frames.
    pub fn prepare(&self, p: &Project, first: usize) {
        if p.grid != self.grid || !p.solver() || first >= p.frames {
            return;
        }
        let base = &p.stack.base;
        if !p.stack.active(base) {
            return;
        }
        let start = if p.stack.simple() {
            Some(first)
        } else {
            Self::exposures(p, first)
                .into_keys()
                .filter(|&t| base.covers(t, p.frames))
                .map(|t| base.source_time(t, p.frames))
                .min()
        };
        if let Some(start) = start {
            if self.cached_frames(p) == 0 {
                self.field.borrow_mut().clear();
            }
            // Any failure here can only cost a cache miss. A later
            // frame_checked rechecks validity before using any state.
            let _ = self.seek(p, start, false, &mut || true);
        }
    }
    pub fn frame(&self, p: &Project, i: usize, width: u32) -> Result<Vec<u8>, String> {
        self.frame_checked(p, i, width, || true)
    }
    /// A single composited output frame can require thousands of skipped
    /// simulation steps. Check for cancellation inside those steps as well.
    pub fn frame_checked(
        &self,
        p: &Project,
        i: usize,
        width: u32,
        mut active: impl FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        if self.failed.load(std::sync::atomic::Ordering::Acquire) {
            return Err("显卡会话已失效，请重新发起任务以重建 GPU 资源".into());
        }
        if p.grid != self.grid {
            return Err("请切换至工程指定的模拟精度".into());
        }
        if width > 1024 || width % 8 != 0 {
            return Err("画面边长必须是 8 的倍数且不超过 1024".into());
        }
        if let Some(current)=self.current_exchange(p,&mut active)? {
            return self.frame_checked(&current,i,width,&mut active as &mut dyn FnMut()->bool);
        }
        if let Some(hold) = &p.stack.hold
            && width > 0
            && hold.any(i)
        {
            let mut baseline = (*hold.baseline).clone();
            // Resolve at the requested precision/view. The baseline's material,
            // transform tracks, seed, shutter and compositing remain immutable.
            baseline.grid = p.grid;
            baseline.scene.faces = p.scene.faces;
            baseline.scene.view = p.scene.view;
            baseline.scene.reverse = p.scene.reverse;
            let old =
                self.frame_checked(&baseline, i, width, &mut active as &mut dyn FnMut() -> bool)?;
            if hold.full(i) {
                return Ok(old);
            }
            let mut edited = p.clone();
            edited.stack.hold = None;
            let mut new =
                self.frame_checked(&edited, i, width, &mut active as &mut dyn FnMut() -> bool)?;
            hold.combine(i, width, &old, &mut new);
            return Ok(new);
        }
        if width > 0 && !p.finish.simple() {
            let mut inner = p.clone();
            inner.finish = crate::finish::Finish::default();
            let (first,last)=p.finish_span.unwrap_or((p.first,p.last));
            return p.finish.process(i, first, last, width, |t, w| {
                self.frame_checked(&inner, t, w, &mut active as &mut dyn FnMut() -> bool)
            });
        }
        if width > 0
            && p.stage.is_none()
            && let Some(env) = &p.environment
            && env.contact > 0.
        {
            let mut inner = p.clone();
            Arc::make_mut(inner.environment.as_mut().unwrap()).contact = 0.;
            let mut pixels =
                self.frame_checked(&inner, i, width, &mut active as &mut dyn FnMut() -> bool)?;
            env.shadow(width as usize, &mut pixels);
            return Ok(pixels);
        }
        // Render each exposure with the matching collision surfaces, smoke
        // profile and model animation. Resolve the full image only afterwards.
        if width > 0 && p.simulation.is_some() && (p.stack.post != Default::default()
            || p.stack.loop_blend != 0 || p.stack.backwards) {
            let mut inner = p.clone();
            inner.stack.post = Default::default();
            inner.stack.loop_blend = 0;
            inner.stack.backwards = false;
            let mut output = Vec::new();
            let mut total = 0.;
            for (t, w) in Self::exposures(p,i) {
                if w<=0. {continue}
                let mut rgba = self.frame_checked(&inner, t, width, &mut active as &mut dyn FnMut()->bool)?;
                p.stack.post.apply(width,t as f32,&mut rgba);
                total+=w;
                if output.is_empty(){output=rgba;}else{crate::post::mix(&mut output,&rgba,w/total);}
            }
            return Ok(output);
        }
        if let Some(stage) = &p.stage {
            let mut optical = false;
            let passthrough = p.simulation.is_some() && stage.all_mounts().next().is_none()
                && width>0 && stage.output != crate::bench::Output::Models;
            let pixels = stage.assemble(p,i,width,|inner,f|{
                if passthrough {
                    let mut q=inner.clone();
                    q.view.record=true;
                    optical=true;
                    self.frame_checked(&q, f, width, &mut active as &mut dyn FnMut() -> bool)
                }else{
                    self.frame_checked(inner, f, width, &mut active as &mut dyn FnMut() -> bool)
                }
            })?;
            if stage.output == crate::bench::Output::Models {
                return Ok(pixels);
            }
            let field=self.field.borrow();
            return crate::fx_render::composite(p,i,width,pixels,&mut active,optical.then_some(&field));
        }
        if !p.stack.simple() {
            let pixels = self.composed(p, i, width, &mut active)?;
            return crate::fx_render::composite(p,i,width,pixels,&mut active,Some(&self.field.borrow()));
        }
        self.children.borrow_mut().clear();
        self.uploaded.replace(None);
        self.recent.replace(Recent::default());
        let mut field = self.field.borrow_mut();
        field.clear();
        field.stage_clip = p.stage_clip.clone();
        let mut sample = p.evaluated(i);
        sample.view.record =
            width > 0 && (p.shading.show_sparks || p.simulation.is_some() || p.view.record) && (p.shading.show_smoke || p.shading.show_fire);
        let mode = if p.solver() {
            Mode::Solver
        } else {
            Mode::Analytic
        };
        if mode == Mode::Solver {
            if width == 0 && i < self.cached_frames(p) {
                return Ok(Vec::new());
            }
            self.seek(p, i, false, &mut active)?;
            for k in self.cached_frames(p)..i {
                if !active() {
                    return Err("已取消模拟".into());
                }
                self.raw(
                    p,
                    k,
                    0,
                    &p.evaluated(k),
                    mode,
                    &mut field,
                    1.,
                    false,
                    &mut active,
                )?;
            }
        }
        if !active() {
            return Err("已取消模拟".into());
        }
        let pixels = self.raw(
            p, i, width, &sample, mode, &mut field, 1., false, &mut active,
        )?;
        crate::fx_render::composite(p, i, width, pixels, &mut active,Some(&field))
    }

    #[allow(clippy::too_many_arguments)]
    fn raw(
        &self,
        p: &Project,
        i: usize,
        width: u32,
        sample: &Project,
        mode: Mode,
        field: &mut Field,
        opacity: f32,
        flow: bool,
        active: &mut dyn FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        // A standalone dome is a function of time only. Seeking it does not
        // read or invalidate the cached fluid field of a different project.
        if mode == Mode::Analytic
            && p.orb.enabled
            && !p.shading.show_fire
            && !p.shading.show_smoke
            && !p.shading.show_sparks
            && !p.fx.wave
            && !p.electric.enabled
        {
            if width == 0 {
                return Ok(Vec::new());
            }
            let mut pixels = vec![0; (width * width * 4) as usize];
            crate::orb::draw_layer(sample, p, i, width, &mut pixels, field);
            return Ok(pixels);
        }
        let ready = self.cached_frames(p);
        let slots = self.capture.len();
        let advance = mode == Mode::Solver && i == ready;
        if mode == Mode::Solver && width > 0 && (i + slots < ready || i < self.cache.floor.get()) {
            return Err("请从头重新计算已移出缓存的帧".into());
        }
        if mode == Mode::Solver && i > ready {
            return Err(format!("缺少模拟帧 {ready}"));
        }
        if !advance && width == 0 {
            return Ok(vec![]);
        }
        let start = Instant::now();
        let mut e = self.device.create_command_encoder(&Default::default());
        let meshes = p.scene.enabled().cloned().collect::<Vec<_>>();
        let barriers=crate::colliders::Obstacles::gas(p);
        let time = if meshes.iter().any(|m| m.animated()) || barriers.as_ref().is_some_and(|b|b.animated()) {
            i
        } else {
            0
        };
        let key = (!meshes.is_empty()||barriers.is_some()).then_some((meshes, time, p.fps,barriers.as_ref().map(|b|b.stamp())));
        if *self.mask_key.borrow() != key {
            let mut mask = crate::mesh::Mask::composite(
                key.as_ref().map_or(&[], |k| k.0.as_slice()),
                self.grid as usize,
                i,
                p.fps,
                barriers.is_some(),
            );
            if let Some(b)=barriers{b.raster(&mut mask,i)?;}
            self.stage_upload("碰撞网格", || {
                self.queue
                    .write_buffer(&self.obstacles, 0, bytemuck::cast_slice(&mask.words));
            })?;
            self.mask.replace(mask);
            self.mask_key.replace(key);
        }
        let uniforms = sample.uniforms(i, width);
        let adaptive=advance&&i>0&&sample.fluid.advanced&&sample.fluid.front>0.;
        let front_readback=adaptive&&width>0;
        self.stage_upload("流体参数", || {
            self.queue
                .write_buffer(&self.uniform, 0, bytemuck::cast_slice(&uniforms));
            if advance {
                if uniforms[uniforms.len() - crate::procedural::WORDS][3] > 0. {
                    let cells = crate::procedural::lattice(p, i);
                    self.queue
                        .write_buffer(&self.lattice, 0, bytemuck::cast_slice(&cells));
                }
                if let Some(bank) = &p.channels {
                    self.queue
                        .write_buffer(&self.channel_inputs, 0, bytemuck::cast_slice(&bank.upload(i)));
                } else {
                    self.queue.write_buffer(&self.channel_inputs, 0, &[0; 4]);
                }
                if let Some(wet) = p.exchange.as_ref().and_then(|link| link.injection(i)) {
                    self.queue
                        .write_buffer(&self.wet, 0, bytemuck::cast_slice(&wet));
                } else {
                    self.queue.write_buffer(&self.wet, 0, &[0; 16]);
                }
            }
        })?;
        if advance {
            let g = self.grid / 4;
            if i > 0 {
                if sample.fluid.advanced {
                    if adaptive {
                        e.clear_buffer(&self.fine_page,0,Some(4));
                        self.scan_front[i%2].dispatch(&mut e,g,g);
                        self.launch_front.dispatch(&mut e,1,1);
                        let mut pass=e.begin_compute_pass(&Default::default());
                        let k=&self.resolve_front[i%2];
                        pass.set_pipeline(&k.pipe);
                        pass.set_bind_group(0,&k.group,&[]);
                        pass.dispatch_workgroups_indirect(&self.fine_work,0);
                    }
                    self.rk_predict[i % 2].dispatch(&mut e, g, g);
                    self.correct[i % 2].dispatch(&mut e, g, g);
                } else {
                    self.predict[i % 2].dispatch(&mut e, g, g);
                }
            }
            self.adv[i % 2][usize::from(sample.fluid.advanced)].dispatch(&mut e, g, g);
            self.div.dispatch(&mut e, g, g);
            for j in 0..match self.grid {
                128 => 12,
                192 => 16,
                256 => 20,
                320 => 24,
                512 => 36,
                _ => 28,
            } {
                self.jac[j % 2].dispatch(&mut e, g, g);
            }
            self.project.dispatch(&mut e, g, g);
            if flow {
                let dim=crate::field::RES as u32 / 4;
                self.coarse_pass[i % 2].dispatch(&mut e, dim, dim);
            }
            self.capture[i % slots].dispatch(&mut e, g, g);
        }
        let bytes = u64::from(width).pow(2) * 4;
        let electric = sample.electric.active();
        let transfer = if electric { 2 * bytes } else { bytes };
        let optical = if sample.view.record { 4 * bytes } else { 0 };
        let velocity = if flow && advance { VELOCITY_BYTES } else { 0 };
        let fine = width > 0
            && mode != Mode::Analytic
            && sample.fluid.advanced
            && sample.fluid.refinement > 0.;
        let read=transfer+optical+velocity+if fine{8}else{0};
        if front_readback {
            e.copy_buffer_to_buffer(&self.fine_page,0,&self.staging,read,4);
        }
        if width > 0 {
            // A ray owns its entire profileOut word. The scene's nearest
            // surface in that ray's coordinates is consumed before the
            // normal optical history overwrites it, with no cross-ray read.
            if let Some(clip) = &sample.stage_clip {
                let z = clip.words(width, sample.view.origin, sample.view.scale)?;
                self.stage_upload("场景深度", || {
                    self.queue
                        .write_buffer(&self.profiles, 0, bytemuck::cast_slice(&z));
                })?;
            }
            if electric {
                let mut map = crate::electric::raster(sample, p, i, width);
                if field.has_profiles() && sample.electric.occlusion > 0. {
                    for (index, pair) in map.strands.iter_mut().enumerate() {
                        for k in [0, 2] {
                            if pair[k] > 0. {
                                let z = sample.view.origin + sample.view.scale * pair[k + 1];
                                pair[k] *= field
                                    .transmission(index % width as usize, index / width as usize, z)
                                    .powf(sample.electric.occlusion);
                            }
                        }
                    }
                }
                self.stage_upload("电弧与散射", || {
                    self.queue
                        .write_buffer(&self.strands, 0, bytemuck::cast_slice(&map.strands));
                    if sample.electric.scatter > 0. {
                        let dim = crate::electric::LIGHT_SIZE;
                        self.queue.write_texture(
                            self.discharge.as_image_copy(),
                            &map.field,
                            TexelCopyBufferLayout {
                                offset: 0,
                                bytes_per_row: Some(dim),
                                rows_per_image: Some(dim),
                            },
                            self.discharge.size(),
                        );
                    }
                })?;
            }
            let index = if mode == Mode::Volume {
                slots
            } else {
                i % slots
            };
            let high = mode != Mode::Analytic && sample.fluid.advanced;
            if high {
                let b = self.grid / 16;
                if fine {
                    e.clear_buffer(&self.fine_page, 0, Some(4));
                    e.clear_buffer(&self.fine_ranks,0,None);
                }
                self.gather[index].dispatch(&mut e, b, b);
                if fine {
                    self.launch_fine.dispatch(&mut e, 1, 1);
                    self.compact_fine.dispatch(&mut e,b,b);
                    let mut pass = e.begin_compute_pass(&Default::default());
                    pass.set_pipeline(&self.refine[index].pipe);
                    pass.set_bind_group(0, &self.refine[index].group, &[]);
                    pass.dispatch_workgroups_indirect(&self.fine_work, 0);
                }
                self.incident.dispatch(&mut e, b, b);
                self.diffuse.dispatch(&mut e, b, b);
                if sample.fluid.scattering>0. {
                    let extra=sample.fluid.scatter_passes.saturating_sub(1);
                    for j in 0..extra { self.scatter_extra[j as usize %2].dispatch(&mut e,b,b); }
                    if extra%2==1 {
                        let [from,to]=&self.scatter_pair;
                        e.copy_texture_to_texture(from.as_image_copy(),to.as_image_copy(),from.size());
                    }
                }
            }
            self.render[index][usize::from(high)].dispatch(&mut e, width / 8, 1);
            self.blur.dispatch(&mut e, width / 8, 1);
            self.composite.dispatch(&mut e, width / 8, 1);
            e.copy_buffer_to_buffer(&self.output, 0, &self.staging, 0, transfer);
        }
        if optical > 0 {
            e.copy_buffer_to_buffer(&self.profiles, 0, &self.staging, transfer, optical);
        }
        if velocity > 0 {
            e.copy_buffer_to_buffer(&self.coarse, 0, &self.staging, transfer + optical, velocity);
        }
        if fine {
            e.copy_buffer_to_buffer(
                &self.fine_page,
                0,
                &self.staging,
                transfer + optical + velocity,
                4,
            );
            e.copy_buffer_to_buffer(&self.fine_work,0,&self.staging,transfer+optical+velocity+4,4);
        }
        self.queue.submit([e.finish()]);
        if width == 0 && velocity == 0 {
            if advance {
                self.recorded(p, i, &uniforms, active)?;
            }
            // Avoid a long backlog of heavyweight submissions on a 512³ seek.
            let sync = (i + 1).is_multiple_of(if self.grid >= 512 { 2 } else { 12 });
            if sync {
                self.device
                    .poll(PollType::wait_indefinitely())
                    .map_err(|e| e.to_string())?;
            }
            self.timed(start, width, advance, sync, false);
            return Ok(vec![]);
        }
        let mut bytes = self.read_map(
            &self.staging,
            read + if front_readback{4}else{0},
        )?;
        if front_readback {
            let offset=bytes.len()-4;
            self.active_front.set(Some((i,u32::from_le_bytes(bytes[offset..].try_into().unwrap()))));
            bytes.truncate(offset);
        }else if advance {self.active_front.set(None)}
        if fine {
            let offset = bytes.len() - 8;
            self.active_bricks
                .set(u32::from_le_bytes(bytes[offset..offset+4].try_into().unwrap()));
            self.selected_bricks.set(u32::from_le_bytes(bytes[offset+4..].try_into().unwrap()));
            crate::output::audit::refinement(i,self.active_bricks.get(),self.selected_bricks.get());
            bytes.truncate(offset);
        } else if width > 0 {
            self.selected_bricks.set(0);
            self.active_bricks.set(0)
        }
        if advance {
            self.recorded(p, i, &uniforms, active)?;
        }
        if velocity > 0 {
            let v = bytemuck::cast_slice::<u8, [f32; 4]>(&bytes[(transfer + optical) as usize..])
                .to_vec();
            field.record(i, v, sample.view.model);
            bytes.truncate((transfer + optical) as usize);
        }
        if width == 0 {
            self.timed(start, width, advance, true, false);
            return Ok(Vec::new());
        }
        if optical > 0 {
            field.profile(
                width,
                sample.view.origin,
                sample.view.scale,
                opacity,
                bytes.split_off(transfer as usize),
            );
        }
        crate::orb::draw_layer(
            sample,
            p,
            i,
            width,
            &mut bytes[..(width * width * 4) as usize],
            field,
        );
        crate::sparks::draw(
            sample,
            i,
            width,
            &uniforms,
            &mut bytes,
            &self.mask.borrow(),
            field,
        );
        if electric {
            let len = bytes.len() / 2;
            let (rgba, values) = bytes.split_at_mut(len);
            let core = values
                .chunks_exact(4)
                .map(|b| f32::from_ne_bytes(b.try_into().unwrap()))
                .collect::<Vec<_>>();
            crate::electric::composite(sample.electric, width, &core, rgba);
            bytes.truncate(len);
        }
        self.timed(
            start,
            width,
            advance,
            true,
            mode == Mode::Solver && !advance,
        );
        Ok(bytes)
    }

}

impl Gpu {
    pub(crate) fn exchange(
        &self,
        p: &mut Project,
        options: crate::liquid::coupling::Exchange,
        active: &mut dyn FnMut() -> bool,
    ) -> Result<serde_json::Value, String> {
        if self.grid != p.grid {
            return Err("请在工程网格精度下烘焙".into());
        }
        let enabled=RefCell::new(active);
        let active=||enabled.borrow_mut()();
        let result = crate::liquid::coupling::solve(
            p,
            options,
            |source, end, capture| {
                self.reset_live();
                let mut field = Field::default();
                for t in 0..=end {
                    if !active() {
                        return Err("烟火与液体耦合已取消".into());
                    }
                    self.raw(
                        source,
                        t,
                        0,
                        &source.evaluated(t),
                        Mode::Solver,
                        &mut field,
                        1.,
                        true,
                        &mut || active(),
                    )?;
                    capture(t, field.samples(t).ok_or("缺少求解器的速度和热量样本")?);
                    field.clear();
                }
                Ok(())
            },
            &active,
        );
        self.reset_live();
        result
    }
}
