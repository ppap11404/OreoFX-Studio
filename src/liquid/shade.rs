// SPDX-License-Identifier: GPL-3.0-only
//! Screen-space fluid reconstruction. Integrate column thickness separately
//! from the first interface. Bilateral depth smoothing stops the foreground
//! droplets from melting into a different, distant sheet.
use super::*;
use glam::Vec4;
use solver::{EXTENT, Phase, unit};
#[inline]
fn sat(v: f32) -> f32 {
    v.clamp(0., 1.)
}
#[inline]
fn smooth(v: f32) -> f32 {
    let x = sat(v);
    x * x * (3. - 2. * x)
}
#[inline]
fn rgb(v: [u8; 3]) -> Vec3 {
    Vec3::from_array(v.map(|u| u as f32 / 255.))
}
#[inline]
fn over(a: &mut Vec4, c: Vec3, alpha: f32) {
    let t = sat(alpha);
    *a = c.clamp(Vec3::ZERO, Vec3::ONE).extend(1.) * t + *a * (1. - t)
}
#[inline]
fn noise(p: Vec2) -> f32 {
    let cell = p.floor();
    let a = cell.as_ivec2();
    let f = p - cell;
    let f = f * f * (3. - 2. * f);
    let sample = |x: i32, y: i32| {
        unit((x as u32).wrapping_mul(0xa511e9b3) ^ (y as u32).wrapping_mul(0x763dd77b))
    };
    let n0 = sample(a.x, a.y) * (1. - f.x) + sample(a.x + 1, a.y) * f.x;
    let n1 = sample(a.x, a.y + 1) * (1. - f.x) + sample(a.x + 1, a.y + 1) * f.x;
    n0 + (n1 - n0) * f.y
}
struct Camera {
    origin: Vec3,
    right: Vec3,
    down: Vec3,
    eye: Vec3,
    sun: Vec3,
    px: f32,
    scale: f32,
    side: usize,
    time: f32,
    base: Vec3,
    crest: Vec3,
    light: f32,
    environment: Option<std::sync::Arc<crate::environment::Environment>>,
    pitch: f32,
}
impl Camera {
    fn new(p: &Project, e: &Liquid, m: Mat4, w: u32, t: usize) -> Self {
        let (r, u, z) = p.basis();
        let inv = m.transpose();
        let local = |axis| inv.transform_vector3(axis).normalize_or_zero();
        let h = w as f32 * 0.5;
        let pos = m.transform_point3(Vec3::ZERO);
        let origin = Vec3::new(
            (1. + p.pan + p.zoom * r.dot(pos)) * h,
            (1. + p.offset - p.zoom * u.dot(pos)) * h,
            z.dot(pos),
        );
        let scale = m.determinant().abs().cbrt();
        let (s, c) = (p.shading.sun + p.yaw).to_radians().sin_cos();
        let l = if let Some(env) = &p.environment {
            let (h, r) = env.light.elevation.to_radians().sin_cos();
            Vec3::new(s * r, h, c * r)
        } else {
            Vec3::new(s, 1.37, c).normalize()
        };
        Self {
            origin,
            right: local(r),
            down: local(-u),
            eye: local(z),
            sun: Vec3::new(l.dot(r), l.dot(-u), l.dot(z)),
            px: (h * p.zoom * scale).max(0.0001),
            scale,
            side: w as usize,
            time: t as f32,
            base: rgb(e.color),
            crest: rgb(e.crest),
            light: p.light.clamp(0.12, 2.6)
                * p.environment.as_ref().map_or(1., |env| env.light.exposure),
            environment: p.environment.clone(),
            pitch: p.elevation.to_radians(),
        }
    }
    fn screen(&self, p: Vec3) -> Vec3 {
        Vec3::new(
            self.right.dot(p) * self.px,
            self.down.dot(p) * self.px,
            self.eye.dot(p) * self.scale,
        ) + self.origin
    }
    fn bounds(&self, p: Vec2, r: Vec2) -> (glam::IVec2, glam::IVec2) {
        (
            (p - r)
                .floor()
                .clamp(Vec2::ZERO, Vec2::splat(self.side as f32))
                .as_ivec2(),
            (p + r)
                .ceil()
                .clamp(Vec2::ZERO, Vec2::splat(self.side as f32))
                .as_ivec2(),
        )
    }
    fn probe(&self, n: Vec3) -> Vec3 {
        if let Some(env) = &self.environment {
            let d = n * (2. * n.z) - Vec3::Z;
            let world = glam::Quat::from_rotation_x(-self.pitch) * Vec3::new(d.x, -d.y, d.z);
            let spec = env.radiance(world);
            return spec / (Vec3::ONE + 0.58 * spec) * env.reflection * env.light.exposure;
        }
        Vec3::ZERO
    }
    fn reflect(&self, n: Vec3) -> f32 {
        n.dot((self.sun + Vec3::Z).normalize_or_zero()).max(0.)
    }
}

