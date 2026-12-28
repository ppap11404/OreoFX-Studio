// SPDX-License-Identifier: GPL-3.0-only
//! Final treatment for game-scale artwork. All resampling is alpha-aware.
//! Operates after stage composition, before SHP quantization or PNG output.
use glam::{Vec3, Vec4};
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Finish {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub palette: Vec<[f32; 4]>,
    pub supersample: u32,
    pub detail: f32,
    pub temporal: f32,
    pub exposure: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub opacity: f32,
    pub tint: [f32; 3],
    pub toe: f32,
    pub shoulder: f32,
    pub vanish: Option<usize>,
    pub fade_in: usize,
    pub fade_out: usize,
    pub lift: f32,
}
impl Default for Finish {
    fn default() -> Self {
        Self {
            palette: vec![],
            supersample: 1,
            detail: 0.,
            temporal: 0.,
            exposure: 0.,
            contrast: 1.,
            saturation: 1.,
            opacity: 1.,
            tint: [1.; 3],
            toe: 0.,
            shoulder: 0.,
            vanish: None,
            fade_in: 0,
            fade_out: 0,
            lift: 0.,
        }
    }
}
impl Finish {
    pub fn simple(&self) -> bool {
        self == &Self::default()
    }
    pub fn valid(&self) -> bool {
        self.palette.len() <= 32
            && self
                .palette
                .iter()
                .flatten()
                .all(|x| (0.0..=4.).contains(x))
            && (1..=4).contains(&self.supersample)
            && (0.0..=2.).contains(&self.detail)
            && (0.0..=1.).contains(&self.temporal)
            && self.exposure.abs() <= 4.
            && (0.0..=3.).contains(&self.contrast)
            && (0.0..=3.).contains(&self.saturation)
            && (0.0..=3.).contains(&self.opacity)
            && self.tint.iter().all(|x| (0.0..=3.).contains(x))
            && self.lift.abs() <= 0.4
            && self.toe.abs() <= 1.
            && (0.0..=1.).contains(&self.shoulder)
            && self.vanish.is_none_or(|f| f < 20480)
            && self.fade_in <= 20480
            && self.fade_out <= 20480
    }
    pub fn preset(k: &str) -> Result<Self, String> {
        let mut v = Self::default();
        match k {
            "clean" => {}
            "game" => {
                v.supersample = 2;
                v.detail = 0.72;
                v.temporal = 0.27;
                v.shoulder = 0.08;
                v.contrast = 1.05
            }
            "pixel" => {
                v.detail = 0.52;
                v.contrast = 1.09;
                v.temporal = 0.11;
                v.toe = 0.08
            }
            "smoke" => {
                v.supersample = 2;
                v.detail = 0.21;
                v.temporal = 0.42;
                v.toe = 0.11;
                v.saturation = 0.93;
                v.shoulder = 0.12
            }
            "spark" => {
                v.supersample = 3;
                v.detail = 1.35;
                v.shoulder = 0.16;
                v.saturation = 1.13
            }
            _ => return Err("可选 game, pixel, smoke, spark, clean".into()),
        }
        Ok(v)
    }
    pub fn process(
        &self,
        i: usize,
        first: usize,
        last: usize,
        side: u32,
        mut render: impl FnMut(usize, u32) -> Result<Vec<u8>, String>,
    ) -> Result<Vec<u8>, String> {
        let scale = self.supersample.min(1024 / side).max(1);
        let high = side * scale;
        let sample = |k: usize,
                      render: &mut dyn FnMut(usize, u32) -> Result<Vec<u8>, String>|
         -> Result<Vec<u8>, String> {
            let pixels = render(k, high)?;
            if pixels.len() != 4 * (high * high) as usize {
                return Err("合成图尺寸有误".into());
            }
            if scale == 1 {
                return Ok(pixels);
            }
            Ok(reduce(&pixels, side as usize, scale as usize, self.detail))
        };
        let smooth = self.temporal > 0. && i > first && i < last;
        let prev = if smooth {
            sample(i - 1, &mut render)?
        } else {
            vec![]
        };
        let mut data = sample(i, &mut render)?;
        if smooth {
            let next = sample(i + 1, &mut render)?;
            stabilize(&prev, &mut data, &next, self.temporal)
        }
        let fade = |age: usize, len: usize| {
            if len == 0 {
                1.
            } else {
                let t = (age as f32 / len as f32).min(1.);
                t * t * (3. - 2. * t)
            }
        };
        let end = self.vanish.unwrap_or(last).min(last);
        let gate = if i > end {
            0.
        } else {
            fade(i.saturating_sub(first), self.fade_in)
                * fade(end.saturating_sub(i), self.fade_out)
                * self.opacity
        };
        let balance = if self.palette.is_empty() {
            Vec4::ONE
        } else {
            let x = (i.saturating_sub(first) as f32 / (last - first).max(1) as f32).clamp(0., 1.)
                * (self.palette.len() - 1) as f32;
            Vec4::from(self.palette[x.floor() as usize])
                .lerp(Vec4::from(self.palette[x.ceil() as usize]), x.fract())
        };
        let gain = Vec3::from(self.tint) * 2f32.powf(self.exposure) * balance.truncate();
        let gate = gate * balance.w;
        let weights = Vec3::new(0.2126, 0.7152, 0.0722);
        for b in data.chunks_exact_mut(4) {
            if b[3] == 0 {
                b.fill(0);
                continue;
            }
            let a = b[3] as f32 / 255.;
            let alpha = (a + self.toe * a * (1. - a)) * gate;
            let mut c = color(b) * gain;
            c = (c - 0.42) * self.contrast + 0.42 + self.lift;
            c = Vec3::splat(c.dot(weights)).lerp(c, self.saturation);
            let excess = (c - 0.62).max(Vec3::ZERO);
            let roll = excess / (Vec3::ONE + excess * (self.shoulder * 3.3));
            c += roll - excess;
            b[..3].copy_from_slice(
                &c.to_array()
                    .map(|v| (v * 255.).round().clamp(0., 255.) as u8),
            );
            b[3] = (alpha * 255.).round().clamp(0., 255.) as u8;
            if b[3] == 0 {
                b.fill(0)
            }
        }
        Ok(data)
    }
}
fn color(b: &[u8]) -> Vec3 {
    Vec3::new(b[0] as f32, b[1] as f32, b[2] as f32) / 255.
}
fn linear(b: &[u8]) -> Vec4 {
    let c = color(b);
    (c * c).extend(1.) * (b[3] as f32 / 255.)
}
fn encode(b: &mut [u8], v: Vec4) {
    if v.w < 0.5 / 255. {
        b.fill(0);
        return;
    }
    b[..3].copy_from_slice(
        &(v.truncate() / v.w)
            .to_array()
            .map(|x| (x.max(0.).sqrt() * 255.).round().min(255.) as u8),
    );
    b[3] = (v.w * 255.).round().clamp(0., 255.) as u8;
}
fn reduce(data: &[u8], n: usize, k: usize, amount: f32) -> Vec<u8> {
    let mut out = vec![0; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            let mut sum = Vec4::ZERO;
            let mut peak = 0f32;
            for b in 0..k {
                for a in 0..k {
                    let at = 4 * ((y * k + b) * n * k + x * k + a);
                    let v = linear(&data[at..]);
                    sum += v;
                    peak = peak.max(v.w)
                }
            }
            if sum.w <= 0. {
                continue;
            }
            let avg = sum / (k * k) as f32;
            let energy = (avg.truncate() / avg.w).max_element().sqrt();
            // Lift only thin disconnected droplets and bright fragments. Keep
            // faint, uniform smoke and the bulk silhouette at their true opacity.
            let mix = amount * 0.37 * (1. - avg.w).powi(2) * (0.18 + 0.82 * energy);
            let a = (avg.w + (peak - avg.w) * mix).min(avg.w * (1.0 + amount * 1.53));
            encode(&mut out[4 * (y * n + x)..], avg * (a / avg.w))
        }
    }
    out
}
fn stabilize(prev: &[u8], data: &mut [u8], next: &[u8], k: f32) {
    for ((before, b), after) in prev
        .chunks_exact(4)
        .zip(data.chunks_exact_mut(4))
        .zip(next.chunks_exact(4))
    {
        let a = linear(before);
        let c = linear(after);
        let q = linear(b);
        if a.w.min(c.w) < 0.005 || q.w < 0.001 || q.w.max(a.w.max(c.w)) > 0.88 {
            continue;
        }
        let agreement = (1. - (a - c).abs().max_element() * 5.).clamp(0., 1.);
        let change = (1. - (q.w - (a.w + c.w) * 0.5).abs() * 3.6).clamp(0., 1.);
        // No temporal smearing over a deliberate flash, a tail or a moving edge.
        let t = agreement * change * k * 0.58;
        if t > 0.001 {
            encode(b, q.lerp((a + c) * 0.5, t))
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn thin_spark_and_transparent_padding() {
        let mut f = Finish::preset("spark").unwrap();
        f.supersample = 2;
        let render = |_: usize, n: u32| {
            let mut v = [0, 255, 0, 0].repeat((n * n) as usize);
            v[..4].copy_from_slice(&[255, 0, 0, 255]);
            Ok(v)
        };
        let a = f.process(0, 0, 6, 8, render).unwrap();
        assert!(a[3] > 64 && a[3] < 220);
        assert_eq!(a[1], 0);
        assert!(a[4..].iter().all(|&x| x == 0));
        f.fade_out = 2;
        assert!(
            f.process(6, 0, 6, 8, render)
                .unwrap()
                .iter()
                .all(|&x| x == 0)
        );
    }
    #[test]
    fn transient_frames_have_no_ghosts() {
        let f = Finish {
            temporal: 1.,
            ..Default::default()
        };
        let flash = |i: usize, n: u32| Ok(vec![if i == 2 { 255 } else { 0 }; (4 * n * n) as usize]);
        assert_eq!(f.process(1, 0, 4, 8, flash).unwrap()[3], 0);
        assert_eq!(f.process(2, 0, 4, 8, flash).unwrap()[3], 255);
    }
}
