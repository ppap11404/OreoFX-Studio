// SPDX-License-Identifier: GPL-3.0-only
//! Alternating solves for gas ↔ water transfer. Store the sparse interface,
//! not every particle or a dense volume. Replays are independent of camera
//! order and do not need a resident second solver.
use super::*;
use crate::field::RES;
use serde_json::{Value, json};
use solver::Phase;
use std::sync::Arc;
const N: usize = RES * RES * RES;
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Exchange {
    pub layer: u32,
    pub steam: f32,
    pub quench: f32,
    pub impulse: f32,
    pub wind: f32,
    pub evaporation: f32,
    pub passes: u32,
    #[serde(default = "old_grid")]
    pub grid: usize,
    pub auto: bool,
}
fn old_grid() -> usize {
    24
}
impl Default for Exchange {
    fn default() -> Self {
        Self {
            layer: 1,
            steam: 1.,
            quench: 1.,
            impulse: 1.,
            wind: 1.,
            evaporation: 1.,
            passes: 1,
            grid: RES,
            auto: false,
        }
    }
}
impl Exchange {
    pub fn valid(&self) -> bool {
        (1..=3).contains(&self.passes)
            && (16..=RES).contains(&self.grid)
            && self.layer > 0
            && [
                self.steam,
                self.quench,
                self.impulse,
                self.wind,
                self.evaporation,
            ]
            .iter()
            .all(|x| (0.0..=5.).contains(x))
    }
}
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Packet(Arc<[[u8; 10]]>);
impl Serialize for Packet {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use base64::Engine;
        s.serialize_str(
            &base64::engine::general_purpose::STANDARD.encode(bytemuck::cast_slice(&self.0)),
        )
    }
}
impl<'de> Deserialize<'de> for Packet {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use base64::Engine;
        let t = String::deserialize(d)?;
        if t.len() > N * 14 {
            return Err(serde::de::Error::custom("coupling packet too large"));
        }
        let b = base64::engine::general_purpose::STANDARD
            .decode(t)
            .map_err(serde::de::Error::custom)?;
        if b.len() % 10 != 0 || b.len() > N * 10 {
            return Err(serde::de::Error::custom("malformed exchange"));
        }
        let data: Vec<[u8; 10]> = bytemuck::cast_slice(&b).to_vec();
        if data.iter().any(|r| index(r) >= N)
            || data.windows(2).any(|r| index(&r[0]) >= index(&r[1]))
        {
            return Err(serde::de::Error::custom("invalid interface cell"));
        }
        Ok(Self(data.into()))
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Link {
    pub options: Exchange,
    pub driver: String,
    pub clock: Vec<usize>,
    pub packets: Vec<Packet>,
    pub pressure: Vec<[f32; 4]>,
    pub evaporation: f32,
    pub overlap: usize,
    pub max_heat: f32,
    pub peak_wind: f32,
}
fn index(r: &[u8; 10]) -> usize {
    u16::from_le_bytes([r[0], r[1]]) as usize
}
fn pack(v: Vec3) -> [u8; 3] {
    v.to_array()
        .map(|x| (x * 635.).round().clamp(-127., 127.) as i8 as u8)
}
fn unpack(q: &[u8]) -> Vec3 {
    Vec3::new(q[0] as i8 as f32, q[1] as i8 as f32, q[2] as i8 as f32) / 635.
}
fn stencil(pos: Vec3, grid: usize, mut add: impl FnMut(usize, f32)) {
    if pos.abs().max_element() > 1. {
        return;
    }
    let q = ((pos + 1.) * (grid as f32 * 0.5) - 0.5)
        .clamp(Vec3::ZERO, Vec3::splat(grid as f32 - 1.001));
    let [x, y, z] = q.floor().as_uvec3().to_array().map(|q| q as usize);
    let w = q.fract();
    for dz in 0..2 {
        for dy in 0..2 {
            for dx in 0..2 {
                let a = [1. - w.x, w.x][dx] * [1. - w.y, w.y][dy] * [1. - w.z, w.z][dz];
                add(x + dx + grid * (y + dy + grid * (z + dz)), a)
            }
        }
    }
}
fn driver(p: &Project, id: u32) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let l = p.stack.layer(id).ok_or("未找到液体层")?;
    let Content::Liquid(e) = &l.content else {
        return Err("请选择液体层".into());
    };
    let mut h = Sha256::new();
    h.update(b"oreofx-fluid-v10");
    if let Some((_, tail)) = p.crown_source() {
        h.update(b"crown-source");
        h.update((tail as u32).to_le_bytes());
    }
    if let Some(signature) = crate::field::gas_signature(p) {
        h.update(signature)
    }
    if let Some(obstacles) = crate::colliders::Obstacles::gas(p) {
        h.update(b"gas-obstacles-v1");
        h.update(obstacles.stamp());
    }
    if e.collision
        && let Some(obstacles) = crate::colliders::Obstacles::liquid(p)
    {
        h.update(b"liquid-obstacles-v1");
        h.update(obstacles.stamp());
    }
    h.update(
        serde_json::to_vec(&(
            p.grid,
            p.fps,
            p.frames,
            p.last,
            p.seed,
            &p.stack.base,
            &l.strip,
            (
                p.scene.focus,
                p.scene.pitch,
                p.scene.enabled().collect::<Vec<_>>(),
            ),
            (p.stack.solo(), p.stack.injectors().collect::<Vec<_>>()),
            e.dynamics(),
        ))
        .map_err(|e| e.to_string())?,
    );
    for i in 0..=l.strip.last(p.frames).min(p.last).min(511) {
        let sample = p.evaluated(i);
        let u = sample.uniforms(i, 0);
        // Numerical source terms only. Exclude render exposure and camera.
        for k in [1, 9] {
            h.update(bytemuck::bytes_of(&u[k]))
        }
        let detail = 11 + 3 * crate::project::STAGE_WORDS;
        // Preset, radial tips, spread and variation affect emission even
        // when all fuel, layer and timing controls remain unchanged.
        h.update(bytemuck::cast_slice::<f32, u8>(&u[5][1..]));
        h.update(bytemuck::bytes_of(&u[detail][0]));
        h.update(bytemuck::cast_slice::<_, u8>(&u[11..detail]));
        h.update(bytemuck::cast_slice::<_, u8>(&u[detail + 4..detail + 7]));
        h.update(bytemuck::cast_slice::<f32, u8>(&u[detail + 7][..3]));
        h.update(bytemuck::cast_slice::<f32, u8>(&u[detail + 8][..3]));
        h.update(bytemuck::bytes_of(&u[detail + 13]));
        h.update(bytemuck::cast_slice::<f32, u8>(&u[detail + 15][1..]));
        h.update(bytemuck::cast_slice::<_, u8>(&u[detail + 19..detail + 21]));
        h.update(bytemuck::cast_slice::<_, u8>(
            &u[detail + 13 + crate::fluid::SOLVER_WORDS..],
        ));
    }
    Ok(h.finalize()
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect::<String>())
}
impl Link {
    pub fn valid(&self) -> bool {
        self.options.valid()
            && self.clock.len() <= 4096
            && self.clock.iter().all(|&t| t < self.packets.len())
            && self.packets.len() <= 512
            && self.packets.iter().all(|p| {
                p.0.last()
                    .is_none_or(|r| index(r) < self.options.grid.pow(3))
            })
            && self.pressure.len() == self.packets.len()
            && self
                .pressure
                .iter()
                .flatten()
                .all(|x| x.is_finite() && x.abs() <= 10.)
            && self.driver.len() == 64
    }
    pub(crate) fn stale(&self, p: &Project) -> bool {
        driver(p, self.options.layer).as_ref() != Ok(&self.driver)
    }
    // A visibility toggle is a reversible edit. Keep a baked link around
    // while muted, but remove its influence from both sides until resumed.
    pub(crate) fn enabled(&self, p: &Project) -> bool {
        p.solver()
            && p.stack.active(&p.stack.base)
            && p.stack.layer(self.options.layer).is_some_and(|l| {
                matches!(l.content, Content::Liquid(_))
                    && p.stack.active(&l.strip)
                    && l.strip.start <= p.last
            })
    }
    pub fn info(&self, p: &Project) -> Value {
        json!({"baked":true,"stale":self.stale(p),"options":self.options,"frames":self.packets.len(),
          "suspended":self.options.auto && !self.enabled(p),
          "grid":self.options.grid,"interface_cells":self.packets.iter().map(|q|q.0.len()).sum::<usize>(),"hot_cells":self.overlap,
          "peak_heat":self.max_heat,"peak_gas_speed":self.peak_wind,"evaporated_volume":self.evaporation,
          "surface_impulses":self.pressure.iter().filter(|x|x[3]>1e-5).count(),"clock":"scene, zero-based","baked_inputs":self.driver})
    }
    pub fn signature(&self, i: usize) -> &[u8] {
        self.packets
            .get(i)
            .map_or(&[], |x| bytemuck::cast_slice(&x.0))
    }
    pub fn injection(&self, i: usize) -> Option<Vec<[f32; 4]>> {
        let rows = &self.packets.get(i)?.0;
        if rows.is_empty() {
            return None;
        }
        let mut v = vec![[0.; 4]; self.options.grid.pow(3) + 1];
        v[0] = [
            self.options.grid as f32,
            self.options.steam,
            self.options.quench,
            self.options.impulse,
        ];
        for row in rows.iter() {
            v[index(row) + 1] = unpack(&row[2..]).extend(row[5] as f32 / 255.).to_array()
        }
        Some(v)
    }
    pub(super) fn feed(&self, i: usize, w: &mut World, model: Mat4, e: &Liquid) {
        if i == 0 {
            return;
        }
        let Some(pkt) = self.packets.get(i - 1) else {
            return;
        };
        let mut field = vec![glam::Vec4::ZERO; self.options.grid.pow(3)];
        for row in pkt.0.iter() {
            field[index(row)] = unpack(&row[6..]).extend(row[9] as f32 / 64.);
        }
        let inv = model.inverse();
        for d in &mut w.drops {
            let mut gas = glam::Vec4::ZERO;
            stencil(
                model.transform_point3(d.p),
                self.options.grid,
                |idx, weight| gas += field[idx] * weight,
            );
            if gas == glam::Vec4::ZERO {
                continue;
            }
            let vel = inv.transform_vector3(gas.truncate());
            let heat = (gas.w * 0.74).clamp(0., 1.3);
            let area = match d.phase {
                Phase::Water => 0.07,
                Phase::Spray => 0.23,
                Phase::Mist => 0.38,
                Phase::Bubble => 0.05,
            };
            let weighted = (vel.length() * 55.).clamp(0., 1.);
            d.v += (vel - d.v) * (area * self.options.wind * weighted).min(0.9);
            if heat > 0.01 && matches!(d.phase, Phase::Water | Phase::Spray) {
                let rate = (area * heat * self.options.evaporation * 0.42).min(0.92);
                let volume = d.r.powi(3);
                w.evaporated += rate * volume;
                d.r *= (1. - rate).cbrt();
                d.air = (d.air + rate * 0.85).min(1.);
                if d.r < 0.0014 {
                    d.phase = Phase::Mist;
                    d.r = 0.017;
                    d.life = d.age + 11.;
                    d.v.y = d.v.y.max(0.003);
                }
            }
        }
        let [x, _, z, k] = self.pressure[i - 1];
        if k > 1e-5 {
            w.surface.impulse(
                Vec2::new(x, z),
                0.13,
                -0.003 * k * e.waves * self.options.impulse,
                0.014 * k,
            )
        }
    }
}
pub(crate) fn solve(
    p: &mut Project,
    settings: Exchange,
    mut compute: impl FnMut(&Project, usize, &mut dyn FnMut(usize, &[[f32; 4]])) -> Result<(), String>,
    active: &dyn Fn() -> bool,
) -> Result<Value, String> {
    let id = settings.layer;
    let n = settings.grid;
    if !settings.valid() {
        return Err("流体交换参数超出范围".into());
    }
    let driver = driver(p, id)?;
    let l = p.stack.layer(id).unwrap().clone();
    let Content::Liquid(e) = &l.content else {
        unreachable!()
    };
    let s = &l.strip;
    let end = s.last(p.frames).min(p.last);
    if end >= 512 {
        return Err("单次交换支持前 512 帧，请先裁切需要耦合的片段".into());
    }
    let base = &p.stack.base;
    if !p.solver()
        || s.start > end
        || !p.stack.active(s)
        || !p.stack.active(base)
        || !base.covers(0, p.frames)
        || !base.covers(end, p.frames)
        || (0..=end).any(|i| base.source_time(i, p.frames) != i)
        || s.reverse
        || s.repeat
    {
        return Err("主烟火需从第 0 帧 1 倍速覆盖到液体结束，液体层支持正放变速".into());
    }
    let base = base.clone();
    let times = s.source_times(end + 1, p.layer_source_length(id));
    if times[end] >= 4096 {
        return Err("液体耦合的源帧范围超出4096".into());
    }
    let mut clock = Vec::new();
    for t in s.start..=end {
        clock.resize(times[t] + 1, t)
    }
    let mut result = Link {
        options: settings.clone(),
        driver,
        clock,
        packets: vec![],
        pressure: vec![],
        evaporation: 0.,
        overlap: 0,
        max_heat: 0.,
        peak_wind: 0.,
    };
    p.exchange = None;
    for iteration in 0..=settings.passes {
        let mut w = World::new(e, s.seed);
        let mut scratch = Scratch::default();
        let input = Inputs::new(e, s, p);
        let mut binding = binding::Binding::new(&input);
        result.packets.clear();
        for t in 0..=end {
            if !active() {
                return Err("交换已取消".into());
            }
            let mut rows = vec![];
            if t >= s.start {
                let local = t - s.start;
                while w.next <= times[t] {
                    let k = w.next;
                    binding.advance(&mut w, &e.at(k), s, p.fps, &mut scratch)?;
                }
                let model = s.pose_at(local).particle_model();
                let transform = base.pose_at(t).model().inverse() * model;
                let barrier = binding
                    .occupancy(s.start + times[t], p.fps)?
                    .map(|mask| Barrier { mask, model });
                let mut grid = vec![glam::Vec4::ZERO; n.pow(3)];
                for d in &w.drops {
                    if barrier.is_some_and(|b| b.blocks(d.p)) {
                        continue;
                    }
                    let pos = transform.transform_point3(d.p);
                    let v = transform.transform_vector3(d.v);
                    let mass = if d.phase == Phase::Mist {
                        0.008
                    } else {
                        (d.r * 73.).powi(3).clamp(0.005, 2.)
                    };
                    stencil(pos, n, |j, w| grid[j] += v.extend(1.) * (mass * w))
                }
                for (j, q) in grid.iter().enumerate() {
                    if q.w < 0.004 {
                        continue;
                    }
                    let mut row = [0u8; 10];
                    row[..2].copy_from_slice(&(j as u16).to_le_bytes());
                    row[2..5].copy_from_slice(&pack(q.truncate() / q.w));
                    let concentration = q.w * (n as f32 / 24.).powi(3);
                    row[5] = ((1. - (-0.12 * concentration).exp()) * 255.)
                        .round()
                        .clamp(1., 255.) as u8;
                    rows.push(row);
                }
            }
            result.packets.push(Packet(rows.into()))
        }
        result.evaporation = w.evaporated;
        if iteration == settings.passes {
            // Retain the exact previous gas samples used by this final liquid pass.
            if let Some(previous) = &p.exchange {
                for (curr, prev) in result.packets.iter_mut().zip(&previous.packets) {
                    let mut indices = BTreeMap::new();
                    for r in curr.0.iter() {
                        indices.insert(index(r), *r);
                    }
                    for r in prev.0.iter() {
                        if r[6..].iter().all(|&x| x == 0) {
                            continue;
                        }
                        let q = indices.entry(index(r)).or_insert_with(|| {
                            let mut k = [0; 10];
                            k[..2].copy_from_slice(&r[..2]);
                            k
                        });
                        q[6..].copy_from_slice(&r[6..])
                    }
                    curr.0 = indices.into_values().collect();
                }
            }
            break;
        }
        result.pressure = vec![[0.; 4]; end + 1];
        result.max_heat = 0.;
        result.peak_wind = 0.;
        result.overlap = 0;
        p.exchange = Some(Arc::new(result.clone()));
        compute(p, end, &mut |t, gas| {
            if t < s.start {
                return;
            }
            let transform =
                s.pose_at(t - s.start).particle_model().inverse() * base.pose_at(t).model();
            let mut center = Vec3::ZERO;
            let mut energy = 0.;
            for row in Arc::make_mut(&mut result.packets[t].0) {
                let k = index(row);
                let coord = Vec3::new((k % n) as f32, (k / n % n) as f32, (k / (n * n)) as f32);
                let position = (coord + 0.5) * (2. / n as f32) - 1.;
                let q = if n == RES {
                    gas[k]
                } else {
                    let mut value = glam::Vec4::ZERO;
                    stencil(position, RES, |i, w| value += glam::Vec4::from(gas[i]) * w);
                    value.to_array()
                };
                let v = Vec3::from_slice(&q);
                row[6..9].copy_from_slice(&pack(v));
                row[9] = (q[3] * 64.).round().clamp(0., 255.) as u8;
                result.max_heat = result.max_heat.max(q[3]);
                result.peak_wind = result.peak_wind.max(v.length());
                if q[3] > 0.025 {
                    result.overlap += 1
                }
                let at = transform.transform_point3(position);
                if at.y.abs() < 0.16 {
                    let impulse = (24. / n as f32).powi(3)
                        * (transform.transform_vector3(v).y.abs() + q[3] * 0.004)
                        * (row[5] as f32 / 255.);
                    center += at * impulse;
                    energy += impulse;
                }
            }
            if energy > 0.00001 {
                result.pressure[t] = (center / energy)
                    .clamp(Vec3::splat(-4.), Vec3::splat(4.))
                    .extend(energy.min(1.6))
                    .to_array()
            }
        })?;
        p.exchange = Some(Arc::new(result.clone()));
    }
    p.exchange = Some(Arc::new(result));
    Ok(p.exchange.as_ref().unwrap().info(p))
}
