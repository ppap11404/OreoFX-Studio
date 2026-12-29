// SPDX-License-Identifier: GPL-3.0-only
//! Orthographic, on-CPU material inspection. Linear interpolation is exact
//! under the same isometric projection used for motion and FX placement.
use super::*;
use crate::bench::motion::io::{Material, SkinMesh};
use crate::bench::phase::Gate;
use crate::bench::raster::{Surface, pack, read};
use glam::{Mat3, Vec2, Vec4};
#[derive(Clone, Copy)]
struct Point {
    p: Vec3,
    n: Vec3,
    uv: Vec2,
    col: Vec4,
    world: Vec3,
}
fn texel(im: &RgbaImage, uv: Vec2) -> Vec4 {
    let (w, h) = im.dimensions();
    let x = uv.x.rem_euclid(1.) * w as f32 - 0.5;
    let y = uv.y.rem_euclid(1.) * h as f32 - 0.5;
    let a = x.floor() as i32;
    let b = y.floor() as i32;
    let u = x - a as f32;
    let v = y - b as f32;
    let sample = |x: i32, y: i32| {
        let i = x.rem_euclid(w as i32) as u32;
        let j = y.rem_euclid(h as i32) as u32;
        Vec4::from(im.get_pixel(i, j).0.map(|b| b as f32)) * (1. / 255.)
    };
    sample(a, b)
        .lerp(sample(a + 1, b), u)
        .lerp(sample(a, b + 1).lerp(sample(a + 1, b + 1), u), v)
}
fn byte(c: [u8; 3]) -> Vec3 {
    Vec3::from(c.map(|v| v as f32 / 255.))
}
struct Paint<'a> {
    surface: &'a SkinMesh,
    mask: Option<&'a RgbaImage>,
    m: &'a Material,
    tint: Option<[Vec3; 16]>,
    mode: Mode,
    view: Vec3,
    light: &'a Light,
}
impl Paint<'_> {
    fn shade(
        &self,
        uv: Vec2,
        mut n: Vec3,
        tangent: Vec3,
        handed: f32,
        color: Vec4,
    ) -> Option<(Vec3, f32, Vec3)> {
        let mat = self.m;
        let base = if let Some(t) = &self.surface.tex {
            color * texel(t, uv)
        } else {
            color
        };
        if mat.alpha >= 0. && base.w < mat.alpha {
            return None;
        }
        let alpha = if mat.alpha == -1. {
            base.w.clamp(0., 1.)
        } else {
            1.
        };
        if alpha < 0.003 {
            return None;
        }
        let mut c = base.truncate();
        let mask = self.mask.map_or(Vec4::ZERO, |m| texel(m, uv));
        let mut dark = mat.unlit || mask.y >= 0.5;
        let remap = mask.x >= 0.5 && self.tint.is_some();
        if let Some(ramp) = &self.tint
            && remap
        {
            let b = (c.max_element().clamp(0., 1.) * 255.).round() as usize;
            c = ramp[(255 - b) / 17]
        }
        let mut emission = mat.emission;
        if let Some(tex) = &mat.glow {
            let t = texel(tex, uv).truncate();
            emission *= t * t
        }
        if dark && remap {
            emission = Vec3::ZERO
        }
        if let Some(tex) = &mat.normal
            && tangent.length_squared() > 1e-10
        {
            let t = (tangent - n * tangent.dot(n)).normalize_or_zero();
            let b = n.cross(t) * handed;
            let q = texel(tex, uv).truncate() * 2. - Vec3::ONE;
            n = (n * q.z + (t * q.x + b * q.y) * mat.normal_gain).normalize_or_zero()
        }
        let orm = mat.orm.as_ref().map_or(Vec4::ONE, |t| texel(t, uv));
        let metal = (orm.z * mat.metallic).clamp(0., 1.);
        let rough = (orm.y * mat.roughness).clamp(0.08, 1.);
        let ao = mat.ao.as_ref().map_or(1., |t| texel(t, uv).x);
        let lamp = emission.max_element() >= 0.5;
        let rgb = match self.mode {
            Mode::Wire => Vec3::new(0.40, 0.93, 0.87),
            Mode::Normals => n * 0.5 + Vec3::splat(0.5),
            Mode::Mask => Vec3::new(
                if mask.x >= 0.5 { 1. } else { 0.045 },
                if mask.y >= 0.5 { 1. } else { 0.055 },
                0.06,
            ),
            Mode::Roughness => Vec3::new(ao, rough, metal),
            Mode::Material => {
                let id = mat.index.unwrap_or(0) as f32;
                Vec3::new(
                    (id * 2.4).cos(),
                    (id * 2.4 + 2.1).cos(),
                    (id * 2.4 + 4.2).cos(),
                ) * 0.32
                    + Vec3::splat(0.58)
            }
            Mode::Emission => {
                if dark {
                    c
                } else {
                    emission.powf(0.5)
                }
            }
            Mode::Albedo => base.truncate(),
            Mode::Lit => {
                if lamp {
                    dark = true
                }
                let lit = if dark {
                    if lamp { Vec3::ZERO } else { c }
                } else {
                    let l = self.light.sun();
                    let half = (l + self.view).normalize_or_zero();
                    let nh = n.dot(half).max(0.);
                    let nl = n.dot(l).max(0.);
                    let nv = n.dot(self.view).abs().clamp(0., 1.);
                    let glint =
                        nh.powf(4. + (1. - rough).powi(3) * 160.) * (1. - rough * 0.8) * nl.sqrt();
                    let fresnel = (1. - nv).powi(4);
                    let spec = Vec3::splat(0.15).lerp(c, metal);
                    let reflected = spec
                        * (glint * 0.7 + fresnel * 0.24)
                        * Vec3::from(self.light.key)
                        * self.light.exposure;
                    (c * self.light.shade(n) * (1. - metal * 0.15) + reflected) * ao
                };
                lit + emission.max(Vec3::ZERO).powf(0.5)
            }
        };
        Some((
            rgb,
            alpha,
            if dark || lamp || self.mode != Mode::Lit {
                Vec3::ZERO
            } else {
                n
            },
        ))
    }
}

