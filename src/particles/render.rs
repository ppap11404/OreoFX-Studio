// SPDX-License-Identifier: GPL-3.0-only

use super::{
    Emitter, Playback, Texture,
    automation::{Settings, Timeline},
    motion,
};
use crate::{field::Field, project::Project};
use glam::{Mat4, Vec2, Vec3, Vec3Swizzles, Vec4};

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0., 1.);
    t * t * (3. - 2. * t)
}

#[derive(Clone, Copy)]
struct Sprite {
    frame: usize,
    rotation: f32,
}

struct Mark {
    a: Vec3,
    b: Vec3,
    radius: f32,
    opacity: f32,
    color: Vec3,
    sprite: Option<Sprite>,
}

struct Canvas<'a> {
    pixels: Vec<Vec4>,
    side: i32,
    field: &'a Field,
    occlusion: f32,
    glow: f32,
    softness: f32,
}

impl Canvas<'_> {
    // All filtering and blending stay premultiplied until final RGBA export.
    fn plot(&mut self, x: i32, y: i32, z: f32, mut src: Vec4, emission: f32) {
        if src.w <= 0.00004 {
            return;
        }
        if self.occlusion > 0. {
            let t = self.field.transmission(x as usize, y as usize, z);
            src *= if self.occlusion == 1. {
                t
            } else {
                t.powf(self.occlusion)
            };
        }
        let i = (y * self.side + x) as usize;
        let through = 1. - src.w;
        let light = through + src.w * emission;
        self.pixels[i] = src + self.pixels[i] * Vec4::new(light, light, light, through);
    }

    fn sprite(&mut self, m: &Mark, head: Sprite, texture: &Texture, tint: bool) {
        let p = m.b.xy();
        let scale = (texture.width.max(texture.height) as f32).recip();
        let raw = Vec2::new(texture.width as f32, texture.height as f32) * (m.radius * scale);
        let r = raw.max(Vec2::splat(0.5));
        let area = (raw.x * 2.).min(1.) * (raw.y * 2.).min(1.);
        let (sin, cos) = head.rotation.sin_cos();
        let ax = Vec2::new(cos, sin);
        let ay = ax.perp();
        let extent = r.x * ax.abs() + r.y * ay.abs() + 0.5;
        let min = (p - extent).floor().max(Vec2::ZERO).as_ivec2();
        let max = (p + extent)
            .ceil()
            .min(Vec2::splat(self.side as f32))
            .as_ivec2();
        let texture = texture.view(head.frame, 2. * m.radius);
        let color = if tint { m.color } else { Vec3::ONE }.extend(1.) * (area * m.opacity);
        for y in min.y..max.y {
            for x in min.x..max.x {
                let d = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - p;
                let uv = Vec2::new(d.dot(ax), d.dot(ay)) / (2. * r) + 0.5;
                if uv.min_element() < 0. || uv.max_element() > 1. {
                    continue;
                }
                let src = texture.sample(uv.x, uv.y) * color;
                self.plot(x, y, m.b.z, src, 0.);
            }
        }
    }

    /// Restrict each scanline to the capsule. Work scales with actual trail
    /// area rather than the bounding box of a long diagonal segment.
    fn stroke(&mut self, m: &Mark) {
        let a = m.a.xy();
        let b = m.b.xy();
        let d = b - a;
        let inv_len2 = d.length_squared().max(1.0e-8).recip();
        let glow = self.glow;
        let emissive = (0.33 * glow).min(0.64);
        let area = (m.radius * 1.9).min(1.);
        // Keep a single antialiased pixel at softness zero. A fully soft
        // particle falls off smoothly from its center through the rim.
        let feather = self.softness * m.radius;
        let rim = m.radius + 0.55 + 0.45 * feather;
        let falloff = (1. + 1.45 * feather).recip();
        let outer = (m.radius * (1. + 2.45 * glow.min(1.).sqrt()) + 0.58).max(rim);
        let outer2 = outer * outer;
        let min = (a.min(b) - outer).floor().max(Vec2::ZERO).as_ivec2();
        let max = (a.max(b) + outer)
            .ceil()
            .min(Vec2::splat(self.side as f32))
            .as_ivec2();
        if max.x <= min.x {
            return;
        }
        let margin = if d.y.abs() > 0.001 {
            outer / d.y.abs()
        } else {
            0.
        };
        for y in min.y..max.y {
            let sy = y as f32 + 0.5 - a.y;
            let (left, right) = if margin > 0. {
                let t = sy / d.y;
                let x0 = a.x + d.x * (t - margin).clamp(0., 1.);
                let x1 = a.x + d.x * (t + margin).clamp(0., 1.);
                (
                    min.x.max((x0.min(x1) - outer).floor() as i32),
                    max.x.min((x0.max(x1) + outer).ceil() as i32),
                )
            } else {
                (min.x, max.x)
            };
            for x in left..right {
                let p = Vec2::new(x as f32 + 0.5 - a.x, sy);
                let u = (p.dot(d) * inv_len2).clamp(0., 1.);
                let dist2 = (p - u * d).length_squared();
                if dist2 > outer2 {
                    continue;
                }
                let core = smooth((rim - dist2.sqrt()) * falloff);
                let halo = (0.23 * glow * (1. - dist2 / outer2).powi(3)).min(1.) * (1. - core);
                let alpha = area * m.opacity;
                let color = m.color * (core + halo * (0.5 + m.color * 0.5));
                let premult = color.extend(core + halo) * alpha;
                self.plot(x, y, m.a.z + (m.b.z - m.a.z) * u, premult, emissive);
            }
        }
    }

    fn finish(self, dst: &mut [u8]) {
        for (src, back) in self.pixels.into_iter().zip(dst.chunks_exact_mut(4)) {
            if src.w < 0.5 / 255. {
                continue;
            }
            let leftover = back[3] as f32 / 255. * (1. - src.w);
            let alpha = src.w + leftover;
            for k in 0..3 {
                let v = (src[k] + (back[k] as f32 / 255.).powi(2) * leftover) / alpha;
                back[k] = (v.sqrt() * 255. + 0.5) as u8;
            }
            back[3] = (alpha * 255. + 0.5) as u8;
        }
    }
}

