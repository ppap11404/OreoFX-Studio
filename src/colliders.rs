// SPDX-License-Identifier: GPL-3.0-only
//! Collision queries in solver/world units. A simulation step spans one output frame.
//! Mesh trees bound both ends of that step so a fast animated face cannot slip
//! through a stationary particle merely because its final AABB misses the particle.
use crate::project::Project;
mod volume;
pub(crate) use volume::{ObstaclePair, Obstacles, stage_key};

fn disabled(v: &bool) -> bool {
    !*v
}
use glam::{EulerRot, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::hash::{DefaultHasher, Hash, Hasher};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    #[default]
    Plane,
    Sphere,
    Box,
    Capsule,
    Mesh,
    Water,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Collider {
    pub shape: Shape,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub center: Option<[f32; 3]>,
    pub normal: [f32; 3],
    pub half: [f32; 3],
    pub radius: f32,
    pub rotation: [f32; 3],
    pub velocity: [f32; 3],
    pub mesh: usize,
    pub marker: String,
    pub start: usize,
    pub end: Option<usize>,
    pub material: u32,
    pub bounce: f32,
    pub friction: f32,
    pub stick: f32,
    pub water: bool,
    #[serde(skip_serializing_if = "disabled")]
    pub gas: bool,
    #[serde(skip_serializing_if = "disabled")]
    pub liquid: bool,
}
impl Default for Collider {
    fn default() -> Self {
        Self {
            shape: Shape::Plane,
            center: None,
            normal: [0., 1., 0.],
            half: [0.25; 3],
            radius: 0.25,
            rotation: [0.; 3],
            velocity: [0.; 3],
            mesh: 0,
            marker: String::new(),
            start: 0,
            end: None,
            material: 0,
            bounce: 1.,
            friction: 0.,
            stick: 0.,
            water: false,
            gas: false,
            liquid: false,
        }
    }
}
impl Collider {
    pub fn origin(&self) -> [f32; 3] {
        self.center.unwrap_or(match self.shape {
            Shape::Plane => [0., -0.385, 0.],
            Shape::Water => [0., -0.36, 0.],
            _ => [0.; 3],
        })
    }
    pub fn valid(&self) -> bool {
        self.origin()
            .iter()
            .chain(&self.rotation)
            .chain(&self.velocity)
            .chain(&self.normal)
            .all(|f| f.abs() <= 10000.)
            && Vec3::from(self.normal).length() > 1e-6
            && self.half.iter().all(|f| (1e-6..=1000.).contains(f))
            && (1e-6..=1000.).contains(&self.radius)
            && self.mesh < 8
            && self.marker.len() <= 256
            && self.start < 20480
            && self.end.is_none_or(|n| n >= self.start && n < 20480)
            && (0.0..=2.).contains(&self.bounce)
            && (0.0..=1.).contains(&self.friction)
            && (0.0..=1.).contains(&self.stick)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Hit {
    pub position: Vec3,
    pub normal: Vec3,
    pub velocity: Vec3,
    pub material: u32,
    pub collider: usize,
    pub t: f32,
    pub bounce: f32,
    pub friction: f32,
    pub stick: f32,
    pub water: bool,
}

pub fn signature(p: &Project) -> u64 {
    let mut h = DefaultHasher::new();
    p.fps.hash(&mut h);
    // Geometries are immutable Arc values. Compute their content hash once per live
    // mesh, not per snapshot. A Weak guard prevents aliasing on allocator address reuse.
    for c in p.scene.all() {
        type Known = Vec<(std::sync::Weak<crate::mesh::Mesh>, u64)>;
        thread_local! {static CACHE:std::cell::RefCell<Known>=const{std::cell::RefCell::new(Vec::new())};}
        let key = CACHE.with(|cache| {
            let mut v = cache.borrow_mut();
            v.retain(|(m, _)| m.strong_count() > 0);
            let weak = std::sync::Arc::downgrade(&c.mesh);
            if let Some((_, key)) = v.iter().find(|(m, _)| m.ptr_eq(&weak)) {
                return *key;
            }
            let mut k = DefaultHasher::new();
            c.mesh.fps.hash(&mut k);
            for clip in &c.mesh.clips {
                clip.name.hash(&mut k);
                for g in &clip.frames {
                    k.write(bytemuck::cast_slice(&g.vertices));
                    k.write(bytemuck::cast_slice(&g.faces));
                }
            }
            let key = k.finish();
            v.push((weak, key));
            key
        });
        key.hash(&mut h);
        let pose = (
            &c.base, &c.keys, c.enabled, c.fill, c.role, c.clip, c.speed, c.looping, c.start,
        );
        h.write(&serde_json::to_vec(&pose).unwrap_or_default());
    }
    if let Some(st) = &p.stage {
        stage_key(st).hash(&mut h);
    }
    h.finish()
}

#[derive(Clone, Copy)]
struct Aabb {
    lo: Vec3,
    hi: Vec3,
}
impl Aabb {
    fn empty() -> Self {
        Self {
            lo: Vec3::splat(f32::MAX),
            hi: Vec3::splat(f32::MIN),
        }
    }
    fn include(&mut self, p: Vec3) {
        self.lo = self.lo.min(p);
        self.hi = self.hi.max(p);
    }
    fn overlaps(self, b: Self) -> bool {
        self.lo.cmple(b.hi).all() && self.hi.cmpge(b.lo).all()
    }
    fn distance(self, p: Vec3) -> f32 {
        (p - p.clamp(self.lo, self.hi)).length()
    }
}
struct Tri {
    a: [Vec3; 3],
    d: [Vec3; 3],
    bounds: Aabb,
}
struct Node {
    bounds: Aabb,
    span: std::ops::Range<usize>,
    children: Option<[usize; 2]>,
}
struct Tree {
    tris: Vec<Tri>,
    nodes: Vec<Node>,
    closed: bool,
}
// Weld exact positions across imported seams. A loose sheet has no inside,
// even though a ray from one side can cross it an odd number of times.
fn watertight(g: &crate::mesh::Geometry) -> bool {
    use std::collections::HashMap;
    let mut weld = HashMap::with_capacity(g.vertices.len());
    let index: Vec<u32> = g
        .vertices
        .iter()
        .map(|v| {
            let key = v.map(|x| if x == 0. { 0 } else { x.to_bits() });
            let ordinal = weld.len() as u32;
            *weld.entry(key).or_insert(ordinal)
        })
        .collect();
    let mut edges = HashMap::with_capacity(g.faces.len() * 3 / 2);
    for f in &g.faces {
        let [a, b, c] = f.map(|i| index[i as usize]);
        for (x, y) in [(a, b), (b, c), (c, a)] {
            if x == y {
                continue;
            }
            let n = edges.entry((x.min(y), x.max(y))).or_insert(0u8);
            *n += 1;
            if *n > 2 {
                return false;
            }
        }
    }
    !edges.is_empty() && edges.values().all(|n| *n == 2)
}
impl Tree {
    fn build(&mut self, span: std::ops::Range<usize>) -> usize {
        let mut b = Aabb::empty();
        let mut centers = Aabb::empty();
        for tr in &self.tris[span.clone()] {
            b.include(tr.bounds.lo);
            b.include(tr.bounds.hi);
            centers.include(tr.bounds.hi + tr.bounds.lo);
        }
        let i = self.nodes.len();
        self.nodes.push(Node {
            bounds: b,
            span: span.clone(),
            children: None,
        });
        if span.len() > 8 {
            let side = centers.hi - centers.lo;
            let ax = if side.x >= side.y && side.x >= side.z {
                0
            } else if side.y > side.z {
                1
            } else {
                2
            };
            let mid = span.len() / 2;
            self.tris[span.clone()].select_nth_unstable_by(mid, |a, b| {
                (a.bounds.hi[ax] + a.bounds.lo[ax]).total_cmp(&(b.bounds.hi[ax] + b.bounds.lo[ax]))
            });
            let p = mid + span.start;
            let branches = [self.build(span.start..p), self.build(p..span.end)];
            self.nodes[i].children = Some(branches);
        }
        i
    }
    fn visit(&self, i: usize, b: Aabb, f: &mut impl FnMut(&Tri)) {
        let mut budget = usize::MAX;
        let _ = self.visit_limited(i, b, &mut budget, f);
    }
    fn visit_limited(
        &self,
        i: usize,
        b: Aabb,
        budget: &mut usize,
        f: &mut impl FnMut(&Tri),
    ) -> Option<()> {
        let node = &self.nodes[i];
        if !node.bounds.overlaps(b) {
            return Some(());
        }
        if let Some([l, r]) = node.children {
            self.visit_limited(l, b, budget, f)?;
            self.visit_limited(r, b, budget, f)?;
        } else {
            *budget = budget.checked_sub(node.span.len())?;
            for t in &self.tris[node.span.clone()] {
                if t.bounds.overlaps(b) {
                    f(t)
                }
            }
        }
        Some(())
    }
    fn closest(
        &self,
        i: usize,
        p: Vec3,
        near: &mut (f32, Vec3, Vec3),
        budget: &mut usize,
    ) -> Option<()> {
        let node = &self.nodes[i];
        if node.bounds.distance(p) > near.0 {
            return Some(());
        }
        if let Some([l, r]) = node.children {
            let (first, second) =
                if self.nodes[l].bounds.distance(p) <= self.nodes[r].bounds.distance(p) {
                    (l, r)
                } else {
                    (r, l)
                };
            self.closest(first, p, near, budget)?;
            self.closest(second, p, near, budget)?;
        } else {
            *budget = budget.checked_sub(node.span.len())?;
            for t in &self.tris[node.span.clone()] {
                let [a, b, c] = std::array::from_fn(|i| t.a[i] + t.d[i]);
                let (pt, w) = closest(p, a, b, c);
                let d = p - pt;
                if d.length() < near.0 {
                    let n = if d.length_squared() > 1e-12 {
                        d.normalize()
                    } else {
                        (b - a).cross(c - a).normalize_or_zero()
                    };
                    *near = (d.length(), n, t.d[0] * w.x + t.d[1] * w.y + t.d[2] * w.z)
                }
            }
        }
        Some(())
    }
    fn sample(&self, p: Vec3, budget: &mut usize) -> Option<(f32, Vec3, Vec3)> {
        let mut near = (f32::MAX, Vec3::ZERO, Vec3::ZERO);
        self.closest(0, p, &mut near, budget)?;
        if !self.closed || self.nodes[0].bounds.distance(p) > 0. || near.0 < 1e-6 {
            return Some(near);
        }
        let dir = Vec3::new(1., 0.000348, -0.000233);
        let end = p + dir * (self.nodes[0].bounds.hi.x - p.x + 1.).max(1.);
        let mut hits = vec![];
        self.visit_limited(
            0,
            Aabb {
                lo: p.min(end),
                hi: p.max(end),
            },
            budget,
            &mut |tr| {
                let [a, b, c] = std::array::from_fn(|i| tr.a[i] + tr.d[i]);
                let u = b - a;
                let v = c - a;
                let h = dir.cross(v);
                let det = h.dot(u);
                if det.abs() < 1e-12 {
                    return;
                }
                let q = p - a;
                let x = q.dot(h) / det;
                let y = dir.dot(q.cross(u)) / det;
                if x >= 0. && y >= 0. && x + y <= 1. {
                    let t = v.dot(q.cross(u)) / det;
                    if t > 0. {
                        hits.push(t)
                    }
                }
            },
        )?;
        hits.sort_by(f32::total_cmp);
        hits.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        Some(if hits.len() % 2 == 1 {
            (-near.0, -near.1, near.2)
        } else {
            near
        })
    }
}

// Closest point and barycentric weights, including degenerate animated triangles.
fn closest(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> (Vec3, Vec3) {
    let ab = b - a;
    let ac = c - a;
    let n = ab.cross(ac);
    let d = n.length_squared();
    if d > 1e-18 {
        let u = (p - a).cross(ac).dot(n) / d;
        let v = ab.cross(p - a).dot(n) / d;
        if u >= 0. && v >= 0. && u + v <= 1. {
            return (a + u * ab + v * ac, Vec3::new(1. - u - v, u, v));
        }
    }
    let mut best = (a, Vec3::X);
    for (x, y, wx, wy) in [
        (a, b, Vec3::X, Vec3::Y),
        (a, c, Vec3::X, Vec3::Z),
        (b, c, Vec3::Y, Vec3::Z),
    ] {
        let e = y - x;
        let t = ((p - x).dot(e) / e.length_squared().max(1e-20)).clamp(0., 1.);
        let pt = x + e * t;
        if p.distance_squared(pt) < p.distance_squared(best.0) {
            best = (pt, wx.lerp(wy, t))
        }
    }
    best
}
struct Object {
    index: usize,
    c: Collider,
    center: Vec3,
    delta: Vec3,
    rot: Quat,
    angular: Vec3,
    tree: Option<Tree>,
}
impl Object {
    fn sdf(&self, pos: Vec3, t: f32) -> (f32, Vec3) {
        let rot = if t == 1. || self.angular == Vec3::ZERO {
            self.rot
        } else {
            Quat::from_scaled_axis(self.angular * (t - 1.)) * self.rot
        };
        let p = rot.conjugate() * (pos - self.center - self.delta * t);
        let half = Vec3::from(self.c.half);
        let r = self.c.radius;
        let sphere = |q: Vec3| (q.length() - r, q.try_normalize().unwrap_or(Vec3::Y));
        let (d, n) = match self.c.shape {
            Shape::Plane | Shape::Water => {
                let n = Vec3::from(self.c.normal).normalize();
                (n.dot(p), n)
            }
            Shape::Sphere => sphere(p),
            Shape::Capsule => sphere(p - Vec3::Y * p.y.clamp(-half.y, half.y)),
            Shape::Box => {
                let q = p.abs() - half;
                let outside = q.max(Vec3::ZERO);
                let d = outside.length() + q.max_element().min(0.);
                let signs = p.signum();
                let n = if outside.length_squared() > 1e-18 {
                    outside.normalize() * signs
                } else if q.x >= q.y && q.x >= q.z {
                    Vec3::X * signs.x
                } else if q.y >= q.z {
                    Vec3::Y * signs.y
                } else {
                    Vec3::Z * signs.z
                };
                (d, n)
            }
            Shape::Mesh => unreachable!("mesh surfaces use the triangle tree"),
        };
        (d, rot * n)
    }
    fn surface_velocity(&self, at: Vec3, t: f32) -> Vec3 {
        self.delta + self.angular.cross(at - (self.center + self.delta * t))
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Surface {
    pub distance: f32,
    pub normal: Vec3,
    pub velocity: Vec3,
    pub material: u32,
    pub collider: usize,
    pub water: bool,
}
pub struct World {
    objects: Vec<Object>,
}
impl World {
    pub fn build(p: &Project, frame: usize) -> Result<Self, String> {
        let mut objects = vec![];
        let prev = frame.saturating_sub(1);
        let Some(system) = p.simulation.as_ref() else {
            return Ok(Self { objects });
        };
        let mut tris = 0;
        for (index, c) in system.colliders.iter().enumerate() {
            if frame < c.start || c.end.is_some_and(|t| frame > t) {
                continue;
            }
            if !c.valid() {
                return Err(format!("Invalid collider {index}"));
            }
            let [x, y, z] = c.rotation.map(f32::to_radians);
            let mut rot = Quat::from_euler(EulerRot::YXZ, y, x, z);
            let at = |t: usize| {
                Vec3::from(c.origin()) + Vec3::from(c.velocity) * t.saturating_sub(c.start) as f32
            };
            let mut previous_rotation = rot;
            let (mut center, mut delta) = (at(prev), at(frame) - at(prev));
            if !c.marker.is_empty() {
                let a = crate::bench::world_marker(p, &c.marker, prev)?;
                let b = crate::bench::world_marker(p, &c.marker, frame)?;
                center = a.transform_point3(at(prev));
                delta = b.transform_point3(at(frame)) - center;
                previous_rotation = a.to_scale_rotation_translation().1.normalize() * rot;
                rot = b.to_scale_rotation_translation().1.normalize() * rot;
            }
            let tree = if c.shape == Shape::Mesh {
                let m = p
                    .scene
                    .all()
                    .nth(c.mesh)
                    .ok_or_else(|| format!("Missing collider mesh slot {}", c.mesh))?;
                if !m.enabled {
                    continue;
                }
                let g = m.geometry(frame, p.fps);
                let old = m.geometry(prev, p.fps); // A collider's local transforms are additional to the animated mesh pose.
                // With a socket, the socket origin replaces the default floor anchor.
                let origin = Vec3::from(crate::mesh::ORIGIN);
                let local = if c.marker.is_empty() {
                    Vec3::ZERO
                } else {
                    origin
                };
                let old_pose = m.pose(prev).transform();
                let pose = m.pose(frame).transform();
                let pivot0 = origin + Vec3::from(m.pose(prev).offset);
                let pivot1 = origin + Vec3::from(m.pose(frame).offset);
                let a = |v| {
                    if c.marker.is_empty() {
                        center + pivot0 + previous_rotation * (old_pose(v) - pivot0)
                    } else {
                        center + previous_rotation * (old_pose(v) - local)
                    }
                };
                let b = |v| {
                    if c.marker.is_empty() {
                        center + delta + pivot1 + rot * (pose(v) - pivot1)
                    } else {
                        center + delta + rot * (pose(v) - local)
                    }
                };
                tris += g.faces.len();
                if tris > 500000 {
                    return Err("Animated collision exceeds 500,000 faces".into());
                }
                let topology = old.vertices.len() == g.vertices.len() && old.faces == g.faces;
                let mut tree = Tree {
                    tris: Vec::with_capacity(g.faces.len()),
                    nodes: vec![],
                    closed: m.fill && watertight(g),
                };
                for face in &g.faces {
                    let va = face.map(|i| {
                        a(if topology {
                            old.vertices[i as usize]
                        } else {
                            g.vertices[i as usize]
                        })
                    });
                    let vb = face.map(|i| b(g.vertices[i as usize]));
                    let mut bounds = Aabb::empty();
                    for point in va.into_iter().chain(vb) {
                        bounds.include(point)
                    }
                    tree.tris.push(Tri {
                        a: va,
                        d: std::array::from_fn(|k| vb[k] - va[k]),
                        bounds,
                    });
                }
                if tree.tris.is_empty() {
                    continue;
                }
                tree.build(0..tree.tris.len());
                Some(tree)
            } else {
                None
            };
            let angular = if previous_rotation == rot || tree.is_some() {
                Vec3::ZERO
            } else {
                let q = (rot * previous_rotation.conjugate()).normalize();
                (if q.w < 0. { -q } else { q }).to_scaled_axis()
            };
            objects.push(Object {
                c: c.clone(),
                index,
                center,
                delta,
                rot,
                angular,
                tree,
            });
        }
        Ok(Self { objects })
    }
    pub fn query_cost(&self) -> usize {
        self.objects
            .iter()
            .map(|o| {
                o.tree.as_ref().map_or(1, |tr| {
                    1 + 2 * tr.tris.len().next_power_of_two().ilog2() as usize
                })
            })
            .sum()
    }
    pub fn nearest(&self, p: Vec3) -> Option<Surface> {
        let mut budget = usize::MAX;
        self.nearest_bounded(p, &mut budget)
            .expect("the world has a fixed face cap")
    }
    pub fn nearest_bounded(&self, p: Vec3, budget: &mut usize) -> Result<Option<Surface>, String> {
        let mut nearest = None;
        for o in &self.objects {
            let (distance, normal, velocity) = if let Some(tr) = &o.tree {
                tr.sample(p, budget).ok_or(
                    "Collision field mesh query budget exhausted. Reduce frames or resolution.",
                )?
            } else {
                let (d, n) = o.sdf(p, 1.);
                (d, n, o.surface_velocity(p - n * d, 1.))
            };
            if nearest
                .as_ref()
                .is_none_or(|s: &Surface| s.distance > distance)
            {
                nearest = Some(Surface {
                    distance,
                    normal,
                    velocity,
                    collider: o.index,
                    material: o.c.material,
                    water: o.c.water || o.c.shape == Shape::Water,
                });
            }
        }
        Ok(nearest)
    }
    pub fn sample(&self, p: Vec3) -> (f32, Vec3) {
        self.nearest(p)
            .map(|s| (s.distance, s.normal))
            .unwrap_or((f32::MAX, Vec3::ZERO))
    }
    pub fn sweep(&self, from: Vec3, to: Vec3, radius: f32) -> Option<Hit> {
        self.sweep_from(from, to, radius, 0.)
    }
    /// Sweep over [start, 1] of the current frame. Hit.t is relative to
    /// this interval. Surface velocity remains in world units per full frame.
    pub fn sweep_from(&self, from: Vec3, to: Vec3, radius: f32, start: f32) -> Option<Hit> {
        if !(0.0..1.0).contains(&start) {
            return None;
        }
        self.sweep_interval(from, to, radius, start, 1. - start)
    }
    /// Corrections made after the ordinary sweep move the particle in space,
    /// not in time. Keep the geometry in its final pose (including animated
    /// triangle vertices) but return its true surface velocity for impulses.
    pub(crate) fn sweep_correction(&self, from: Vec3, to: Vec3, radius: f32) -> Option<Hit> {
        self.sweep_interval(from, to, radius, 1., 0.)
    }
    fn sweep_interval(
        &self,
        from: Vec3,
        to: Vec3,
        radius: f32,
        start: f32,
        dt: f32,
    ) -> Option<Hit> {
        let mut best: Option<Hit> = None;
        let ray = to - from;
        let r = radius.max(1e-6);
        let bounds = Aabb {
            lo: from.min(to) - Vec3::splat(r),
            hi: from.max(to) + Vec3::splat(r),
        };
        for obj in &self.objects {
            let c = &obj.c;
            let mut record = |t: f32, n: Vec3, velocity: Vec3, d: f32| {
                if t > 1. || best.is_some_and(|h| t >= h.t) || n.length_squared() < 0.5 {
                    return;
                }
                if t == 0. && (ray - velocity * dt).dot(n) >= -1e-7 * dt {
                    return;
                }
                best = Some(Hit {
                    t,
                    position: from + ray * t + n * ((r - d).max(0.) + 0.000002),
                    normal: n,
                    velocity,
                    collider: obj.index,
                    material: c.material,
                    bounce: c.bounce,
                    friction: c.friction,
                    stick: c.stick,
                    water: c.water || c.shape == Shape::Water,
                });
            };
            if let Some(tree) = &obj.tree {
                tree.visit(0, bounds, &mut |tri| {
                    let rel = tri
                        .d
                        .map(|v| (ray - v * dt).length())
                        .into_iter()
                        .fold(0f32, f32::max);
                    if rel < 1e-8 {
                        return;
                    }
                    let mut t = 0.;
                    for _ in 0..48 {
                        let center = from + ray * t;
                        let [a, b, c] =
                            std::array::from_fn(|i| tri.a[i] + tri.d[i] * (start + dt * t));
                        let (point, w) = closest(center, a, b, c);
                        let d = center.distance(point);
                        if d <= r + 1e-6 {
                            let v = tri.d[0] * w.x + tri.d[1] * w.y + tri.d[2] * w.z;
                            let normal = (center - point).try_normalize().unwrap_or_else(|| {
                                let n = (b - a).cross(c - a).normalize_or_zero();
                                if n.dot(ray - v * dt) > 0. { -n } else { n }
                            });
                            record(t, normal, v, d);
                            return;
                        }
                        // Plane distance is an exact linear lower bound for
                        // translating faces, even with large tangential motion.
                        let speed = if dt == 0. || tri.d[0] == tri.d[1] && tri.d[1] == tri.d[2] {
                            let proj = (tri.d[0] * dt - ray).dot((center - point) / d);
                            if proj <= 0. {
                                return;
                            }
                            proj
                        } else {
                            rel
                        };
                        t += (d - r) / speed;
                        if t > 1. {
                            return;
                        }
                    }
                });
            } else {
                // A bone can rotate a thin box through a stationary particle
                // while both endpoint shapes miss. Bound the relative distance
                // change in the rotating local frame, including partial sweeps.
                let rotating = dt > 0. && obj.angular != Vec3::ZERO && c.shape != Shape::Sphere;
                let max_rate = if rotating {
                    let d0 = from - obj.center - obj.delta * start;
                    let d1 = to - obj.center - obj.delta;
                    (ray - obj.delta * dt).length()
                        + dt * obj.angular.length() * d0.length().max(d1.length())
                } else {
                    0.
                };
                let mut t = 0.;
                for _ in 0..64 {
                    let time = start + dt * t;
                    let point = from + ray * t;
                    let (d, n) = obj.sdf(point, time);
                    if d <= r + 1e-6 {
                        record(t, n, obj.surface_velocity(point - n * d, time), d);
                        break;
                    }
                    let approaching = if rotating {
                        max_rate
                    } else {
                        (obj.delta * dt - ray).dot(n)
                    };
                    if approaching < 1e-9 {
                        break;
                    }
                    t += (d - r) / approaching;
                    if t > 1. {
                        break;
                    }
                }
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rotating_primitive_sweeps_the_arc_and_carries_surface_velocity() {
        let angle = std::f32::consts::FRAC_PI_2;
        let world = World {
            objects: vec![Object {
                c: Collider {
                    shape: Shape::Box,
                    half: [0.7, 0.01, 0.025],
                    ..Default::default()
                },
                index: 0,
                center: Vec3::ZERO,
                delta: Vec3::ZERO,
                rot: Quat::from_rotation_z(angle),
                angular: Vec3::Z * angle,
                tree: None,
            }],
        };
        let p = Vec3::new(0.31, 0.31, 0.);
        let obj = &world.objects[0];
        assert!(obj.sdf(p, 0.).0 > 0.25 && obj.sdf(p, 1.).0 > 0.25);
        let hit = world.sweep(p, p, 0.005).expect("mid-frame contact");
        assert!((0.46..0.50).contains(&hit.t) && hit.velocity.dot(hit.normal) > 0.55);
        let after = world.sweep_from(p, p, 0.005, 0.25).unwrap();
        assert!((after.t * 0.75 + 0.25 - hit.t).abs() < 2e-5);
        assert!(world.sweep_from(p, p, 0.005, 0.65).is_none());
        let sample = world.nearest(Vec3::new(-0.02, 0.5, 0.)).unwrap();
        assert!((sample.velocity.x + 0.5 * angle).abs() < 1e-5);
    }
    #[test]
    fn swept_spheres_and_moving_planes() {
        let mut p = Project::default();
        p.simulation=Some(std::sync::Arc::new(serde_json::from_value(serde_json::json!({
            "emitters":[{"name":"probe"}],"colliders":[{"shape":"sphere","center":[0,0,0],"radius":0.04},
            {"shape":"water","center":[0,-1,0],"velocity":[0,0.1,0]}]
        })).unwrap()));
        let w = World::build(&p, 2).unwrap();
        let h = w.sweep(Vec3::X * 8., Vec3::X * (-8.), 0.01).unwrap();
        assert!((h.position.x - 0.05).abs() < 1e-5 && h.normal.x > 0.99);
        let h = w
            .sweep(Vec3::new(3., 0., 0.), Vec3::new(3., -2., 0.), 0.1)
            .unwrap();
        assert!(h.water && h.collider == 1 && (h.t - 0.8 / 2.1).abs() < 0.0001);
        assert!(w.sample(Vec3::ZERO).0 < 0.);
    }
    #[test]
    fn subframe_motion_and_mesh_transform() -> Result<(), String> {
        let mut p = Project::default();
        let mut m = crate::mesh::Mesh::load(std::path::Path::new("tests/wall.obj"), 30)?;
        m.base.offset = [0., 0.36, 0.];
        m.base.scale = 1.;
        p.insert_mesh(m, false)?;
        for shape in ["mesh", "plane"] {
            p.simulation=Some(std::sync::Arc::new(serde_json::from_value(serde_json::json!({
                "emitters":[{"name":"probe"}],"colliders":[{"shape":shape,"normal":[0,0,1],"rotation":[0,90,0],
                  "center":[0.12,0,0],"velocity":[0.04,0,0]}]
            })).unwrap()));
            let w = World::build(&p, 2)?;
            if shape == "mesh" {
                assert!(w.query_cost() >= 3);
                let mut budget = 1;
                assert!(w.nearest_bounded(Vec3::ZERO, &mut budget).is_err());
                let at = w.nearest(Vec3::new(0.12, 0.18, 0.)).unwrap();
                assert!(
                    (at.distance - 0.08).abs() < 1e-5
                        && at.normal.x < -0.999
                        && (at.velocity.x - 0.04).abs() < 1e-5
                );
            }
            let h = w
                .sweep_from(
                    Vec3::new(0.2, 0.18, 0.),
                    Vec3::new(0.1, 0.18, 0.),
                    0.005,
                    0.5,
                )
                .unwrap();
            assert!((h.t - 0.015 / 0.12).abs() < 1e-4, "{shape} {h:?}");
            assert!(h.normal.x > 0.999 && (h.velocity.x - 0.04).abs() < 1e-6);
            assert!(w.sweep_from(Vec3::X, Vec3::ZERO, 0.005, 1.).is_none());
        }
        Ok(())
    }
    #[test]
    fn closed_mesh_distance_and_grazing() {
        let a = Vec3::ZERO;
        let b = Vec3::X;
        let c = Vec3::Y;
        let (pt, w) = closest(Vec3::new(0.8, 0.8, 0.2), a, b, c);
        assert!(pt.distance(Vec3::splat(0.5) * Vec3::new(1., 1., 0.)) < 1e-5);
        assert_eq!(pt, a * w.x + b * w.y + c * w.z);
    }
}