#[derive(Default, Clone, Copy)]
struct Hit {
    front: f32,
    mass: f32,
    foam: f32,
    mist: f32,
    lens: f32,
    bubbles: f32,
}
fn surface(cam: &Camera, e: &Liquid, q: &World, out: &mut [Vec4], barrier: Option<Barrier<'_>>) {
    if !e.show_surface || cam.eye.y.abs() < 0.008 {
        return;
    }
    let f = &q.surface;
    let n = f.n;
    let scale = f.scale();
    let k = scale / cam.px;
    let dx = (cam.right - cam.eye * (cam.right.y / cam.eye.y)).xz() * k;
    let dy = (cam.down - cam.eye * (cam.down.y / cam.eye.y)).xz() * k;
    let center = cam.origin.xy() - 0.5;
    let upper = (n - 3) as f32;
    let frac = |p: f32| p - p.floor();
    let bw = Vec3::new(0.08, 0.105, 0.168);
    let sky = cam.crest;
    // Local ray/plane intersection and a displacement correction. Outside
    // the disturbance the surface has exactly zero opacity: no blue tile.
    // A tilted plane projects onto a narrow screen band in isometric views.
    // The conservative box includes the sprite boundary and all rotations.
    let delta = Vec2::new(
        cam.right.xz().abs().element_sum(),
        cam.down.xz().abs().element_sum(),
    ) * EXTENT
        * cam.px
        + 2.;
    let (lo, hi) = cam.bounds(cam.origin.xy(), delta);
    for y in lo.y as usize..hi.y as usize {
        let row = Vec2::splat(EXTENT * scale) + dy * (y as f32 - center.y) - dx * center.x;
        for x in lo.x as usize..hi.x as usize {
            let mut point = row + dx * x as f32;
            if point.min_element() < 1. || point.max_element() > upper {
                continue;
            }
            let i = point.x as usize + point.y as usize * n;
            let h = f.height[i];
            if h.abs()
                + f.froth[i] * 0.1
                + f.velocity[i].abs()
                + f.height[i + 1].abs()
                + f.height[i + n].abs()
                < 0.000014
            {
                continue;
            }
            point += cam.eye.xz() * (h.clamp(-0.025, 0.025) * scale / cam.eye.y);
            if point.min_element() < 1. || point.max_element() > upper {
                continue;
            }
            let g = point.x as usize + point.y as usize * n;
            let (ax, ay) = (frac(point.x), frac(point.y));
            let bilerp = |d: &[f32], i: usize| {
                let a = d[i] + ax * (d[i + 1] - d[i]);
                let b = d[i + n] + ax * (d[i + n + 1] - d[i + n]);
                a + ay * (b - a)
            };
            let hs = &f.height;
            let sx = (bilerp(hs, g - 1) - bilerp(hs, g + 1)) * scale * 0.5;
            let sz = (bilerp(hs, g - n) - bilerp(hs, g + n)) * scale * 0.5;
            let h = bilerp(hs, g);
            let foam = bilerp(&f.froth, g) * e.foam;
            let slope = sx.hypot(sz);
            let energy = (slope * 2.85 + h.abs() * 14.).min(1.);
            if energy + foam < 0.003 {
                continue;
            }
            let plane = point / scale - EXTENT;
            // Test the actual displaced interface. Foam interpolated from a
            // neighbouring height cell cannot cover a solid in this column.
            if barrier.is_some_and(|b| b.blocks(Vec3::new(plane.x, h, plane.y))) {
                continue;
            }
            let edge = smooth((1.04 - plane.length()) / 0.235);
            if edge < 0.001 {
                continue;
            }
            let uv = plane * 29. + Vec2::splat(cam.time * 0.021);
            let n1 = noise(uv);
            let n2 = noise(uv * 3.74);
            let rough = energy * (n2 - 0.5) * 0.19;
            let world = Vec3::new(sx + rough, 1., sz - rough).normalize();
            let normal = Vec3::new(
                cam.right.dot(world),
                cam.down.dot(world),
                cam.eye.dot(world),
            );
            let dir = normal.dot(cam.sun).max(0.);
            let fresnel = (1. - sat(normal.z)).powi(3);
            let white = cam.reflect(normal).powi(90) * e.glint;
            let side = 0.5
                + 0.5
                    * (sx * cam.eye.x + sz * cam.eye.z + 0.016 * h.signum()).clamp(-0.24, 0.24)
                    * 4.;
            let ridge = sat(0.40 + 0.44 * (side - 0.5) + 1.85 * fresnel + 0.42 * (dir - 0.64));
            let mut c = bw
                .lerp(cam.base, 0.24 + 0.48 * ridge)
                .lerp(sky, ridge * ridge * 0.85);
            c += sky * white * 0.92 + cam.probe(normal) * (0.18 + 0.42 * fresnel);
            let froth = 1. - (-foam * (1.43 + 1.35 * n1 + 2.1 * n2)).exp();
            c = c.lerp(sky * (0.73 + 0.24 * n2), froth);
            let alpha =
                (energy * (0.36 + 0.22 * n1 + 0.23 * ridge + white * 0.8) + froth * 0.92) * edge;
            over(
                &mut out[x + cam.side * y],
                c,
                sat(alpha) * e.waves.min(1.).max(sat(foam)),
            );
        }
    }
}

