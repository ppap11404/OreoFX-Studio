// SPDX-License-Identifier: GPL-3.0-only
//! RGBA is straight on the interchange boundary. Work associated while
//! filtering, including at the outer edge of the sprite and in the shutter.
use crate::layers::{Blend, Pose};
use glam::{Vec3, Vec4};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct Post {
    pub exposure: f32,
    pub bloom: f32,
    pub threshold: f32,
    pub radius: f32,
    pub aberration: f32,
    pub distortion: f32,
    pub frequency: f32,
    pub shutter: f32,
    pub samples: usize,
}
impl Default for Post {
    fn default() -> Self {
        Self {
            exposure: 0.,
            bloom: 0.,
            threshold: 0.64,
            radius: 0.025,
            aberration: 0.,
            distortion: 0.,
            frequency: 1.,
            shutter: 0.,
            samples: 3,
        }
    }
}
impl Post {
    pub fn valid(self) -> bool {
        self.exposure.abs() <= 6.
            && (0.0..=6.).contains(&self.bloom)
            && (0.0..=1.).contains(&self.threshold)
            && (0.001..=0.25).contains(&self.radius)
            && self.aberration.abs() <= 0.05
            && (0.0..=0.08).contains(&self.distortion)
            && (0.01..=20.).contains(&self.frequency)
            && (0.0..=8.).contains(&self.shutter)
            && (2..=9).contains(&self.samples)
    }
    pub fn apply(self, side: u32, clock: f32, pixels: &mut [u8]) {
        if self.distortion != 0. || self.aberration != 0. {
            distort(self, side as usize, clock, pixels);
        }
        if self.exposure != 0. {
            let ev = (self.exposure / 2.2).exp2();
            let lut: [u8; 256] = std::array::from_fn(|i| (i as f32 * ev).round() as u8);
            for p in pixels.chunks_exact_mut(4) {
                for c in &mut p[..3] {
                    *c = lut[*c as usize];
                }
            }
        }
        if self.bloom > 0. {
            bloom(self, side as usize, pixels);
        }
    }
}
pub fn tint(rgba: &mut [u8], pose: Pose) {
    if pose.opacity == 1. && pose.tint == [255; 3] && pose.gain == 1. {
        return;
    }
    let scale = pose.tint.map(|v| v as f32 * pose.gain / 255.);
    for a in rgba.chunks_exact_mut(4) {
        a[3] = (a[3] as f32 * pose.opacity).round() as u8;
        if a[3] == 0 {
            a.fill(0);
        } else {
            for c in 0..3 {
                a[c] = (a[c] as f32 * scale[c]).round() as u8;
            }
        }
    }
}
fn rgb(p: &[u8]) -> Vec3 {
    Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32) * (1. / 255.)
}
fn read(p: &[u8]) -> Vec4 {
    let a = p[3] as f32 * (1. / 255.);
    (rgb(p) * a).extend(a)
}
fn write(p: &mut [u8], c: Vec4) {
    let a = c.w;
    p[3] = (a * 255.).round() as u8;
    if p[3] == 0 {
        p.fill(0);
        return;
    }
    p[..3].copy_from_slice(
        &(c.truncate() * (255. / a))
            .to_array()
            .map(|v| v.round() as u8),
    );
}
pub fn mix(a: &mut [u8], b: &[u8], t: f32) {
    debug_assert_eq!(a.len(), b.len());
    for (x, y) in a.chunks_exact_mut(4).zip(b.chunks_exact(4)) {
        if x != y {
            write(x, read(x).lerp(read(y), t));
        }
    }
}
pub fn composite(dst: &mut [u8], src: &[u8], blend: Blend) {
    debug_assert_eq!(dst.len(), src.len());
    for (d, s) in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
        if s[3] == 0 {
            continue;
        }
        if blend == Blend::Erase {
            d[3] = ((d[3] as u32 * (255 - s[3] as u32) + 127) / 255) as u8;
            if d[3] == 0 {
                d.fill(0);
            }
            continue;
        }
        if d[3] == 0 || (s[3] == 255 && blend == Blend::Normal) {
            d.copy_from_slice(s);
            continue;
        }
        let b = read(d);
        let a = read(s);
        let out = match blend {
            Blend::Normal => a + b * (1. - a.w),
            Blend::Add => (a.truncate() + b.truncate()).extend((a.w + b.w).min(1.)),
            Blend::Screen => a + b - a * b,
            Blend::Multiply => a * (1. - b.w) + b * (1. - a.w) + a * b,
            Blend::Erase => unreachable!(),
        };
        write(d, out);
    }
}
fn bilinear(x: f32, y: f32, f: impl Fn(i32, i32) -> Vec4) -> Vec4 {
    let (i, j) = (x.floor() as i32, y.floor() as i32);
    let u = x - i as f32;
    let a = f(i, j).lerp(f(i + 1, j), u);
    let b = f(i, j + 1).lerp(f(i + 1, j + 1), u);
    a.lerp(b, y - j as f32)
}
fn distort(p: Post, n: usize, t: f32, rgba: &mut [u8]) {
    let src = rgba.to_vec();
    let at = |x: i32, y: i32| {
        if (x as usize) >= n || (y as usize) >= n {
            Vec4::ZERO
        } else {
            read(&src[(y as usize * n + x as usize) * 4..])
        }
    };
    for (i, d) in rgba.chunks_exact_mut(4).enumerate() {
        let (x, y) = ((i % n) as f32, (i / n) as f32);
        let (dx, dy) = (x + 0.5 - 0.5 * n as f32, y + 0.5 - 0.5 * n as f32);
        let (mut u, mut v) = (x, y);
        if p.distortion > 0. {
            // The outward ripple follows the hot region, not the rectangular tile.
            let q = 12. * p.frequency / n as f32;
            let a = q * dx;
            let b = q * dy + t * 0.26;
            let heat = read(d).truncate().max_element();
            let m = n as f32 * p.distortion * (0.3 + 0.7 * heat);
            u += m * ((a + b * 2.7).sin() * 0.45 + (b * 1.38 + (a - b * 0.75).sin()).sin() * 0.55);
            v += m * ((a * 1.68 - b * 0.87).cos() * 0.6 + (a * 2.74 + b * 2.1).cos() * 0.4);
        }
        let mut c = bilinear(u, v, at);
        if p.aberration != 0. {
            let k = p.aberration * 2.;
            let r = bilinear(u + k * dx, v + k * dy, at);
            let b = bilinear(u - k * dx, v - k * dy, at);
            c.x = r.x;
            c.z = b.z;
            c.w = c.w.max(r.w.max(b.w));
        }
        write(d, c);
    }
}
fn blur(s: &[Vec4], n: usize, r: i32) -> Vec<Vec4> {
    // Two separable box passes in each dimension approximate a tent kernel.
    let mut src = s.to_vec();
    let mut dst = vec![Vec4::ZERO; s.len()];
    for _ in 0..4 {
        for y in 0..n {
            let at = |x: i32| {
                if x as usize >= n {
                    Vec4::ZERO
                } else {
                    src[y * n + x as usize]
                }
            };
            let mut accum = Vec4::ZERO;
            for x in 0..=r {
                accum += at(x);
            }
            for x in 0..n {
                dst[x * n + y] = accum * (1. / (2 * r + 1) as f32);
                accum += at(x as i32 + r + 1) - at(x as i32 - r);
            }
        }
        std::mem::swap(&mut src, &mut dst);
    }
    src
}
fn bloom(p: Post, n: usize, rgba: &mut [u8]) {
    let step = if p.radius * n as f32 >= 5. { 4 } else { 1 };
    let m = n.div_ceil(step);
    let mut glow = vec![Vec4::ZERO; m * m];
    for (i, d) in rgba.chunks_exact(4).enumerate() {
        if d[3] == 0 {
            continue;
        }
        let c = read(d);
        let lum = c
            .truncate()
            .dot(Vec3::new(0.30, 0.57, 0.13))
            .max(c.truncate().max_element() * 0.86);
        let f = ((lum - p.threshold * c.w) / (1. - p.threshold).max(0.01)).clamp(0., 1.);
        glow[(i / n / step) * m + i % n / step] += c * (f / (step * step) as f32);
    }
    let tight = blur(
        &glow,
        m,
        ((p.radius * m as f32 * 0.5).round() as i32).max(1),
    );
    let wide = blur(
        &glow,
        m,
        ((p.radius * m as f32 * 1.7).round() as i32).max(2),
    );
    let sample = |x: i32, y: i32| {
        if (x as usize) >= m || (y as usize) >= m {
            Vec4::ZERO
        } else {
            let k = y as usize * m + x as usize;
            tight[k] * 0.63 + wide[k] * 0.37
        }
    };
    for (i, d) in rgba.chunks_exact_mut(4).enumerate() {
        let uv = |j: usize| (j as f32 + 0.5) / step as f32 - 0.5;
        let halo = bilinear(uv(i % n), uv(i / n), sample) * p.bloom;
        if halo.w < 0.001 {
            continue;
        }
        let c = read(d);
        let a = 1. - (1. - c.w) * (1. - halo.w.min(1.));
        write(d, (c.truncate() + halo.truncate()).extend(a));
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn associated_filtering() {
        let mut src = [255, 0, 0, 255];
        mix(&mut src, &[0, 0, 255, 0], 0.5);
        assert_eq!(src, [255, 0, 0, 128]);
        let mut dst = [0, 0, 255, 255];
        composite(&mut dst, &src, Blend::Normal);
        assert_eq!(dst, [128, 0, 127, 255]);
        composite(&mut dst, &src, Blend::Erase);
        assert_eq!(dst, [128, 0, 127, 127]);
    }
    #[test]
    fn glow_falls_off() {
        let mut img = vec![0; 64 * 64 * 4];
        for i in 29..36 {
            img[(i * 64 + 29) * 4..(i * 64 + 36) * 4].fill(255);
        }
        Post {
            bloom: 1.,
            radius: 0.07,
            ..Post::default()
        }
        .apply(64, 0., &mut img);
        let a = |i: usize| img[(32 * 64 + i) * 4 + 3];
        assert!(a(32) > a(37) && a(37) > a(43) && a(0) == 0);
        assert!(img.chunks_exact(4).all(|d| d[3] != 0 || d == [0; 4]));
    }
}
