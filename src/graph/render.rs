// SPDX-License-Identifier: GPL-3.0-only

//! Inputs stay borrowed until a node needs to modify them. Shared outputs
//! use copy-on-write and are released immediately after their last consumer.

use super::{Graph, Node, Op};
use crate::{layers::Pose, post};
use glam::Vec2;
use std::{borrow::Cow, collections::BTreeMap, rc::Rc};

type Image<'a> = Rc<Cow<'a, [u8]>>;
fn own(pixels: Vec<u8>) -> Image<'static> {
    Rc::new(Cow::Owned(pixels))
}
fn edit<'a>(image: &'a mut Image<'_>) -> &'a mut [u8] {
    Rc::make_mut(image).to_mut()
}
fn alpha(v: f32) -> Pose {
    Pose {
        opacity: v,
        ..Default::default()
    }
}

fn value(seed: u32, v: Vec2) -> f32 {
    let f = v.floor();
    let t = v - f;
    let u = t * t * (3. - 2. * t);
    let i = f.as_ivec2();
    let sample = |x: u32, y: u32| {
        let mut h = seed
            ^ (i.x as u32).wrapping_add(x).wrapping_mul(0x8da6b343)
            ^ (i.y as u32).wrapping_add(y).wrapping_mul(0xd8163841);
        h = (h ^ (h >> 16)).wrapping_mul(0x7feb352d);
        h = (h ^ (h >> 15)).wrapping_mul(0x846ca68b);
        ((h ^ (h >> 16)) >> 8) as f32 * (1. / 16777216.)
    };
    let mix = |a: f32, b: f32, t: f32| a + t * (b - a);
    mix(
        mix(sample(0, 0), sample(1, 0), u.x),
        mix(sample(0, 1), sample(1, 1), u.x),
        u.y,
    )
}

fn image(side: u32, mut f: impl FnMut(Vec2) -> [u8; 4]) -> Image<'static> {
    let mut out = Vec::with_capacity(side as usize * side as usize * 4);
    let step = 1. / side as f32;
    for y in 0..side {
        for x in 0..side {
            let uv = (Vec2::new(x as f32, y as f32) + 0.5) * step;
            out.extend_from_slice(&f(uv));
        }
    }
    own(out)
}

