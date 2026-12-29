// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use std::sync::OnceLock;

type Triangle = [Vec3; 3];
fn radial(rings: &[(f32, f32)], sides: usize, rough: f32) -> Vec<Triangle> {
    let mut faces = vec![];
    let vertex = |j: usize, i: usize| {
        let i = i % sides;
        let theta = std::f32::consts::TAU * i as f32 / sides as f32;
        let (z, r) = rings[j];
        let r = r * (1. + rough * (unit((j * sides + i) as u32) - 0.5));
        Vec3::new(theta.cos() * r, theta.sin() * r, z)
    };
    for j in 0..rings.len() - 1 {
        for i in 0..sides {
            let a = vertex(j, i);
            let b = vertex(j, i + 1);
            let c = vertex(j + 1, i);
            let d = vertex(j + 1, i + 1);
            if b != a {
                faces.push([a, b, c])
            }
            if c != d {
                faces.push([c, b, d])
            }
        }
    }
    faces
}
fn primitive(name: &str) -> &'static [Triangle] {
    static GEOM: OnceLock<std::collections::BTreeMap<&'static str, Vec<Triangle>>> =
        OnceLock::new();
    let shapes = GEOM.get_or_init(|| {
        let mut shapes = std::collections::BTreeMap::new();
        for (key, half) in [
            ("plate", Vec3::new(0.86, 0.083, 0.5)),
            ("box", Vec3::splat(0.64)),
        ] {
            let mut faces = vec![];
            for i in 0..3 {
                for k in [-1., 1.] {
                    let mut n = Vec3::ZERO;
                    let mut x = n;
                    let mut y = n;
                    n[i] = k;
                    x[(i + 1) % 3] = k;
                    y[(i + 2) % 3] = 1.;
                    let [a, b, c, d] =
                        [n + x + y, n - x + y, n - x - y, n + x - y].map(|q| q * half);
                    faces.extend([[a, b, c], [a, c, d]]);
                }
            }
            shapes.insert(key, faces);
        }
        shapes.insert(
            "shell",
            radial(
                &[
                    (-1., 0.),
                    (-1., 0.47),
                    (-0.91, 0.47),
                    (-0.9, 0.4),
                    (-0.8, 0.43),
                    (0.8, 0.4),
                    (1., 0.33),
                    (1., 0.26),
                    (0.63, 0.26),
                    (0.63, 0.),
                ],
                10,
                0.,
            ),
        );
        shapes.insert(
            "shard",
            radial(&[(-1., 0.), (-0.24, 0.64), (0.59, 0.35), (1., 0.)], 4, 1.2),
        );
        shapes.insert(
            "rock",
            radial(
                &[
                    (-0.82, 0.),
                    (-0.6, 0.58),
                    (0.1, 0.87),
                    (0.47, 0.65),
                    (0.89, 0.),
                ],
                7,
                0.7,
            ),
        );
        let ring = (0..=10)
            .map(|i| {
                let (s, c) = (std::f32::consts::PI * (i as f32 / 10. - 0.5)).sin_cos();
                (s, c.max(0.))
            })
            .collect::<Vec<_>>();
        shapes.insert("sphere", radial(&ring, 16, 0.));
        let mut rocket = radial(
            &[
                (-1., 0.),
                (-1., 0.14),
                (-0.77, 0.12),
                (-0.7, 0.16),
                (0.56, 0.16),
                (0.77, 0.117),
                (1., 0.),
            ],
            10,
            0.,
        );
        for i in 0..4 {
            let rot = Quat::from_rotation_z(i as f32 * std::f32::consts::FRAC_PI_2);
            rocket.push([
                rot * Vec3::new(0.11, 0., -0.9),
                rot * Vec3::new(0.45, 0., -1.),
                rot * Vec3::new(0.11, 0., -0.38),
            ])
        }
        shapes.insert("missile", rocket);
        shapes
    });
    &shapes[name]
}

