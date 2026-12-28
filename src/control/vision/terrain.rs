// SPDX-License-Identifier: GPL-3.0-only
//! Original terrain and scale props. Lighting is fixed in screen space when
//! the vehicle rotates. Ground distances use 60x30 screen pixels per cell.
use super::*;
use crate::reference::source_over;

type Rgb = [u8; 3];
type Pt = [f32; 2];

fn grain(x: i32, y: i32) -> f32 {
    let v = (x as u32)
        .wrapping_mul(917_521)
        .wrapping_add((y as u32).wrapping_mul(327_119));
    let v = (v ^ (v >> 12)).wrapping_mul(1_328_317);
    ((v ^ (v >> 9)) & 0xffff) as f32 / 65535. - 0.5
}
fn cloudy(x: f32, y: f32, period: f32) -> f32 {
    let x = x / period;
    let y = y / period;
    let (u, v) = (x.floor() as i32, y.floor() as i32);
    let ease = |f: f32| f * f * (3. - 2. * f);
    let (a, b) = (ease(x - u as f32), ease(y - v as f32));
    let row = |j| grain(u, j) * (1. - a) + grain(u + 1, j) * a;
    row(v) * (1. - b) + row(v + 1) * b
}
fn shade(c: Rgb, light: f32) -> Rgb {
    c.map(|v| (v as f32 * light).round().clamp(0., 255.) as u8)
}
fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|k| {
        (a[k] as f32 + (b[k] as f32 - a[k] as f32) * t.clamp(0., 1.)).round() as u8
    })
}
fn paint(rgb: Rgb, alpha: u8) -> [u8; 4] {
    [rgb[0], rgb[1], rgb[2], alpha]
}

fn dirt(p: Pt, kind: &str) -> Rgb {
    let x = p[0] + 173.;
    let y = p[1] * 2. + 89.;
    let grain = grain(p[0] as i32, p[1] as i32);
    let fine = cloudy(x, y, 4.);
    let pile = cloudy(x + 8., y, 13.);
    let slope = cloudy(x, y, 53.);
    let wind = cloudy(x - 40., y, 108.);
    let erosion = slope * 0.7 + pile * 0.35 + fine * 0.13 + wind * 0.7;
    let graininess = grain * 0.21 + fine * 0.28 + pile * 0.24;
    if kind == "city" {
        let u = (p[0] + p[1] * 2.) * 0.707_106_77;
        let v = (p[0] - p[1] * 2.) * 0.707_106_77;
        let d = (u - 46.).abs();
        if d < 85. {
            let lane = d < 1.5 && v.rem_euclid(42.) < 23. || (76.0..=78.0).contains(&d);
            let worn = grain + fine * 0.6 + slope * 0.5;
            let asphalt = if lane && worn > -0.54 {
                if d < 2. {
                    [180, 156, 89]
                } else {
                    [180, 175, 150]
                }
            } else if d > 81. {
                [48, 51, 54]
            } else {
                [73, 76, 79]
            };
            let track = ((d - 22.).abs().min((d - 56.).abs()) / 15.).min(1.);
            return shade(
                asphalt,
                0.93 + track * 0.09 + graininess * 0.55 + erosion * 0.12,
            );
        }
        let edge = (d - 85.).rem_euclid(21.);
        let seam = v.rem_euclid(21.);
        let mut c = if d < 91. {
            [171, 168, 149]
        } else {
            [136, 137, 129]
        };
        if edge < 1.1 || seam < 1.1 {
            c = [72, 75, 74];
        } else if edge < 2.2 || seam < 2.2 {
            c = shade(c, 1.17);
        }
        return shade(c, 1. + graininess * 0.42 + wind * 0.17 + erosion * 0.12);
    }
    if kind == "water" {
        let ripple = cloudy(x + y * 0.12, y * 3.8, 17.);
        let jag = cloudy(x - 15., y * 3., 6.);
        let tint = 0.36 + wind * 0.6 + slope * 0.56 + ripple * 0.35 + jag * 0.22;
        let foam = ((ripple + jag * 0.28 - 0.29) * 6.).max(0.);
        let sea = mix([20, 51, 78], [46, 131, 154], tint);
        return mix(shade(sea, 1. + grain * 0.08), [126, 186, 193], foam * 0.52);
    }
    if kind == "snow" {
        let r = (0.45 + erosion * 1.45 + fine * 0.13).clamp(0., 1.);
        let deep = mix([126, 146, 166], [183, 200, 212], r);
        let drift = mix(deep, [239, 246, 245], r);
        return shade(drift, 1. + graininess * 0.24 + grain.max(0.).powi(5) * 2.);
    }
    if kind == "sand" {
        let ridge = (x * 0.14 + y * 0.21 + wind * 8. + pile * 0.7).sin() * 0.034;
        let stone = if grain > 0.47 && fine > 0.2 { 0.74 } else { 1. };
        let silt = mix([158, 117, 74], [210, 173, 111], 0.52 + erosion * 1.23);
        return shade(silt, (1. + graininess * 0.45 + ridge) * stone);
    }
    let moss = 0.46 - erosion * 1.6;
    let weeds = mix([127, 107, 68], [91, 112, 56], moss * 1.8);
    let turf = mix(weeds, [60, 87, 53], (moss - 0.45) * 1.62);
    let blade = if grain > 0.27 && fine > 0.22 {
        0.19
    } else if grain < -0.44 && pile < -0.25 {
        -0.2
    } else {
        0.
    };
    let c = shade(turf, 0.99 + graininess * 0.97 + blade);
    if kind == "night" {
        [
            c[0] / 4,
            (u16::from(c[1]) * 2 / 5) as u8,
            (u16::from(c[2]) * 3 / 5) as u8 + 11,
        ]
    } else {
        c
    }
}

