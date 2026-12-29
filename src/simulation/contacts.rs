// SPDX-License-Identifier: GPL-3.0-only
//! Contact response uses the same world positions used by the renderers and
//! event stream. Swept sphere pairs have deterministic traversal and hard
//! work limits; an overfull spatial region is diagnosed rather than silently
//! dropping a subset of colliders.
use super::dynamics::StepError;
use super::*;
use crate::colliders::World;
use std::collections::HashMap;
const REST: f32 = 0.00025;
pub(super) const MAX_PAIRS: usize = 4_000_000;
const MAX_HITS: usize = 262_144;
pub(super) fn radius(q: &Particle, e: &Emitter) -> f32 {
    if e.collision_radius > 0. {
        e.collision_radius
    } else {
        q.size.max(0.00001)
    }
}
pub(super) fn mass(q: &Particle) -> f32 {
    if q.custom.by_name.contains_key("mass") {
        q.value("mass").x.clamp(0.0001, 1e6)
    } else {
        1.
    }
}
pub(super) fn kinetic(q: &Particle, velocity: Vec3) -> f64 {
    0.5 * mass(q) as f64 * velocity.length_squared() as f64
}
/// Inspect only passive contact responses. Scripted forces and moving
/// surfaces can add energy on purpose. Check the surface-relative frame
/// before invoking an artist's collision script.
fn audit_response(perf: &mut Profile, id: u32, before: f64, after: f64, driven: bool) {
    let gain = after - before;
    if gain <= 1e-9 + before * 0.00005 {
        return;
    }
    if driven {
        perf.driven_energy_gains += 1;
    } else {
        perf.passive_energy_gains += 1;
        if gain > perf.max_passive_energy_gain {
            perf.max_passive_energy_gain = gain;
            perf.energy_gain_id = Some(id);
        }
    }
}
fn set_contact(
    q: &mut Particle,
    velocity: Vec3,
    speed: f32,
    normal: Vec3,
    material: u32,
    water: bool,
) {
    q.normal = normal;
    q.event_velocity = velocity;
    q.hit_speed = speed;
    q.energy = (0.5 * mass(q) * speed * speed).min(vm::MAX_VALUE);
    q.material = material;
    q.water = water;
    q.hits = q.hits.saturating_add(1);
}
pub(super) const MAX_IMPACTS: usize = 8;

/// Share one per-particle budget between the ordinary world sweep and any
/// follow-up corrections from peer impulses. Indices stay stable until settle
/// removes dead particles.
pub(super) struct Scene {
    world: World,
    impacts: Vec<u8>,
}

impl Scene {
    pub(super) fn new(world: World, count: usize) -> Self {
        Self {
            world,
            impacts: vec![0; count],
        }
    }

    fn exhausted(&mut self, idx: usize, perf: &mut Profile) -> bool {
        let n = &mut self.impacts[idx];
        if usize::from(*n) == MAX_IMPACTS {
            *n += 1; // mark as reported, even with many more peers
            perf.contact_limit += 1;
        }
        usize::from(*n) >= MAX_IMPACTS
    }

    /// A bounce changes the remaining trajectory. Continue sweeping in global
    /// frame time, including moving geometry. A contact script can change the
    /// outgoing direction or kill the particle before the next sub-step.
    pub(super) fn sweep(
        &mut self,
        idx: usize,
        q: &mut Particle,
        e: &Emitter,
        perf: &mut Profile,
        mut contact: impl FnMut(&mut Particle, usize),
    ) {
        let mut from = q.prior;
        let mut elapsed = 0.;
        loop {
            let previous = q.contact.take();
            perf.world_sweeps += 1;
            let Some(hit) = self.world.sweep_from(from, q.pos, radius(q, e), elapsed) else {
                // A tangent slide ending without another impact is still a resting contact.
                if self.impacts[idx] != 0 {
                    q.contact = previous;
                }
                return;
            };
            self.impacts[idx] += 1;
            q.world_hit = true;
            if e.penetration > 0. && previous == Some(hit.collider) {
                q.contact = previous;
                return;
            }
            elapsed = (elapsed + (1. - elapsed) * hit.t).clamp(0., 1.);
            q.pos = hit.position;
            if respond(q, e, hit, previous, false, perf) {
                contact(q, hit.collider);
            }
            if q.dead || elapsed >= 1. {
                return;
            }
            if e.penetration > 0. {
                // Intentional pass-through. Do not hit the entry face repeatedly.
                q.pos += q.vel * (1. - elapsed);
                return;
            }
            if self.exhausted(idx, perf) {
                // Never advance untested through another wall after the budget.
                q.pos = hit.position;
                return;
            }
            from = q.pos;
            q.pos += q.vel * (1. - elapsed);
        }
    }