#[derive(Clone, Copy)]
struct PhaseFace<'a> {
    gate: &'a Gate,
    points: [Vec3; 3],
}
impl PhaseFace<'_> {
    #[inline]
    fn sample(&self, u: f32, v: f32, w: f32) -> Option<f32> {
        let [a, b, c] = self.points;
        self.gate.at(a * w + b * u + c * v)
    }
}

fn triangle(dst: &mut Surface, s: &Paint<'_>, [a, b, c]: [Point; 3], phase: Option<PhaseFace<'_>>) {
    let n = dst.cam.width;
    let low = a.p.min(b.p).min(c.p).floor().max(Vec3::ZERO);
    let high = a.p.max(b.p).max(c.p).ceil().min(Vec3::splat(n as f32));
    let ab = (b.p - a.p).truncate();
    let ac = (c.p - a.p).truncate();
    let det = ab.perp_dot(ac);
    if det.abs() < 1e-7 || !det.is_finite() || low.x >= high.x || low.y >= high.y {
        return;
    }
    let e = b.uv - a.uv;
    let g = c.uv - a.uv;
    let handed = if e.perp_dot(g) < 0. { -1. } else { 1. };
    let tangent = if s.m.normal.is_some() {
        ((b.world - a.world) * g.y - (c.world - a.world) * e.y).normalize_or_zero() * handed
    } else {
        Vec3::ZERO
    };
    let width = if s.mode == Mode::Wire {
        let k = 0.75 / det.abs();
        Vec3::new((ab - ac).length(), ac.length(), ab.length()) * k
    } else {
        Vec3::ZERO
    };
    let inv = 1. / det;
    for y in low.y as usize..high.y as usize {
        for x in low.x as usize..high.x as usize {
            let q = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - a.p.truncate();
            let u = q.perp_dot(ac) * inv;
            let v = ab.perp_dot(q) * inv;
            let w = 1. - u - v;
            if w < -1e-6 || u < -1e-6 || v < -1e-6 {
                continue;
            }
            let i = y * n + x;
            let z = a.p.z * w + b.p.z * u + c.p.z * v;
            if z <= dst.z[i] {
                continue;
            }
            let edge = if let Some(fragment) = phase {
                let Some(edge) = fragment.sample(u, v, w) else {
                    continue;
                };
                edge
            } else {
                0.
            };
            let normal = (a.n * w + b.n * u + c.n * v).normalize_or_zero();
            let uv = a.uv * w + b.uv * u + c.uv * v;
            let Some((mut col, alpha, receiver)) = s.shade(
                uv,
                normal,
                tangent,
                handed,
                a.col * w + b.col * u + c.col * v,
            ) else {
                continue;
            };
            if s.mode == Mode::Wire && w > width.x && u > width.y && v > width.z {
                col = Vec3::new(0.068, 0.105, 0.128)
            }
            if edge > 0.
                && matches!(s.mode, Mode::Lit | Mode::Emission)
                && let Some(fragment) = phase
            {
                col = fragment.gate.shade(col, edge);
            }
            if alpha < 1. {
                let base = read(&dst.rgba[i]);
                let opacity = alpha + base.w * (1. - alpha);
                let rgb = (col * alpha + base.truncate() * (1. - alpha)) / opacity.max(1e-6);
                dst.rgba[i] = pack(rgb, opacity);
            } else {
                dst.rgba[i] = pack(col, 1.)
            }
            dst.write_normal(i, receiver);
            dst.write_depth(i, z)
        }
    }
}

