// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use glam::{Vec2, Vec4};
pub struct Surface {
    pub cam: Camera,
    pub light: Light,
    pub(super) z: Vec<f32>,
    pub(super) rgba: Vec<[u8; 4]>,
}
#[derive(Clone, Copy)]
pub struct Vertex {
    pub p: Vec3,
    pub color: Vec3,
    pub uv: Vec2,
}
pub(super) fn pack(c: Vec3, a: f32) -> [u8; 4] {
    let c = (c.clamp(Vec3::ZERO, Vec3::ONE) * 255. + Vec3::splat(0.5)).as_uvec3();
    [c.x as u8, c.y as u8, c.z as u8, (a * 255. + 0.5) as u8]
}
pub(super) fn read(s: &[u8]) -> Vec4 {
    let a = s[3] as f32 / 255.;
    Vec4::new(
        s[0] as f32 / 255. * a,
        s[1] as f32 / 255. * a,
        s[2] as f32 / 255. * a,
        a,
    )
}
impl Surface {
    pub fn new(cam: Camera, light: Light, hidden: bool) -> Self {
        let count = if hidden { 0 } else { cam.width * cam.width };
        Self {
            cam,
            light,
            z: vec![-f32::MAX; count],
            rgba: vec![[0; 4]; count],
        }
    }
    pub fn spot(&mut self, center: Vec3, radius: f32, color: Vec3, smooth: bool) {
        let n = self.cam.width as i32;
        let r = radius.clamp(0.53, n as f32 * 0.08);
        for y in ((center.y - r).floor() as i32).max(0)..((center.y + r).ceil() as i32).min(n) {
            for x in ((center.x - r).floor() as i32).max(0)..((center.x + r).ceil() as i32).min(n) {
                let u = (x as f32 + 0.5 - center.x) / r;
                let v = (y as f32 + 0.5 - center.y) / r;
                let d = 1. - u * u - v * v;
                if smooth && d < 0. {
                    continue;
                }
                let i = (y * n + x) as usize;
                let z = center.z
                    + if smooth {
                        d.max(0.).sqrt() * r * 0.48
                    } else {
                        0.
                    };
                if z > self.z[i] {
                    self.z[i] = z;
                    self.rgba[i] = pack(color, 1.)
                }
            }
        }
    }
    pub fn triangle(&mut self, v: [Vertex; 3], tex: Option<&image::RgbaImage>) {
        let [a, b, c] = v;
        let n = self.cam.width;
        let low = a.p.min(b.p).min(c.p).floor().max(Vec3::ZERO);
        let high = a.p.max(b.p).max(c.p).ceil().min(Vec3::splat(n as f32));
        let ab = (b.p - a.p).truncate();
        let ac = (c.p - a.p).truncate();
        let det = ab.perp_dot(ac);
        if det.abs() < 1e-7_f32 || !det.is_finite() {
            return;
        }
        for y in low.y as usize..high.y as usize {
            for x in low.x as usize..high.x as usize {
                let q = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - a.p.truncate();
                let u = q.perp_dot(ac) / det;
                let t = ab.perp_dot(q) / det;
                let s = 1. - u - t;
                if u < -1e-5 || t < -1e-5 || s < -1e-5 {
                    continue;
                }
                let z = a.p.z * s + b.p.z * u + c.p.z * t;
                let i = x + n * y;
                if z <= self.z[i] {
                    continue;
                }
                let mut rgb = a.color * s + b.color * u + c.color * t;
                if let Some(tex) = tex {
                    let uv = a.uv * s + b.uv * u + c.uv * t;
                    let w = tex.width();
                    let h = tex.height();
                    let pix = tex.get_pixel(
                        ((uv.x.rem_euclid(1.) * w as f32) as u32).min(w - 1),
                        ((uv.y.rem_euclid(1.) * h as f32) as u32).min(h - 1),
                    );
                    if pix[3] < 96 {
                        continue;
                    }
                    rgb *= Vec3::new(pix[0] as f32, pix[1] as f32, pix[2] as f32) / 255.;
                }
                self.z[i] = z;
                self.rgba[i] = pack(rgb, 1.);
            }
        }
    }
    pub fn bone(&mut self, a: Vec3, b: Vec3, r: f32) {
        let n = (b - a).length().min(self.cam.width as f32 * 2.).ceil() as usize;
        for k in 0..=n {
            let mut p = a.lerp(b, k as f32 / n.max(1) as f32);
            p.z += self.cam.width as f32;
            self.spot(p, r, Vec3::new(0.21, 0.96, 0.83), true)
        }
        let mut tip = a;
        tip.z += self.cam.width as f32 * 1.1;
        self.spot(tip, r * 1.9, Vec3::new(1., 0.63, 0.24), true)
    }
    pub fn shadow(&mut self, world: Vec3, floor: f32, r: f32) {
        let light = self.light.sun();
        let dir = light / light.y.max(0.22);
        let p = self.cam.project(world - dir * (world.y - floor).max(0.));
        let n = self.cam.width as i32;
        let r = r.clamp(0.75, 0.05 * n as f32);
        for y in ((p.y - r) as i32).max(0)..((p.y + r + 1.) as i32).min(n) {
            for x in ((p.x - r) as i32).max(0)..((p.x + r + 1.) as i32).min(n) {
                let k = (y * n + x) as usize;
                let d = ((x as f32 - p.x).powi(2) + (y as f32 - p.y).powi(2)) / (r * r);
                let a = (104. * (1. - d)) as u8;
                if a > self.rgba[k][3] {
                    self.rgba[k] = [12, 18, 28, a]
                }
            }
        }
    }
    pub fn finish(
        self,
        n: usize,
        fx: Vec<u8>,
        mount: Option<(Vec3, &Mount)>,
        output: Output,
    ) -> Vec<u8> {
        let aa = self.cam.width / n;
        let mut out = vec![0; n * n * 4];
        let at = |x: i32, y: i32| {
            if fx.is_empty() || x < 0 || y < 0 || x >= n as i32 || y >= n as i32 {
                Vec4::ZERO
            } else {
                read(&fx[(y as usize * n + x as usize) * 4..])
            }
        };
        let effect = |x: usize, y: usize| {
            if fx.is_empty() {
                return Vec4::ZERO;
            }
            if let Some((a, m)) = mount {
                let uv = (Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - a.truncate()) / m.size
                    + Vec2::from(m.pivot) * (n as f32)
                    - Vec2::splat(0.5);
                if uv.x < -1. || uv.y < -1. || uv.x >= n as f32 || uv.y >= n as f32 {
                    return Vec4::ZERO;
                }
                let base = uv.floor();
                let f = uv - base;
                let x = base.x as i32;
                let y = base.y as i32;
                at(x, y)
                    .lerp(at(x + 1, y), f.x)
                    .lerp(at(x, y + 1).lerp(at(x + 1, y + 1), f.x), f.y)
            } else {
                at(x as i32, y as i32)
            }
        };
        let mut light = Vec3::ZERO;
        if self.light.spill > 0. && mount.is_some() && output == Output::Composite {
            let mut total = 0.;
            for b in fx.chunks_exact(4).step_by(11) {
                let q = read(b);
                light += q.truncate() * q.truncate().max_element();
                total += q.w
            }
            if total > 0. {
                light *= self.light.spill / total * 0.72;
            }
        }
        for y in 0..n {
            for x in 0..n {
                let pixel = effect(x, y);
                let mut acc = Vec4::ZERO;
                if self.rgba.is_empty() {
                    acc = pixel
                } else {
                    let mut glow = Vec3::ZERO;
                    if let Some((pt, m)) = mount {
                        let d = pt
                            .truncate()
                            .distance_squared(Vec2::new(x as f32, y as f32))
                            / (n as f32 * m.size).powi(2);
                        glow = light / (1. + d * 45.);
                    }
                    for v in 0..aa {
                        for u in 0..aa {
                            let k = (y * aa + v) * self.cam.width + x * aa + u;
                            let mut actor = read(&self.rgba[k]);
                            actor += glow.extend(0.) * actor.w;
                            if mount.is_some_and(|(pt, m)| {
                                !m.front && self.z[k] / aa as f32 > pt.z + 1.5
                            }) {
                                acc += actor + pixel * (1. - actor.w)
                            } else {
                                acc += pixel + actor * (1. - pixel.w)
                            }
                        }
                    }
                    acc /= (aa * aa) as f32;
                }
                if acc.w > 0.00196 {
                    let k = (y * n + x) * 4;
                    out[k..k + 4].copy_from_slice(&pack(acc.truncate() / acc.w, acc.w))
                }
            }
        }
        out
    }
}