    /// A peer impulse (or just separating two overlapping spheres) can push a
    /// settled particle through a support. Sweep only the displacement from
    /// the last verified endpoint, not the previous frame or an already
    /// reflected trajectory. Slide the residual correction along each wall.
    fn correct(
        &mut self,
        idx: usize,
        q: &mut Particle,
        e: &Emitter,
        mut from: Vec3,
        perf: &mut Profile,
        mut peer: bool,
        contact: &mut impl FnMut(&mut Particle, Option<usize>),
    ) {
        while from != q.pos {
            if self.exhausted(idx, perf) {
                q.pos = from;
                break;
            }
            perf.world_sweeps += 1;
            let Some(hit) = self.world.sweep_correction(from, q.pos, radius(q, e)) else {
                break;
            };
            self.impacts[idx] += 1;
            q.world_hit = true;
            let remainder = (q.pos - from) * (1. - hit.t);
            let slide = remainder - hit.normal * remainder.dot(hit.normal);
            q.pos = hit.position;
            // Peer events must see a safe position and their own normal before
            // a possible second, world contact replaces the event attributes.
            if peer {
                contact(q, None);
                peer = false;
                if q.dead {
                    return;
                }
            }
            // Pure overlap correction must not cancel an outward velocity.
            if (q.vel - hit.velocity).dot(hit.normal) < 0. {
                let previous = q.contact.take();
                if respond(q, e, hit, previous, true, perf) {
                    contact(q, Some(hit.collider));
                    if q.dead {
                        return;
                    }
                }
            }
            from = q.pos;
            q.pos += slide;
        }
        if peer {
            contact(q, None);
        }
    }
}

fn respond(
    q: &mut Particle,
    e: &Emitter,
    hit: crate::colliders::Hit,
    previous: Option<usize>,
    correction: bool,
    perf: &mut Profile,
) -> bool {
    let incoming = q.vel;
    let rel = incoming - hit.velocity;
    let normal_speed = rel.dot(hit.normal);
    let speed = (-normal_speed).max(0.);
    let mut emit = true;
    if e.penetration > 0. {
        q.contact = Some(hit.collider);
        q.vel = hit.velocity + rel * e.penetration;
    } else {
        let tangent = rel - normal_speed * hit.normal;
        let sticking = (1. - hit.stick) * (1. - e.stick);
        let bounce = (e.bounce * hit.bounce).min(2.) * speed * sticking;
        let friction = (1. - e.friction) * (1. - hit.friction) * sticking;
        // A rebound smaller than half the gravity increment cannot span
        // a full time step. Suppress recurring events for resting contacts.
        let downward = (-Vec3::from(e.gravity).dot(hit.normal)).max(0.);
        let rest = bounce < REST.max(downward * 0.5);
        q.vel = hit.velocity + tangent * friction + hit.normal * if rest { 0. } else { bounce };
        if rest {
            q.contact = Some(hit.collider);
            // For a correction t measures distance, not elapsed frame time.
            emit = previous != q.contact || (!correction && hit.t >= 0.01);
        }
    }
    audit_response(
        perf,
        q.id,
        kinetic(q, rel),
        kinetic(q, q.vel - hit.velocity),
        e.penetration == 0. && e.bounce * hit.bounce > 1.,
    );
    if emit {
        set_contact(q, incoming, speed, hit.normal, hit.material, hit.water);
        perf.collisions += 1;
    }
    emit
}