// Track occupied scanline spans. Thin jets and late ripples touch a
// small fraction of a full frame. The bound is deliberately conservative.
#[derive(Clone, Copy)]
struct Span {
    first: usize,
    end: usize,
}
impl Span {
    fn extend(&mut self, lo: i32, hi: i32) {
        self.first = self.first.min(lo as usize);
        self.end = self.end.max(hi as usize);
    }
}
fn splat(
    cam: &Camera,
    e: &Liquid,
    q: &World,
    hit: &mut [Hit],
    spans: &mut [Span],
    barrier: Option<Barrier<'_>>,
) {
    for d in &q.drops {
        if barrier.is_some_and(|b| b.blocks(d.p)) {
            continue;
        }
        let p = cam.screen(d.p);
        let v = Vec2::new(cam.right.dot(d.v), cam.down.dot(d.v)) * cam.px;
        let bubble = d.phase == Phase::Bubble;
        let mist = d.phase == Phase::Mist;
        let spray = d.phase == Phase::Spray;
        let decay = smooth((d.life - d.age) / (d.life * 0.26).max(1.));
        let r = cam.px
            * d.r
            * (if mist {
                0.7 + 0.032 * d.age
            } else if bubble {
                0.85 + 0.27 * d.age.min(32.) / 32.
            } else {
                e.thickness.sqrt()
            });
        let aa = (r / 0.82).min(1.).powi(2);
        let sheet = if d.phase == Phase::Water && e.kind != Kind::Stream {
            1. + 0.44 * smooth((d.age - 4.) / 12.) * smooth((40. - d.age) / 12.)
        } else {
            1.
        };
        let r = r * sheet;
        let r = r.max(0.82);
        let axis = if v.length_squared() > 0.001 {
            v.normalize()
        } else {
            Vec2::X
        };
        let len = r + if bubble || mist {
            0.
        } else {
            (v.length()
                * if spray {
                    0.17
                } else if e.kind == Kind::Stream {
                    0.145
                } else {
                    0.18
                })
            .min(3.2 * r)
        };
        let extent = axis.abs() * (len - r) + r + 0.6;
        let (lo, hi) = cam.bounds(p.xy(), extent);
        if hi.x <= lo.x || hi.y <= lo.y {
            continue;
        }
        let long = axis / (len + 0.38);
        let cross = axis.perp() / (r + 0.38);
        let under = (-d.p.y).max(0.);
        let optical = aa * decay * (-1.24 * under).exp() / (sheet * sheet);
        let depth_len = cam.scale * d.r;
        let fade_gas = if mist {
            smooth(d.age * 0.27) * 0.067 * optical
        } else {
            0.
        };
        let froth = d.air + 0.19 * sat(d.age * 0.051);
        for y in lo.y..hi.y {
            spans[y as usize].extend(lo.x, hi.x);
            let dy = y as f32 + 0.5 - p.y;
            for x in lo.x..hi.x {
                let delta = Vec2::new(x as f32 + 0.5 - p.x, dy);
                let a = long.dot(delta);
                let b = cross.dot(delta);
                let w = 1. - a * a - b * b;
                if w <= 0. {
                    continue;
                }
                if barrier.is_some_and(|b| {
                    let offset = (cam.right * delta.x + cam.down * delta.y) / cam.px;
                    b.blocks(d.p + offset)
                }) {
                    continue;
                }
                let t = &mut hit[x as usize + cam.side * y as usize];
                if mist {
                    t.mist += w * w * fade_gas;
                } else if bubble {
                    let rim = 1. - smooth(w * 2.2);
                    let s = sat(w * (2.4 + r));
                    let n = (long * a * len + cross * b * r).dot(cam.sun.xy());
                    let light = sat(0.54 + n).powi(3);
                    let z = (0.09 + rim * 0.61 + 0.68 * light) * s * optical;
                    t.lens += z * (0.11 + rim * 0.32 + light);
                    t.bubbles += z;
                } else {
                    let weight = w * w * optical * (if spray { 1.84 } else { 1. });
                    let front = p.z + depth_len * w.sqrt();
                    if t.mass == 0. || front > t.front {
                        t.front = if t.mass == 0. {
                            front
                        } else {
                            t.front + (front - t.front) * sat(3.8 * w)
                        };
                    }
                    t.mass += weight;
                    t.foam += weight * froth;
                }
            }
        }
    }
}