#[derive(Default)]
struct Indexed {
    vertices: Vec<Vec3>,
    indices: Vec<[u32; 3]>,
}
impl Indexed {
    fn primitive(name: &str) -> Self {
        let mut out = Self::default();
        let mut weld = std::collections::BTreeMap::new();
        for face in primitive(name) {
            out.indices.push(face.map(|p| {
                let k = p.to_array().map(|x| if x == 0. { 0 } else { x.to_bits() });
                *weld.entry(k).or_insert_with(|| {
                    out.vertices.push(p);
                    (out.vertices.len() - 1) as u32
                })
            }));
        }
        out
    }
}
// One indexed source per mesh sample, shared by all emitters. Instances use a
// single scratch vertex stream, maintaining draw order for translucent faces.
// The geometry pointers below are keys only. Their owner is the immutable
// Project that lives until this frame's batch has been dropped.
#[derive(Default)]
pub(super) struct Batch {
    primitives: std::collections::HashMap<String, Indexed>,
    imported: std::collections::HashMap<usize, Vec<Vec3>>,
    scratch: Vec<(Vec3, Vec3)>,
    pub faces: usize,
    pub instances: usize,
    pub vertices: usize,
}
impl Batch {
    pub(super) fn draw(
        &mut self,
        canvas: &mut Canvas,
        p: &Project,
        d: &Particle,
        r: &Renderer,
        s: &Shade,
    ) -> Res<()> {
        self.instances += 1;
        let cam = canvas.cam;
        let angle = d.angle;
        let mut rot = particle_rotation(angle);
        if r.align
            && let Some(dir) = d.vel.try_normalize()
        {
            rot = Quat::from_rotation_arc(Vec3::Z, dir) * rot;
        }
        let scale = Vec3::from(r.stretch_xyz) * s.radius;
        let center = cam.project(d.pos);
        let project = |v: Vec3| {
            let w = rot * (scale * v);
            (
                w,
                center
                    + Vec3::new(
                        cam.right.dot(w) * cam.scale,
                        -cam.up.dot(w) * cam.scale,
                        cam.eye.dot(w),
                    ),
            )
        };
        let mut raster = |triangle: Triangle, transform: [(Vec3, Vec3); 3], cut: bool| -> Res<()> {
            self.faces += 1;
            if self.faces > 3_000_000 {
                return Err(format!("Mesh budget exceeded at frame {}", cam.frame));
            }
            let world = transform.map(|v| v.0);
            let [a, b, c] = transform.map(|v| v.1);
            let u = b - a;
            let v = c - a;
            let area = u.xy().perp_dot(v.xy());
            if area.abs() < 1e-5 || (!r.double_sided && area > 0.) {
                return Ok(());
            }
            let mut normal = (world[1] - world[0])
                .cross(world[2] - world[0])
                .normalize_or_zero();
            if normal.dot(cam.eye) < 0. {
                normal = -normal;
            }
            let (xs, ys) = canvas.rect(a.min(b).min(c).xy(), a.max(b).max(c).xy(), 2)?;
            // Project in model space. Changing the camera, light or instance
            // orientation cannot change which coordinates feed a material map.
            let base = (triangle[1] - triangle[0])
                .cross(triangle[2] - triangle[0])
                .abs();
            let tx = if base.x > base.y && base.x > base.z {
                1
            } else {
                0
            };
            let ty = if base.z > base.y && base.z > base.x {
                1
            } else {
                2
            };
            for y in ys {
                for x in xs.clone() {
                    let q = Vec2::new(x as f32 + 0.5, y as f32 + 0.5) - a.xy();
                    let f = q.perp_dot(v.xy()) / area;
                    let g = u.xy().perp_dot(q) / area;
                    if f < -1e-5 || g < -1e-5 || f + g > 1.00001 {
                        continue;
                    }
                    let z = a.z + f * u.z + g * v.z;
                    if z < canvas.z[y * cam.n + x] {
                        continue;
                    }
                    let local = triangle[0] * (1. - f - g) + triangle[1] * f + triangle[2] * g;
                    let uv = Vec2::new(local[tx], local[ty]) * 0.5 + 0.5;
                    let grain = if s.dissolve > 0. || s.m.turbulence > 0. {
                        fbm(local * s.m.frequency + s.phase, s.m.octaves)
                    } else {
                        0.5
                    };
                    let mut color = s.shade(uv, normal, normal.dot(cam.eye), &cam, 1., grain);
                    if cut {
                        color *= Vec4::new(0.64, 0.52, 0.43, 1.)
                    }
                    if s.m.distortion != 0. || s.m.blend == Blend::Refract {
                        let strength = if s.m.distortion == 0. {
                            0.12
                        } else {
                            s.m.distortion
                        };
                        canvas.refract(
                            x,
                            y,
                            z,
                            cam.screen_dir(normal) * s.radius * cam.scale * strength,
                            color.w,
                        );
                    }
                    canvas.plot(x, y, z, normal, color, s.m, true)
                }
            }
            Ok(())
        };
        if let Some(parts) = &r.fragments {
            let part = &parts[d.index % parts.len()];
            let bend = part.bend * smooth(0., 3., d.age);
            for (i, t) in part.triangles.iter().enumerate() {
                let tri = t.map(|[x, y, z]| Vec3::new(x, y + bend * (x * x + z * z), z));
                self.vertices += 3;
                raster(tri, tri.map(project), i >= part.outer)?;
            }
            return Ok(());
        }
        let (vertices, faces) = if let Some(slot) = r.mesh {
            let source = p
                .scene
                .all()
                .nth(slot)
                .ok_or_else(|| format!("Missing mesh instance slot {slot}"))?;
            let g = source.geometry(d.age as usize, p.fps);
            let key = std::ptr::from_ref(g) as usize;
            let stream = self
                .imported
                .entry(key)
                .or_insert_with(|| g.vertices.iter().map(|&v| Vec3::from(v) * 2.).collect());
            (stream.as_slice(), g.faces.as_slice())
        } else {
            if !self.primitives.contains_key(&r.primitive) {
                self.primitives
                    .insert(r.primitive.clone(), Indexed::primitive(&r.primitive));
            }
            let g = &self.primitives[&r.primitive];
            (g.vertices.as_slice(), g.indices.as_slice())
        };
        self.vertices += vertices.len();
        if self.vertices > 9_000_000 {
            return Err(format!(
                "Mesh vertex budget exceeded at frame {}",
                cam.frame
            ));
        }
        self.scratch.clear();
        self.scratch.extend(vertices.iter().copied().map(project));
        for &face in faces {
            raster(
                face.map(|i| vertices[i as usize]),
                face.map(|i| self.scratch[i as usize]),
                false,
            )?;
        }
        Ok(())
    }
}

#[test]
fn indexing_preserves_shared_geometry_and_winding() {
    for name in [
        "plate", "shell", "rock", "missile", "box", "shard", "sphere",
    ] {
        let batch = Indexed::primitive(name);
        let faces = primitive(name);
        assert!(batch.vertices.len() < faces.len() * 3);
        assert_eq!(batch.indices.len(), faces.len());
        for (&idx, t) in batch.indices.iter().zip(faces) {
            assert_eq!(idx.map(|i| batch.vertices[i as usize]), *t);
        }
    }
}