fn project_shadow(dst: &mut Surface, pts: [Vec3; 3], floor: f32, phase: Option<PhaseFace<'_>>) {
    let light = dst.light.sun();
    if light.y < 0.04 {
        return;
    }
    let [a, b, c] = pts.map(|p| {
        dst.cam
            .project(p - light * ((p.y - floor).max(0.) / light.y.max(0.22)))
            .truncate()
    });
    let ab = b - a;
    let ac = c - a;
    let det = ab.perp_dot(ac);
    if det.abs() < 1e-7 || !det.is_finite() {
        return;
    }
    let n = dst.cam.width;
    let high = a.max(b).max(c).ceil().min(Vec2::splat(n as f32));
    let low = a.min(b).min(c).floor().max(Vec2::ZERO);
    for y in low.y as usize..high.y as usize {
        for x in low.x as usize..high.x as usize {
            let q = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - a;
            let u = q.perp_dot(ac) / det;
            let v = ab.perp_dot(q) / det;
            if u >= 0.
                && v >= 0.
                && u + v <= 1.
                && dst.rgba[y * n + x][3] < 92
                && phase.is_none_or(|fragment| fragment.sample(u, v, 1. - u - v).is_some())
            {
                dst.rgba[y * n + x] = [15, 19, 25, 92]
            }
        }
    }
}
impl Model {
    pub fn draw(
        &self,
        i: usize,
        fps: u16,
        dst: &mut Surface,
        shadow: bool,
        parent: Option<Mat4>,
    ) -> Res<()> {
        let f = self.file()?;
        let world = self.matrices(i, fps)?;
        let m = self.matrix(&dst.cam, parent)?;
        let visible = self.visible(&f.rig);
        let floor = if parent.is_some() {
            -0.36
        } else {
            m.transform_point3(self.bounds()?.lo).y
        };
        let parts = f.rig.geometry.iter().filter(|q| visible[q.node]);
        Geometry {
            bind: &f.rig.bind,
            model: Some(self),
            floor: shadow.then_some(floor),
        }
        .draw(dst, parts, &world, m)
    }
}

fn tint(ramp: Option<[[u8; 3]; 16]>, team: Option<[u8; 3]>) -> Option<[Vec3; 16]> {
    ramp.map(|v| v.map(byte)).or_else(|| {
        team.map(|rgb| {
            std::array::from_fn(|k| {
                let t = (15 - k) as f32 / 15.;
                byte(rgb) * (0.12 + 0.96 * t) + Vec3::splat(t.powi(4) * 0.23)
            })
        })
    })
}

