// SPDX-License-Identifier: GPL-3.0-only

//! A ground-anchored half sphere of moving filaments. Coordinate the launch,
//! differential rotation and shedding by particle identity, not by visit order.
//! The image is reprojected from 3D for every camera and output resolution.
use crate::project::Project;
use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::f32::consts::TAU;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Orb {
    pub enabled: bool,
    pub radius: f32,
    pub height: f32,
    pub spin: f32,
    pub density: f32,
    pub streak: f32,
    pub core: f32,
    pub breakup: f32,
    pub power: f32,
    pub rim: [u8; 3],
    pub tint: [u8; 3],
    pub hot: [u8; 3],
}

impl Default for Orb {
    fn default() -> Self {
        Self {
            enabled: false,
            radius: 0.69,
            height: 1.03,
            spin: 1.,
            density: 1.,
            streak: 1.,
            core: 1.,
            breakup: 1.,
            power: 1.,
            rim: [37, 101, 220],
            tint: [133, 216, 255],
            hot: [253, 254, 255],
        }
    }
}
impl Orb {
    pub fn valid(self) -> bool {
        (0.0..=2.).contains(&self.radius)
            && (0.0..=2.).contains(&self.height)
            && (-5.0..=5.).contains(&self.spin)
            && (0.0..=4.).contains(&self.density)
            && (0.0..=4.).contains(&self.streak)
            && (0.0..=2.).contains(&self.core)
            && (0.0..=3.).contains(&self.breakup)
            && (0.0..=4.).contains(&self.power)
    }
    pub fn visible(self) -> bool {
        self.enabled && self.radius > 0. && self.power > 0. && self.density > 0.
    }
}

fn smooth(lo: f32, hi: f32, x: f32) -> f32 {
    let u = ((x - lo) / (hi - lo)).clamp(0., 1.);
    u * u * (3. - 2. * u)
}

// Separate streams per bundle keep untouched particles fixed when keying density.
struct Stream(u32);
impl Stream {
    fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(747796405).wrapping_add(2891336453);
        let word = ((self.0 >> ((self.0 >> 28) + 4)) ^ self.0).wrapping_mul(277803737);
        ((word >> 22) ^ word) as f32 * (1. / 4294967296.)
    }
    fn bell(&mut self) -> f32 {
        self.next() + self.next() + self.next() - 1.5
    }
}

struct Stroke {
    center: Vec2,
    half: Vec2,
    radius: f32,
    color: Vec3,
    opacity: f32,
}

// Taper both ends of each streak. Restrict scanlines to the support of a
// swept circle and integrate edge coverage for subpixel features.
fn paint(dst: &mut [u8], n: i32, stroke: Stroke) {
    let Stroke {
        center,
        half,
        radius,
        color,
        opacity,
    } = stroke;
    let feather = (radius * 0.6).clamp(0.54, 1.10);
    let r = radius + feather;
    let min = (center - half.abs() - r).floor().max(Vec2::ZERO).as_ivec2();
    let max = (center + half.abs() + r)
        .ceil()
        .min(Vec2::splat(n as f32))
        .as_ivec2();
    let inv = 1. / half.length_squared().max(1e-5);
    let opacity = opacity * (radius * 1.9).min(1.);
    if min.x >= max.x || opacity < 0.002 {
        return;
    }
    let margin = if half.y.abs() > 0.001 {
        r / half.y.abs()
    } else {
        0.
    };
    for y in min.y..max.y {
        let dy = y as f32 + 0.5 - center.y;
        let (left, right) = if margin > 0. {
            let along = dy / half.y;
            let x0 = half.x * (along - margin).clamp(-1., 1.);
            let x1 = half.x * (along + margin).clamp(-1., 1.);
            (
                min.x.max((center.x + x0.min(x1) - r).floor() as i32),
                max.x.min((center.x + x0.max(x1) + r).ceil() as i32),
            )
        } else {
            (min.x, max.x)
        };
        for x in left..right {
            let v = Vec2::new(x as f32 + 0.5 - center.x, dy);
            let u = (v.dot(half) * inv).clamp(-1., 1.);
            let dd = (v - half * u).length_squared();
            if dd >= r * r {
                continue;
            }
            let a = opacity
                * ((radius * (1. - 0.63 * u * u) + feather - dd.sqrt()) / (2. * feather))
                    .clamp(0., 1.);
            if a < 0.002 {
                continue;
            }
            let i = ((y * n + x) * 4) as usize;
            let px = &mut dst[i..i + 4];
            let b = (1. - a) * px[3] as f32 / 255.;
            let k = a / (a + b);
            for j in 0..3 {
                let old = px[j] as f32;
                px[j] = (old + (color[j] - old) * k + 0.5) as u8;
            }
            px[3] = ((a + b) * 255. + 0.5) as u8;
        }
    }
}