pub(in crate::control) fn ground(
    kind: &str,
    w: u32,
    h: u32,
    center: Pt,
    custom: Option<&RgbaImage>,
    grid: bool,
) -> Res<RgbaImage> {
    if !matches!(
        kind,
        "grass" | "water" | "city" | "night" | "snow" | "sand" | "custom"
    ) {
        return Err(
            "Unknown terrain. Choose grass, snow, sand, city, water, night or custom".into(),
        );
    }
    if kind == "custom" && custom.is_none_or(|img| img.dimensions() != (w, h)) {
        return Err("Custom terrain requires background_path".into());
    }
    Ok(RgbaImage::from_fn(w, h, |x, y| {
        let p = [x as f32 - center[0], y as f32 - center[1]];
        let mut c = if kind == "custom" {
            source_over([25, 28, 29, 255], custom.unwrap().get_pixel(x, y).0)
        } else {
            paint(dirt(p, kind), 255)
        };
        if grid {
            let (u, v) = (p[0] / 60. + p[1] / 30., p[0] / 60. - p[1] / 30.);
            let mid = (u.abs().max(v.abs()) - 0.5).abs();
            let d = (u.rem_euclid(1.) - 0.5)
                .abs()
                .min((v.rem_euclid(1.) - 0.5).abs());
            let edge = if mid < 0.021 {
                [113, 251, 210, 175]
            } else if kind == "snow" || kind == "sand" {
                [32, 40, 44, 62]
            } else {
                [210, 225, 221, 58]
            };
            let alpha = (1.1 - d * 33.).clamp(0., 1.);
            c = source_over(
                c,
                [edge[0], edge[1], edge[2], (edge[3] as f32 * alpha) as u8],
            );
        }
        Rgba(c)
    }))
}

fn dot(img: &mut RgbaImage, x: i32, y: i32, c: [u8; 4]) {
    if let Some(v) = img.get_pixel_mut_checked(x as u32, y as u32) {
        v.0 = source_over(v.0, c);
    }
}
fn line(img: &mut RgbaImage, a: Pt, b: Pt, c: [u8; 4]) {
    let (x, y) = (b[0] - a[0], b[1] - a[1]);
    let steps = (x.abs().max(y.abs()).ceil() as i32).max(1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        dot(
            img,
            (a[0] + x * t).round() as i32,
            (a[1] + y * t).round() as i32,
            c,
        );
    }
}
fn patch(img: &mut RgbaImage, p: [Pt; 4], color: [u8; 4]) {
    let min = |k: usize| p.iter().map(|v| v[k].floor() as i32).min().unwrap();
    let max = |k: usize| p.iter().map(|v| v[k].ceil() as i32).max().unwrap();
    for y in min(1)..=max(1) {
        for x in min(0)..=max(0) {
            let (mut neg, mut pos) = (false, false);
            for i in 0..4 {
                let a = p[i];
                let b = p[(i + 1) % 4];
                let value = (b[0] - a[0]) * (y as f32 + 0.5 - a[1])
                    - (b[1] - a[1]) * (x as f32 + 0.5 - a[0]);
                neg |= value < -0.001;
                pos |= value > 0.001;
            }
            if !(neg && pos) {
                dot(img, x, y, color);
            }
        }
    }
}

pub(super) fn marker(img: &mut RgbaImage, anchor: Pt) {
    for i in [0, 1] {
        for s in [-1., 1.] {
            let mut a = anchor;
            let mut b = anchor;
            a[i] += s * 2.;
            b[i] += s * 8.;
            line(img, a, b, [10, 15, 16, 200]);
            b[i] -= s;
            line(img, a, b, [250, 218, 112, 235]);
        }
    }
}