fn soften(a: &[Hit], w: usize, px: f32, scale: f32, spans: &[Span], depth: &mut [Vec<f32>; 2]) {
    let [z, out] = depth;
    z.resize(a.len(), 0.);
    out.resize(a.len(), 0.);
    // Unoccupied neighbours never enter the filter or contribute a normal.
    for (y, r) in spans.iter().enumerate() {
        for x in r.first..r.end {
            let i = w * y + x;
            z[i] = a[i].front;
            out[i] = z[i];
        }
    }
    let cutoff = 0.074 * scale;
    let stride = (px * 0.0031).round().clamp(1., 4.) as usize;
    if w <= 2 * stride {
        return;
    }
    for r in [1, stride, 1] {
        for y in 0..w {
            let b = spans[y];
            for x in b.first..b.end {
                if y < r || y >= w - r || x < r || x >= w - r {
                    out[w * y + x] = z[w * y + x];
                    continue;
                }
                let i = w * y + x;
                if a[i].mass < 0.021 {
                    continue;
                }
                let d = z[i];
                let mut shift = 0.;
                let mut weight = 1.;
                for j in [
                    i - r,
                    i + r,
                    i - r * w,
                    i + r * w,
                    i - r * w - r,
                    i - r * w + r,
                    i + r * w - r,
                    i + r * w + r,
                ] {
                    if a[j].mass <= 0.003 {
                        continue;
                    }
                    let delta = z[j] - d;
                    let f = (1. - (delta / cutoff).powi(2)).max(0.) * sat(a[j].mass * 2.3);
                    shift += delta * f;
                    weight += f;
                }
                out[i] = d + shift / weight;
            }
        }
        std::mem::swap(z, out);
    }
}
fn water(
    cam: &Camera,
    e: &Liquid,
    w: &World,
    field: &Field,
    out: &mut [Vec4],
    a: &[Hit],
    spans: &mut [Span],
    depth: &mut [Vec<f32>; 2],
) {
    let size = cam.side;
    soften(a, size, cam.px, cam.scale, spans, depth);
    let z = &depth[0];
    let under = (e.hydro.refraction > 0.).then(|| out.to_vec());
    let wet = e.kind == Kind::Underwater;
    let center = cam.screen(if wet { w.center } else { Vec3::ZERO });
    let cr = (cam.px * w.cavity).max(0.5);
    let fire = if e.kind == Kind::Stream {
        0.
    } else {
        e.flash * (-cam.time * 0.22).exp()
    };
    let rad = (cam.px * (if wet { 0.24 } else { 0.155 }) * (0.67 + sat(cam.time * 0.33))).max(0.5);
    let haze = cam.crest.lerp(cam.base, 0.22);
    let base = cam.base;
    let extent = (if fire > 0.002 { rad * 4.5 } else { 0.0 }).max(if wet && w.cavity > 0.006 {
        cr * 1.25
    } else {
        0.0
    });
    if extent > 0. {
        let (lo, hi) = cam.bounds(center.xy(), Vec2::splat(extent + 1.));
        for y in lo.y..hi.y {
            spans[y as usize].extend(lo.x, hi.x);
        }
    }
    for (y, span) in spans.iter().enumerate() {
        for x in span.first..span.end {
            let i = y * size + x;
            let h = &a[i];
            let mut pixel = Vec4::ZERO;
            let d = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - center.xy();
            let mut at = center.z;
            if fire > 0.002 {
                let fade = (-d.length_squared() / (rad * rad)).exp();
                over(
                    &mut pixel,
                    cam.crest.lerp(Vec3::new(1., 0.96, 0.71), fade) * 1.23,
                    fire * 1.2 * fade,
                )
            }
            if wet && w.cavity > 0.006 && d.length_squared() < cr * cr * 1.55 {
                let uv = d / cr;
                let jitter = noise(uv * 4.2 + cam.time * 0.031)
                    + 0.47 * noise(uv * 13.7 - cam.time * 0.057)
                    - 0.735;
                let r = uv.length() + jitter * 0.134;
                let a =
                    smooth((1.06 - r) * 8.) * sat(w.cavity * 9.) * sat((-w.center.y + 0.07) * 4.);
                let n = uv.extend((1. - r * r).max(0.).sqrt()).normalize_or_zero();
                let accent = cam.reflect(n).powi(20);
                let light = sat(0.50 + 0.42 * n.dot(cam.sun));
                let rim = (1. - n.z).powi(2);
                let caustic = (1. - (r - 0.91).abs() * 13.).max(0.);
                let fold = noise(uv * 6.4 + 0.93 * jitter - cam.time * 0.05) - 0.5;
                let inner = base * (0.48 + 0.4 * light)
                    + cam.crest * (0.10 * light + 0.14 * jitter + 0.24 * fold);
                let color = inner.lerp(
                    cam.crest,
                    sat(0.33 * rim + 0.55 * caustic + accent * e.glint + fire * 0.82),
                );
                over(
                    &mut pixel,
                    color,
                    a * (0.24 + 0.37 * rim + 0.36 * caustic + 0.23 * accent),
                );
            }
            if h.mist > 0.0008 {
                let opacity = 1. - (-h.mist * e.mist).exp();
                let shade = 0.68
                    + 0.24 * noise(d / (0.090 * cam.px) + cam.time * 0.017)
                    + 0.11 * noise(d / (0.025 * cam.px) - cam.time * 0.073);
                over(&mut pixel, haze * shade, opacity * 0.86);
            }
            if h.bubbles > 0.0001 {
                let shade = sat(h.lens / h.bubbles + 0.07);
                let glow = cam.crest * (shade * e.glint * 0.25 + 0.19 * (1. - (-h.bubbles).exp()));
                over(
                    &mut pixel,
                    base.lerp(cam.crest, sat(shade * 1.39)) + glow,
                    1. - (-h.bubbles * e.bubbles * 1.35).exp(),
                );
            }
            if h.mass > 0.0001 {
                at = z[i];
                let diff = |j: usize| {
                    let d = (at - z[j]) * cam.px / cam.scale;
                    if a[j].mass > 0.006 && d.abs() < cam.px * 0.045 {
                        d.clamp(-4., 4.)
                    } else {
                        0.
                    }
                };
                let normal = if x > 0 && y > 0 && x + 1 < size && y + 1 < size {
                    let grad =
                        Vec2::new(diff(i + 1) - diff(i - 1), diff(i + size) - diff(i - size))
                            * 0.43;
                    let edge = Vec2::new(
                        a[i - 1].mass - a[i + 1].mass,
                        a[i - size].mass - a[i + size].mass,
                    ) / (h.mass + 0.35);
                    (grad + 0.47 * edge).extend(1.).normalize()
                } else {
                    Vec3::Z
                };
                let light = sat(normal.dot(cam.sun) * 0.60 + 0.44);
                let fresnel = (1. - normal.z).powi(3);
                let gloss = cam.reflect(normal);
                let reflect =
                    (gloss.powi(10) * 0.24 + gloss.powi(74) * 0.86) * (0.57 + 0.43 * sat(h.mass));
                let t = 1. - (-h.mass * 0.70).exp();
                let density = 1. - (-h.mass * (1.52 - 0.64 * e.clarity)).exp();
                let foam = sat((h.foam / h.mass) * e.foam * (0.65 + 0.47 * t));
                let inside = 0.49 + 0.36 * light + 0.095 * (1. - t);
                let diffuse = base * (0.68 + 0.40 * light);
                let horizon = sat(0.24 - 0.43 * normal.y + 0.52 * fresnel);
                let color = diffuse.lerp(haze, horizon * (0.42 + 0.24 * e.clarity));
                let mut lit = color.lerp(cam.crest * inside, foam) * cam.light.sqrt()
                    + cam.crest * (reflect * e.glint + fresnel * 0.40 + 0.034 * (1. - t));
                lit += cam.probe(normal) * (0.074 + fresnel * 0.76) * (1. - 0.82 * foam);
                if let Some(surface) = under.as_ref() {
                    let eta = 1. / e.hydro.ior;
                    let bend = eta * normal.z
                        - (1. - eta * eta * (1. - normal.z * normal.z)).max(0.).sqrt();
                    let offset =
                        normal.xy() * (bend * cam.px * (0.012 + 0.065 * t) * e.hydro.refraction);
                    let uv = (Vec2::new(x as f32, y as f32) + offset)
                        .round()
                        .clamp(Vec2::ZERO, Vec2::splat((size - 1) as f32))
                        .as_uvec2();
                    let sample = surface[uv.x as usize + uv.y as usize * size];
                    let rgb = sample.truncate() / sample.w.max(0.002);
                    let ray = (normal * bend - Vec3::Z * eta).normalize_or_zero();
                    let sky = base.lerp(cam.crest, 0.26 * (1. - ray.y));
                    let transmitted = sky.lerp(rgb, sat(sample.w));
                    let f0 = ((1. - eta) / (1. + eta)).powi(2);
                    let f = f0 + (1. - f0) * (1. - normal.z).powi(5);
                    let strength = sat((1. - f)
                        * (1. - foam)
                        * e.clarity
                        * e.hydro.refraction
                        * (1. - 0.63 * t));
                    lit = lit.lerp(transmitted, strength * 0.54) + cam.crest * (f * e.glint * 0.28);
                }
                over(
                    &mut pixel,
                    lit,
                    sat(
                        density * (0.65 + 0.29 * foam + reflect * e.glint + 0.21 * fresnel)
                            + 0.29 * t,
                    ),
                );
            }
            if pixel.w < 0.0005 {
                continue;
            }
            pixel *= field.transmission(x, y, at);
            if wet {
                out[i] = out[i] + pixel * (1. - out[i].w)
            } else {
                out[i] = pixel + out[i] * (1. - pixel.w)
            }
        }
    }
}
// Reuse large allocations across preview, playback and export. Clear only
// previously splatted spans. Both rotated, disjoint water jets and changes
// of resolution must produce the same frame as a fresh render.
#[derive(Default)]
pub(super) struct Buffers {
    out: Vec<Vec4>,
    hit: Vec<Hit>,
    spans: Vec<Span>,
    depth: [Vec<f32>; 2],
}
#[allow(clippy::too_many_arguments)]
pub(super) fn draw(
    e: &Liquid,
    q: &World,
    p: &Project,
    m: Mat4,
    width: u32,
    field: &Field,
    buf: &mut Buffers,
    mask: Option<&crate::mesh::Mask>,
) -> Vec<u8> {
    let cam = Camera::new(p, e, m, width, q.next.saturating_sub(1));
    let barrier = mask.map(|mask| Barrier { mask, model: m });
    let n = cam.side * cam.side;
    let Buffers {
        out,
        hit,
        spans,
        depth,
    } = buf;
    out.resize(n, Vec4::ZERO);
    out.fill(Vec4::ZERO);
    surface(&cam, e, q, out, barrier);
    if hit.len() == n {
        for (y, s) in spans.iter().enumerate() {
            if s.end > s.first {
                hit[y * cam.side + s.first..y * cam.side + s.end].fill(Hit::default());
            }
        }
    } else {
        hit.clear();
        hit.resize(n, Hit::default());
    }
    spans.clear();
    spans.resize(
        cam.side,
        Span {
            first: cam.side,
            end: 0,
        },
    );
    splat(&cam, e, q, hit, spans, barrier);
    film(&cam, e, q, hit, spans, barrier);
    water(&cam, e, q, field, out, hit, spans, depth);
    let mut bytes = vec![0; n * 4];
    for (v, b) in out.iter().copied().zip(bytes.chunks_exact_mut(4)) {
        let a = (sat(v.w * e.opacity) * 255.).round() as u8;
        if a == 0 {
            continue;
        }
        let c = (v.truncate() / v.w).clamp(Vec3::ZERO, Vec3::ONE);
        b[0] = (255. * c.x).round() as u8;
        b[1] = (255. * c.y).round() as u8;
        b[2] = (255. * c.z).round() as u8;
        b[3] = a;
    }
    bytes
}

