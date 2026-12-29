// SPDX-License-Identifier: GPL-3.0-only
//! Long-lived, bounded device buffers are shared by inspection, preview and
//! export. Events/contacts converge on the host after each dispatch, so a
//! device never determines which child gets the next stable ID.
use super::{
    Emitter, Particle, Res,
    contacts::{Candidates, MAX_PAIRS, bucket_count},
    vm,
};
use glam::{Vec3, Vec4};
use std::{
    sync::{Arc, Mutex, OnceLock, mpsc},
    time::Duration,
};
use wgpu::*;

const CAPACITY: usize = 1 << 20; // 16 MiB per buffer, including custom attributes
const MAX_PEERS: usize = 1 << 18;
const MAX_BUCKETS: usize = MAX_PEERS * 4;
const COMPACT_BYTES: usize = 16 + 8 * MAX_PEERS + 4 * MAX_PAIRS;
pub(super) const READBACK_BYTES: usize = CAPACITY * 16;
pub(super) const UPDATE_BYTES: usize = 64 + vm::MAX_INSTRUCTIONS * 16 + CAPACITY * 16;
pub(super) const PEER_BYTES: usize = MAX_BUCKETS * 12 + MAX_PEERS * 4 + COMPACT_BYTES;
// Decisions use actual live work, never elapsed time. A replay on the same
// backend must choose the same arithmetic even if the machine is under load.
pub(super) const AUTO_LIVE: usize = 8192;
pub(super) const AUTO_CODE: usize = 32;
pub(super) const AUTO_PEERS: usize = 4096;
pub(super) fn worthwhile(live: usize, code: usize) -> bool {
    live >= AUTO_LIVE && code >= AUTO_CODE
}
pub(super) fn capacity(stride: usize) -> usize {
    CAPACITY / stride
}

struct Kernel {
    device: Device,
    queue: Queue,
    name: String,
    uniform: Buffer,
    program: Buffer,
    state: Buffer,
    read: Buffer,
    pipeline: ComputePipeline,
    group: BindGroup,
    peers: Option<PeerKernel>,
    staging: Vec<[f32; 4]>,
    fault: Arc<OnceLock<String>>,
}
struct PeerKernel {
    buckets: Buffer,
    compact: Buffer,
    stages: [(ComputePipeline, BindGroup); 2],
}
pub(super) struct PeerReply {
    pub pairs: Candidates,
    pub buckets: usize,
    pub transfer_bytes: usize,
    pub readbacks: usize,
    pub device: String,
}

/// None is the hard pair budget, independent of adapter health. The runtime
/// may replay on CPU after device errors but cannot bypass a budget violation.
pub(super) fn candidates(sums: &[[f32; 4]], scale: f32) -> Res<Option<PeerReply>> {
    if !(2..=MAX_PEERS).contains(&sums.len()) || !scale.is_finite() || scale <= 0. {
        return Err("Invalid GPU peer batch".into());
    }
    with(|k| {
        if k.peers.is_none() {
            k.peers = Some(PeerKernel::new(k)?);
        }
        k.peers.as_ref().unwrap().run(k, sums, scale)
    })
}
static KERNEL: OnceLock<Mutex<Option<Kernel>>> = OnceLock::new();
fn with<T>(f: impl FnOnce(&mut Kernel) -> Res<T>) -> Res<T> {
    let m = KERNEL.get_or_init(|| Mutex::new(None));
    let mut guard = m
        .lock()
        .map_err(|_| "GPU simulation service was interrupted")?;
    if guard.is_none() {
        *guard = Some(Kernel::new()?);
    }
    let result = f(guard.as_mut().unwrap());
    if result.is_err() {
        *guard = None;
    }
    result
}

pub(super) fn device() -> Res<String> {
    with(|k| {
        if let Some(error) = k.fault.get() {
            return Err(error.clone());
        }
        Ok(k.name.clone())
    })
}
/// Plain emitters may have different force constants, but execute the same
/// integrator. They share a compact batch with per-particle force parameters.
#[derive(Clone, Copy)]
pub(super) enum Update<'a> {
    Motion,
    Program {
        emitter: &'a Emitter,
        phase: Vec3,
        code: &'a [vm::Inst],
        stride: usize,
    },
}
impl Update<'_> {
    pub fn stride(self) -> usize {
        match self {
            Self::Motion => 6,
            Self::Program { stride, .. } => stride,
        }
    }
    pub fn transfer_bytes(self, count: usize) -> usize {
        let op_bytes = match self {
            Self::Motion => 0,
            Self::Program { code, .. } => 16 * code.len(),
        };
        64 + op_bytes + count * self.stride() * 32
    }
}

