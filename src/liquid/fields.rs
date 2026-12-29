// SPDX-License-Identifier: GPL-3.0-only
//! Material and free surface samples exported for particle logic. The surface
//! remains a height field, droplets use a conservative cloud-in-cell scatter.
use super::*;
use glam::Vec4;

pub(crate) fn source_stamp(p: &Project, id: u32) -> Result<[u8; 32], String> {
    let l = p.stack.layer(id).ok_or("Missing liquid layer")?;
    let Content::Liquid(e) = &l.content else {
        return Err("Expected a liquid layer".into());
    };
    if !p.stack.active(&l.strip) {
        return Err("Inactive liquid layer".into());
    }
    let input = Inputs::new(e, &l.strip, p);
    let exchange = input
        .exchange
        .as_ref()
        .filter(|(q, _)| !q.options.auto || q.enabled(p))
        .map(|(q, base)| (&q.driver, &q.options, base));
    let clipped = !input.meshes.is_empty() || input.obstacles.is_some();
    let base = crate::field::hash_value(&(
        if clipped {
            "liquid-clipped-v1"
        } else {
            "liquid-v1"
        },
        input.dynamics,
        input.meshes,
        input.emitter,
        exchange,
        &l.strip,
        p.frames,
        p.fps,
    ))?;
    // A frozen exchange only reads its saved packets. A live exchange
    // also follows obstacles that change the gas feeding the droplets.
    let gas = exchange
        .filter(|(_, options, _)| options.auto)
        .and_then(|_| crate::colliders::Obstacles::gas(p))
        .map(|o| o.stamp());
    let liquid = input.obstacles.as_ref().map(|o| o.stamp());
    if gas.is_none() && liquid.is_none() {
        return Ok(base);
    }
    crate::field::hash_value(&("liquid-obstacles-v1", base, liquid, gas))
}

fn surface(v: &solver::Surface, q: Vec3) -> Vec3 {
    let grid = v.n;
    let pos = (q.xz() + solver::EXTENT) * v.scale();
    if pos.min_element() < 0. || pos.max_element() > grid as f32 - 1. {
        return Vec3::ZERO;
    }
    let base = pos.floor().as_uvec2();
    let w = pos.fract();
    let mut value = Vec3::ZERO;
    for dz in 0..2 {
        for dx in 0..2 {
            let k =
                (base.x as usize + dx).min(grid - 1) + grid * (base.y as usize + dz).min(grid - 1);
            let weight = [1. - w.x, w.x][dx] * [1. - w.y, w.y][dz];
            value += Vec3::new(v.height[k], v.velocity[k], v.froth[k]) * weight;
        }
    }
    value
}

/// Writes [velocity, wetness, distance, foam, height, mist] on the scene clock.
/// Distance is signed relative to the displaced surface, not a box collider.
pub(crate) fn sample(
    p: &Project,
    id: u32,
    times: &[usize],
    grid: usize,
    points: &[Vec3],
    active: &mut dyn FnMut() -> bool,
    mut write: impl FnMut(usize, Vec<[f32; 8]>, Option<&crate::mesh::Mask>) -> Result<(), String>,
) -> Result<(), String> {
    let l = p.stack.layer(id).ok_or("Expected a liquid layer")?;
    let s = &l.strip;
    let Content::Liquid(e) = &l.content else {
        return Err("Expected a liquid layer".into());
    };
    if times.is_empty()
        || !p.stack.active(s)
        || times.iter().any(|&t| !s.covers(t, p.frames))
        || points.len() != grid.pow(3)
    {
        return Err("Select frames inside an active liquid layer".into());
    }
    let n = p.layer_source_length(id);
    let mut frames = BTreeMap::<usize, Vec<usize>>::new();
    for &t in times {
        frames.entry(s.source_time(t, n)).or_default().push(t)
    }
    let input = Inputs::new(e, s, p);
    let mut w = World::new(e, s.seed);
    let mut scratch = Scratch::default();
    let mut binding = binding::Binding::new(&input);
    for (i, outputs) in frames {
        while w.next <= i {
            if !active() {
                return Err("Liquid field sampling cancelled".into());
            }
            let k = w.next;
            binding.advance(&mut w, &e.at(k), s, p.fps, &mut scratch)?;
        }
        let mask = binding.occupancy(s.start + i, p.fps)?;
        for t in outputs {
            let pose = s.pose_at(s.local(t));
            let model = pose.particle_model();
            let inv = model.inverse();
            let mut droplets = vec![Vec4::ZERO; points.len()];
            let mut aerosol = vec![0.; points.len()];
            for d in &w.drops {
                let position = model.transform_point3(d.p);
                if position.abs().max_element() > 1.
                    || d.phase == solver::Phase::Bubble
                    || mask.is_some_and(|m| m.occupied_at(position))
                {
                    continue;
                }
                let cell = ((position + 1.) * (grid as f32 * 0.5) - 0.5)
                    .clamp(Vec3::ZERO, Vec3::splat(grid as f32 - 1.001));
                let o = cell.floor().as_uvec3();
                let v = model.transform_vector3(d.v);
                let alpha = cell.fract();
                let mass = (pose.scale * d.r * grid as f32).powi(3).min(8.);
                for dz in 0..2 {
                    for dy in 0..2 {
                        for dx in 0..2 {
                            let j = (o.x as usize + dx)
                                + grid * (o.y as usize + dy + grid * (o.z as usize + dz));
                            let weight = mass
                                * [1. - alpha.x, alpha.x][dx]
                                * [1. - alpha.y, alpha.y][dy]
                                * [1. - alpha.z, alpha.z][dz];
                            if d.phase == solver::Phase::Mist {
                                aerosol[j] += weight
                            }
                            droplets[j] += v.extend(1.) * weight;
                        }
                    }
                }
            }
            let mut data = Vec::with_capacity(points.len());
            for (k, pos) in points.iter().enumerate() {
                let q = inv.transform_point3(*pos);
                let on_surface = surface(&w.surface, q);
                let delta = (q.y - on_surface.x).max(q.xz().abs().max_element() - solver::EXTENT)
                    * pose.scale;
                if mask.is_some_and(|m| m.occupied_at(*pos)) {
                    data.push([0., 0., 0., 0., delta, 0., 0., 0.]);
                    continue;
                }
                let wet = (0.5 - delta * grid as f32 * 0.45).clamp(0., 1.);
                let foam = on_surface.z * (1. - delta.abs() * grid as f32 * 0.4).max(0.);
                let d = droplets[k];
                let v = (d.truncate() + model.transform_vector3(Vec3::Y * on_surface.y) * wet)
                    / (d.w + wet).max(0.0001);
                data.push([
                    v.x,
                    v.y,
                    v.z,
                    1. - (1. - wet) * (-d.w).exp(),
                    delta,
                    foam,
                    on_surface.x * pose.scale,
                    1. - (-aerosol[k]).exp(),
                ]);
            }
            write(t, data, mask)?;
        }
    }
    Ok(())
}
