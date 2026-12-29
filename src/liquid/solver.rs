// SPDX-License-Identifier: GPL-3.0-only
//! A spatially hashed, symmetric SPH pair step for free water, an aerated
//! particle phase, and a damped finite-difference free surface. Linear
//! gravity waves are suitable here: overturning sheets leave the grid.
use super::*;
use std::f32::consts::TAU;
pub(super) const EXTENT: f32 = 1.21;
const MAX_ACTIVE: usize = 56_000;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Phase {
    Water,
    Spray,
    Bubble,
    Mist,
}
#[derive(Clone, Copy, Debug)]
pub(super) struct Drop {
    pub p: Vec3,
    pub v: Vec3,
    pub r: f32,
    pub air: f32,
    pub age: f32,
    pub life: f32,
    pub phase: Phase,
    pub id: u32,
}
#[derive(Clone)]
pub(super) struct Surface {
    pub n: usize,
    pub height: Vec<f32>,
    pub velocity: Vec<f32>,
    pub froth: Vec<f32>,
}
impl Surface {
    fn new(n: usize) -> Self {
        Self {
            n,
            height: vec![0.; n * n],
            velocity: vec![0.; n * n],
            froth: vec![0.; n * n],
        }
    }
    pub(super) fn scale(&self) -> f32 {
        (self.n - 1) as f32 / (2. * EXTENT)
    }
    // A compact push-pull stencil, with a compensating trough around
    // the centre. Deposits use the impact footprint instead of a texel.
    pub(super) fn impulse(&mut self, p: Vec2, r: f32, energy: f32, foam: f32) {
        let s = self.scale();
        let mid = (p + EXTENT) * s;
        let rad = (r * s).max(1.65);
        let min = (mid - rad).floor().max(Vec2::ONE).as_ivec2();
        let max = (mid + rad)
            .ceil()
            .min(Vec2::splat(self.n as f32 - 2.))
            .as_ivec2();
        let inv = 1. / (rad * rad);
        for z in min.y..=max.y {
            let dy = (z as f32 - mid.y).powi(2);
            for x in min.x..=max.x {
                let a = ((x as f32 - mid.x).powi(2) + dy) * inv;
                if a >= 1. {
                    continue;
                }
                let i = z as usize * self.n + x as usize;
                let b = (1. - a) * (1. - a);
                self.velocity[i] =
                    (self.velocity[i] + energy * b * (1. - 4. * a)).clamp(-0.095, 0.095);
                self.froth[i] = (self.froth[i] + foam * b).min(1.7);
            }
        }
    }
    fn flow(&mut self, e: &Liquid, barrier: Option<Barrier<'_>>, walls: &mut Vec<bool>) {
        let n = self.n;
        // The height equation is linearized at the resting interface. A
        // solid crossing that plane reflects waves with zero normal flux.
        // A floating plate only clips the part of a crest it actually touches.
        if let Some(b) = barrier {
            let step = self.scale().recip();
            walls.resize(n * n, false);
            for z in 0..n {
                for x in 0..n {
                    let i = z * n + x;
                    let point = Vec3::new(x as f32 * step - EXTENT, 0., z as f32 * step - EXTENT);
                    walls[i] = b.blocks(point);
                    if walls[i] {
                        self.height[i] = 0.;
                        self.velocity[i] = 0.;
                        self.froth[i] = 0.;
                    }
                }
            }
        } else {
            walls.clear();
        }
        // Keep propagation speed in *world* units when quality changes.
        // 2D Courant number stays below 1/sqrt(2) for every allowed grid.
        let speed = self.scale() * 0.0146;
        let steps = (speed / 0.64).ceil().max(1.) as usize;
        let dt = 1. / steps as f32;
        let k = speed * speed * dt;
        let visc = (1. - dt * (0.032 * e.damping + 0.006 * e.viscosity)).max(0.01);
        let decay = (-dt * 0.084 * e.damping.sqrt()).exp();
        for _ in 0..steps {
            let h = &self.height;
            for z in 1..n - 1 {
                let edge_z = z.min(n - 1 - z);
                for x in 1..n - 1 {
                    let i = z * n + x;
                    let lap = if walls.is_empty() {
                        h[i + 1] + h[i - 1] + h[i - n] + h[i + n] - 4. * h[i]
                    } else {
                        if walls[i] {
                            continue;
                        }
                        let at = |j: usize| if walls[j] { h[i] } else { h[j] };
                        at(i + 1) + at(i - 1) + at(i - n) + at(i + n) - 4. * h[i]
                    };
                    // Absorbing boundary prevents a square reflection.
                    let d = edge_z.min(x).min(n - 1 - x);
                    let sponge = 1. - 0.38 * dt * (1. - d as f32 / 12.).max(0.).powi(2);
                    let v = (self.velocity[i] + k * lap) * visc * sponge;
                    self.velocity[i] = v;
                    let breaking = (lap.abs() - 0.0095).max(0.) * dt * 0.74;
                    self.froth[i] = (self.froth[i] * decay + breaking).min(1.7);
                }
            }
            for (h, v) in self.height.iter_mut().zip(&self.velocity) {
                *h = (*h + *v * dt).clamp(-0.145, 0.145);
            }
        }
    }
}
pub(super) fn mix32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846ca68b);
    x ^ (x >> 16)
}
#[inline]
pub(super) fn unit(x: u32) -> f32 {
    (mix32(x) >> 8) as f32 * (1. / 16777216.)
}
struct Dice(u32);
impl Dice {
    #[inline]
    fn f(&mut self) -> f32 {
        self.0 = self.0.wrapping_add(0x9e3779b9);
        unit(self.0)
    }
    #[inline]
    fn s(&mut self) -> f32 {
        self.f() * 2. - 1.
    }
    fn ball(&mut self) -> Vec3 {
        let y = self.s();
        let xz = (1. - y * y).max(0.).sqrt();
        let (s, c) = (TAU * self.f()).sin_cos();
        Vec3::new(xz * c, y, xz * s)
    }
}
// Sorting into adjacent cells gives bounded, deterministic work even for
// coincident sources. A half stencil visits each unordered pair once.
#[derive(Default)]
pub(super) struct Scratch {
    walls: Vec<bool>,
    heads: Vec<u32>,
    cells: Vec<glam::IVec3>,
    next: Vec<u32>,
    impulse: Vec<Vec3>,
    extra: Vec<Drop>,
}
#[inline]
fn hash(c: glam::IVec3, mask: usize) -> usize {
    (c.x.wrapping_mul(73856093) ^ c.y.wrapping_mul(19349663) ^ c.z.wrapping_mul(83492791)) as usize
        & mask
}
impl Scratch {
    fn pairs(&mut self, water: &mut [Drop], e: &Liquid, dt: f32) {
        if !water.iter().any(|d| d.phase == Phase::Water)
            || e.pressure + e.tension + e.viscosity == 0.
        {
            return;
        }
        let n = water.len();
        let h = (0.026 * (9200. / e.count as f32).cbrt()).clamp(0.014, 0.037);
        let inv = 1. / h;
        let entries = (n * 4).next_power_of_two().max(256);
        let mask = entries - 1;
        self.heads.resize(entries, 0);
        self.heads.fill(0);
        self.cells.resize(n, glam::IVec3::ZERO);
        self.next.resize(n, 0);
        self.impulse.resize(n, Vec3::ZERO);
        self.impulse.fill(Vec3::ZERO);
        let q = h * h;
        // Tabulate earlier neighbours only. A symmetric pair force uses
        // the same old positions/velocities for both sides.
        for (i, a) in water.iter().enumerate() {
            if a.phase != Phase::Water {
                continue;
            }
            let c = (a.p * inv).floor().as_ivec3();
            self.cells[i] = c;
            let mut force = Vec3::ZERO;
            let mut hits = 0;
            'search: for dz in -1..=1 {
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let neighbor = c + glam::IVec3::new(dx, dy, dz);
                        let mut link = self.heads[hash(neighbor, mask)];
                        for _ in 0..48 {
                            if link == 0 {
                                break;
                            }
                            let j = (link - 1) as usize;
                            link = self.next[j];
                            let b = water[j];
                            let d = a.p - b.p;
                            let r2 = d.length_squared();
                            if r2 >= q || r2 < 1.0e-10 || self.cells[j] != neighbor {
                                continue;
                            }
                            let r = r2.sqrt();
                            let u = r * inv;
                            let w = 1. - u;
                            let dv = b.v - a.v;
                            let dir = d / r;
                            let normal = dv.dot(dir);
                            let rest = if e.kind == Kind::Stream { 0.30 } else { 0.425 };
                            let compression = (rest - u).max(0.);
                            let tension = (u - rest).max(0.);
                            let acc = dir
                                * (e.pressure * 0.0026 * compression * w
                                    - e.tension * 0.00034 * tension * w
                                    + 0.031 * normal.max(0.) * w * w)
                                + dv * (e.viscosity * 0.025 * w * w);
                            force += acc;
                            self.impulse[j] -= acc;
                            hits += 1;
                            if hits >= 46 {
                                break 'search;
                            }
                        }
                    }
                }
            }
            self.impulse[i] += force;
            let k = hash(c, mask);
            self.next[i] = self.heads[k];
            self.heads[k] = (i + 1) as u32;
        }
        for (d, f) in water.iter_mut().zip(&self.impulse) {
            d.v += f.clamp_length_max(0.0062) * dt;
        }
    }
}