pub(super) fn advance(
    frame: usize,
    update: Update<'_>,
    indices: &[usize],
    particles: &mut [Particle],
    pack: impl FnMut(&Particle, &mut [Vec4]),
) -> Res<String> {
    if let Update::Program { code, stride, .. } = update
        && (!(vm::BASE..=vm::MAX_REGS).contains(&stride)
            || code.is_empty()
            || code.len() > vm::MAX_INSTRUCTIONS)
    {
        return Err("Invalid compute program".into());
    }
    if indices.is_empty() || indices.len() > capacity(update.stride()) {
        return Err("Invalid compute batch".into());
    }
    with(|k| {
        k.advance(frame, update, indices, particles, pack)?;
        Ok(k.name.clone())
    })
}
impl Kernel {
    fn new() -> Res<Self> {
        let instance = Instance::new(InstanceDescriptor {
            backends: Backends::PRIMARY,
            ..InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&RequestAdapterOptions {
            power_preference: PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .map_err(|e| format!("No compute adapter: {e}"))?;
        let info = adapter.get_info();
        let name = format!("{} · {:?}", info.name, info.backend);
        if info.device_type == DeviceType::Cpu {
            return Err(format!("Only a software adapter is available ({name})"));
        }
        let (device, queue) =
            pollster::block_on(adapter.request_device(&DeviceDescriptor::default()))
                .map_err(|e| format!("Unable to open {name}: {e}"))?;
        // A driver reset or OOM must propagate to the caller. The default
        // wgpu uncaptured error handler panics, preventing an automatic replay.
        let fault = Arc::new(OnceLock::new());
        let uncaptured = fault.clone();
        device.on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
            let _ = uncaptured.set(error.to_string());
        }));
        let lost = fault.clone();
        device.set_device_lost_callback(move |reason, message| {
            let _ = lost.set(format!("Device lost ({reason:?}): {message}"));
        });
        let validation = device.push_error_scope(ErrorFilter::Validation);
        let memory = device.push_error_scope(ErrorFilter::OutOfMemory);
        let wgsl = vm::Code::wgsl() + include_str!("dynamics.wgsl");
        let module = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("v10 particle bytecode"),
            source: ShaderSource::Wgsl(wgsl.into()),
        });
        let pipeline = device.create_compute_pipeline(&ComputePipelineDescriptor {
            label: Some("Simulation update"),
            layout: None,
            module: &module,
            entry_point: Some("advance"),
            compilation_options: Default::default(),
            cache: None,
        });
        use BufferUsages as B;
        let buffer = |size: usize, usage| {
            device.create_buffer(&BufferDescriptor {
                label: None,
                size: size as u64,
                usage,
                mapped_at_creation: false,
            })
        };
        let uniform = buffer(64, B::UNIFORM | B::COPY_DST);
        let program = buffer(vm::MAX_INSTRUCTIONS * 16, B::STORAGE | B::COPY_DST);
        let state = buffer(CAPACITY * 16, B::STORAGE | B::COPY_DST | B::COPY_SRC);
        let read = buffer(CAPACITY * 16, B::COPY_DST | B::MAP_READ);
        let oom = pollster::block_on(memory.pop());
        let bad = pollster::block_on(validation.pop());
        if let Some(error) = oom.or(bad) {
            return Err(format!("Cannot initialize particle GPU: {error}"));
        }
        let error = device.push_error_scope(ErrorFilter::Validation);
        let group = device.create_bind_group(&BindGroupDescriptor {
            label: Some("v10 particle resources"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: program.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: state.as_entire_binding(),
                },
            ],
        });
        if let Some(problem) = pollster::block_on(error.pop()) {
            return Err(problem.to_string());
        }
        if let Some(problem) = fault.get() {
            return Err(problem.clone());
        }
        Ok(Self {
            device,
            queue,
            name,
            uniform,
            program,
            state,
            read,
            pipeline,
            group,
            peers: None,
            staging: vec![],
            fault,
        })
    }
    fn advance(
        &mut self,
        frame: usize,
        update: Update<'_>,
        indices: &[usize],
        particles: &mut [Particle],
        mut pack: impl FnMut(&Particle, &mut [Vec4]),
    ) -> Res<()> {
        if let Some(problem) = self.fault.get() {
            return Err(problem.clone());
        }
        let n = indices.len();
        let stride = update.stride();
        let mut words = [0u32; 16];
        words[0] = n as u32;
        words[1] = stride as u32;
        words[3] = frame as u32;
        if let Update::Program {
            emitter: e,
            phase,
            code,
            ..
        } = update
        {
            words[2] = code.len() as u32;
            words[4..13].copy_from_slice(&[
                e.gravity[0].to_bits(),
                e.gravity[1].to_bits(),
                e.gravity[2].to_bits(),
                e.drag.to_bits(),
                phase.x.to_bits(),
                phase.y.to_bits(),
                phase.z.to_bits(),
                e.turbulence.to_bits(),
                e.frequency.to_bits(),
            ]);
            self.queue
                .write_buffer(&self.program, 0, bytemuck::cast_slice(code));
        }
        self.queue
            .write_buffer(&self.uniform, 0, bytemuck::cast_slice(&words));

        // Reuse a single host upload allocation across frames. Never create
        // another full-size Vec<Vec4> just to unpack mapped GPU results.
        self.staging.clear();
        self.staging.reserve_exact((n * stride).next_power_of_two());
        let mut tmp = [Vec4::ZERO; vm::MAX_REGS];
        let row = &mut tmp[..stride];
        for &index in indices {
            pack(&particles[index], row);
            self.staging.extend(row.iter().map(|v| v.to_array()));
        }
        self.queue
            .write_buffer(&self.state, 0, bytemuck::cast_slice(&self.staging));
        let mut enc = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.group, &[]);
            pass.dispatch_workgroups((n as u32).div_ceil(128), 1, 1);
        }
        let len = (n * stride) as u64 * 16;
        enc.copy_buffer_to_buffer(&self.state, 0, &self.read, 0, len);
        self.readback(enc, len, |mapped| {
            let values: &[[f32; 4]] =
                bytemuck::try_cast_slice(mapped).map_err(|_| "Misaligned GPU particle readback")?;
            if values.len() != n * stride {
                return Err("Incomplete GPU particle readback".into());
            }
            for (&index, src) in indices.iter().zip(values.chunks_exact(stride)) {
                let q = &mut particles[index];
                if matches!(update, Update::Motion) {
                    q.pos = Vec3::from_slice(&src[0]);
                    q.vel = Vec3::from_slice(&src[1]);
                    q.angle = Vec3::from_slice(&src[2]);
                    if !q.pos.is_finite() || !q.vel.is_finite() || !q.angle.is_finite() {
                        return Err("Non-finite GPU motion result, simulation aborted".into());
                    }
                } else {
                    for (v, r) in row.iter_mut().zip(src) {
                        *v = Vec4::from_array(*r);
                        if !v.is_finite() {
                            return Err("Non-finite GPU result, simulation aborted".into());
                        }
                    }
                    vm::unpack(q, row);
                }
            }
            Ok(())
        })
    }

    fn readback<T>(
        &self,
        enc: CommandEncoder,
        len: u64,
        decode: impl FnOnce(&[u8]) -> Res<T>,
    ) -> Res<T> {
        let submission = self.queue.submit([enc.finish()]);
        let slice = self.read.slice(..len);
        let (tx, rx) = mpsc::channel();
        slice.map_async(MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device
            .poll(PollType::Wait {
                submission_index: Some(submission),
                timeout: Some(Duration::from_secs(30)),
            })
            .map_err(|e| e.to_string())?;
        if let Some(problem) = self.fault.get() {
            return Err(problem.clone());
        }
        rx.recv_timeout(Duration::from_secs(5))
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        let result = {
            let mapped = slice.get_mapped_range().map_err(|e| e.to_string())?;
            decode(&mapped)
        };
        self.read.unmap();
        result
    }
}

