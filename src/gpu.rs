// SPDX-License-Identifier: GPL-3.0-only

use crate::project::GRIDS;
use crate::project::Project;
use std::cell::{Cell, RefCell};
use std::sync::mpsc;
use wgpu::*;
// Even size preserves the solver's ping-pong parity on wrap.
pub fn cache_slots(grid: u32) -> usize {
    match grid {
        320 => 12,
        256 => 32,
        192 => 48,
        _ => 96,
    }
}
pub fn memory_gib(grid: u32) -> f32 {
    // Eight RGBA16F fields, two pressure buffers, divergence, snapshots and scratch.
    ((76 + cache_slots(grid) * 8) as f64 * (grid as f64).powi(3) / 1073741824. + 0.075) as f32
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
pub struct Gpu {
    pub name: String,
    pub grid: u32,
    device: Device,
    queue: Queue,
    uniform: Buffer,
    obstacles: Buffer,
    mask: RefCell<crate::mesh::Mask>,
    mask_key: RefCell<Option<(Vec<crate::mesh::Collider>, usize, u16)>>,
    output: Buffer,
    strands: Buffer,
    discharge: Texture,
    staging: Buffer,
    predict: [Kernel; 2],
    adv: [Kernel; 2],
    div: Kernel,
    jac: [Kernel; 2],
    project: Kernel,
    capture: Vec<Kernel>,
    render: Vec<Kernel>,
    blur: Kernel,
    composite: Kernel,
    cached: RefCell<Option<Project>>,
    ready: Cell<usize>,
}
impl Gpu {
    pub fn new(grid: u32) -> Result<Self, String> {
        if !GRIDS.contains(&grid) {
            return Err("模拟精度不受支持".into());
        }
        let instance = Instance::new(InstanceDescriptor {
            backends: Backends::PRIMARY,
            ..InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&RequestAdapterOptions {
            power_preference: PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?;
        let info = adapter.get_info();
        let name = format!("{} · {:?}", info.name, info.backend);
        let (device, queue) =
            pollster::block_on(adapter.request_device(&DeviceDescriptor::default()))
                .map_err(|e| e.to_string())?;
        let module = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("Volume"),
            source: ShaderSource::Wgsl(
                include_str!("volume.wgsl")
                    .replace("// CROWN_VOLUME", include_str!("crown.wgsl"))
                    .replace("// VAPOR_VOLUME", include_str!("vapor.wgsl"))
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
        let staging = buf(2 * MAX, BufferUsages::COPY_DST | BufferUsages::MAP_READ);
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
        let tex = |dim: u32, format: TextureFormat| {
            device
                .create_texture(&TextureDescriptor {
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
                    usage: TextureUsages::TEXTURE_BINDING | TextureUsages::STORAGE_BINDING,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let flow = || tex(grid, TextureFormat::Rgba16Float);
        let vel = flow();
        let tmp = flow();
        let inks = [flow(), flow()];
        let history = [flow(), flow()];
        let predicted = flow();
        let transported = flow();
        let volume_noise = tex(128, TextureFormat::Rgba8Unorm);
        let kernel = |name: &str, entries: &[(u32, BindingResource)]| {
            let pipe = device.create_compute_pipeline(&ComputePipelineDescriptor {
                label: Some(name),
                layout: None,
                module: &module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            });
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
        let adv = [0, 1].map(|i| {
            kernel(
                "advect",
                &[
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
        let mut capture = Vec::new();
        let mut render = Vec::new();
        for i in 0..cache_slots(grid) {
            let sample = tex(grid, TextureFormat::Rgba8Unorm);
            let motion = tex(grid, TextureFormat::Rgba8Unorm);
            capture.push(kernel(
                "snapshot",
                &[
                    (3, T(&inks[1 - i % 2])),
                    (9, T(&sample)),
                    (17, T(&history[1 - i % 2])),
                    (19, T(&motion)),
                ],
            ));
            render.push(kernel(
                "render",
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
                ],
            ));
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
            queue,
            uniform,
            obstacles,
            mask: RefCell::new(crate::mesh::Mask::bake(None, grid as usize, 0, 30)),
            mask_key: RefCell::new(None),
            output,
            strands,
            discharge,
            staging,
            predict,
            adv,
            div,
            jac,
            project,
            capture,
            render,
            blur,
            composite,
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
        self.cached.replace(None);
        self.ready.set(0);
    }
    // Before sequential traversal, rewind only if the requested start was evicted.
    pub fn prepare(&self, p: &Project, first: usize) {
        if self.cached_frames(p) > first + self.capture.len() {
            self.clear_cache();
        }
    }
    pub fn frame(&self, p: &Project, i: usize, width: u32) -> Result<Vec<u8>, String> {
        if p.grid != self.grid {
            return Err("请切换至工程指定的模拟精度".into());
        }
        // A standalone dome is a function of time only. Seeking it does not
        // read or invalidate the cached fluid field of a different project.
        if p.orb.enabled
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
            crate::orb::draw(&p.evaluated(i), p, i, width, &mut pixels);
            return Ok(pixels);
        }
        let ready = self.cached_frames(p);
        let slots = self.capture.len();
        if width > 0 && i + slots < ready {
            return Err("请从头重新计算已移出缓存的帧".into());
        }
        if i < ready && width == 0 {
            return Ok(vec![]);
        }
        if i > ready {
            return Err(format!("缺少模拟帧 {ready}"));
        }
        let mut e = self.device.create_command_encoder(&Default::default());
        let meshes = p.scene.enabled().cloned().collect::<Vec<_>>();
        let time = if meshes.iter().any(|m| m.animated()) {
            i
        } else {
            0
        };
        let key = (!meshes.is_empty()).then_some((meshes, time, p.fps));
        if *self.mask_key.borrow() != key {
            let mask = crate::mesh::Mask::scene(
                key.as_ref().map_or(&[], |k| k.0.as_slice()),
                self.grid as usize,
                i,
                p.fps,
            );
            self.queue
                .write_buffer(&self.obstacles, 0, bytemuck::cast_slice(&mask.words));
            self.mask.replace(mask);
            self.mask_key.replace(key);
        }
        let sample = p.evaluated(i);
        let uniforms = sample.uniforms(i, width);
        self.queue
            .write_buffer(&self.uniform, 0, bytemuck::cast_slice(&uniforms));
        if i == ready {
            let g = self.grid / 4;
            if i > 0 {
                self.predict[i % 2].dispatch(&mut e, g, g);
            }
            self.adv[i % 2].dispatch(&mut e, g, g);
            self.div.dispatch(&mut e, g, g);
            for j in 0..match self.grid {
                128 => 12,
                192 => 16,
                256 => 20,
                _ => 24,
            } {
                self.jac[j % 2].dispatch(&mut e, g, g);
            }
            self.project.dispatch(&mut e, g, g);
            self.capture[i % slots].dispatch(&mut e, g, g);
            if ready == 0 {
                self.cached.replace(Some(p.clone()));
            }
            self.ready.set(i + 1);
        }
        let bytes = u64::from(width).pow(2) * 4;
        let electric = sample.electric.active();
        let transfer = if electric { 2 * bytes } else { bytes };
        if width > 0 {
            if electric {
                let map = crate::electric::raster(&sample, p, i, width);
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
            }
            self.render[i % slots].dispatch(&mut e, width / 8, 1);
            self.blur.dispatch(&mut e, width / 8, 1);
            self.composite.dispatch(&mut e, width / 8, 1);
            e.copy_buffer_to_buffer(&self.output, 0, &self.staging, 0, transfer);
        }
        self.queue.submit([e.finish()]);
        if width == 0 {
            if i % 12 == 11 {
                self.device
                    .poll(PollType::wait_indefinitely())
                    .map_err(|e| e.to_string())?;
            }
            return Ok(vec![]);
        }
        let slice = self.staging.slice(0..transfer);
        let (tx, rx) = mpsc::channel();
        slice.map_async(MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device
            .poll(PollType::wait_indefinitely())
            .map_err(|e| e.to_string())?;
        rx.recv()
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        let mut bytes = slice
            .get_mapped_range()
            .map_err(|e| e.to_string())?
            .to_vec();
        self.staging.unmap();
        crate::orb::draw(
            &sample,
            p,
            i,
            width,
            &mut bytes[..(width * width * 4) as usize],
        );
        crate::sparks::draw(
            &sample,
            i,
            width,
            &uniforms,
            &mut bytes,
            &self.mask.borrow(),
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
        Ok(bytes)
    }
}
