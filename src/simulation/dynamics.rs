// SPDX-License-Identifier: GPL-3.0-only
//! Frame order: system, emitter, old particles, swept contacts, secondary
//! stages, scheduled births, then breadth-first event bursts. Rendering never
//! changes emission. Local random streams are keyed by emitter and ordinal.
use super::*;
use crate::mesh::SurfaceSampler;
use compiler::Program;
use glam::{EulerRot, Quat};
use std::{collections::HashMap, time::Instant};
use vm::{BASE, Inst, MAX_REGS};
const MAX_DEFERRED: usize = 65_536;
const MAX_TRAIL_POINTS: usize = 12_000_000;

/// Keep driver failures distinct from graph data, cancellation and budgets.
/// Only a device failure can trigger a complete replay on the CPU.
pub(super) enum StepError {
    Device(String),
    Other(String),
}
impl From<String> for StepError {
    fn from(msg: String) -> Self {
        Self::Other(msg)
    }
}
impl From<&str> for StepError {
    fn from(msg: &str) -> Self {
        Self::Other(msg.into())
    }
}
impl StepError {
    pub fn message(self) -> String {
        match self {
            Self::Device(msg) | Self::Other(msg) => msg,
        }
    }
    pub fn at(self, frame: usize) -> Self {
        match self {
            Self::Device(msg) => {
                Self::Device(format!("Simulation F{frame}: GPU dispatch failed: {msg}"))
            }
            Self::Other(msg) => Self::Other(format!("Simulation F{frame}: {msg}")),
        }
    }
}

struct Stream(u32);
impl Stream {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9e37_79b9);
        vm::unit(self.0)
    }
    fn centered(&mut self) -> f32 {
        self.next() * 2. - 1.
    }
    fn ring(&mut self) -> Vec3 {
        let (s, c) = (self.next() * std::f32::consts::TAU).sin_cos();
        Vec3::new(c, 0., s)
    }
    fn cone(&mut self, axis: Vec3, degrees: f32) -> Vec3 {
        if degrees == 0. {
            return axis;
        }
        let c = 1. - self.next() * (1. - degrees.to_radians().cos());
        let d = self.ring();
        let a = axis.any_orthonormal_vector();
        c * axis + (1. - c * c).max(0.).sqrt() * (a * d.x + axis.cross(a) * d.z)
    }
}

/// A complete context is immutable for a frame. Every stage sees the same
/// emitter parameters. Field samples refer to the position on stage entry.
struct Context {
    template: Vec<Vec4>,
    origin: Vec3,
    velocity: Vec3,
    rate: f32,
    seed: u32,
    phase: Vec3,
    marker: Mat4,
    previous: Mat4,
    follow: Mat4,
}
struct Tick<'a> {
    p: &'a Project,
    s: &'a System,
    program: &'a Program,
    frame: usize,
    context: Vec<Context>,
    drive: Vec<(usize, Clock, &'a crate::animation::Track)>,
}