impl PeerKernel {
    /// Lazily allocate the hash table and compact rows once. VM and collision
    /// passes are ordered, so they share uniform, input and mapped buffers.
    fn new(k: &Kernel) -> Res<Self> {
        let device = &k.device;
        let validation = device.push_error_scope(ErrorFilter::Validation);
        let memory = device.push_error_scope(ErrorFilter::OutOfMemory);
        let module = device.create_shader_module(ShaderModuleDescriptor {
            label: Some("v10 swept peer hash"),
            source: ShaderSource::Wgsl(include_str!("peers.wgsl").into()),
        });
        let pipelines = ["build", "gather"].map(|name| {
            device.create_compute_pipeline(&ComputePipelineDescriptor {
                label: Some(name),
                layout: None,
                module: &module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            })
        });
        use BufferUsages as B;
        let storage = |label, bytes: usize, extra| {
            device.create_buffer(&BufferDescriptor {
                label: Some(label),
                size: bytes as u64,
                usage: B::STORAGE | extra,
                mapped_at_creation: false,
            })
        };
        let buckets = storage("peer hash buckets", MAX_BUCKETS * 12, B::COPY_DST);
        let links = storage("peer links", MAX_PEERS * 4, B::empty());
        let compact = storage(
            "compact peer rows",
            COMPACT_BYTES,
            B::COPY_SRC | B::COPY_DST,
        );
        let oom = pollster::block_on(memory.pop());
        let bad = pollster::block_on(validation.pop());
        if let Some(e) = oom.or(bad) {
            return Err(format!("Cannot initialize GPU peer hash: {e}"));
        }
        let validation = device.push_error_scope(ErrorFilter::Validation);
        let stages = pipelines.map(|pipeline| {
            let entries: Vec<_> = [&k.uniform, &k.state, &buckets, &links, &compact]
                .iter()
                .enumerate()
                .map(|(i, b)| BindGroupEntry {
                    binding: i as u32,
                    resource: b.as_entire_binding(),
                })
                .collect();
            let group = device.create_bind_group(&BindGroupDescriptor {
                label: Some("v10 peer hash resources"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &entries,
            });
            (pipeline, group)
        });
        if let Some(error) = pollster::block_on(validation.pop()) {
            return Err(format!("Cannot bind GPU peer hash: {error}"));
        }
        Ok(Self {
            buckets,
            compact,
            stages,
        })
    }

    fn run(&self, k: &Kernel, sums: &[[f32; 4]], scale: f32) -> Res<Option<PeerReply>> {
        if let Some(problem) = k.fault.get() {
            return Err(problem.clone());
        }
        let n = sums.len();
        let buckets = bucket_count(n);
        let cfg = [
            n as u32,
            (buckets - 1) as u32,
            scale.to_bits(),
            MAX_PAIRS as u32,
        ];
        k.queue
            .write_buffer(&k.uniform, 0, bytemuck::cast_slice(&cfg));
        k.queue
            .write_buffer(&k.state, 0, bytemuck::cast_slice(sums));
        let mut enc = k.device.create_command_encoder(&Default::default());
        enc.clear_buffer(&self.buckets, 0, Some((buckets * 12) as u64));
        enc.clear_buffer(&self.compact, 0, Some(16));
        // Separate passes provide a device-wide visibility boundary after
        // all bucket heads and linked lists have been populated.
        for (pipeline, group) in &self.stages {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            pass.dispatch_workgroups((n as u32).div_ceil(128), 1, 1);
        }
        // Most frames return in one submission. Dense scenes copy only
        // the missing tail, without re-running the broad phase.
        let prefix = (4 * n).min(n * (n - 1) / 2);
        let header = 16 + 8 * n;
        let bytes = header + prefix * 4;
        debug_assert!(bytes <= READBACK_BYTES);
        enc.copy_buffer_to_buffer(&self.compact, 0, &k.read, 0, bytes as u64);
        let read = k.readback(enc, bytes as u64, |data| {
            let words: &[u32] = bytemuck::try_cast_slice(data).map_err(|_| "Misaligned GPU peer readback")?;
            let count = words[0] as usize;
            if words[1] & 1 != 0 {
                return Ok(None);
            }
            if words[1] != 0 {
                return Err("GPU peer hash exceeded 128 slot probes. Change particle spacing or select CPU.".into());
            }
            if count > MAX_PAIRS || count > n * (n - 1) / 2 {
                return Err("Invalid GPU peer count".into());
            }
            let rows = words[4..4 + 2 * n].chunks_exact(2).map(|r| [r[0], r[1]]).collect();
            let mut keys = Vec::with_capacity(count);
            keys.extend_from_slice(&words[4 + 2 * n..4 + 2 * n + count.min(prefix)]);
            Ok(Some((Candidates { rows, keys }, count)))
        })?;
        let Some((mut pairs, count)) = read else {
            return Ok(None);
        };
        let tail = 4 * count.saturating_sub(prefix);
        if tail > 0 {
            debug_assert!(tail <= READBACK_BYTES);
            let mut enc = k.device.create_command_encoder(&Default::default());
            enc.copy_buffer_to_buffer(&self.compact, bytes as u64, &k.read, 0, tail as u64);
            k.readback(enc, tail as u64, |data| {
                pairs.keys.extend_from_slice(
                    bytemuck::try_cast_slice(data).map_err(|_| "Misaligned GPU peer tail")?,
                );
                Ok(())
            })?;
        }
        pairs.canonicalize()?;
        Ok(Some(PeerReply {
            pairs,
            device: k.name.clone(),
            buckets,
            readbacks: 1 + (tail != 0) as usize,
            transfer_bytes: 16 + 16 * n + bytes + tail,
        }))
    }
}