// Follow the leading patch of the main jet. The first fine droplet can
// land half-way along the arc. It still contributes ripples, but must not
// launch the main impact cue. Keep separated jets from averaging into air.
#[derive(Default)]
struct Impact {
    anchor: Option<Vec3>,
    moment: Vec3,
    mass: f32,
}
impl Impact {
    fn add(&mut self, d: &Drop, at: Vec3) {
        if !matches!(d.phase, Phase::Water | Phase::Bubble) {
            return;
        }
        if self.anchor.get_or_insert(at).distance_squared(at) > 0.11 * 0.11 {
            return;
        }
        let weight = d.r.powi(3);
        self.moment += at * weight;
        self.mass += weight;
    }
    fn commit(self, to: &mut Option<(usize, Vec3)>, time: usize) {
        if self.mass > 0. {
            to.get_or_insert((time, self.moment / self.mass));
        }
    }
}
#[derive(Clone)]
pub(super) struct World {
    pub next: usize,
    pub surface: Surface,
    pub transport: flip::Transport,
    pub drops: Vec<Drop>,
    pub seed: u32,
    pub cavity: f32,
    pub center: Vec3,
    pub contacts: u32,
    pub secondary: u32,
    pub evaporated: f32,
    pub merged: u32,
    pub broken: u32,
    pub breakout: Option<usize>,
    pub solid_hits: u32,
    pub first_hit: Option<(usize, Vec3)>,
    pub first_solid: Option<(usize, Vec3)>,
    cavity_v: f32,
    vented: bool,
}
impl World {
    pub fn new(e: &Liquid, seed: u32) -> Self {
        Self {
            next: 0,
            surface: Surface::new(e.cells as usize),
            transport: Default::default(),
            drops: Vec::with_capacity(e.count as usize),
            seed,
            cavity: 0.038,
            cavity_v: 0.109 * e.speed,
            center: Vec3::new(0., -e.depth, 0.),
            contacts: 0,
            secondary: 0,
            evaporated: 0.,
            merged: 0,
            broken: 0,
            solid_hits: 0,
            first_hit: None,
            first_solid: None,
            breakout: None,
            vented: false,
        }
    }
    pub fn bytes(&self) -> usize {
        self.drops.capacity() * std::mem::size_of::<Drop>()
            + self.surface.height.len() * 12
            + self.transport.bytes()
    }
    // Water occupies the initial jet core. Fine drops and entrained mist
    // have much greater area per unit mass and fall behind the crest.
    fn splash(&self, e: &Liquid, id: u32, start: Vec3, energy: f32, age: f32) -> Drop {
        let mut rng = Dice(id);
        let seed = unit(self.seed) * TAU;
        let a = rng.f() * TAU;
        let v = rng.f();
        let fine = rng.f() < 0.185 * e.spray;
        let mist = !fine && rng.f() < 0.158;
        let (s, c) = a.sin_cos();
        let mut radial = Vec3::new(c, 0., s);
        let branch =
            (a * 11. + seed + 0.84 * (a * 4. - seed).sin() + 0.57 * (a * 7. + 0.7).sin()).sin();
        let accent = (0.5 + 0.5 * branch).powi(4);
        let arc = 0.65
            + 0.15 * (3. * a + seed).sin()
            + 0.13 * (7. * a - 1.8 * seed).cos()
            + 0.07 * rng.s();
        let (r, lift, spread) = if v < 0.337 {
            // Conical sheet feeding a corrugated crown.
            (
                e.radius * (0.77 + 0.16 * rng.f()),
                0.053 * arc + 0.019 * accent,
                0.0189 * (1.12 + 0.24 * branch + 0.135 * rng.s()),
            )
        } else if v < 0.86 {
            // Independent near-vertical fingers, each continuous along age.
            let arm = (rng.f() * 7.) as u32;
            let tag = self.seed.wrapping_add(arm.wrapping_mul(137));
            let b = seed + TAU * (arm as f32 + 0.53 * unit(tag)) / 7. + 0.069 * rng.s();
            radial = Vec3::new(b.cos(), 0., b.sin());
            let v = (1. - 0.455 * age) * (0.98 + 0.063 * rng.s());
            (
                e.radius * (0.1 + 0.30 * rng.f()),
                (0.062 + 0.028 * unit(tag ^ 0x3234)) * v,
                (0.008 + 0.018 * unit(tag ^ 0x2243)) * (0.99 + 0.08 * rng.s()),
            )
        } else {
            (
                e.radius * rng.f() * 0.46,
                0.082 * (1. - 0.58 * age) * (0.95 + 0.12 * rng.s()),
                0.003 + 0.004 * rng.f(),
            )
        };
        let p = start + radial * r + Vec3::Y * (0.004 + 0.017 * rng.f());
        let mut vel =
            Vec3::Y * lift + radial * (spread * e.spread) + rng.ball() * (0.0025 * e.turbulence);
        if fine {
            vel += rng.ball() * 0.007;
            vel *= 1.075;
        }
        if mist {
            vel *= 0.71;
        }
        let diameter = (8800. / e.count as f32).cbrt().clamp(0.65, 2.);
        let (phase, r, life) = if mist {
            (Phase::Mist, 0.035 + 0.026 * rng.f(), 16. + 17. * rng.f())
        } else if fine {
            (Phase::Spray, 0.0015 + 0.003 * rng.f(), 60.)
        } else {
            (Phase::Water, diameter * (0.0092 + 0.0076 * rng.f()), 80.)
        };
        Drop {
            p,
            v: vel * energy,
            r,
            air: 0.10 + 0.56 * rng.f(),
            age: 0.,
            life,
            phase,
            id,
        }
    }