impl<'a> Tick<'a> {
    fn new(
        p: &'a Project,
        s: &'a System,
        program: &'a Program,
        state: &mut Snapshot,
        seed: u32,
    ) -> Res<Self> {
        let frame = state.frame;
        let mut row = [Vec4::ZERO; MAX_REGS];
        let start = BASE + program.attrs.defaults.len();
        let variables = start + state.globals.len();
        row[start..variables].copy_from_slice(&state.globals);
        row[9] = Vec4::new(frame as f32, (seed & 0x00ff_ffff) as f32, 0., 0.);
        row[10] = Vec4::new(p.fps as f32, frame as f32 / p.fps.max(1) as f32, 0., 0.);
        let mut drive = vec![];
        let mut local_keys = vec![];
        for (i, binding) in s.curves.values().enumerate() {
            let slot = start + s.parameters.len() + i;
            let (clock, keys) = binding.source();
            match clock {
                Clock::Frame => row[slot].x = keys.sample(frame as f32) * 0.01,
                Clock::Local => local_keys.push((slot, keys)),
                Clock::Age | Clock::Life => drive.push((slot, clock, keys)),
            }
        }
        if frame == 0 {
            vm::exec(&program.system_spawn, &mut row);
        }
        vm::exec(&program.system_update, &mut row);
        state.globals.copy_from_slice(&row[start..variables]);
        let targets = if program.uses_stage {
            crate::bench::world_markers(p, frame)?
        } else {
            BTreeMap::new()
        };
        let mut context = Vec::with_capacity(s.emitters.len());
        for (i, (e, c)) in s.emitters.iter().zip(&program.emitters).enumerate() {
            let local = &mut state.contexts[i];
            let end = variables + local.len();
            row[variables..end].copy_from_slice(local);
            let hash = e
                .name
                .as_bytes()
                .iter()
                .fold(seed ^ e.seed, |h, &b| h.wrapping_mul(16_777_619) ^ b as u32);
            let stream = vm::hash(hash);
            row[7].y = i as f32;
            row[9].y = (stream & 0x00ff_ffff) as f32;
            for &(slot, keys) in &local_keys {
                row[slot].x = keys.sample(frame.saturating_sub(e.start) as f32) * 0.01;
            }
            if e.enabled && frame >= e.start {
                if frame == e.start {
                    vm::exec(&c.emitter_spawn, &mut row);
                }
                vm::exec(&c.emitter_update, &mut row);
                local.copy_from_slice(&row[variables..end]);
            }
            let marker = if e.marker.is_empty() || !e.enabled {
                Mat4::IDENTITY
            } else {
                *targets
                    .get(&e.marker)
                    .ok_or_else(|| format!("{}: missing marker {}", e.name, e.marker))?
            };
            if !marker.is_finite() || marker.determinant().abs() < 1e-7 {
                return Err(format!("Invalid marker transform for {}", e.name));
            }
            let previous = if frame == 0 { marker } else { state.markers[i] };
            state.markers[i] = marker;
            let mut rng = Stream(stream);
            let phase = Vec3::new(rng.next(), rng.next(), rng.next()) * std::f32::consts::TAU;
            context.push(Context {
                template: row[..end].to_vec(),
                origin: local[local.len() - 3].truncate(),
                velocity: local[local.len() - 2].truncate(),
                rate: local[local.len() - 1].x.clamp(0., 32.),
                seed: stream,
                phase,
                marker,
                previous,
                follow: marker * previous.inverse(),
            });
        }
        Ok(Self {
            p,
            s,
            program,
            frame,
            context,
            drive,
        })
    }
    fn fill(&self, q: &Particle, r: &mut [Vec4]) {
        let e = &self.context[q.emitter];
        vm::pack(q, self.frame, r);
        r[10] = e.template[10];
        let n = BASE + q.attrs.len();
        r[n..e.template.len()].copy_from_slice(&e.template[n..]);
        for &(slot, clock, keys) in &self.drive {
            let time = if clock == Clock::Life {
                r[7].w * keys.frames().next_back().unwrap_or(0) as f32
            } else {
                q.age
            };
            r[slot].x = keys.sample(time) * 0.01;
        }
        for (i, name) in self.program.emitters[q.emitter].fields.iter().enumerate() {
            if !name.is_empty() {
                r[e.template.len() + i] = crate::field::sample(self.p, self.frame, name, q.pos);
            }
        }
    }
    fn run(&self, q: &mut Particle, code: &[Inst]) {
        if code.is_empty() {
            return;
        }
        let mut row = [Vec4::ZERO; MAX_REGS];
        self.fill(q, &mut row);
        vm::exec(code, &mut row);
        vm::unpack(q, &row);
    }
    fn follow(&self, q: &mut Particle) {
        let e = &self.s.emitters[q.emitter];
        if e.follow {
            let d = self.context[q.emitter].follow;
            q.pos = d.transform_point3(q.pos);
            q.vel = d.transform_vector3(q.vel);
            let local = Quat::from_euler(EulerRot::YXZ, q.angle.y, q.angle.x, q.angle.z);
            let (y, x, z) =
                (d.to_scale_rotation_translation().1.normalize() * local).to_euler(EulerRot::YXZ);
            q.angle = Vec3::new(x, y, z);
            for v in &mut q.path {
                *v = d.transform_point3(*v);
            }
        }
    }
    fn dispatch(
        &self,
        state: &mut Snapshot,
        indices: &[usize],
        update: kernel::Update<'_>,
        active: &mut dyn FnMut() -> bool,
    ) -> Result<(), StepError> {
        let motion = matches!(update, kernel::Update::Motion);
        for batch in indices.chunks(kernel::capacity(update.stride())) {
            if !active() {
                return Err("Simulation cancelled".into());
            }
            let time = Instant::now();
            state.profile.device =
                kernel::advance(self.frame, update, batch, &mut state.particles, |q, row| {
                    if motion {
                        let e = &self.s.emitters[q.emitter];
                        row[0] = q.pos.extend(e.frequency);
                        row[1] = q.vel.extend(0.);
                        row[2] = q.angle.extend(0.);
                        row[3] = q.spin.extend(0.);
                        row[4] = Vec3::from(e.gravity).extend(e.drag);
                        row[5] = self.context[q.emitter].phase.extend(e.turbulence);
                    } else {
                        self.fill(q, row);
                    }
                })
                .map_err(StepError::Device)?;
            state.profile.gpu_us += time.elapsed().as_micros() as u64;
            state.profile.gpu_particles += batch.len();
            state.profile.gpu_transfer_bytes += update.transfer_bytes(batch.len());
            state.profile.dispatches += 1;
            if motion {
                state.profile.motion_dispatches += 1;
                state.profile.motion_particles += batch.len();
            }
        }
        Ok(())
    }
    fn integrate(
        &self,
        state: &mut Snapshot,
        allow_gpu: bool,
        active: &mut dyn FnMut() -> bool,
    ) -> Result<(), StepError> {
        let mut runs = vec![Vec::new(); self.context.len()];
        for (i, q) in state.particles.iter_mut().enumerate() {
            q.prior = q.pos;
            q.world_hit = false;
            q.age += 1.;
            if q.age >= q.life {
                q.dead = true;
                continue;
            }
            self.follow(q);
            runs[q.emitter].push(i);
        }
        let mut motion = Vec::new();
        for (k, indices) in runs.into_iter().enumerate() {
            if indices.is_empty() {
                continue;
            }
            let e = &self.s.emitters[k];
            let c = &self.program.emitters[k];
            let ctx = &self.context[k];
            if allow_gpu
                && (self.s.backend == Backend::Gpu
                    || kernel::worthwhile(indices.len(), c.update.len()))
            {
                if c.update.is_empty() {
                    state.profile.motion_emitters += 1;
                    if motion.is_empty() {
                        motion = indices;
                    } else {
                        motion.extend(indices);
                    }
                } else {
                    let update = kernel::Update::Program {
                        emitter: e,
                        phase: ctx.phase,
                        code: &c.update,
                        stride: ctx.template.len() + c.fields.len(),
                    };
                    self.dispatch(state, &indices, update, active)?;
                }
                continue;
            }
            if allow_gpu && indices.len() >= kernel::AUTO_LIVE {
                state.profile.backend_reason = "auto_simple";
            }
            state.profile.cpu_particles += indices.len();
            for batch in indices.chunks(2048) {
                if !active() {
                    return Err("Simulation cancelled".into());
                }
                if c.update.is_empty() {
                    for &j in batch {
                        let q = &mut state.particles[j];
                        q.vel = vm::velocity(q.pos, q.vel, e, self.frame, ctx.phase);
                        q.pos += q.vel;
                        q.angle += q.spin;
                    }
                } else {
                    let mut row = [Vec4::ZERO; MAX_REGS];
                    for &j in batch {
                        let q = &mut state.particles[j];
                        self.fill(q, &mut row);
                        vm::exec(&c.update, &mut row);
                        vm::integrate(&mut row, e, self.frame, ctx.phase);
                        vm::unpack(q, &row);
                    }
                }
            }
        }
        // Updates never inspect another particle. Events and contacts still
        // run later in the original global ID order, independent of batching.
        if !motion.is_empty() {
            self.dispatch(state, &motion, kernel::Update::Motion, active)?;
        }
        Ok(())
    }