pub fn draw_layer(
    sample: &Project,
    project: &Project,
    frame: usize,
    side: u32,
    dst: &mut [u8],
    field: &crate::field::Field,
) {
    let o = sample.orb;
    if !o.visible() {
        return;
    }
    let dt = 84. / (project.frames - 1) as f32;
    let t = frame as f32 * dt;
    if t <= 2. || t >= 81. {
        return;
    }
    let (right, up, eye) = sample.basis();
    let down = -up;
    let stretch = Vec3::new(1., o.height, 1.);
    let project_dir = |v: Vec3| Vec2::new(right.dot(v * stretch), down.dot(v * stretch));
    let offset = sample.offset + 0.385 * up.y * sample.zoom;
    let mid = Vec2::new(1. + sample.pan - 0.385 * right.y * sample.zoom, 1. + offset)
        * (0.5 * side as f32);
    // Integrate speed rather than multiplying elapsed time by the current key.
    let angle = if project.curves[64].frames().next().is_none() {
        o.spin * t
    } else {
        project.orb.spin
            * dt
            * (0..frame)
                .map(|i| project.curves[64].sample(i as f32 + 0.5) * 0.01)
                .sum::<f32>()
    };
    let opening = 1. - (-((t - 2.12).max(0.) / 7.62).powf(1.84)).exp();
    let radius = side as f32
        * 0.5
        * sample.zoom
        * o.radius
        * opening
        * (0.934
            + 0.064 * smooth(15., 65., t)
            + 0.026 * (1. - smooth(10., 17., t))
            + 0.025 * smooth(60., 77., t));
    if radius < 0.1 {
        return;
    }
    let scale = (radius / 340.).min(3.);
    let color = |c: [u8; 3]| Vec3::from_array(c.map(f32::from));
    let (rim, tint, hot) = (color(o.rim), color(o.tint), color(o.hot));
    let shine = (o.power.max(1.)).sqrt();
    let width_scale = scale.powf(0.77);
    let mut bins: [Vec<Stroke>; 128] = std::array::from_fn(|_| Vec::new());
    let mature = smooth(9., 23., t);
    let collapse = smooth(29., 71., t);
    let release = smooth(52., 78., t);
    let beam = o.core * (0.767 - 0.41 * collapse - 0.22 * smooth(64., 72., t));
    let bundling = (o.breakup - 1.).clamp(-1., 2.);
    // Three interleaved populations: hot interior, circulating cyan sheet
    // and loose peripheral knots. Only the first population contracts.
    for (layer, bundles, count) in [(0u32, 490u32, 115), (1, 320, 135), (2, 123, 142)] {
        let inner = layer == 0;
        let edge = layer == 2;
        let size = match layer {
            0 => o.core * (0.748 - 0.386 * collapse - 0.19 * smooth(64., 73., t)),
            1 => 0.858 - 0.055 * release,
            _ => 0.979 + 0.013 * release,
        };
        if size <= 0.001 {
            continue;
        }
        for j in 0..bundles {
            let mut rng = Stream(
                (project.seed + 3571 * layer + 11).wrapping_mul(1013904223)
                    ^ j.wrapping_mul(2654435761),
            );
            let u = (j as f32 + rng.next()) / bundles as f32;
            let drift = rng.bell() * 0.016;
            let speed = if inner {
                0.066
            } else if edge {
                0.039
            } else {
                0.049
            };
            let phase = TAU * rng.next();
            let a = j as f32 * 2.3999631 + 0.43 * rng.bell() - angle * (speed + drift - 0.009 * u)
                + 0.19 * (phase + angle * 0.085).sin();
            let h = (u + 0.135 * (phase + angle * 0.074).sin() * (1. - u))
                .abs()
                .min(1.);
            let (sn, cs) = a.sin_cos();
            let lat = (1. - h * h).sqrt();
            let axis = Vec3::new(sn * lat, h, cs * lat);
            let tangent = Vec3::new(-cs, 0., sn);
            let meridian = tangent.cross(axis);
            let twist = 0.64 * (3. * a - angle * 0.029 + h * 4.).cos() + 0.19 * rng.bell();
            let stream = (tangent + meridian * twist).normalize();
            let across = stream.cross(axis);
            let fade = if inner {
                1. - smooth(63.8, 70.6, t + rng.bell() * 2.1)
            } else {
                let end = if edge {
                    69.2 + u * 5.1
                } else {
                    67.45 + u * 2.2
                };
                1. - smooth(end - 6., end + 4.3, t + 4.9 * rng.bell())
            };
            if fade <= 0. {
                continue;
            }
            let tone = rng.next();
            let energy = (phase + angle * 0.094).sin();
            let outer = if edge { 0.9 } else { 1. };
            let mask = if inner {
                1.
            } else {
                (0.78 + 0.48 * energy + 0.68 * rng.bell() - 0.1 * bundling).clamp(0., 1.)
            };
            let decay = if inner {
                1.
            } else {
                1. - 0.42 * smooth(29., 62., t)
            };
            let pop = (fade * mask * o.density * decay).min(3.);
            let distance = size * (1. + (if edge { 0.042 } else { 0.068 }) * rng.bell());
            let area = (1. - 0.39 * bundling) * (0.46 + 0.35 * mature) * (0.8 + 0.43 * rng.next());
            let longitudinal = if edge {
                0.131
            } else if inner {
                0.266
            } else {
                0.23
            };
            let cross = if edge {
                0.075
            } else if inner {
                0.228
            } else {
                0.168
            };
            let fullness = if edge {
                0.045
            } else if inner {
                0.229
            } else {
                0.13
            };
            let length = 0.73 + 0.60 * rng.next();
            let color_mix = if inner {
                if tone < 0.102 {
                    0.02
                } else {
                    1.08 - 0.20 * (1. - mature) - 0.41 * rng.next().powi(4)
                }
            } else if edge {
                -1.02 + 1.09 * tone + 0.5 * (1. - mature)
            } else {
                -0.15 + 0.49 * tone
            };
            let alpha = if inner {
                0.99
            } else if edge {
                0.94
            } else {
                0.76
            };
            let n = (count as f32 * pop).ceil() as usize;
            for k in 0..n {
                let weight = (count as f32 * pop - k as f32).min(1.);
                let q = rng.bell();
                let r = rng.bell();
                let local = axis + (stream * (q * longitudinal) + across * (r * cross)) * area;
                let radial = local.normalize();
                let shell = distance
                    * (1. + fullness * rng.bell())
                    * if inner && k % 4 == 0 {
                        0.64
                    } else if !edge && k % 9 == 0 {
                        0.71
                    } else {
                        1.
                    };
                let pos = Vec3::new(radial.x, radial.y.abs() * 1.012, radial.z) * shell;
                let pos = if inner {
                    pos + Vec3::Y * (0.026 * mature * (1. - collapse))
                } else {
                    pos
                };
                let depth = eye.dot(pos * stretch);
                let band = (64. + depth * 55.).clamp(0., 127.) as usize;
                let rotation = Vec3::new(-pos.z, 0., pos.x);
                let curl = Vec3::new(
                    (3. * pos.y + angle * 0.043).cos(),
                    (3. * pos.x + angle * 0.042).sin(),
                    0.3,
                );
                let bulk = if inner {
                    radial * 0.96 + rotation * 0.43 + curl * 0.32 + stream * 0.13 * energy
                } else {
                    rotation * 0.61 + stream * 0.45 + curl * 0.42 + radial * (0.29 + energy * 0.36)
                };
                let shear = bulk * mature
                    + (radial * 0.63 + stream * 0.51) * (1. - mature)
                    + meridian * 0.19 * rng.bell()
                    + radial * 0.11 * rng.bell();
                let v = project_dir(shear);
                let half = v * (scale * o.streak.min(6.) * length * (4. + 5. * rng.next()));
                let width = (0.62 + 1.34 * rng.next()) * width_scale * outer;
                let light =
                    color_mix + 0.084 * rng.bell() - if inner { 0. } else { 0.03 * release };
                let rgb = if light < 0. {
                    tint.lerp(rim, (-light).min(1.))
                } else {
                    tint.lerp(hot, light.min(1.))
                };

                let depth_through =
                    project_dir(pos - Vec3::Y * (beam * (0.31 - 0.14 * collapse))).length();
                let heated = if inner || beam < 0.001 {
                    0.
                } else {
                    (1. - smooth(beam * 0.72, beam * 1.07, depth_through))
                        * (0.32 + 0.68 * mature)
                        * (1. - smooth(62., 71., t))
                        * (0.97 + 0.04 * energy)
                };
                let projected = project_dir(pos).length();
                let scattered = if edge {
                    rgb.lerp(tint, 0.91 * (1. - smooth(0.55, 1., projected)))
                } else {
                    rgb
                };
                // Widen the cool fringe at grazing angles without tinting the core.
                let cool =
                    smooth(0.89, 1.06, projected) * (1. - smooth(0., 0.65, depth.abs())) * 0.54;
                let rgb = scattered
                    .lerp(rim, cool)
                    .lerp(hot, if tone < 0.215 { 0.04 } else { heated });
                let opacity = (alpha
                    * weight
                    * fade
                    * (0.8 + 0.4 * rng.next())
                    * o.power.min(1.)
                    * (1. - smooth(75., 81., t)))
                .min(1.);
                bins[band].push(Stroke {
                    center: mid + project_dir(pos) * radius,
                    half,
                    radius: width,
                    color: rgb * shine,
                    opacity,
                });
            }
        }
    }
    // Threads follow long arcs of the shell, visible through breaks
    // between the short, faster moving particle bundles.
    for strand in 0..32u32 {
        let mut rng = Stream(project.seed.wrapping_mul(747796405) ^ strand.wrapping_mul(73856093));
        let base = TAU * rng.next() - angle * (0.036 + 0.023 * rng.next());
        let latitude = 0.16 + 0.80 * rng.next();
        let pitch = rng.bell() * 1.15;
        let r = 0.85 + 0.1 * rng.next();
        let phase = TAU * rng.next() + angle * 0.19;
        let reach = (0.39 + 0.9 * rng.next()) * o.streak.min(2.);
        let strength = smooth(8., 20., t) * (1. - smooth(67. + rng.next() * 5., 75., t));
        let color = tint.lerp(rim, 0.16 * rng.next()) * shine;
        if strength == 0. || reach == 0. {
            continue;
        }
        for step in 0..136 {
            let f = step as f32 / 136.;
            let v = (f - 0.5) * reach;
            let a = base + v + 0.033 * (13. * v + phase).sin();
            let l = latitude + v * pitch + 0.054 * (v * 8. + phase).sin();
            let (sn, cs) = a.sin_cos();
            let (h, x) = l.sin_cos();
            if h < 0. {
                continue;
            }
            let dir = Vec3::new(sn * x, h, cs * x);
            let spread = 0.002 + 0.004 * (0.5 + 0.5 * (v * 12. + phase).cos());
            let center = dir * (r + 0.017 * (v * 12. + phase).sin() + spread * rng.bell());
            let depth = eye.dot(center * stretch);
            let band = (64. + depth * 55.).clamp(0., 127.) as usize;
            let velocity = Vec3::new(cs * x, 0., -sn * x) + Vec3::new(-sn * h, x, -cs * h) * pitch;
            bins[band].push(Stroke {
                center: mid + project_dir(center) * radius,
                half: project_dir(velocity) * (2. + rng.next() * 2.) * scale * o.streak.min(4.),
                radius: scale * (0.47 + 0.64 * rng.next()),
                opacity: (strength
                    * o.power.min(1.)
                    * o.density.min(1.)
                    * (1. - (2. * f - 1.).powi(4)))
                .min(1.),
                color,
            });
        }
    }
    for (band, strokes) in bins.into_iter().enumerate() {
        let plane = (band as f32 + 0.5 - 64.) / 55.;
        let depth = sample.view.origin
            + sample.view.scale
                * (plane * radius * 2. / (side as f32 * sample.zoom) - 0.385 * eye.y);
        for mut stroke in strokes {
            if field.has_profiles() {
                stroke.opacity *=
                    field.transmission(stroke.center.x as usize, stroke.center.y as usize, depth);
            }
            paint(dst, side as i32, stroke);
        }
    }
}