struct Projection {
    at: Pt,
    scale: f32,
    s: f32,
    c: f32,
}
impl Projection {
    fn point(&self, x: f32, y: f32, z: f32) -> Pt {
        [
            self.at[0] + self.scale * (x * self.c + y * self.s),
            self.at[1] + self.scale * ((x * self.s - y * self.c) * 0.5 - z * 0.866_025_4),
        ]
    }
    fn rect(&self, p: [f32; 3], size: Pt) -> [Pt; 4] {
        let [x, y, z] = p;
        let [w, h] = size;
        [[-1., -1.], [1., -1.], [1., 1.], [-1., 1.]]
            .map(|[a, b]| self.point(x + w * 0.5 * a, y + h * 0.5 * b, z))
    }
    fn part(&self, img: &mut RgbaImage, p: [f32; 3], size: [f32; 3], c: Rgb) {
        let [x, y, z] = p;
        let [w, h, d] = size;
        let low = self.rect(p, [w, h]);
        let top = self.rect([x, y, z + d], [w, h]);
        let faces = [
            [-self.s, self.c],
            [self.c, self.s],
            [self.s, -self.c],
            [-self.c, -self.s],
        ];
        for (i, [nx, ny]) in faces.into_iter().enumerate() {
            if ny <= 0.001 {
                continue;
            }
            let j = (i + 1) % 4;
            let tone = shade(c, 0.58 - 0.24 * nx);
            patch(img, [low[i], low[j], top[j], top[i]], paint(tone, 255));
            line(img, low[i], low[j], paint(shade(tone, 0.47), 200));
        }
        patch(img, top, paint(c, 255));
        for (i, [nx, ny]) in faces.into_iter().enumerate() {
            let edge = shade(c, (0.92 - 0.42 * nx - 0.36 * ny).clamp(0.4, 1.4));
            line(img, top[i], top[(i + 1) % 4], paint(edge, 188));
        }
    }
}

/// Small original isometric scale models. Returns screen position of the
/// barrel end, allowing an AI to test a muzzle anchor before game integration.
pub(super) fn unit(img: &mut RgbaImage, kind: &str, at: Pt, yaw: f32, scale: f32) -> Pt {
    let (s, c) = yaw.to_radians().sin_cos();
    let view = Projection { at, scale, s, c };
    let part = |img: &mut RgbaImage, p, size, color| view.part(img, p, size, color);
    let tank = kind == "tank";
    let footprint = if tank { [24., 41.] } else { [49., 50.] };
    for (shift, alpha) in [(5., 55), (2., 87)] {
        let shadow = view
            .rect([0.; 3], footprint)
            .map(|[x, y]| [x + shift * scale, y + shift * scale * 0.6]);
        patch(img, shadow, [12, 17, 17, alpha]);
    }
    if tank {
        let order = if s >= 0. { [-1., 1.] } else { [1., -1.] };
        for j in order {
            part(img, [j * 9., 0., 0.], [6., 35., 6.], [71, 72, 66]);
            for i in -4..=4 {
                let p = view.point(j * 11.8, i as f32 * 3.7, 3.);
                if j * s > 0. {
                    dot(
                        img,
                        p[0].round() as i32,
                        p[1].round() as i32,
                        [111, 108, 93, 233],
                    );
                }
            }
            part(img, [j * 9., -1., 5.], [5., 37., 2.], [114, 126, 88]);
        }
        part(img, [0., -1., 4.], [17., 32., 5.], [132, 138, 96]);
        part(img, [0., -12., 9.], [13., 7., 0.8], [61, 67, 56]);
        for i in [-14., -12., -10.] {
            line(
                img,
                view.point(-6., i, 10.),
                view.point(6., i, 10.),
                [125, 128, 103, 210],
            );
        }
        for i in [-1., 1.] {
            part(img, [i * 6.5, 14., 9.], [2., 2., 0.5], [227, 206, 127]);
            part(img, [i * 9., 8., 7.], [4., 6., 1.], [159, 56, 48]);
        }
        let barrel = |img: &mut RgbaImage| {
            part(img, [0., 20., 12.5], [2.5, 29., 2.4], [135, 142, 120]);
            part(img, [0., 31.7, 12.1], [3.4, 5.8, 3.3], [75, 79, 71]);
        };
        if c > 0. {
            barrel(img);
        }
        part(img, [0., -1., 9.], [14., 16., 5.], [123, 135, 93]);
        part(img, [0., -1., 14.], [12., 12., 1.7], [146, 153, 104]);
        part(img, [-2., -2., 15.7], [5., 5., 1.4], [99, 111, 79]);
        part(img, [4., -2., 15.7], [2., 7., 0.6], [178, 61, 50]);
        if c <= 0. {
            barrel(img);
        }
        view.point(0., 34.6, 13.75)
    } else {
        part(img, [0., 0., 0.], [46., 46., 4.], [113, 111, 100]);
        part(img, [0., 0., 4.], [39., 39., 7.], [137, 133, 115]);
        part(img, [0., 0., 11.], [37., 37., 4.], [56, 60, 62]);
        part(img, [0., 0., 15.], [40., 40., 4.], [162, 157, 136]);
        part(img, [0., -5., 19.], [22., 16., 2.], [102, 106, 96]);
        for j in -2..=2 {
            part(
                img,
                [j as f32 * 4., -5., 21.],
                [1.5, 14., 0.6],
                [70, 74, 72],
            );
        }
        for j in [-1., 1.] {
            part(img, [j * 15., 0., 19.], [3.2, 40., 1.], [154, 64, 49]);
        }
        view.point(0., 19., 13.)
    }
}
