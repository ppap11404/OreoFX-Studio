// SPDX-License-Identifier: GPL-3.0-only

//! Deterministic streaks projected through the volume's orthographic camera.
//! Subpixel coverage and short motion trails survive downsampling to game size.
use crate::project::Project;

fn smooth(x: f32) -> f32 {
    let v = x.clamp(0., 1.);
    v * v * (3. - 2. * v)
}
fn line(
    pixels: &mut [u8],
    w: i32,
    a: [f32; 2],
    b: [f32; 2],
    radius: f32,
    opacity: f32,
    col: [f32; 3],
) {
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let inv = 1. / (dx * dx + dy * dy).max(0.0001);
    let r = radius + 0.52;
    let area = (radius * 1.8).min(1.);
    let xmin = ((a[0].min(b[0]) - r).floor() as i32).max(0);
    let xmax = ((a[0].max(b[0]) + r).ceil() as i32).min(w);
    for y in
        ((a[1].min(b[1]) - r).floor() as i32).max(0)..((a[1].max(b[1]) + r).ceil() as i32).min(w)
    {
        // Intersect this scanline with the capsule's swept bounding box.
        // A long diagonal trail should cost roughly its length times its width.
        let (left, right) = if dy.abs() > 0.001 {
            let t = (y as f32 + 0.5 - a[1]) / dy;
            let margin = r / dy.abs();
            let x0 = a[0] + dx * (t - margin).clamp(0., 1.);
            let x1 = a[0] + dx * (t + margin).clamp(0., 1.);
            (
                xmin.max((x0.min(x1) - r).floor() as i32),
                xmax.min((x0.max(x1) + r).ceil() as i32),
            )
        } else {
            (xmin, xmax)
        };
        for x in left..right {
            let sx = x as f32 + 0.5 - a[0];
            let sy = y as f32 + 0.5 - a[1];
            let h = ((sx * dx + sy * dy) * inv).clamp(0., 1.);
            let dist = (sx - dx * h).powi(2) + (sy - dy * h).powi(2);
            if dist >= r * r {
                continue;
            }
            let alpha = opacity * area * smooth(r - dist.sqrt()) * (0.32 + 0.68 * h);
            if alpha < 0.002 {
                continue;
            }
            let offset = (y * w + x) as usize * 4;
            let px = &mut pixels[offset..offset + 4];
            let prev = px[3] as f32 / 255.;
            let out = alpha + prev * (1. - alpha);
            for i in 0..3 {
                let old = px[i] as f32 / 255.;
                px[i] = (((old * old * prev * (1. - alpha * 0.5) + col[i] * col[i] * alpha) / out)
                    .sqrt()
                    * 255.)
                    .round() as u8;
            }
            px[3] = (out * 255.).round() as u8;
        }
    }
}
pub fn draw(
    p: &Project,
    frame: usize,
    w: u32,
    uniforms: &[[f32; 4]],
    pixels: &mut [u8],
    mask: &crate::mesh::Mask,
    field: &crate::field::Field,
) {
    if p.shading.sparks == 0. || !p.shading.show_sparks || frame >= p.frames - 1 || frame == 0 {
        return;
    }
    for n in 0..3 {
        let base = 11 + n * crate::project::STAGE_WORDS;
        let [t, gain, span, _] = uniforms[base];
        if t <= 0. || gain <= 0. || t > 32. {
            continue;
        }
        let end = smooth((p.frames - 1 - frame) as f32 / 8.);
        let extension = 1. - (-0.137 * (t + 0.45)).exp();
        let (right, up, front) = p.basis();
        let mut seed = p
            .seed
            .wrapping_add(71 + 7919 * n as u32)
            .wrapping_mul(171461);
        let mut rand = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed >> 8) as f32 / 16777216.
        };
        let scale = w as f32 / 512. * p.zoom;
        let spray = p.preset == 1;
        let count = if spray { 3850. } else { 1800. };
        // Bound CPU raster work when particle size, count and zoom are all animated.
        let area = (scale * p.fx.size).max(1.).powi(2);
        let budget = (3_000_000. / area).clamp(64., 42_000.);
        let wanted = count * p.shading.sparks * gain;
        for k in 0..wanted.min(budget) as usize {
            let j = if p.preset == 1 { k % 28 } else { 13 + k % 15 };
            let s = uniforms[base + 1 + 3 * j];
            let root = uniforms[base + 3 + 3 * j];
            let axis = [s[0] - root[0], s[1] - root[1], s[2] - root[2]];
            let filament = if spray { k % 3 != 0 } else { k % 5 == 0 };
            let skew = if filament {
                0.048 + rand() * 0.196
            } else {
                0.07 + rand() * 0.35
            };
            let dir = axis.map(|v| v / extension + (rand() - 0.5) * skew * span);
            let wisp = spray && filament && k % 2 == 0;
            let radius = (0.24 + rand().powi(4) * 0.71) * p.fx.size;
            let life = 6. + rand().powi(2) * 21.;
            let birth = rand() * 3.5;
            let extent = if wisp {
                0.44 + rand() * 0.54
            } else if filament {
                0.72 + rand() * 0.44
            } else {
                0.57 + rand() * 0.72
            };
            let gravity = (0.0004 + rand() * 0.0011) * p.fx.gravity;
            let streak = if filament {
                0.31 + rand() * 1.08
            } else {
                rand() * 0.39 + 0.09
            };
            let brightness = 0.52 + rand() * 0.47;
            let streak = streak * p.fx.trail * if wisp { 1.47 } else { 1. };
            let spin = (rand() - 0.5) * 0.00058;
            let phase = rand() * 6.28;
            let age = t - birth;
            if age < 0. || age >= life || uniforms[base + 2 + 3 * j][3] <= 0. {
                continue;
            }

            let pos = |a: f32| {
                let factor = extent * (1. - (-a * 0.176).exp());
                let emerge = smooth(a * 0.58);
                let x = root[0] * emerge + dir[0] * factor + p.wind * a * 0.006 + spin * a * a;
                let y = (root[1] + 0.36) * emerge + dir[1] * factor - 0.36 - gravity * a * a;
                let z = root[2] * emerge + dir[2] * factor;
                let particle = glam::Vec3::new(x, y, z);
                let horizontal = particle.dot(right);
                let vertical = particle.dot(up);
                [
                    (1. + p.pan + horizontal * p.zoom) * w as f32 * 0.5,
                    (1. + p.offset - vertical * p.zoom) * w as f32 * 0.5,
                    particle.dot(front),
                    y,
                    x,
                    z,
                ]
            };
            let b = pos(age);
            if mask.blocked([b[4], b[3], b[5]]) {
                continue;
            }
            let a = pos((age - streak).max(0.));
            let front = if field.has_profiles() {
                field.transmission(
                    b[0] as usize,
                    b[1] as usize,
                    p.view.origin + p.view.scale * b[2],
                )
            } else {
                0.27 + 0.73 * smooth((b[2] + 0.35) * 1.7)
            };
            let border = b[0].min(b[1]).min(w as f32 - b[0]).min(w as f32 - b[1]);
            let strength = if wisp { 0.69 } else { 1. }
                * end
                * (0.84 + 0.16 * (phase + age * 0.96).sin())
                * smooth(age)
                * smooth((life - age) * 0.22)
                * brightness
                * front
                * smooth((b[3] + 0.55) * 7.)
                * smooth(border / (scale * 24.));
            if strength < 0.008 {
                continue;
            }
            let hot = smooth(1. - age / life);
            if filament && streak > 0. {
                let tail = pos((age - streak * 3.7).max(age * 0.22));
                let ember = p.flame.map(|c| c as f32 / 255.);
                line(
                    pixels,
                    w as i32,
                    [tail[0], tail[1]],
                    [b[0], b[1]],
                    radius * scale * if wisp { 3.3 } else { 1.7 },
                    strength * if wisp { 0.24 } else { 0.11 } * hot,
                    ember,
                );
            }
            let hot = if wisp {
                smooth(1. - age / (life + 5.))
            } else {
                hot
            };
            let color = std::array::from_fn(|i| {
                let warm = p.shading.ember[i] as f32 * (1. - hot) + p.flame[i] as f32 * hot;
                (warm + (p.shading.core[i] as f32 - warm) * hot.powi(3) * brightness) / 255.
            });
            if radius > 0.67 || streak < 0.01 {
                let head = [b[0], b[1]];
                line(
                    pixels,
                    w as i32,
                    head,
                    head,
                    radius * scale * 2.6,
                    strength * 0.16,
                    p.flame.map(|v| v as f32 / 255.),
                );
                line(
                    pixels,
                    w as i32,
                    head,
                    head,
                    radius * scale * 1.08,
                    strength * 0.86,
                    color,
                );
            }
            let bend = pos((age - streak * 0.48).max(0.));
            if streak > 1.2 {
                line(
                    pixels,
                    w as i32,
                    [a[0], a[1]],
                    [bend[0], bend[1]],
                    radius * scale * 0.78,
                    strength * 0.51,
                    color,
                );
            }
            line(
                pixels,
                w as i32,
                if streak > 1.2 {
                    [bend[0], bend[1]]
                } else {
                    [a[0], a[1]]
                },
                [b[0], b[1]],
                radius * scale,
                strength,
                color,
            );
        }
    }
}