// Rasterize continuous film into the existing thickness and front-depth
// channels. Retain fine mist and detached drops from the particle pass.
fn film(
    cam: &Camera,
    e: &Liquid,
    w: &World,
    hit: &mut [Hit],
    spans: &mut [Span],
    barrier: Option<Barrier<'_>>,
) {
    if e.hydro.sheet <= 0. {
        return;
    }
    let skin = super::skin::Skin::build(
        w,
        (e.hydro.grid as usize + 16).clamp(56, 144),
        e.hydro.sheet,
        false,
        barrier,
    );
    let pos = skin.pos.iter().map(|&v| cam.screen(v)).collect::<Vec<_>>();
    let mut back = vec![f32::INFINITY; hit.len()];
    let mut front = vec![f32::NEG_INFINITY; hit.len()];
    for &[i, j, k] in &skin.faces {
        let [a, b, c] = [i, j, k].map(|i| pos[i as usize]);
        let min = a.min(b).min(c).xy().floor().max(Vec2::ZERO).as_ivec2();
        let max = a
            .max(b)
            .max(c)
            .xy()
            .ceil()
            .min(Vec2::splat(cam.side as f32))
            .as_ivec2();
        if min.x >= max.x || min.y >= max.y {
            continue;
        }
        let ab = b - a;
        let ac = c - a;
        let area = ab.xy().perp_dot(ac.xy());
        if area.abs() < 1e-6 {
            continue;
        }
        let db = -ac.xy().perp() / area;
        let dc = ab.xy().perp() / area;
        for y in min.y..max.y {
            let row = y as usize * cam.side;
            spans[y as usize].extend(min.x, max.x);
            for x in min.x..max.x {
                let d = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - a.xy();
                let u = db.dot(d);
                let v = dc.dot(d);
                if u.min(v) < -0.00001 || u + v > 1.00001 {
                    continue;
                }
                if barrier.is_some_and(|wall| {
                    let [a, b, c] = [i, j, k].map(|i| skin.pos[i as usize]);
                    wall.blocks(a + (b - a) * u + (c - a) * v)
                }) {
                    continue;
                }
                let z = a.z + ab.z * u + ac.z * v;
                let at = row + x as usize;
                front[at] = front[at].max(z);
                back[at] = back[at].min(z);
            }
        }
    }
    for (y, s) in spans.iter().enumerate() {
        for x in s.first..s.end {
            let i = cam.side * y + x;
            if front[i] <= back[i] {
                continue;
            }
            let d = (front[i] - back[i]) / cam.scale;
            let thickness = 1.16 * (1. - (-d * 23.).exp()) * e.hydro.sheet * e.thickness;
            let a = &mut hit[i];
            if a.mass < 0.003 {
                a.front = front[i]
            } else {
                a.front += (front[i] - a.front).max(0.) * 0.82;
            }
            a.mass += thickness;
            a.foam += thickness * (0.09 + 0.21 * (-d * 28.).exp());
        }
    }
}