    fn stream(&self, e: &Liquid, id: u32, birth: f32) -> Drop {
        let mut rng = Dice(id);
        let (s, c) = e.heading.to_radians().sin_cos();
        let (se, ce) = e.pitch.to_radians().sin_cos();
        let dir = Vec3::new(c * ce, se, -s * ce);
        let x = Vec3::new(s, 0., c);
        let up = x.cross(dir);
        let (a, b) = (TAU * rng.f()).sin_cos();
        let r = rng.f().sqrt();
        let normal = up * a + x * b;
        let fine = r > 0.75 && rng.f() < 0.15 * e.spray;
        let mist = r > 0.92 && rng.f() < 0.21;
        let disk = normal * r * e.radius;
        let t = birth * 0.36 + unit(self.seed) * TAU;
        let fluct = (x * (t * 1.4).cos() + up * (t * 0.83).sin()) * 0.0017 * e.turbulence;
        let mut v = dir * (0.070 * (1. - 0.046 * r * r + 0.042 * rng.s())) + fluct;
        v += normal * ((0.0006 + 0.0032 * r.powi(4)) * e.spread)
            + rng.ball() * (0.0014 * e.turbulence);
        if fine || mist {
            v += rng.ball() * (0.014 * e.spread);
            v *= 0.82;
        }
        let diameter = (e.duration as f32 * 250. / e.count as f32)
            .cbrt()
            .clamp(0.6, 2.4);
        let (phase, r, life) = if mist {
            (Phase::Mist, 0.017, 14.)
        } else if fine {
            (Phase::Spray, 0.003, 38.)
        } else {
            (Phase::Water, (0.008 + 0.006 * rng.f()) * diameter, 90.)
        };
        Drop {
            p: Vec3::from(e.nozzle) + disk,
            v: v * e.speed,
            r,
            air: 0.04 + 0.33 * rng.f(),
            phase,
            age: 0.,
            life,
            id,
        }
    }
    fn underwater(&self, e: &Liquid, id: u32) -> Drop {
        let mut rng = Dice(id);
        let tag = self
            .seed
            .wrapping_add(((rng.f() * 13.) as u32).wrapping_mul(43113));
        let mut plume = Dice(tag);
        let axis = (plume.ball() + Vec3::Y * 0.28).normalize_or_zero();
        let normal = if rng.f() < 0.74 {
            (axis + rng.ball() * (0.09 + 0.43 * rng.f())).normalize_or_zero()
        } else {
            rng.ball()
        };
        let radius = rng.f().cbrt();
        let micro = rng.f();
        let mist = micro < 0.34;
        let phase = if mist { Phase::Mist } else { Phase::Bubble };
        let r = if mist {
            0.029 + rng.f() * 0.041
        } else {
            0.0013 + 0.012 * rng.f().powi(6)
        };
        let mut p = self.center + normal * e.radius * radius;
        p.y = p.y.min(-0.008);
        let pulse = (0.43 + 0.57 * radius) * (0.92 + 0.24 * rng.s());
        let mut v =
            (normal * Vec3::new(e.spread, 1., e.spread) * pulse + Vec3::Y * 0.12) * 0.039 * e.speed;
        if micro > 0.90 {
            v.y += 0.019;
        }
        Drop {
            p,
            v,
            r,
            air: 0.31 + 0.65 * rng.f(),
            phase,
            age: 0.,
            life: if mist {
                29. + 23. * rng.f()
            } else {
                41. + 47. * rng.f()
            },
            id,
        }
    }
    // Damped radial oscillation, rising with the gas displacement. Its
    // intersection with the free surface emits one burst, never a fixed cue.
    fn cavity_step(&mut self, e: &Liquid) {
        let t = self.next as f32;
        if self.vented {
            self.cavity *= 0.75;
            return;
        }
        let eq = e.radius * 1.11 * (1. - t / 52.).clamp(0., 1.);
        let k = 0.126 / (0.38 + e.radius * 4.5);
        self.cavity_v += k * (eq - self.cavity) - 0.175 * self.cavity_v;
        self.cavity = (self.cavity + self.cavity_v).max(0.);
        self.center +=
            Vec3::from(e.wind) * 0.0009 + Vec3::Y * (0.010 + 0.026 * self.cavity) * e.buoyancy;
        if self.center.y + self.cavity > 0. || self.center.y >= 0. {
            self.vented = true;
            self.breakout = Some(self.next);
            let energy = (1.04 * e.speed / (1. + 1.28 * e.depth)).min(1.22);
            self.surface.impulse(
                self.center.xz(),
                (self.cavity * 1.05).clamp(0.065, 0.36),
                0.036 * energy * e.waves,
                1.1 * energy,
            );
            let n = (e.count as f32 * 0.415 * e.secondary) as usize;
            for j in 0..n.min(MAX_ACTIVE.saturating_sub(self.drops.len())) {
                let id = mix32(self.seed ^ j as u32 ^ 0x132df6);
                let pos = Vec3::new(self.center.x, 0., self.center.z);
                let mut d = self.splash(e, id, pos, energy, unit(id));
                d.v.y *= 1.04;
                self.drops.push(d);
                self.secondary += 1;
            }
        } else if t > 54. {
            self.cavity *= 0.85;
        }
    }
    fn seed_surface(&mut self, e: &Liquid) {
        for (i, a) in e
            .pulses
            .iter()
            .enumerate()
            .filter(|(_, a)| a.frame == self.next)
        {
            self.surface.impulse(
                a.position.into(),
                a.radius,
                a.energy * 0.032 * e.waves,
                a.froth,
            );
            let n = (a.splash * e.count as f32 * 0.18) as usize;
            for j in 0..n.min(MAX_ACTIVE.saturating_sub(self.drops.len())) {
                let id = mix32((self.seed ^ (i as u32 * 41 + 3)) ^ (j as u32).wrapping_mul(71933));
                let p = Vec3::new(a.position[0], 0., a.position[1]);
                let d = self.splash(e, id, p, (a.energy.abs() * 0.38 + 0.3).min(1.6), unit(id));
                self.drops.push(d);
            }
        }
        if e.kind == Kind::Splash && self.next == 0 {
            // Depress the column, lift the asymmetric lip and aerate the rim.
            self.surface
                .impulse(Vec2::ZERO, 1.49 * e.radius, -0.068 * e.waves, 0.44);
            for i in 0..42 {
                let a = i as f32 * TAU / 42.;
                let v = unit(self.seed + i);
                let pos = Vec2::new(a.cos(), a.sin()) * e.radius * (0.84 + 0.31 * v);
                self.surface.impulse(
                    pos,
                    e.radius * 0.42,
                    (0.009 + 0.009 * v) * e.waves,
                    0.31 + 0.46 * v,
                );
            }
        }
        if e.kind == Kind::Underwater {
            if self.next == 0 {
                let q = e.speed / (1. + e.depth * 3.);
                self.surface
                    .impulse(Vec2::ZERO, e.radius * 1.66, 0.033 * q * e.waves, q * 0.45);
            }
            self.cavity_step(e);
        }
    }
    fn emit(&mut self, e: &Liquid, step: u32, mut feed: Option<&mut binding::Feed<'_, '_>>) {
        let m = e.substeps as usize;
        let i = self.next * m + step as usize;
        let n = e.duration as usize * m;
        if i >= n {
            return;
        }
        let count = e.count as usize;
        let x = i * count / n;
        let y = (i + 1) * count / n;
        for k in x..y {
            if self.drops.len() >= MAX_ACTIVE {
                break;
            }
            let id = mix32(self.seed.wrapping_add((k as u32).wrapping_mul(17713)));
            let f = k as f32 / count as f32;
            let mut d = match e.kind {
                Kind::Splash => self.splash(e, id, Vec3::ZERO, e.speed * (1. - 0.26 * f * f), f),
                Kind::Stream => self.stream(e, id, f * e.duration as f32),
                Kind::Underwater => self.underwater(e, id),
            };
            // Interleave births within this step to avoid a stack of discs
            // from a fast stream, independent of presentation frame rate.
            let delay = (k - x) as f32 / ((y - x).max(1) * m) as f32;
            if let Some(source) = &e.source {
                let Some(feed) = feed.as_mut() else { continue };
                let (s, c) = e.heading.to_radians().sin_cos();
                let (se, ce) = e.pitch.to_radians().sin_cos();
                let axis = Vec3::new(c * ce, se, -s * ce);
                if feed
                    .birth(source, &mut d, axis, step as f32 / m as f32 + delay)
                    .is_none()
                {
                    continue;
                }
            }
            d.age = -delay;
            self.drops.push(d);
        }
    }
    pub fn step(
        &mut self,
        e: &Liquid,
        scratch: &mut Scratch,
        mask: Option<(&crate::mesh::Mask, Mat4)>,
        mut feed: Option<&mut binding::Feed<'_, '_>>,
    ) -> Result<(), String> {
        self.seed_surface(e);
        let dt = (e.substeps as f32).recip();
        let wet = e.kind == Kind::Underwater;
        let collision = mask.map(|(m, b)| (m, b, b.inverse()));
        let mut hit = Impact::default();
        let mut wall = Impact::default();
        for k in 0..e.substeps {
            self.emit(e, k, feed.as_deref_mut());
            scratch.pairs(&mut self.drops, e, dt);
            self.transport.transfer(&mut self.drops, e, dt)?;
            scratch.extra.clear();
            for d in &mut self.drops {
                let dt = (dt + d.age.min(0.)).max(0.);
                let sub = wet && d.p.y < 0.;
                let foam = d.phase == Phase::Mist;
                let bubble = d.phase == Phase::Bubble;
                let micro = d.phase == Phase::Spray;
                let wind = Vec3::from(e.wind);
                let drag = e.drag
                    * if sub {
                        0.106
                    } else if foam {
                        0.078
                    } else if micro {
                        0.018
                    } else {
                        0.003
                    };
                let gravity = if sub {
                    (0.00079 + 0.065 * d.r.min(0.016)) * e.buoyancy
                } else if foam {
                    0.00018 * e.buoyancy
                } else {
                    -0.00364 * e.gravity
                };
                let mut acc = Vec3::Y * gravity + (wind * 0.009 - d.v) * drag;
                let w = d.p * 13. + Vec3::new(0.09, 0.073, -0.047) * self.next as f32;
                let f = Vec3::new((w.y + w.z).sin(), (w.z - w.x).cos(), (w.x + w.y).sin());
                acc += f
                    * (e.turbulence
                        * if sub {
                            0.00058
                        } else if foam {
                            0.00057
                        } else {
                            0.00018
                        });
                if sub {
                    let v = d.p - self.center;
                    let out = (self.cavity - v.length()).max(0.);
                    acc += v.normalize_or_zero() * (0.026 * out);
                }
                d.v = (d.v + acc * dt).clamp_length_max(0.31);
                let mut next = d.p + dt * d.v;
                if let Some((ob, b, inv)) = collision {
                    let start = b.transform_point3(d.p);
                    let end = b.transform_point3(next);
                    if let Some((t, n)) = ob.liquid_contact(start, end) {
                        let norm = inv.transform_vector3(n).normalize_or_zero();
                        next = d.p.lerp(next, t) + norm * 0.003;
                        d.v = (d.v - 1.26 * norm * d.v.dot(norm)) * 0.79;
                        d.air = 1.;
                        if self.first_solid.is_none() {
                            wall.add(d, next)
                        }
                        self.solid_hits += 1;
                    }
                }
                d.age = d.age.max(0.) + dt;
                let down = !bubble && !foam && next.y <= 0. && d.v.y < 0.;
                let up = (bubble || foam && sub) && next.y >= 0.;
                if down || up {
                    let t = (d.p.y / (d.p.y - next.y)).clamp(0., 1.);
                    let pos = d.p.lerp(next, if t.is_finite() { t } else { 0. });
                    let strength = (d.v.y.abs() * 23.).clamp(0.05, 1.85);
                    let k = (d.r * 86.).clamp(0.08, 1.55);
                    let energy = if down { -0.0027 } else { 0.0016 } * strength * k;
                    self.surface.impulse(
                        pos.xz(),
                        0.008 + 1.1 * d.r.min(0.025),
                        energy * e.waves,
                        0.18 * k * strength,
                    );
                    if self.first_hit.is_none() {
                        hit.add(d, pos)
                    }
                    self.contacts += 1;
                    let mut rng = Dice(d.id ^ 0xc3e4ab6);
                    if (d.phase == Phase::Water || bubble)
                        && rng.f() < 0.22 * strength * e.secondary
                        && scratch.extra.len() < 2600
                    {
                        let mut v = d.v * 0.18 + rng.ball() * 0.010;
                        v.y = (0.009 + rng.f() * 0.024) * strength.sqrt();
                        scratch.extra.push(Drop {
                            p: Vec3::new(pos.x, 0.004, pos.z),
                            v,
                            r: 0.002 + 0.005 * rng.f(),
                            age: 0.,
                            life: 14.,
                            phase: Phase::Spray,
                            air: 1.,
                            id: d.id ^ 0x2417,
                        });
                        self.secondary += 1;
                    }
                    d.age = d.life;
                }
                d.p = next;
            }
            self.drops
                .retain(|d| d.age < d.life && d.p.abs().max_element() < 4.);
            let n = scratch
                .extra
                .len()
                .min(MAX_ACTIVE.saturating_sub(self.drops.len()));
            self.drops.extend_from_slice(&scratch.extra[..n]);
        }
        if e.hydro.bubble_merge > 0. && wet {
            self.merge(e.hydro.bubble_merge)
        }
        if e.hydro.breakup > 0. {
            self.fragment(e)
        }
        hit.commit(&mut self.first_hit, self.next);
        wall.commit(&mut self.first_solid, self.next);
        self.surface.flow(
            e,
            mask.filter(|(m, _)| m.solid_words().is_some())
                .map(|(mask, model)| Barrier { mask, model }),
            &mut scratch.walls,
        );
        self.next += 1;
        Ok(())
    }
}