    fn distribution(
        &self,
        e: &Emitter,
        rng: &mut Stream,
        surface: &mut SurfaceSampler<'a>,
    ) -> Res<Option<(Vec3, Vec3, f32)>> {
        let axis = Vec3::from(e.direction).normalize();
        let facing = Quat::from_rotation_arc(Vec3::Y, axis);
        let (point, dir, strength) =
            match e.shape {
                Shape::Point => (Vec3::ZERO, axis, 1.),
                Shape::Sphere | Shape::Hemisphere | Shape::Surface => {
                    let n = rng.cone(
                        axis,
                        if e.shape == Shape::Hemisphere {
                            90.
                        } else {
                            180.
                        },
                    );
                    let radius = e.radius
                        * if e.shape == Shape::Surface {
                            1.
                        } else {
                            rng.next().cbrt()
                        };
                    (n * radius, n, 1.)
                }
                Shape::Ring => {
                    let n = facing * rng.ring();
                    (n * e.radius, n, 1.)
                }
                Shape::Cone => (
                    facing * rng.ring() * (e.radius * rng.next().sqrt()),
                    axis,
                    1.,
                ),
                Shape::Box => {
                    let v = Vec3::new(rng.centered(), rng.centered(), rng.centered());
                    (facing * v * e.radius, axis, 1.)
                }
                Shape::Mesh => {
                    let object =
                        self.p.scene.all().nth(e.mesh).ok_or_else(|| {
                            format!("Emitter {} needs scene mesh {}", e.name, e.mesh)
                        })?;
                    let pose = object.pose(self.frame);
                    if !object.enabled || pose.power <= 0. {
                        return Ok(None);
                    }
                    let data = object.geometry(self.frame, self.p.fps);
                    let (_, face, t) = surface
                        .sample(data, || rng.next())
                        .ok_or("Empty mesh emission surface")?;
                    let transform = pose.transform();
                    let [a, b, c] = face.map(|v| transform(v.to_array()));
                    let n = (b - a).cross(c - a).try_normalize().unwrap_or(axis);
                    (a * t.x + b * t.y + c * t.z, n, pose.power)
                }
            };
        let spread = if e.spread == 180.
            && matches!(
                e.shape,
                Shape::Sphere | Shape::Hemisphere | Shape::Surface | Shape::Ring | Shape::Mesh
            ) {
            0.
        } else {
            e.spread
        };
        Ok(Some((point, rng.cone(dir, spread), strength)))
    }
    fn particle(
        &self,
        k: usize,
        index: usize,
        id: u32,
        parent: Option<&Event>,
        surface: &mut SurfaceSampler<'a>,
    ) -> Res<Option<Particle>> {
        let e = &self.s.emitters[k];
        let ctx = &self.context[k];
        let seed = vm::hash(ctx.seed ^ (index as u32).wrapping_mul(0x9e37_79b9));
        let mut rng = Stream(seed);
        let Some((point, dir, power)) = self.distribution(e, &mut rng, surface)? else {
            return Ok(None);
        };
        let source =
            |v: &[[f32; 3]]| Vec3::from(v.get(index % v.len().max(1)).copied().unwrap_or([0.; 3]));
        let local = ctx.origin + point + source(&e.points);
        let local_v = ctx.velocity
            + dir * (power * e.speed * (1. - rng.next() * e.speed_spread))
            + e.jitter * Vec3::new(rng.centered(), rng.centered(), rng.centered())
            + source(&e.velocities);
        let life = (e.life * (1. - rng.next() * e.life_spread)).max(1.);
        let size = e
            .sizes
            .get(index % e.sizes.len().max(1))
            .copied()
            .unwrap_or(e.size)
            * (1. - rng.next() * e.size_spread);
        let mut pos = ctx.marker.transform_point3(local);
        let mut vel = ctx.marker.transform_vector3(local_v);
        let mut orientation = ctx.marker.to_scale_rotation_translation().1.normalize();
        if e.inherit_marker != 0. {
            vel += (pos - ctx.previous.transform_point3(local)) * e.inherit_marker;
        }
        let normal = parent.map_or(Vec3::ZERO, |v| Vec3::from(v.normal));
        let event_velocity = parent.map_or(Vec3::ZERO, |v| Vec3::from(v.velocity));
        if let Some(payload) = parent {
            if e.align_normal
                && let Some(n) = normal.try_normalize()
            {
                let d = Quat::from_rotation_arc(Vec3::Y, n);
                pos = d * pos;
                vel = d * vel;
                orientation = d * orientation;
            }
            pos += Vec3::from(payload.position);
            vel += event_velocity * e.inherit_velocity;
        }
        let attrs = if let Some(ev) = parent
            && e.inherit_attributes
        {
            ev.attrs.data.clone()
        } else {
            self.program.attrs.defaults.clone()
        };
        let mut angle = Vec3::from(e.angle);
        if !e.marker.is_empty() || e.align_normal {
            let base = Quat::from_euler(EulerRot::YXZ, angle.y, angle.x, angle.z);
            let (y, x, z) = (orientation * base).to_euler(EulerRot::YXZ);
            angle = Vec3::new(x, y, z);
        }
        let mut q = Particle {
            id,
            parent: parent.map_or(0, |v| v.id),
            emitter: k,
            index,
            pos,
            vel,
            age: 0.,
            life,
            size,
            color: e.color.into(),
            angle,
            spin: e.spin.into(),
            path: Vec::new(),
            normal,
            material: parent.map_or(0, |v| v.material),
            hits: 0,
            energy: parent.map_or(0., |v| v.energy),
            distance: 0.,
            water: parent.is_some_and(|v| v.water),
            depth: parent.map_or(0, |v| v.depth + 1),
            event_velocity,
            hit_speed: event_velocity.length(),
            custom: self.program.attrs.clone(),
            attrs,
            seed: seed & 0x00ff_ffff,
            dead: false,
            flags: 0,
            prior: pos,
            contact: None,
            world_hit: false,
        };
        let c = &self.program.emitters[k];
        if parent.is_some() {
            self.run(&mut q, &c.event);
        }
        if !q.dead {
            self.run(&mut q, &c.spawn);
        }
        q.prior = q.pos;
        q.path.push(q.pos);
        Ok(Some(q))
    }
}

