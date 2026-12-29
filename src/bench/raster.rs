// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use glam::{Vec2, Vec4};
pub struct Surface {
    pub cam: Camera,
    pub light: Light,
    pub(super) z: Vec<f32>,
    pub(super) rgba: Vec<[u8; 4]>,
    pub(super) pass: Option<model::Mode>,
    pub(super) object_id: u32,
    pub(super) phase: Option<phase::Sample>,
    pub(super) ids: Vec<u32>,
    /// Camera-space surface normal (Y up, +Z toward the eye). A zero
    /// vector excludes emissive and unlit surfaces from light receivers.
    pub(super) receivers: Vec<[i8; 3]>,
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
            pass: None,
            object_id: 0,
            phase: None,
            ids: vec![],
            receivers: vec![],
        }
    }
    pub(super) fn write_depth(&mut self, i: usize, depth: f32) {
        self.z[i] = depth;
        if let Some(id) = self.ids.get_mut(i) {
            *id = self.object_id;
        }
    }
    pub(super) fn write_normal(&mut self, i: usize, normal: Vec3) {
        if let Some(packed) = self.receivers.get_mut(i) {
            *packed = (self.cam.screen * normal * 127.)
                .to_array()
                .map(|x| x.round() as i8);
        }
    }
    pub(super) fn receiver(&self, i: usize) -> Vec3 {
        self.receivers
            .get(i)
            .map_or(Vec3::ZERO, |v| Vec3::from(v.map(f32::from)) / 127.)
    }
    /// Screen-space contact shadows. Measure the horizon along eight
    /// azimuths in orthographic camera space. Keep one horizon per ray to
    /// avoid counting the same foreground occluder at every sample radius.
    pub(super) fn ambient_contact(&mut self, diagnostic: bool) {
        let w = self.cam.width;
        let radius = (w as f32 * self.cam.zoom * 0.055).clamp(3., 160.);
        let reach2 = radius * radius;
        let taps = [
            (1., 0.),
            (0.707, 0.707),
            (0., 1.),
            (-0.707, 0.707),
            (-1., 0.),
            (-0.707, -0.707),
            (0., -1.),
            (0.707, -0.707),
        ]
        .map(|(dx, dy)| {
            [0.16, 0.51].map(|frac| {
                let r = (radius * frac).max(1.);
                ((dx * r).round() as i32, (dy * r).round() as i32)
            })
        });
        for i in 0..self.z.len() {
            let z = self.z[i];
            if z == -f32::MAX || self.rgba[i][3] < 128 {
                if diagnostic {
                    self.rgba[i] = [0; 4];
                }
                continue;
            }
            let n = self.receiver(i);
            let mut sum = 0.;
            if n != Vec3::ZERO {
                let px = (i % w) as i32;
                let py = (i / w) as i32;
                for ray in &taps {
                    let mut horizon = 0.0_f32;
                    for &(dx, dy) in ray {
                        let x = (px + dx) as usize;
                        let y = (py + dy) as usize;
                        if x >= w || y >= w {
                            continue;
                        }
                        let j = y * w + x;
                        let dz = self.z[j] - z;
                        if dz.abs() >= radius || self.rgba[j][3] < 128 {
                            continue;
                        }
                        let v = Vec3::new(dx as f32, -(dy as f32), dz);
                        let d2 = v.length_squared();
                        if d2 < reach2 {
                            let visibility = n.dot(v) / d2.sqrt() - 0.085;
                            horizon = horizon.max(visibility * (1. - d2 / reach2));
                        }
                    }
                    sum += horizon;
                }
            }
            let occlusion = (sum * (1.64 / 8.)).min(0.84);
            if diagnostic {
                self.rgba[i] = pack(Vec3::splat(1. - occlusion), 1.);
            } else if occlusion > 0. {
                let gain = 1. - self.light.occlusion * occlusion;
                for channel in &mut self.rgba[i][..3] {
                    *channel = (*channel as f32 * gain + 0.5) as u8;
                }
            }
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
                    self.write_depth(i, z);
                    self.write_normal(i, Vec3::ZERO);
                    self.rgba[i] = pack(color, 1.)
                }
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