impl World {
    // A local coalescence pass. A bubble can join at most one neighbour in
    // a frame. We keep volume, centroid and momentum, including at low counts.
    fn merge(&mut self, strength: f32) {
        let mut bins = std::collections::HashMap::new();
        let t = self.next as u32;
        let shift = Vec3::new(unit(t), unit(t ^ 315), unit(t ^ 1572));
        for i in 0..self.drops.len() {
            let a = self.drops[i];
            if a.phase != Phase::Bubble || a.age < 0.7 || a.r >= 0.023 {
                continue;
            }
            let key = (a.p * 32. + shift).floor().as_ivec3();
            let Some(j) = bins.remove(&key) else {
                bins.insert(key, i);
                continue;
            };
            let b: Drop = self.drops[j];
            let rel = (a.v - b.v).length();
            let chance = (0.7 * strength / (1. + rel * 110.)).min(1.);
            if a.p.distance(b.p) > (a.r + b.r) * 1.3 || unit(a.id ^ b.id ^ t) > chance {
                bins.insert(key, if a.r > b.r { i } else { j });
                continue;
            }
            let volume = a.r.powi(3) + b.r.powi(3);
            let f = a.r.powi(3) / volume;
            self.drops[j] = Drop {
                r: volume.cbrt(),
                p: b.p.lerp(a.p, f),
                v: b.v.lerp(a.v, f),
                air: b.air + (a.air - b.air) * f,
                life: b.life.max(b.age + a.life - a.age),
                ..b
            };
            self.drops[i].r = 0.;
            self.merged += 1;
        }
        self.drops.retain(|d| d.r > 0.);
    }
    fn fragment(&mut self, e: &Liquid) {
        let t = self.next as u32;
        for i in 0..self.drops.len() {
            if self.drops.len() >= MAX_ACTIVE {
                break;
            }
            let d = self.drops[i];
            if d.phase != Phase::Water || d.age < 2.5 || d.r < 0.006 || d.p.y < 0.04 {
                continue;
            }
            let rel = d.v - Vec3::from(e.wind) * 0.009;
            let stress = (rel.length_squared() * d.r * 28000. + d.air * 0.36)
                / (0.8 + e.tension + e.viscosity);
            let mut rng = Dice(mix32(d.id ^ t.wrapping_mul(0x63d83595)));
            if rng.f() >= (stress - 0.16).clamp(0., 1.8) * 0.065 * e.hydro.breakup {
                continue;
            }
            let z = 0.045 + 0.19 * rng.f();
            let axis = rng.ball().cross(rel).normalize_or_zero();
            let sep = axis * d.r * 1.14;
            let kick = axis * (0.002 + rng.f() * 0.009) + rel * 0.04;
            let small = Drop {
                p: d.p + sep * (1. - z),
                v: d.v + kick * (1. - z),
                r: d.r * z.cbrt(),
                air: 1.,
                phase: Phase::Spray,
                id: mix32(d.id ^ t),
                ..d
            };
            self.drops[i] = Drop {
                p: d.p - sep * z,
                v: d.v - kick * z,
                r: d.r * (1. - z).cbrt(),
                ..d
            };
            self.drops.push(small);
            self.broken += 1;
        }
    }
}
