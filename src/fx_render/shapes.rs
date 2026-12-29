// SPDX-License-Identifier: GPL-3.0-only
use super::*;

// Per-ellipsoid local ray integration. Domain rotation is the particle's own,
// so both billows and their key light stay anchored between direction exports.
struct Cloud {
    inv: Quat,
    size: Vec3,
    origin: Vec3,
    dx: Vec3,
    dy: Vec3,
    view: Vec3,
    sun: Vec3,
}
impl Cloud {
    fn new(cam: Camera, p: &Particle, r: &Renderer, s: &Shade) -> Self {
        let inv = particle_rotation(p.angle).conjugate();
        let size = s.radius * Vec3::new(r.aspect[0], r.aspect[1], 1.) * Vec3::from(r.stretch_xyz);
        let map = |v| (inv * v) / size;
        Self {
            inv,
            size,
            origin: s.phase,
            dx: map(cam.right) / cam.scale,
            dy: map(-cam.up) / cam.scale,
            view: map(cam.eye),
            sun: map(cam.sun).normalize_or_zero(),
        }
    }
    fn sample(
        &self,
        canvas: &mut Canvas,
        r: &Renderer,
        s: &Shade,
        x: usize,
        y: usize,
        q: Vec2,
        center: Vec3,
    ) {
        let cam = canvas.cam;
        let o = self.dx * q.x + self.dy * q.y;
        let a = self.view.length_squared();
        let b = o.dot(self.view);
        let disc = b * b - a * (o.length_squared() - 1.);
        if disc <= 0. {
            return;
        }
        let root = disc.sqrt();
        let near = (-b + root) / a;
        let far = ((-b - root) / a).max(canvas.z[y * cam.n + x] - center.z);
        if far >= near {
            return;
        }
        let step = (near - far) / r.steps as f32;
        let vstep = step / s.radius;
        let m = s.m;
        let density = |v: Vec3, octaves: usize| {
            let edge = 1. - v.length_squared();
            if edge <= 0. {
                return 0.;
            }
            let val = fbm(v * m.frequency + self.origin, octaves);
            let mask = (edge + (val - 0.53) * m.turbulence - 0.25 - s.dissolve * 0.86).max(0.);
            mask * edge.sqrt()
        };
        let mut through = 1.;
        let mut c = Vec3::ZERO;
        let mut depth = 0.;
        let uv = q / (s.radius * cam.scale * 2.) + 0.5;
        for k in 0..r.steps {
            let t = near - (k as f32 + 0.5) * step;
            let pos = o + self.view * t;
            let d = density(pos, m.octaves);
            if d <= 0.0001 {
                continue;
            }
            let absorb = 1. - (-vstep * d * r.density).exp();
            let shadow = density(pos + self.sun * 0.24, m.octaves.min(2)) * 0.42
                + density(pos + self.sun * 0.58, 1) * 0.75;
            let lit = (-shadow * r.density * 0.9).exp();
            let local = cam.fill * 0.64 + cam.key * (0.8 * lit + 0.095);
            let rgb = s.base.truncate()
                * (Vec3::ONE.lerp(local, m.illuminate.min(1.)) + s.power * (0.34 + d * 1.1));
            let w = through * absorb;
            c += rgb * w;
            depth += w * t;
            through *= 1. - absorb;
            if through < 0.007 {
                break;
            }
        }
        let a = 1. - through;
        if a <= 1e-5 {
            return;
        }
        let front = o + self.view * near;
        let mut normal = self.inv.conjugate() * (front / self.size).normalize_or_zero();
        let texel = s.texel(uv, &mut normal, &cam);
        let color = (c / a).extend((a * s.base.w).clamp(0., 1.)) * texel;
        canvas.plot(x, y, center.z + depth / a, normal, color, m, false);
    }
}