fn pair(
    a: &mut Particle,
    b: &mut Particle,
    e: &Emitter,
    f: &Emitter,
    ra: f32,
    rb: f32,
    perf: &mut Profile,
) -> bool {
    let r = ra + rb;
    let delta = a.prior - b.prior;
    let da = a.pos - a.prior;
    let db = b.pos - b.prior;
    let d = da - db;
    let gap = delta.length_squared() - r * r;
    let t = if gap <= 0. {
        0.
    } else {
        let vel = d.length_squared();
        let closing = delta.dot(d);
        if closing >= 0. || vel <= 1e-14 {
            return false;
        }
        let disc = closing * closing - gap * vel;
        if disc < 0. {
            return false;
        }
        let time = gap / (-closing + disc.sqrt());
        if time > 1. {
            return false;
        }
        time
    };
    let p = a.prior + t * da;
    let q = b.prior + t * db;
    let n = (p - q)
        .try_normalize()
        .or_else(|| (-d).try_normalize())
        .unwrap_or(Vec3::X);
    let va = a.vel;
    let vb = b.vel;
    let dv = va - vb;
    let vn = dv.dot(n);
    let w1 = 1. / mass(a);
    let w2 = 1. / mass(b);
    let fraction = w1 / (w1 + w2);
    let adjust = |a: &mut Particle, b: &mut Particle| {
        let overlap = r - (a.pos - b.pos).dot(n);
        if overlap > 0. {
            a.pos += n * (overlap * fraction);
            b.pos -= n * (overlap * (1. - fraction));
        }
    };
    if vn >= -1e-7 {
        adjust(a, b);
        return false;
    }
    let rebound = (e.bounce * f.bounce).sqrt();
    let tangent = dv - vn * n;
    let impulse = -n * (1. + rebound) * vn - tangent * (e.friction * f.friction).sqrt();
    a.vel += impulse * fraction;
    b.vel -= impulse * (1. - fraction);
    audit_response(
        perf,
        a.id,
        kinetic(a, va) + kinetic(b, vb),
        kinetic(a, a.vel) + kinetic(b, b.vel),
        rebound > 1.,
    );
    a.pos = p + a.vel * (1. - t);
    b.pos = q + b.vel * (1. - t);
    adjust(a, b);
    let material_a = a.value("material_id").x as u32;
    let material_b = b.value("material_id").x as u32;
    set_contact(a, va, -vn, n, material_b, false);
    set_contact(b, vb, -vn, -n, material_a, false);
    true
}

/// Rows use the compact participant order (ascending stable ID). Atomics
/// allocate GPU rows in any order. The key restores the reference traversal
/// (x, y, z, then earlier particle ID) before a single impulse is applied.
pub(super) struct Candidates {
    pub rows: Vec<[u32; 2]>,
    pub keys: Vec<u32>,
}
const INDEX_BITS: u32 = 18;
const INDEX_MASK: u32 = (1 << INDEX_BITS) - 1;
impl Candidates {
    pub fn row(&self, i: usize) -> &[u32] {
        let [base, count] = self.rows[i];
        &self.keys[base as usize..(base + count) as usize]
    }
    pub fn canonicalize(&mut self) -> Res<()> {
        let mut total = 0usize;
        for (i, &[offset, count]) in self.rows.iter().enumerate() {
            let end = offset as usize + count as usize;
            if count as usize > i || end > self.keys.len() {
                return Err(format!("Invalid GPU peer range for participant {i}"));
            }
            let row = &mut self.keys[offset as usize..end];
            row.sort_unstable();
            let mut prev = None;
            for &key in &*row {
                if key >> INDEX_BITS >= 27 || (key & INDEX_MASK) as usize >= i || prev == Some(key)
                {
                    return Err(format!("Invalid GPU peer candidate for participant {i}"));
                }
                prev = Some(key);
            }
            total += count as usize;
        }
        if total != self.keys.len() {
            return Err("Incomplete GPU peer readback".into());
        }
        Ok(())
    }
}
pub(super) const PAIR_BUDGET: &str =
    "Peer broad phase exceeded 4M pairs in one frame. Spread the source or reduce the peer layer.";

const NONE: u32 = u32::MAX;
type Cell = (i32, i32, i32);