/// Skinned actors and scene models use exactly the same material evaluation,
/// normal mapping, alpha tests, lighting and receiver geometry.
pub(in crate::bench) struct Geometry<'a> {
    pub bind: &'a [Mat4],
    pub model: Option<&'a Model>,
    pub floor: Option<f32>,
}
impl Geometry<'_> {
    pub fn draw<'g>(
        &self,
        dst: &mut Surface,
        parts: impl Iterator<Item = &'g SkinMesh>,
        world: &[Mat4],
        m: Mat4,
    ) -> Res<()> {
        let light = dst.light.clone();
        let mode = dst
            .pass
            .unwrap_or_else(|| self.model.map_or(Mode::Lit, |m| m.settings.mode));
        let override_mask = self
            .model
            .and_then(|v| v.mask.as_ref())
            .map(|q| q.get())
            .transpose()?;
        let override_tint = self
            .model
            .and_then(|v| tint(v.settings.ramp, v.settings.team));
        let masks = match self.model {
            Some(v) if override_mask.is_none() => v.masks()?,
            _ => &[],
        };
        let mut geometry = parts.collect::<Vec<_>>();
        geometry.sort_by_key(|q| q.material.alpha == -1.);
        if geometry.is_empty() {
            return Ok(());
        }
        let phase = dst
            .phase
            .map(|sample| Gate::new(sample, &geometry, self.bind))
            .transpose()?;
        for q in geometry {
            let local = phase
                .as_ref()
                .map(|gate| (gate, gate.coordinates(q, self.bind)));
            let fragment = |tri: &[usize]| {
                local.as_ref().map(|(gate, v)| PhaseFace {
                    gate,
                    points: [v[tri[0]], v[tri[1]], v[tri[2]]],
                })
            };
            let palette = q
                .joints
                .iter()
                .map(|(id, b)| m * world[*id] * *b)
                .collect::<Vec<_>>();
            let normal = palette
                .iter()
                .map(|mat| {
                    let a = Mat3::from_mat4(*mat);
                    if a.determinant().abs() < 1e-20 {
                        a
                    } else {
                        a.inverse().transpose()
                    }
                })
                .collect::<Vec<_>>();
            let mut verts = Vec::with_capacity(q.vertices.len());
            for vertex in &q.vertices {
                let p = point(vertex, &palette);
                if !p.is_finite() {
                    return Err("GLB 顶点变换无效".into());
                }
                let mut n = Vec3::ZERO;
                for j in 0..4 {
                    if vertex.weights[j] > 0. {
                        n += normal[vertex.indices[j]] * vertex.normal * vertex.weights[j]
                    }
                }
                verts.push(Point {
                    p: dst.cam.project(p),
                    n: n.normalize_or_zero(),
                    world: p,
                    col: vertex.color.extend(vertex.alpha),
                    uv: vertex.uv,
                })
            }
            let style = masks
                .iter()
                .find(|m| m.entry.first <= q.node && q.node < m.entry.first + m.entry.count);
            let mask = override_mask.or(style.map(|s| s.mask.get()).transpose()?);
            let tint =
                override_tint.or_else(|| style.and_then(|s| tint(s.entry.ramp, s.entry.team)));
            let paint = Paint {
                surface: q,
                mask,
                m: &q.material,
                mode,
                tint,
                view: dst.cam.screen.conjugate() * Vec3::Z,
                light: &light,
            };
            let face = |a: &[usize]| [verts[a[0]], verts[a[1]], verts[a[2]]];
            if mode == Mode::Lit
                && let Some(floor) = self.floor
            {
                for a in q.indices.chunks_exact(3) {
                    project_shadow(dst, face(a).map(|v| v.world), floor, fragment(a))
                }
            }
            if q.material.alpha == -1. {
                let mut faces = q.indices.chunks_exact(3).collect::<Vec<_>>();
                faces.sort_by_cached_key(|q| {
                    (face(q).iter().map(|p| p.p.z).sum::<f32>() * 256.) as i32
                });
                for a in faces {
                    triangle(dst, &paint, face(a), fragment(a))
                }
            } else {
                for a in q.indices.chunks_exact(3) {
                    triangle(dst, &paint, face(a), fragment(a))
                }
            }
        }
        Ok(())
    }
}