pub(super) fn draw(canvas: &mut Canvas, p: &Particle, r: &Renderer, s: &Shade) -> Res<()> {
    let cam = canvas.cam;
    let center = cam.project(p.pos);
    let m = s.m;
    let speed = cam.screen_dir(p.vel);
    let angle = if r.align && speed.length_squared() > 1e-12 {
        speed.y.atan2(speed.x)
    } else {
        s.key
    };
    let (sn, cs) = angle.sin_cos();
    let ax = Vec2::new(cs, sn);
    let ay = ax.perp();
    let cloud = (r.kind == Kind::Volume).then(|| Cloud::new(cam, p, r, s));
    let raw = s.radius * cam.scale;
    let rad = raw.max(r.min_pixels).max(0.35);
    let weight = (raw / rad)
        .min(1.)
        .max(if r.min_pixels > 0. { 0.45 } else { 0. })
        .powi(2);
    let radius = Vec2::from(r.aspect) * rad + Vec2::new(speed.length() * cam.scale * r.stretch, 0.);
    let plane = r.kind == Kind::Decal;
    let normal = if plane {
        p.normal.try_normalize().unwrap_or(Vec3::Y)
    } else {
        cam.eye
    };
    let basis = if normal.x.abs() < 0.94 {
        Vec3::X
    } else {
        Vec3::Z
    };
    let tangent = normal.cross(basis).normalize_or_zero();
    let omega = tangent.cross(normal);
    let denom = cam.eye.dot(normal);
    if plane && denom.abs() < 1e-5 {
        return Ok(());
    }
    let ext = if let Some(v) = &cloud {
        Vec2::splat(v.size.max_element() * cam.scale)
    } else if plane {
        Vec2::splat(radius.max_element())
    } else {
        ax.abs() * radius.x + ay.abs() * radius.y
    };
    let halo = if m.glow > 0. { 1.9 } else { 1. };
    let extent = ext * halo + 1.;
    let cost = if cloud.is_some() {
        (r.steps * 3) as u64
    } else {
        1
    };
    let (xr, yr) = canvas.rect(center.xy() - extent, center.xy() + extent, cost)?;
    for y in yr {
        for x in xr.clone() {
            let q = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - center.xy();
            if let Some(v) = &cloud {
                v.sample(canvas, r, s, x, y, q, center);
                continue;
            }
            let mut z = center.z;
            let q2 = if plane {
                let v = cam.right * q.x - cam.up * q.y;
                let dz = -v.dot(normal) / denom;
                let d = v + cam.eye * dz;
                z += dz / cam.scale;
                Vec2::new(d.dot(tangent), d.dot(omega))
            } else {
                q
            };
            let local = Vec2::new(q2.dot(ax), q2.dot(ay)) / radius;
            let d = local.length();
            if d > halo + 0.75 / rad {
                continue;
            }
            let mut uv = local * 0.5 + 0.5;
            let grain = if m.turbulence > 0.
                || s.dissolve > 0.
                || r.kind == Kind::Distortion
                || m.distortion != 0.
            {
                fbm(
                    Vec3::new(local.x, local.y, 0.) * m.frequency + s.phase,
                    m.octaves,
                )
            } else {
                0.5
            };
            let u = (d + 0.32 * (0.5 - grain) * m.turbulence).max(0.);
            let soft = m.softness.max((0.65 / rad).min(1.));
            let mut falloff = 1. - smooth(1. - soft, 1. + 0.4 / rad, u);
            if r.kind == Kind::Light {
                falloff = (1. - smooth(0.0, 1., u)) / (1. + 12. * u * u);
            }
            let norm_z = (1. - d * d).max(0.).sqrt();
            let n = if plane {
                normal
            } else {
                (cam.right * q.x / radius.x - cam.up * q.y / radius.y + cam.eye * norm_z)
                    .normalize_or_zero()
            };
            if !plane && r.kind != Kind::Light {
                z += norm_z * s.radius;
            }
            if m.distortion != 0. || m.blend == Blend::Refract || r.kind == Kind::Distortion {
                let f = if m.distortion == 0. {
                    0.14
                } else {
                    m.distortion
                };
                let offset = (q.normalize_or_zero() * (0.25 + d)
                    + Vec2::new(grain - 0.5, 0.5 - grain) * 0.65)
                    * f
                    * rad;
                uv += offset / (radius * 2.);
                let alpha = s
                    .shade(uv, n, n.dot(cam.eye), &cam, falloff * weight, grain)
                    .w;
                canvas.refract(x, y, z, offset, alpha);
                if r.kind == Kind::Distortion && canvas.pass == Pass::Beauty {
                    continue;
                }
            }
            let glow = if m.glow > 0. {
                (-u * u * 1.9).exp() * m.glow * 0.35 * (1. - smooth(1.6, 1.9, u))
            } else {
                0.
            };
            if glow + falloff <= 0.00001 {
                continue;
            }
            let mut color = s.shade(
                uv,
                n,
                n.dot(cam.eye),
                &cam,
                (falloff + glow) * weight,
                grain,
            );
            if r.kind == Kind::Light && canvas.pass == Pass::Beauty {
                let idx = y * cam.n + x;
                // A light only illuminates receiving surfaces, including the
                // opaque GLB pass. It creates no opaque rectangle in transparent exports.
                let depth = canvas.z[idx];
                let a = canvas.pixels[idx].w;
                if a > 0. {
                    let dz = if depth < -1e10 {
                        0.
                    } else {
                        (depth - z) / s.radius
                    };
                    let incidence = if depth < -1e10 {
                        1.
                    } else {
                        let dir = cam.right * (-q.x / cam.scale)
                            + cam.up * (q.y / cam.scale)
                            + cam.eye * (z - depth);
                        let receiver = canvas.normals[idx];
                        if receiver == Vec3::ZERO {
                            0.
                        } else {
                            0.1 + 0.9 * receiver.dot(dir.normalize_or_zero()).max(0.)
                        }
                    };
                    let optical = if m.occlusion > 0. {
                        canvas
                            .field
                            .map_or(1., |f| f.transmission(x, y, z).powf(m.occlusion))
                    } else {
                        1.
                    };
                    let energy = color.w * a * incidence * optical / (1. + dz * dz * 6.);
                    canvas.pixels[idx] += color.truncate().extend(0.) * energy;
                }
                continue;
            }
            if r.kind == Kind::Decal
                && m.blend == Blend::Multiply
                && canvas.pixels[y * cam.n + x].w < 0.001
            {
                color.w *= 0.75
            }
            canvas.plot(x, y, z, n, color, m, false);
        }
    }
    Ok(())
}