/// The compact table has one head per occupied cell, with a predecessor
/// for each particle. Exact keys in a spill map keep hostile probe clusters
/// bounded without turning a hash alias into a physical contact.
struct CpuHash {
    heads: Vec<u32>,
    links: Vec<(Cell, u32)>,
    spill: HashMap<Cell, u32>,
}
pub(super) fn bucket_count(n: usize) -> usize {
    (4 * n).next_power_of_two().max(16)
}
impl CpuHash {
    fn new(n: usize) -> Self {
        Self {
            heads: vec![NONE; bucket_count(n)],
            links: Vec::with_capacity(n),
            spill: HashMap::new(),
        }
    }
    #[inline]
    fn previous(&mut self, cell: Cell, insert: bool) -> u32 {
        let mask = self.heads.len() - 1;
        let key = (cell.0 as u32).wrapping_mul(0x9e37_79b9)
            ^ (cell.1 as u32).wrapping_mul(0x7f4a_7c15)
            ^ (cell.2 as u32).wrapping_mul(0x85eb_ca6b);
        let mut h = vm::hash(key) as usize & mask;
        for _ in 0..32 {
            let slot = self.heads[h];
            if slot == NONE || self.links[slot as usize].0 == cell {
                if insert {
                    self.heads[h] = self.links.len() as u32;
                    self.links.push((cell, slot));
                }
                return slot;
            }
            h = (h + 1) & mask;
        }
        if insert {
            let prev = self
                .spill
                .insert(cell, self.links.len() as u32)
                .unwrap_or(NONE);
            self.links.push((cell, prev));
            prev
        } else {
            self.spill.get(&cell).copied().unwrap_or(NONE)
        }
    }
}
pub(super) fn cpu_candidates(
    sums: &[[f32; 4]],
    scale: f32,
    active: &mut dyn FnMut() -> bool,
) -> Res<Candidates> {
    let mut cells = CpuHash::new(sums.len());
    let mut keys = Vec::new();
    let mut rows = Vec::with_capacity(sums.len());
    for (i, v) in sums.iter().enumerate() {
        if i % 1024 == 0 && !active() {
            return Err("Simulation cancelled".into());
        }
        let cell = (Vec3::from_slice(v) * scale)
            .floor()
            .clamp(Vec3::splat(-1e8), Vec3::splat(1e8))
            .as_ivec3();
        let start = keys.len();
        let mut ordinal = 0u32;
        for x in cell.x - 1..=cell.x + 1 {
            for y in cell.y - 1..=cell.y + 1 {
                for z in cell.z - 1..=cell.z + 1 {
                    let mut head = cells.previous((x, y, z), ordinal == 13);
                    let group = keys.len();
                    while head != NONE {
                        if keys.len() == MAX_PAIRS {
                            return Err(PAIR_BUDGET.into());
                        }
                        keys.push((ordinal << INDEX_BITS) | head);
                        head = cells.links[head as usize].1;
                    }
                    if keys.len() > group + 1 {
                        keys[group..].reverse();
                    }
                    ordinal += 1;
                }
            }
        }
        rows.push([start as u32, (keys.len() - start) as u32]);
    }
    Ok(Candidates { rows, keys })
}