// Extreme combinations of 60,000 wide, glowing sprites and 32-frame
// ribbons cannot be allowed to block interactive editing. Use a stable,
// resolution-independent prefix of births in such cases.
fn draw_count(emitter: &Emitter, e: &Settings, count: u32, frames: usize, scale: f32) -> u32 {
    let max = emitter.keys.iter().fold(0_f32, |r, k| r.max(k.size));
    let radius = e.size * scale * max;
    let glow = if e.glow > 0. { 2. } else { 1. };
    let head = (2. + 2. * radius * glow).powi(2);
    let movement = 256. * scale * (e.speed.abs() + e.lift.abs() + e.vortex.abs() * e.range * 0.5);
    let tail = if e.width > 0. {
        let d = 1. + 2. * e.width * radius * glow;
        e.trail.ceil() * d * (d + movement)
    } else {
        0.
    };
    let live = (28_000_000. / (head + tail)).clamp(1., 240_000. / (1. + e.trail.ceil()));
    let window = if emitter.periodic || emitter.duration == 0 {
        frames as f32
    } else {
        emitter.duration.min(frames as u32) as f32
    };
    let cap = live * (window / e.life.max(1.)).max(1.);
    count.min(cap.ceil() as u32)
}

fn texture_frame(e: &Emitter, age: f32, life: f32, n: usize) -> usize {
    match e.playback {
        Playback::Life => ((n as f32 * age / life) as usize).min(n - 1),
        Playback::Loop => ((age * e.rate) as usize) % n,
        Playback::Once => ((age * e.rate) as usize).min(n - 1),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    e: &Emitter,
    camera: &Project,
    frame: usize,
    start: usize,
    side: u32,
    model: Mat4,
    field: &Field,
    dst: &mut [u8],
) {
    if side == 0 || e.count == 0 || e.size <= 0. || frame >= camera.frames || !model.is_finite() {
        return;
    }
    let scale = model.determinant().abs().cbrt() * camera.zoom;
    if !scale.is_finite() || scale < 1.0e-6 || e.keys.len() < 2 {
        return;
    }
    let fade = if e.periodic || e.fade == 0 || camera.frames == 1 {
        1.
    } else {
        smooth((camera.frames - 1 - frame) as f32 / e.fade.min((camera.frames / 2) as u32) as f32)
    };
    if fade == 0. {
        return;
    }
    let timeline = Timeline::new(e, frame, camera.frames);
    let active = timeline.at(frame);
    if active.opacity <= 0. || active.size <= 0. || timeline.births() == 0 {
        return;
    }
    let (right, up, eye) = camera.basis();
    let down = -up;
    let to_screen = |point: &Vec3| {
        let uv = Vec2::new(right.dot(*point), down.dot(*point)) * camera.zoom
            + Vec2::new(1. + camera.pan, 1. + camera.offset);
        (uv * (side as f32 * 0.5)).extend(eye.dot(*point))
    };
    let size = active.size * scale * side as f32 / 512.;
    let mut bins: [Vec<Mark>; 192] = std::array::from_fn(|_| Vec::new());
    let mut push = |m: Mark| {
        if m.opacity < 0.0001 || m.radius < 0.005 {
            return;
        }
        let index = (96. + (m.a.z + m.b.z) * 36.).clamp(0., 191.) as usize;
        bins[index].push(m);
    };
    motion::visit(
        e,
        camera,
        frame,
        start,
        model,
        field,
        &timeline,
        draw_count(e, active, timeline.births(), camera.frames, scale),
        |p| {
            let life = e.sample(p.age / p.life);
            let radius = life.size * size * p.scale;
            let opacity = (life.opacity * p.power * fade * active.opacity).min(1.);
            if opacity <= 0. || radius <= 0. {
                return;
            }
            let color = Vec3::from_array(life.color.map(|c| (c as f32 / 255.).powi(2)));
            let mut a = to_screen(&p.path[0]);
            if active.trail > 0. && active.width > 0. {
                let last = p.path.len() - 1;
                let tail = active.trail.min(p.age).max(0.0001);
                for (i, world) in p.path.iter().enumerate().skip(1) {
                    let b = to_screen(world);
                    let len = (a.xy() - b.xy()).length();
                    let progress = 1. - (last - i) as f32 / tail;
                    let w = progress - 0.5 * (1. / tail).min(progress);
                    push(Mark {
                        a,
                        b,
                        color,
                        radius: radius * active.width * (0.24 + 0.76 * w),
                        opacity: opacity * 0.82 * w * (len * 0.76).min(1.),
                        sprite: None,
                    });
                    a = b;
                }
            } else {
                a = to_screen(p.path.last().unwrap());
            }
            let sprite = e.texture.as_ref().map(|t| Sprite {
                frame: texture_frame(e, p.age, p.life, t.len()),
                rotation: p.rotation,
            });
            push(Mark {
                a,
                b: a,
                color,
                radius,
                opacity,
                sprite,
            });
        },
    );
    if bins.iter().all(Vec::is_empty) {
        return;
    }
    let mut canvas = Canvas {
        pixels: vec![Vec4::ZERO; (side as usize).pow(2)],
        side: side as i32,
        field,
        occlusion: active.occlusion,
        glow: active.glow,
        softness: active.softness,
    };
    for mark in bins.into_iter().flatten() {
        if let (Some(head), Some(texture)) = (mark.sprite, &e.texture) {
            canvas.sprite(&mark, head, texture, e.tint);
        } else {
            canvas.stroke(&mark);
        }
    }
    canvas.finish(dst);
}
