// SPDX-License-Identifier: GPL-3.0-only
use super::*;

fn lightning(a: Vec3, b: Vec3, count: usize, key: u32, jitter: f32) -> Vec<Vec3> {
    let ray = b - a;
    let dir = ray.normalize_or_zero();
    let ax = if dir.length_squared() < 1e-9 {
        Vec3::X
    } else {
        dir.any_orthonormal_vector()
    };
    let ay = dir.cross(ax);
    let freq = [3., 7., 17., 39., 83.];
    (0..=count)
        .map(|k| {
            let t = k as f32 / count as f32;
            if k == 0 {
                return a;
            }
            if k == count {
                return b;
            }
            let mut q = Vec2::ZERO;
            let mut amp = 1.;
            for (h, f) in freq.into_iter().enumerate() {
                let x = t * f;
                let i = x as u32;
                let u = x - i as f32;
                let n = |j: u32| {
                    let ord = key.wrapping_add(j + (h as u32) * 137);
                    Vec2::new(unit(ord), unit(ord ^ 0x4837caa0)) * 2. - 1.
                };
                q += n(i).lerp(n(i + 1), u) * amp;
                amp *= 0.59;
            }
            a + ray * t
                + (ax * q.x + ay * q.y) * (ray.length() * jitter * (t * (1. - t) * 4.).sqrt())
        })
        .collect()
}
pub(super) fn draw(
    canvas: &mut Canvas,
    p: &Project,
    part: &Particle,
    r: &Renderer,
    s: &Shade,
) -> Res<()> {
    if r.kind == Kind::Ribbon {
        return stroke(canvas, &part.path, r, s, 1., 1., false);
    }
    let end = if !r.target_marker.is_empty() {
        crate::bench::world_marker(p, &r.target_marker, canvas.cam.frame)?
            .transform_point3(Vec3::from(r.target))
    } else if !r.target_attr.is_empty() {
        part.value(&r.target_attr).truncate()
    } else {
        Vec3::from(r.target)
    };
    let tick = part.age as usize / r.pulse;
    let key = hash(part.id ^ p.seed ^ ((tick as u32).wrapping_mul(191141)));
    let path = lightning(part.pos, end, r.segments, key, r.jitter);
    let negative = r.negative && (part.age as usize % r.pulse == 1);
    for i in 0..r.branches {
        let base = key.wrapping_add((i as u32 + 1) * 293);
        let ord = ((0.1 + 0.72 * unit(base)) * r.segments as f32) as usize;
        let x = path[ord];
        let y = x
            + (end - part.pos) * (0.08 + unit(base.wrapping_add(1)) * 0.22)
            + Vec3::new(
                unit(base.wrapping_add(2)) - 0.5,
                unit(base.wrapping_add(3)) - 0.5,
                unit(base.wrapping_add(4)) - 0.5,
            ) * part.pos.distance(end)
                * 0.36;
        let branch = lightning(
            x,
            y,
            (r.segments / 3).max(3),
            base ^ 0x498acf,
            r.jitter * 1.4,
        );
        stroke(canvas, &branch, r, s, 0.42, 0.55, negative)?;
    }
    stroke(canvas, &path, r, s, 1., 1., negative)
}
fn stroke(
    canvas: &mut Canvas,
    path: &[Vec3],
    r: &Renderer,
    s: &Shade,
    width: f32,
    alpha: f32,
    negative: bool,
) -> Res<()> {
    if path.len() < 2 {
        return Ok(());
    }
    let cam = canvas.cam;
    let m = s.m;
    let length = path.windows(2).map(|w| w[0].distance(w[1])).sum::<f32>();
    if length <= 1e-8 {
        return Ok(());
    }
    let mut distance = 0.;
    for (i, pair) in path.windows(2).enumerate() {
        let a = cam.project(pair[0]);
        let b = cam.project(pair[1]);
        let l = pair[0].distance(pair[1]);
        let v = b.xy() - a.xy();
        let denom = v.length_squared();
        if denom < 1e-9 {
            distance += l;
            continue;
        }
        let raw = s.radius * cam.scale * width;
        let halo = if m.glow > 0. { 3.8 } else { 1. };
        let extent = Vec2::splat(raw.max(r.min_pixels) * r.end_width.max(1.) * halo + 1.);
        let (xr, yr) = canvas.rect(a.xy().min(b.xy()) - extent, a.xy().max(b.xy()) + extent, 1)?;
        let axis = v.normalize();
        for y in yr {
            for x in xr.clone() {
                let pixel = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
                let u = ((pixel - a.xy()).dot(v) / denom).clamp(0., 1.);
                let delta = pixel - a.xy() - v * u;
                let d = delta.length();
                // Partition shared caps into exact Voronoi regions, preserving UV
                // continuity while avoiding hotspots at every polyline junction.
                let closer = |q: Vec3, end: Vec3| {
                    let dir = q.xy() - end.xy();
                    let t = (pixel - end.xy()).dot(dir) / dir.length_squared().max(1e-6);
                    (pixel - end.xy() - dir * t.clamp(0., 1.)).length_squared()
                };
                if i > 0 && closer(cam.project(path[i - 1]), a) <= delta.length_squared() + 1e-6 {
                    continue;
                }
                if i + 2 < path.len()
                    && closer(cam.project(path[i + 2]), b) < delta.length_squared() - 1e-6
                {
                    continue;
                }
                let t = ((distance + u * l) / length).clamp(0., 1.);
                let along = if r.kind == Kind::Beam { 1. - t } else { t };
                let factor = if r.taper > 0. {
                    along.powf(r.taper)
                } else {
                    1.
                };
                let rad = (raw * (r.end_width + (1. - r.end_width) * factor))
                    .max(r.min_pixels)
                    .max(0.24);
                let dn = d / rad;
                if d > rad * halo + 0.7 {
                    continue;
                }
                let v = delta.dot(axis.perp()) / rad;
                let soft = m.softness.max(0.1);
                let core = 1. - smooth(rad * (1. - soft), rad + 0.6, d);
                let glow = if negative {
                    0.
                } else {
                    m.glow * (-0.35 * dn * dn).exp() * 0.28
                };
                let fade = if r.kind == Kind::Beam {
                    1.
                } else {
                    smooth(0., 0.85, t).sqrt()
                };
                let opacity = (core + glow) * alpha * fade;
                if opacity < 0.0001 {
                    continue;
                }
                let dir = cam.right * (-axis.y) - cam.up * axis.x;
                let nz = (1. - v * v).max(0.).sqrt();
                let normal = if r.tube {
                    (cam.eye * nz + dir * v).normalize_or_zero()
                } else {
                    cam.eye
                };
                let z = a.z + (b.z - a.z) * u + if r.tube { nz * rad / cam.scale } else { 0. };
                let grain = if m.turbulence > 0. || s.dissolve > 0. {
                    fbm(Vec3::new(t * 6., v, 0.) * m.frequency + s.phase, m.octaves)
                } else {
                    0.5
                };
                let mut shade = s.shade(
                    Vec2::new(t, v * 0.5 + 0.5),
                    normal,
                    nz,
                    &cam,
                    opacity,
                    grain,
                );
                if negative {
                    shade = Vec3::splat(0.002).extend(shade.w);
                    let dark = Material {
                        blend: Blend::Over,
                        depth_fade: m.depth_fade,
                        occlusion: m.occlusion,
                        ..Default::default()
                    };
                    canvas.plot(x, y, z, normal, shade, &dark, false);
                } else {
                    let beam = (1. - smooth(0., 0.8, dn)) * s.power.min(2.) * core;
                    shade += Vec3::splat(beam).extend(0.);
                    if m.distortion != 0. {
                        canvas.refract(x, y, z, axis.perp() * m.distortion * v * rad, shade.w)
                    }
                    canvas.plot(x, y, z, normal, shade, m, false);
                }
            }
        }
        distance += l;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn beam_endpoints_are_pinned() {
        let path = lightning(Vec3::X, Vec3::Z, 27, 1, 0.18);
        assert_eq!(path[0], Vec3::X);
        assert_eq!(path[27], Vec3::Z);
        assert_ne!(path, lightning(Vec3::X, Vec3::Z, 27, 2, 0.18));
    }
}