pub(super) fn peers(
    s: &System,
    particles: &mut [Particle],
    perf: &mut Profile,
    mut scene: Option<&mut Scene>,
    allow_gpu: bool,
    active: &mut dyn FnMut() -> bool,
    mut contact: impl FnMut(&mut Particle, Option<usize>),
) -> Result<(), StepError> {
    // Every swept sphere fits in the cube of this width centered on the midpoint.
    // One neighborhood always covers the two original paths, even for fast shots.
    let time = std::time::Instant::now();
    let mut width = 0.0001f32;
    let mut indices = Vec::new();
    let mut sums = Vec::new();
    for (i, q) in particles.iter().enumerate() {
        let e = &s.emitters[q.emitter];
        if e.peers && !q.dead {
            width = width.max((q.pos - q.prior).abs().max_element() + 2. * radius(q, e));
            indices.push(i);
            sums.push((q.pos + q.prior).extend(0.).to_array());
        }
    }
    let n = indices.len();
    perf.peer_live = n;
    if n < 2 {
        perf.peer_broad_us = time.elapsed().as_micros() as u64;
        return Ok(());
    }
    if !active() {
        return Err("Simulation cancelled".into());
    }
    let scale = 0.5 / width;
    let pairs = if allow_gpu && (s.backend == Backend::Gpu || n >= kernel::AUTO_PEERS) {
        let t = std::time::Instant::now();
        let result = kernel::candidates(&sums, scale)
            .map_err(StepError::Device)?
            .ok_or(PAIR_BUDGET)?;
        perf.peer_backend = "gpu";
        perf.device = result.device;
        perf.peer_hash_buckets = result.buckets;
        perf.peer_readbacks = result.readbacks;
        perf.peer_dispatches = 2;
        perf.peer_transfer_bytes = result.transfer_bytes;
        perf.peer_gpu_us = t.elapsed().as_micros() as u64;
        perf.gpu_us += perf.peer_gpu_us;
        perf.gpu_transfer_bytes += perf.peer_transfer_bytes;
        perf.dispatches += perf.peer_dispatches;
        result.pairs
    } else {
        perf.peer_backend = "cpu";
        perf.peer_hash_buckets = bucket_count(n);
        cpu_candidates(&sums, scale, active)?
    };
    perf.peer_broad_us = time.elapsed().as_micros() as u64;
    perf.peer_checks = pairs.keys.len();
    for (k, &idx) in indices.iter().enumerate() {
        if k % 256 == 0 && !active() {
            return Err("Simulation cancelled".into());
        }
        let row = pairs.row(k);
        perf.peer_max_neighbors = perf.peer_max_neighbors.max(row.len());
        if row.is_empty() {
            continue;
        }
        let (past, tail) = particles.split_at_mut(idx);
        let q = &mut tail[0];
        let e = &s.emitters[q.emitter];
        for &key in row {
            let other_idx = indices[(key & INDEX_MASK) as usize];
            let other = &mut past[other_idx];
            if q.dead || other.dead {
                continue;
            }
            let f = &s.emitters[other.emitter];
            let (from_a, from_b) = (q.pos, other.pos);
            let (r, ro) = (radius(q, e), radius(other, f));
            let hit = pair(q, other, e, f, r, ro, perf);
            if hit {
                perf.peer_hits += 1;
                if perf.peer_hits > MAX_HITS {
                    return Err("Exceeded 262144 peer contacts per frame".into());
                }
            } else if q.pos == from_a && other.pos == from_b {
                continue;
            }
            for (i, body, emitter, from) in [
                (other_idx, &mut *other, f, from_b),
                (idx, &mut *q, e, from_a),
            ] {
                if emitter.collide
                    && emitter.penetration == 0.
                    && let Some(scene) = scene.as_deref_mut()
                {
                    scene.correct(i, body, emitter, from, perf, hit, &mut contact);
                } else if hit {
                    contact(body, None);
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene(graph: Value) -> Project {
        let system: System = serde_json::from_value(graph).unwrap();
        compile(&system).unwrap();
        Project {
            simulation: Some(Arc::new(system)),
            ..Project::default()
        }
    }

    #[test]
    fn peer_pressure_slides_along_resting_water_without_duplicate_splashes() {
        let p = scene(json!({
            "backend":"cpu",
            "colliders":[{"shape":"box","center":[0,-0.12,0],"half":[0.31,0.12,0.75],
                "water":true, "material":9}],
            "emitters":[{"count":2,"peers":true,"collide":true,"size":0.01,
                "bounce":0,"friction":0,"points":[[0,0.010002,0],[0.01,0.04,0]],
                "velocities":[[0,-0.004,0],[-0.01,-0.024,0]]}]
        }));
        let s = snapshot(&p, 1).unwrap();
        let q = &s.particles[0];
        assert_eq!(s.profile.peer_hits, 1);
        assert_eq!(s.profile.collisions, 1);
        assert!(q.pos.y >= 0.01 && q.vel.y.abs() < 1e-6);
        assert!(q.pos.x < -1e-4 && q.vel.x < 0.);
        assert_eq!(s.events.iter().filter(|ev| ev.event == "water").count(), 1);
        assert_eq!(s.events.iter().filter(|ev| ev.event == "peer").count(), 2);
        assert!(s.events.iter().all(|ev| ev.position[1] >= 0.01));
        assert_eq!(s.profile.passive_energy_gains, 0);
        let result = query(&p, "simulation_validate", &json!({"frame":1}), &mut || true).unwrap();
        assert_eq!(result["sampled_possible_penetrations"], 0);
    }

    #[test]
    fn separating_overlaps_cannot_push_through_ground_or_cancel_outgoing_motion() {
        let p = scene(json!({
            "backend":"cpu",
            "colliders":[{"shape":"plane","center":[0,0,0]}],
            "emitters":[{"count":2,"peers":true,"collide":true,"size":0.01,
                "points":[[0,0.01001,0],[0,0.025,0]],"velocity":[0.001,0.001,0]}]
        }));
        let s = snapshot(&p, 1).unwrap();
        let q = &s.particles[0];
        assert!(q.pos.y >= 0.01 && q.pos.y < 0.01001);
        assert!((q.vel.y - 0.001).abs() < 1e-6);
        assert!(s.events.is_empty());
        assert_eq!(s.profile.peer_hits, 0);
    }

    #[test]
    fn fast_peer_impulse_uses_end_pose_and_world_velocity_of_a_thin_moving_wall() {
        let mut p = scene(json!({
            "backend":"cpu",
            "colliders":[{"shape":"box","center":[0.05,0,0],"half":[0.002,0.5,0.5],
                "velocity":[0.02,0,0],"material":7}],
            "emitters":[
                {"name":"ball","peers":true,"collide":true,"bounce":1,"friction":0},
                {"name":"striker","peers":true,"position":[-0.1,0,0],"velocity":[0.35,0,0],
                    "bounce":1,"friction":0}
            ]
        }));
        let s = snapshot(&p, 1).unwrap();
        let q = &s.particles[0];
        assert_eq!(s.profile.peer_hits, 1);
        assert_eq!(s.profile.collisions, 1);
        assert!((q.pos.x - 0.058).abs() < 1e-5);
        assert!((q.vel.x + 0.31).abs() < 1e-5);
        assert_eq!(s.profile.passive_energy_gains, 0);
        let wall = s.events.iter().find(|e| e.collider == Some(0)).unwrap();
        assert_eq!(wall.material, 7);
        assert!((wall.velocity[0] - 0.35).abs() < 1e-5);
        assert!(s.events.iter().all(|e| e.position[0] <= 0.05801));
        Arc::make_mut(p.simulation.as_mut().unwrap()).emitters[0].penetration = 1.;
        let through = snapshot(&p, 1).unwrap();
        assert!(through.particles[0].pos.x > 0.2);
        assert_eq!(through.profile.collisions, 0);
    }

    #[test]
    fn ordinary_sweeps_and_peer_corrections_share_one_contact_budget() {
        let p = scene(json!({
            "backend":"cpu",
            "colliders":[{"shape":"plane","center":[0,0,0]}],
            "emitters":[{"collide":true,"peers":true,"bounce":0,
                "position":[0,0.011,0],"velocity":[0,-0.005,0]}]
        }));
        let mut q = snapshot(&p, 0).unwrap().particles[0].clone();
        let e = &p.simulation.as_ref().unwrap().emitters[0];
        let mut scene = Scene::new(World::build(&p, 1).unwrap(), 1);
        let mut perf = Profile::default();
        q.prior = q.pos;
        q.pos += q.vel;
        scene.sweep(0, &mut q, e, &mut perf, |_, _| {});
        assert_eq!(perf.collisions, 1);
        for _ in 0..MAX_IMPACTS + 3 {
            let from = q.pos;
            q.pos.y = -0.01;
            q.vel.y = -0.02;
            scene.correct(0, &mut q, e, from, &mut perf, false, &mut |_, _| {});
            assert!(q.pos.y >= 0.01);
        }
        assert_eq!(perf.contact_limit, 1);
        assert_eq!(perf.world_sweeps, MAX_IMPACTS + 1); // one free slide after the first sweep
    }
}
