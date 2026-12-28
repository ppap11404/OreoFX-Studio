// SPDX-License-Identifier: GPL-3.0-only
//! Sparse active-node GPU pressure projection shared by renderer, inspector,
//! event analysis and headless exports. No hidden fallback on device failure.
use super::{
    Liquid,
    solver::{Drop, Phase},
};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};
use wgpu::*;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Engine {
    #[default]
    Sph,
    Flip,
    Apic,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Hydro {
    pub engine: Engine,
    pub grid: u32,
    pub iterations: u32,
    pub flip_ratio: f32,
    pub affine: f32,
    pub projection: f32,
    pub separation: f32,
    pub sheet: f32,
    pub breakup: f32,
    pub refraction: f32,
    pub ior: f32,
    pub bubble_merge: f32,
}
impl Default for Hydro {
    fn default() -> Self {
        Self {
            engine: Engine::Sph,
            grid: 72,
            iterations: 12,
            flip_ratio: 0.94,
            affine: 0.92,
            projection: 0.96,
            separation: 0.00016,
            sheet: 0.,
            breakup: 0.,
            refraction: 0.,
            ior: 1.333,
            bubble_merge: 0.,
        }
    }
}
impl Hydro {
    pub fn valid(&self) -> bool {
        (24..=128).contains(&self.grid)
            && (2..=48).contains(&self.iterations)
            && self.iterations % 2 == 0
            && (0.0..=1.).contains(&self.flip_ratio)
            && (0.0..=1.).contains(&self.affine)
            && (0.0..=1.6).contains(&self.projection)
            && (0.0..=0.003).contains(&self.separation)
            && [self.sheet, self.breakup, self.refraction, self.bubble_merge]
                .iter()
                .all(|x| (0.0..=3.).contains(x))
            && (1.0..=2.5).contains(&self.ior)
    }
}
type Res<T> = Result<T, String>;
type Point = [[f32; 4]; 5];
type Basis = [[f32; 4]; 3];
#[derive(Clone, Default)]
pub(super) struct Transport {
    pub steps: u32,
    pub nodes: u32,
    pub water: usize,
    pub dx: f32,
    pub device: String,
    affine: HashMap<u32, Basis>,
}
impl Transport {
    pub fn bytes(&self) -> usize {
        self.affine.capacity() * 64
    }
    pub fn transfer(&mut self, drops: &mut [Drop], e: &Liquid, dt: f32) -> Res<()> {
        let cfg = &e.hydro;
        if cfg.engine == Engine::Sph {
            return Ok(());
        }
        let apic = cfg.engine == Engine::Apic;
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = Vec3::splat(f32::MIN);
        let primary = |d: &&Drop| matches!(d.phase, Phase::Water | Phase::Bubble);
        self.nodes = 0;
        self.water = 0;
        for d in drops.iter().filter(primary) {
            lo = lo.min(d.p);
            hi = hi.max(d.p);
            self.water += 1
        }
        if self.water < 2 {
            self.affine.clear();
            return Ok(());
        }
        // Two guard nodes on every side for the quadratic transfer and pressure stencil.
        let n = cfg.grid;
        let dx = (hi - lo).max_element().max(1.35) / (n - 6) as f32;
        let center = (hi + lo) * 0.5;
        let mut points = Vec::with_capacity(self.water);
        let ratio = dx / self.dx.max(1e-5);
        for d in drops.iter().filter(primary) {
            let p = (d.p - center) / dx + Vec3::splat((n - 1) as f32 * 0.5);
            let mass = (d.r * 98.).powi(3).clamp(0.10, 1.);
            let mut t = [
                p.extend(mass).to_array(),
                d.v.extend(0.).to_array(),
                [0.; 4],
                [0.; 4],
                [0.; 4],
            ];
            if apic && let Some(axes) = self.affine.get(&d.id) {
                for i in 0..3 {
                    t[2 + i] = axes[i].map(|v| v * ratio)
                }
            }
            points.push(t)
        }
        let params = [
            n,
            self.water as u32,
            if apic { 0f32 } else { cfg.flip_ratio }.to_bits(),
            if apic { cfg.affine } else { 0. }.to_bits(),
            cfg.projection.to_bits(),
            cfg.separation.to_bits(),
            dt.to_bits(),
            0,
        ];
        let mut guard = KERNEL
            .get_or_init(|| Mutex::new(None))
            .lock()
            .map_err(|_| "液体 GPU 服务已中断")?;
        if guard.as_ref().is_none_or(|k| k.n < n) {
            *guard = None;
            *guard = Some(Kernel::new(n)?);
        }
        let k = guard.as_ref().unwrap();
        self.nodes = k.run(&params, cfg.iterations, &mut points)?;
        self.device.clone_from(&k.name);
        drop(guard);
        if !points.iter().flatten().flatten().all(|x| x.is_finite()) {
            return Err("液体网格出现非有限速度".into());
        }
        self.steps += 1;
        self.dx = dx;
        self.affine.clear();
        for (d, v) in drops
            .iter_mut()
            .filter(|d| matches!(d.phase, Phase::Water | Phase::Bubble))
            .zip(points)
        {
            d.v = Vec3::from_slice(&v[1]).clamp_length_max(0.31);
            if apic {
                self.affine.insert(d.id, [v[2], v[3], v[4]]);
            }
        }
        Ok(())
    }
}
struct Pass {
    pipeline: ComputePipeline,
    group: BindGroup,
}
impl Pass {
    fn bind<'a>(&'a self, pass: &mut ComputePass<'a>) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
    }
}
static KERNEL: OnceLock<Mutex<Option<Kernel>>> = OnceLock::new();
struct Kernel {
    n: u32,
    name: String,
    device: Device,
    queue: Queue,
    uniform: Buffer,
    points: Buffer,
    acc: Buffer,
    work: Buffer,
    indirect: Buffer,
    read: Buffer,
    scatter: Pass,
    prepare: Pass,
    div: Pass,
    even: Pass,
    odd: Pass,
    project: Pass,
    gather: Pass,
}
impl Kernel {
    fn new(n: u32) -> Res<Self> {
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
        let error = device.push_error_scope(ErrorFilter::Validation);
        let memory = device.push_error_scope(ErrorFilter::OutOfMemory);
        let module = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("3D FLIP/APIC"),
            source: ShaderSource::Wgsl(include_str!("flip.wgsl").into()),
        });
        let size = n.pow(3) as u64;
        let max = 56_000 * std::mem::size_of::<Point>() as u64;
        let buf = |len, usage| {
            device.create_buffer(&BufferDescriptor {
                label: None,
                size: len,
                usage,
                mapped_at_creation: false,
            })
        };
        use BufferUsages as U;
        let uniform = buf(32, U::UNIFORM | U::COPY_DST);
        let points = buf(max, U::STORAGE | U::COPY_SRC | U::COPY_DST);
        let acc = buf(16 * size, U::STORAGE | U::COPY_DST);
        let cells = buf(32 * size, U::STORAGE);
        let work = buf(4 * (size + 1), U::STORAGE | U::COPY_DST | U::COPY_SRC);
        let indirect = buf(12, U::STORAGE | U::INDIRECT);
        let read = buf(max + 4, U::COPY_DST | U::MAP_READ);
        let buffers = [&uniform, &points, &acc, &cells, &work, &indirect];
        let make = |name: &'static str, bindings: &[u32]| {
            let pipeline = device.create_compute_pipeline(&ComputePipelineDescriptor {
                label: Some(name),
                layout: None,
                module: &module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            });
            let group = device.create_bind_group(&BindGroupDescriptor {
                label: Some(name),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &bindings
                    .iter()
                    .map(|&binding| BindGroupEntry {
                        binding,
                        resource: buffers[binding as usize].as_entire_binding(),
                    })
                    .collect::<Vec<_>>(),
            });
            Pass { pipeline, group }
        };
        let scatter = make("deposit", &[0, 1, 2, 4]);
        let prepare = make("prepare", &[4, 5]);
        let div = make("divergence", &[0, 2, 3, 4]);
        let even = make("even_pass", &[0, 2, 3, 4]);
        let odd = make("odd_pass", &[0, 2, 3, 4]);
        let project = make("projection", &[0, 2, 3, 4]);
        let gather = make("gather", &[0, 1, 2, 3]);
        let oom = pollster::block_on(memory.pop());
        let bad = pollster::block_on(error.pop());
        if let Some(e) = oom.or(bad) {
            return Err(e.to_string());
        }
        Ok(Self {
            n,
            name,
            device,
            queue,
            uniform,
            points,
            acc,
            work,
            indirect,
            read,
            scatter,
            prepare,
            div,
            even,
            odd,
            project,
            gather,
        })
    }
    fn run(&self, params: &[u32; 8], iterations: u32, points: &mut Vec<Point>) -> Res<u32> {
        let len = (points.len() * std::mem::size_of::<Point>()) as u64;
        let batches = (points.len() as u32).div_ceil(64);
        self.queue
            .write_buffer(&self.uniform, 0, bytemuck::cast_slice(params));
        self.queue
            .write_buffer(&self.points, 0, bytemuck::cast_slice(points));
        let mut enc = self.device.create_command_encoder(&Default::default());
        enc.clear_buffer(&self.acc, 0, Some(16 * params[0].pow(3) as u64));
        enc.clear_buffer(&self.work, 0, Some(4));
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            self.scatter.bind(&mut pass);
            pass.dispatch_workgroups(batches, 1, 1);
            self.prepare.bind(&mut pass);
            pass.dispatch_workgroups(1, 1, 1);
            self.div.bind(&mut pass);
            pass.dispatch_workgroups_indirect(&self.indirect, 0);
            for _ in 0..iterations / 2 {
                self.even.bind(&mut pass);
                pass.dispatch_workgroups_indirect(&self.indirect, 0);
                self.odd.bind(&mut pass);
                pass.dispatch_workgroups_indirect(&self.indirect, 0);
            }
            self.project.bind(&mut pass);
            pass.dispatch_workgroups_indirect(&self.indirect, 0);
            self.gather.bind(&mut pass);
            pass.dispatch_workgroups(batches, 1, 1);
        }
        enc.copy_buffer_to_buffer(&self.points, 0, &self.read, 0, len);
        enc.copy_buffer_to_buffer(&self.work, 0, &self.read, len, 4);
        self.queue.submit([enc.finish()]);
        let slice = self.read.slice(0..len + 4);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device
            .poll(PollType::wait_indefinitely())
            .map_err(|e| e.to_string())?;
        rx.recv()
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        let n = {
            let b = slice.get_mapped_range().map_err(|e| e.to_string())?;
            bytemuck::cast_slice_mut(points).copy_from_slice(&b[..len as usize]);
            u32::from_le_bytes(b[len as usize..].try_into().unwrap())
        };
        self.read.unmap();
        Ok(n)
    }
}
