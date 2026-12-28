// SPDX-License-Identifier: GPL-3.0-only
//! Portable environment probes. Bake a small latitude/longitude radiance
//! table and a fitted direct/sky/ground model into the project. Never load
//! files when reopening an untrusted scene.
use crate::bench::Light;
use glam::Vec3;
use serde::{Deserialize, Serialize};
use std::{
    f32::consts::{PI, TAU},
    path::Path,
};
const W: usize = 48;
const H: usize = 24;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Environment {
    pub name: String,
    pub light: Light,
    pub reflection: f32,
    pub rotation: f32,
    pub contact: f32,
    pub softness: f32,
    pub anchor: [f32; 2],
    pub map: Vec<[f32; 3]>,
    pub source_sun: f32,
}
impl Default for Environment {
    fn default() -> Self {
        Self {
            name: "studio".into(),
            light: Light::default(),
            reflection: 0.72,
            rotation: 0.,
            contact: 0.,
            softness: 0.38,
            anchor: [0.5, 0.65],
            map: vec![],
            source_sun: -46.,
        }
    }
}
impl Environment {
    pub fn valid(&self) -> bool {
        self.name.len() <= 512
            && self.light.valid()
            && self.light.elevation >= 0.
            && self.rotation.abs() <= 360.
            && self.source_sun.abs() <= 360.
            && (0.0..=3.).contains(&self.reflection)
            && (0.0..=1.).contains(&self.contact)
            && (0.0..=1.).contains(&self.softness)
            && self.anchor.iter().all(|v| (0.0..=1.).contains(v))
            && (self.map.is_empty() || self.map.len() == W * H)
            && self.map.iter().flatten().all(|v| (0.0..=25.).contains(v))
    }
    pub fn preset(id: &str) -> Result<Self, String> {
        let mut e = Self::default();
        e.name = id.into();
        let k = &mut e.light;
        match id {
            "studio" => {}
            "grass" | "temperate" => {
                k.azimuth = -52.;
                k.elevation = 50.;
                k.ambient = 0.53;
                k.sky = [0.84, 0.94, 1.08];
                k.bounce = [0.65, 0.78, 0.48];
                k.key = [1.06, 0.97, 0.82]
            }
            "snow" => {
                k.azimuth = -52.;
                k.elevation = 40.;
                k.ambient = 0.62;
                k.sky = [0.78, 0.89, 1.1];
                k.bounce = [0.86, 0.93, 1.03];
                k.key = [1.02, 1., 0.94]
            }
            "water" => {
                k.azimuth = -50.;
                k.elevation = 47.;
                k.sky = [0.65, 0.87, 1.14];
                k.key = [1.03, 0.97, 0.88];
                k.bounce = [0.25, 0.62, 0.74];
                k.ambient = 0.54;
                e.reflection = 1.
            }
            "night" => {
                k.azimuth = -41.;
                k.elevation = 33.;
                k.ambient = 0.37;
                k.key = [0.54, 0.74, 1.05];
                k.sky = [0.5, 0.64, 1.];
                k.bounce = [0.3, 0.39, 0.54];
                k.spill = 1.65;
                k.exposure = 0.81
            }
            "desert" => {
                k.azimuth = -55.;
                k.elevation = 61.;
                k.ambient = 0.49;
                k.sky = [0.85, 0.9, 1.1];
                k.bounce = [0.99, 0.78, 0.53];
                k.key = [1.11, 0.95, 0.71]
            }
            _ => return Err("请选择 studio / grass / snow / water / night / desert".into()),
        }
        e.source_sun = k.azimuth;
        Ok(e)
    }
    pub fn load(path: &Path) -> Result<Self, String> {
        let data = crate::bench::bytes(path, 128 << 20)?;
        let reader = image::ImageReader::new(std::io::Cursor::new(&data))
            .with_guessed_format()
            .map_err(|e| e.to_string())?;
        let hdr = reader.format() == Some(image::ImageFormat::Hdr);
        let (w, h) = reader.into_dimensions().map_err(|e| e.to_string())?;
        if w < 4 || h < 2 || w > 16384 || h > 8192 || w as u64 * h as u64 > 42_000_000 {
            return Err("环境图尺寸需在 4×2 至 4200 万像素之间".into());
        }
        let image = image::load_from_memory(&data)
            .map_err(|e| e.to_string())?
            .into_rgb32f();
        let mut env = Self::default();
        env.name = crate::bench::file(path);
        let mut values = vec![Vec3::ZERO; W * H];
        let mut counts = vec![0f32; W * H];
        let mut upper = Vec3::ZERO;
        let mut lower = Vec3::ZERO;
        let mut direct = Vec3::ZERO;
        let mut sky_area = 0.;
        let mut ground_area = 0.;
        let mut axis = Vec3::ZERO;
        let mut peak = 0.;
        let step = (w.max(h) / 1024).max(1) as usize;
        let luma = Vec3::new(0.2126, 0.7152, 0.0722);
        for y in (0..h).step_by(step) {
            let v = (y as f32 + 0.5) / h as f32;
            let (area, up) = (v * PI).sin_cos();
            for x in (0..w).step_by(step) {
                let u = (x as f32 + 0.5) / w as f32;
                let raw = image.get_pixel(x, y).0;
                let c = Vec3::from(raw.map(|f| {
                    if !f.is_finite() {
                        0.
                    } else if hdr {
                        f.clamp(0., 4096.)
                    } else {
                        f.powf(2.2)
                    }
                }));
                let bin = (v * H as f32) as usize * W + (u * W as f32) as usize;
                values[bin] += c;
                counts[bin] += 1.;
                if up > 0. {
                    upper += c * area;
                    sky_area += area;
                    let l = c.dot(luma);
                    let power = l * l * area;
                    let (s, z) = ((u - 0.5) * TAU).sin_cos();
                    axis += Vec3::new(area * s, up, area * z) * power;
                    direct += c * power;
                    peak += power;
                } else {
                    lower += c * area;
                    ground_area += area
                }
            }
        }
        if peak < 1e-9 || sky_area <= 0. || ground_area <= 0. {
            return Err("环境图上半球没有有效亮度".into());
        }
        let mean = upper / sky_area;
        let scale = 0.8 / mean.dot(luma).max(0.0001);
        let col = |c: Vec3| {
            (c * scale)
                .clamp(Vec3::ZERO, Vec3::splat(3.24))
                .to_array()
                .map(f32::sqrt)
        };
        let sun = direct / peak;
        let k = &mut env.light;
        k.sky = col(mean);
        k.bounce = col(lower / ground_area);
        k.key = col(sun / (sun.dot(luma) * scale).max(0.55) * 1.12);
        k.ambient = (0.68 - 0.07 * (sun.dot(luma) * scale).max(1.).log2()).clamp(0.23, 0.64);
        let n = axis.normalize_or_zero();
        if n.x.hypot(n.z) > 0.012 {
            k.azimuth = n.x.atan2(n.z).to_degrees();
            k.elevation = n.y.asin().to_degrees().clamp(4., 88.);
        }
        env.source_sun = k.azimuth;
        env.map = values
            .into_iter()
            .zip(counts)
            .enumerate()
            .map(|(i, (v, w))| {
                let c = if w > 0. {
                    v / w
                } else if i < W * H / 2 {
                    mean
                } else {
                    lower / ground_area
                };
                (c * scale).clamp(Vec3::ZERO, Vec3::splat(25.)).to_array()
            })
            .collect();
        if !env.valid() {
            return Err("无法提取有效环境光".into());
        }
        Ok(env)
    }
    pub fn radiance(&self, d: Vec3) -> Vec3 {
        if self.map.is_empty() {
            let sky = Vec3::from(self.light.bounce)
                .lerp(self.light.sky.into(), (d.y * 2. + 0.5).clamp(0., 1.));
            return sky * sky * self.light.ambient
                + Vec3::from(self.light.key) * d.dot(self.light.sun()).max(0.).powi(31);
        }
        let x = ((d.x.atan2(d.z) - (self.light.azimuth - self.source_sun).to_radians()) / TAU
            + 0.5)
            * W as f32
            - 0.5;
        let y = (d.y.clamp(-1., 1.).acos() / PI * H as f32 - 0.5).clamp(0., H as f32 - 1.);
        let x = x.rem_euclid(W as f32);
        let row = |k: usize| {
            Vec3::from(self.map[(x.floor() as usize % W) + W * k]).lerp(
                self.map[((x.floor() as usize + 1) % W) + W * k].into(),
                x.fract(),
            )
        };
        row(y.floor() as usize).lerp(row(y.ceil() as usize), y.fract())
    }
    pub fn info(&self) -> serde_json::Value {
        serde_json::json!({"name":self.name,"light":self.light,"ambient_map":if self.map.is_empty(){[0,0]}else{[W,H]},"reflection":self.reflection,"rotation":self.rotation,"contact":self.contact,"anchor":self.anchor,"softness":self.softness})
    }
    pub fn shadow(&self, w: usize, bytes: &mut [u8]) {
        let mut mask = vec![0f32; w * w];
        let x0 = self.anchor[0] * w as f32;
        let y0 = self.anchor[1] * w as f32;
        let d = self.light.sun();
        let slope = (1. / d.y.max(0.24)).min(3.);
        for (i, p) in bytes.chunks_exact(4).enumerate() {
            if p[3] < 3 {
                continue;
            }
            let x = (i % w) as f32;
            let y = (i / w) as f32;
            let h = (y0 - y).max(0.);
            let sx = (x0 + (x - x0) * 0.95 - d.x * h * slope * 0.56).round() as i32;
            let sy = (y0 + (y - y0) * 0.23 - d.z * h * slope * 0.24).round() as i32;
            if sx >= 0 && sy >= 0 && sx < w as i32 && sy < w as i32 {
                let index = sy as usize * w + sx as usize;
                mask[index] = mask[index].max(p[3] as f32 / 255. * (-h * 1.1 / w as f32).exp())
            }
        }
        let mut tmp = vec![0.; w * w];
        let radius = (self.softness * w as f32 * 0.022).round().max(1.) as usize;
        for _ in 0..2 {
            for dir in [1, w] {
                for row in 0..w {
                    let at = |j: usize| row * (if dir == 1 { w } else { 1 }) + j * dir;
                    let mut sum = (0..radius.min(w)).map(|k| mask[at(k)]).sum::<f32>();
                    for k in 0..w {
                        if k + radius < w {
                            sum += mask[at(k + radius)]
                        }
                        if k > radius {
                            sum -= mask[at(k - radius - 1)]
                        }
                        tmp[at(k)] = sum / (2 * radius + 1) as f32;
                    }
                }
                std::mem::swap(&mut mask, &mut tmp)
            }
        }
        let shade = Vec3::from(self.light.bounce) * 23.;
        for (a, b) in mask.into_iter().zip(bytes.chunks_exact_mut(4)) {
            let alpha = b[3] as f32 / 255.;
            let shadow = a * self.contact * (1. - alpha);
            if shadow < 0.001 {
                continue;
            }
            for i in 0..3 {
                b[i] = ((b[i] as f32 * alpha + shade[i] * shadow) / (alpha + shadow)).round() as u8
            }
            b[3] = ((alpha + shadow) * 255.).round() as u8
        }
    }
}