fn opacity(mut src: Image<'_>, k: f32) -> Image<'_> {
    if k < 1. {
        post::tint(edit(&mut src), alpha(k));
    }
    src
}

struct Render<'a> {
    layers: &'a [(u32, Vec<u8>)],
    blank: Image<'a>,
    frame: usize,
    side: u32,
}
impl<'a> Render<'a> {
    fn node(&self, n: &Node, mut a: Image<'a>, mut b: Image<'a>) -> Image<'a> {
        if n.bypass {
            return a;
        }
        let k = (n.curve.sample(self.frame as f32) * 0.01).clamp(0., 1.);
        if k <= 0. {
            return match n.op {
                Op::Opacity { .. } => self.blank.clone(),
                _ => a,
            };
        }
        match n.op {
            Op::Layer { layer } => {
                let pixels = self
                    .layers
                    .iter()
                    .find(|l| l.0 == layer && l.1.len() == self.blank.len());
                pixels.map_or_else(
                    || self.blank.clone(),
                    |(_, v)| opacity(Rc::new(Cow::Borrowed(v)), k),
                )
            }
            Op::Empty => self.blank.clone(),
            Op::Solid { color, opacity } => {
                let byte = (opacity * k * 255.).round() as u8;
                if byte == 0 {
                    return self.blank.clone();
                }
                let [r, g, b] = color;
                own([r, g, b, byte].repeat(self.side as usize * self.side as usize))
            }
            Op::Gradient {
                from,
                to,
                center,
                radius,
                radial,
                angle,
            } => {
                let (s, c) = angle.to_radians().sin_cos();
                let dir = Vec2::new(c, s);
                image(self.side, |uv| {
                    let p = (uv - Vec2::from_array(center)) / radius;
                    let t = if radial {
                        p.length()
                    } else {
                        p.dot(dir) * 0.5 + 0.5
                    }
                    .clamp(0., 1.);
                    let a = (1. - t) * from[3] as f32;
                    let b = t * to[3] as f32;
                    let alpha = ((a + b) * k).round() as u8;
                    if alpha == 0 {
                        return [0; 4];
                    }
                    let mix = |i: usize| {
                        ((from[i] as f32 * a + to[i] as f32 * b) / (a + b)).round() as u8
                    };
                    [mix(0), mix(1), mix(2), alpha]
                })
            }
            Op::Noise {
                scale,
                velocity,
                seed,
                contrast,
                octaves,
            } => {
                let delta = Vec2::from_array(velocity) * self.frame as f32;
                image(self.side, |uv| {
                    let mut p = (uv - delta) * scale;
                    let (mut amp, mut total, mut sum) = (1., 0., 0.);
                    for octave in 0..octaves {
                        sum += amp * value(seed.wrapping_add(octave), p);
                        p = Vec2::new(p.x * 1.6 + p.y * 1.2, p.y * 1.6 - p.x * 1.2);
                        total += amp;
                        amp *= 0.5;
                    }
                    let g = (((sum / total - 0.5) * contrast + 0.5) * 255.).round() as u8;
                    let alpha = (k * 255.).round() as u8;
                    if alpha == 0 { [0; 4] } else { [g, g, g, alpha] }
                })
            }
            Op::Mask {
                luma,
                black,
                white,
                invert,
                amount,
            } => {
                let factor = k * amount;
                if factor <= 0. {
                    return a;
                }
                for (px, mask) in edit(&mut a).chunks_exact_mut(4).zip(b.chunks_exact(4)) {
                    if px[3] == 0 {
                        continue;
                    }
                    let mut matte = mask[3] as f32 / 255.;
                    if luma {
                        matte *= (0.2126 * mask[0] as f32
                            + 0.7152 * mask[1] as f32
                            + 0.0722 * mask[2] as f32)
                            / 255.;
                    }
                    matte = ((matte - black) / (white - black)).clamp(0., 1.);
                    if invert {
                        matte = 1. - matte;
                    }
                    px[3] = (px[3] as f32 * (1. + factor * (matte - 1.))).round() as u8;
                    if px[3] == 0 {
                        px.fill(0);
                    }
                }
                a
            }
            Op::Blend {
                mode,
                opacity: strength,
            } => {
                if strength <= 0. || Rc::ptr_eq(&b, &self.blank) {
                    return a;
                }
                b = opacity(b, k * strength);
                post::composite(edit(&mut a), &b, mode);
                a
            }
            Op::Mix { value } => {
                let mix = k * value;
                if mix >= 1. {
                    return b;
                }
                if mix > 0. {
                    post::mix(edit(&mut a), &b, mix);
                }
                a
            }
            Op::Opacity { value } => opacity(a, k * value),
            Op::Tint { .. } | Op::Grade { .. } => {
                let original = (k < 1.).then(|| a.clone());
                match n.op {
                    Op::Tint { color, gain } => post::tint(
                        edit(&mut a),
                        Pose {
                            tint: color,
                            gain,
                            ..Default::default()
                        },
                    ),
                    Op::Grade { post } => post.apply(self.side, self.frame as f32, edit(&mut a)),
                    _ => unreachable!(),
                }
                if let Some(original) = original {
                    post::mix(edit(&mut a), &original, 1. - k);
                }
                a
            }
            Op::Output => a,
        }
    }
}

impl Graph {
    pub fn render(&self, side: u32, time: usize, layers: &[(u32, Vec<u8>)]) -> Vec<u8> {
        if side == 0 {
            return vec![];
        }
        let bytes = side as usize * side as usize * 4;
        let empty = vec![0; bytes];
        if !self.enabled || !self.valid() {
            return empty;
        }
        let blank = Rc::new(Cow::Borrowed(empty.as_slice()));
        let render = Render {
            layers,
            blank: blank.clone(),
            frame: time,
            side,
        };
        let order = self.order();
        let mut uses = BTreeMap::<u32, usize>::new();
        for &id in &order {
            let n = self.node(id).unwrap();
            for link in [n.a, if n.bypass { None } else { n.b }]
                .into_iter()
                .flatten()
            {
                *uses.entry(link).or_default() += 1;
            }
        }
        let mut images = BTreeMap::<u32, Image<'_>>::new();
        for id in order {
            let n = self.node(id).unwrap();
            let mut take = |key: Option<u32>| {
                let Some(key) = key else {
                    return blank.clone();
                };
                let left = uses.get_mut(&key).unwrap();
                *left -= 1;
                if *left == 0 {
                    images.remove(&key).unwrap()
                } else {
                    images[&key].clone()
                }
            };
            let a = take(n.a);
            let b = take(if n.bypass { None } else { n.b });
            let out = render.node(n, a, b);
            if n.op == Op::Output {
                return Rc::unwrap_or_clone(out).into_owned();
            }
            images.insert(id, out);
        }
        empty
    }
}