type Cell = (usize, i32, i32, i32);
/// Listeners take priority over inspection-only records. A burst of unrelated
/// births cannot hide a contact that actually drives a child emitter.
struct Bus<'t, 'a> {
    tick: &'t Tick<'a>,
    queue: Vec<Event>,
    passive: Vec<Event>,
    merged: usize,
    dropped: usize,
    truncated: usize,
    groups: HashMap<(String, String), usize>,
    buckets: HashMap<Cell, Vec<Vec3>>,
}
impl<'t, 'a> Bus<'t, 'a> {
    fn new(tick: &'t Tick<'a>) -> Self {
        Self {
            tick,
            queue: vec![],
            passive: vec![],
            merged: 0,
            dropped: 0,
            truncated: 0,
            groups: HashMap::new(),
            buckets: HashMap::new(),
        }
    }
    fn listens(&self, e: &Emitter, source: &str) -> bool {
        let due = self.tick.frame + e.delay;
        e.count > 0
            && (e.source.is_empty() || e.source == source)
            && due >= e.start
            && due < crate::project::MAX_FRAMES
            && e.end.is_none_or(|end| due <= end)
    }
    fn accept(&mut self, name: &str, source: &str, pos: Vec3) -> Option<bool> {
        let s = self.tick.s;
        let routed = self
            .tick
            .program
            .sinks
            .get(name)
            .is_some_and(|sinks| sinks.iter().any(|&k| self.listens(&s.emitters[k], source)));
        if (if routed {
            self.queue.len()
        } else {
            self.passive.len()
        }) >= s.max_events
        {
            self.dropped += 1;
            self.truncated += usize::from(!routed);
            return None;
        }
        if s.merge_distance > 0. {
            let r = s.merge_distance.max(1e-7);
            let next = self.groups.len();
            let g = *self
                .groups
                .entry((name.into(), source.into()))
                .or_insert(next);
            let cell = (pos / r)
                .floor()
                .clamp(Vec3::splat(-1e8), Vec3::splat(1e8))
                .as_ivec3();
            for x in cell.x - 1..=cell.x + 1 {
                for y in cell.y - 1..=cell.y + 1 {
                    for z in cell.z - 1..=cell.z + 1 {
                        if let Some(points) = self.buckets.get(&(g, x, y, z))
                            && points.iter().any(|p| pos.distance_squared(*p) <= r * r)
                        {
                            self.merged += 1;
                            return None;
                        }
                    }
                }
            }
            self.buckets
                .entry((g, cell.x, cell.y, cell.z))
                .or_default()
                .push(pos);
        }
        Some(routed)
    }
    fn insert(&mut self, routed: bool, event: Event) {
        if routed {
            self.queue.push(event)
        } else {
            self.passive.push(event)
        }
    }
    fn emit(&mut self, q: &Particle, name: &str, collider: Option<usize>) {
        let source = &self.tick.s.emitters[q.emitter].name;
        let Some(routed) = self.accept(name, source, q.pos) else {
            return;
        };
        let incoming = matches!(name, "collision" | "water" | "peer");
        self.insert(
            routed,
            Event {
                frame: self.tick.frame,
                event: name.into(),
                emitter: source.clone(),
                id: q.id,
                parent: q.parent,
                depth: q.depth,
                position: q.pos.to_array(),
                velocity: if incoming { q.event_velocity } else { q.vel }.to_array(),
                normal: q.normal.to_array(),
                material: q.material,
                energy: q.energy,
                water: q.water,
                collider,
                attrs: Payload {
                    schema: q.custom.clone(),
                    data: q.attrs.clone(),
                },
            },
        );
    }
    fn flush(&mut self, q: &mut Particle) {
        while q.flags != 0 {
            let i = q.flags.trailing_zeros();
            q.flags &= q.flags - 1;
            self.emit(q, &self.tick.program.names[i as usize], None);
        }
    }
    fn death(&mut self, q: &mut Particle, perf: &mut Profile) {
        perf.deaths += 1;
        self.tick
            .run(q, &self.tick.program.emitters[q.emitter].death);
        self.flush(q);
        self.emit(q, "death", None);
    }
    fn contact(&mut self, q: &mut Particle, peer: bool, collider: Option<usize>) {
        self.tick
            .run(q, &self.tick.program.emitters[q.emitter].collision);
        self.emit(q, "collision", collider);
        if peer {
            self.emit(q, "peer", None);
        }
        if q.water {
            self.emit(q, "water", collider);
        }
        self.flush(q);
    }
    fn settle(
        &mut self,
        state: &mut Snapshot,
        allow_gpu: bool,
        active: &mut dyn FnMut() -> bool,
    ) -> Result<(), StepError> {
        let tick = self.tick;
        let time = Instant::now();
        let mut scene = if tick.program.uses_colliders && !state.particles.is_empty() {
            Some(contacts::Scene::new(
                crate::colliders::World::build(tick.p, tick.frame)?,
                state.particles.len(),
            ))
        } else {
            None
        };
        for (idx, q) in state.particles.iter_mut().enumerate() {
            if idx % 2048 == 0 && !active() {
                return Err("Simulation cancelled".into());
            }
            let e = &tick.s.emitters[q.emitter];
            self.flush(q);
            if !q.dead
                && e.collide
                && let Some(world) = &mut scene
            {
                world.sweep(idx, q, e, &mut state.profile, |q, collider| {
                    self.contact(q, false, Some(collider))
                });
            }
        }
        if tick.s.emitters.iter().any(|e| e.peers) {
            contacts::peers(
                tick.s,
                &mut state.particles,
                &mut state.profile,
                scene.as_mut(),
                allow_gpu,
                active,
                |q, collider| self.contact(q, collider.is_none(), collider),
            )?;
        }
        state.profile.collision_us = time.elapsed().as_micros() as u64;
        for q in &mut state.particles {
            if !q.dead {
                let c = &tick.program.emitters[q.emitter];
                q.distance = (q.distance + q.pos.distance(q.prior)).min(vm::MAX_VALUE);
                tick.run(q, &c.after);
                if q.age >= q.life {
                    q.dead = true;
                }
                self.flush(q);
            }
            if q.dead {
                self.death(q, &mut state.profile);
            } else {
                let n = tick.s.emitters[q.emitter].trail;
                if n == 0 {
                    q.path[0] = q.pos;
                } else {
                    if q.path.len() > n {
                        q.path.remove(0);
                    }
                    q.path.push(q.pos);
                }
            }
        }
        state.particles.retain(|q| !q.dead);
        Ok(())
    }
    fn burst(
        &mut self,
        state: &mut Snapshot,
        k: usize,
        parent: Option<&Event>,
        surface: &mut SurfaceSampler<'a>,
        active: &mut dyn FnMut() -> bool,
    ) -> Res<()> {
        let tick = self.tick;
        let e = &tick.s.emitters[k];
        if !e.enabled || tick.frame < e.start || e.end.is_some_and(|end| tick.frame > end) {
            return Ok(());
        }
        let requested = if parent.is_some() {
            e.count as usize
        } else {
            let mut local = tick.frame - e.start;
            if e.period > 0 {
                local %= e.period;
            }
            if local >= e.duration {
                return Ok(());
            }
            let births = |t: usize| (e.count as usize * t).div_ceil(e.duration);
            births(local + 1) - births(local)
        };
        let mass = state.carry[k] + requested as f32 * tick.context[k].rate;
        let count = mass.floor() as usize;
        state.carry[k] = mass.fract();
        let limit = tick.s.max_particles;
        let room = (limit - state.particles.len()).min(limit.saturating_sub(state.profile.births));
        if count > room {
            state.profile.dropped_particles =
                state.profile.dropped_particles.saturating_add(count - room);
        }
        for i in 0..count.min(room) {
            if i % 2048 == 0 && !active() {
                return Err("Simulation cancelled".into());
            }
            let index = state.ordinals[k];
            state.ordinals[k] += 1;
            let Some(mut q) = tick.particle(k, index, state.next_id, parent, surface)? else {
                continue;
            };
            state.next_id = state.next_id.checked_add(1).ok_or("Particle ID overflow")?;
            state.profile.births += 1;
            self.emit(&q, "birth", None);
            self.flush(&mut q);
            if q.dead {
                self.death(&mut q, &mut state.profile);
            } else {
                state.particles.push(q);
            }
        }
        Ok(())
    }
    fn produce(&mut self, state: &mut Snapshot, active: &mut dyn FnMut() -> bool) -> Res<()> {
        let tick = self.tick;
        let mut surfaces: Vec<SurfaceSampler<'a>> = (0..tick.s.emitters.len())
            .map(|_| SurfaceSampler::default())
            .collect();
        if let Some(due) = state.deferred.remove(&tick.frame) {
            for (k, parent) in &due {
                self.burst(state, *k, Some(parent), &mut surfaces[*k], active)?;
            }
        }
        let mut deferred = state.deferred.values().map(Vec::len).sum::<usize>();
        if let Some(sources) = tick.program.signals.get(&tick.frame) {
            for ev in sources {
                if let Some(routed) = self.accept(&ev.event, "", ev.position.into()) {
                    self.insert(routed, ev.clone());
                }
            }
        }
        for (k, e) in tick.s.emitters.iter().enumerate() {
            if e.on.is_empty() {
                self.burst(state, k, None, &mut surfaces[k], active)?;
            }
        }
        let mut i = 0;
        while i < self.queue.len() {
            if i % 512 == 0 && !active() {
                return Err("Simulation cancelled".into());
            }
            let parent = Arc::new(self.queue[i].clone());
            i += 1;
            for &k in &tick.program.sinks[&parent.event] {
                let e = &tick.s.emitters[k];
                if !self.listens(e, &parent.emitter) {
                    continue;
                }
                if parent.depth >= tick.s.max_depth {
                    state.profile.depth_limited += 1;
                    continue;
                }
                if e.delay > 0 {
                    let due = tick.frame + e.delay;
                    if deferred >= MAX_DEFERRED {
                        self.dropped += 1;
                        continue;
                    }
                    deferred += 1;
                    state
                        .deferred
                        .entry(due)
                        .or_default()
                        .push((k, parent.clone()));
                } else {
                    self.burst(state, k, Some(&parent), &mut surfaces[k], active)?;
                }
            }
        }
        let room = tick.s.max_events - self.queue.len();
        let hidden = self.passive.len().saturating_sub(room);
        self.dropped += hidden;
        self.queue.extend(self.passive.drain(..).take(room));
        state.profile.dropped_events = self.dropped;
        state.profile.truncated_records = self.truncated + hidden;
        state.profile.merged_events = self.merged;
        state.events = std::mem::take(&mut self.queue);
        Ok(())
    }
}

pub(super) fn advance(
    p: &Project,
    s: &System,
    program: &Program,
    state: &mut Snapshot,
    seed: u32,
    allow_gpu: bool,
    active: &mut dyn FnMut() -> bool,
) -> Result<(), StepError> {
    let tick = Tick::new(p, s, program, state, seed)?;
    state.events.clear();
    tick.integrate(state, allow_gpu, active)?;
    let mut bus = Bus::new(&tick);
    bus.settle(state, allow_gpu, active)?;
    bus.produce(state, active)?;
    let mut points = 0usize;
    for q in &state.particles {
        points += q.path.len();
        if !q.pos.is_finite()
            || q.pos.abs().max_element() > 1e7
            || !q.vel.is_finite()
            || q.vel.abs().max_element() > 1e6
            || !q.angle.is_finite()
            || !q.color.is_finite()
            || !q.size.is_finite()
            || q.attrs.iter().any(|v| !v.is_finite())
        {
            return Err(format!("Particle {} left the finite simulation domain", q.id).into());
        }
    }
    if points > MAX_TRAIL_POINTS {
        return Err("More than 12M path points. Shorten trails or lower count.".into());
    }
    Ok(())
}
