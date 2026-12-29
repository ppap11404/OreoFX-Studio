// SPDX-License-Identifier: GPL-3.0-only
//! Deterministic Voronoi fracture of an animated mesh sample. Clip polygons
//! against pairwise site bisectors and close each connected edge loop. Fragments
//! retain their actual surface and cut triangles inside the project.
use crate::{
    colliders::Collider,
    fx_render::{Kind, Material, Renderer},
    project::Project,
    simulation::{Emitter, System},
};
use glam::Vec3;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
type Res<T> = Result<T, String>;
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub triangles: Vec<[[f32; 3]; 3]>,
    pub outer: usize,
    #[serde(default)]
    pub bend: f32,
}
impl Part {
    pub fn valid(&self) -> bool {
        self.bend.abs() <= 1.
            && !self.triangles.is_empty()
            && self.outer <= self.triangles.len()
            && self
                .triangles
                .iter()
                .flatten()
                .flatten()
                .all(|v| v.abs() <= 4.)
    }
}
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Matter {
    #[default]
    Concrete,
    Metal,
    Glass,
}
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Plan {
    pub name: String,
    pub slot: Option<usize>,
    pub frame: usize,
    pub start: usize,
    pub seed: u32,
    pub parts: usize,
    pub center: [f32; 3],
    pub half: [f32; 3],
    pub impact: Option<[f32; 3]>,
    pub material: Matter,
    pub power: f32,
    pub lift: f32,
    pub gravity: f32,
    pub strength: f32,
    pub deform: f32,
    pub delay: usize,
    pub secondary: bool,
    pub smoke: bool,
    pub floor: f32,
    pub life: usize,
    pub intact: bool,
}
impl Default for Plan {
    fn default() -> Self {
        Self {
            name: "debris".into(),
            slot: None,
            frame: 0,
            start: 0,
            seed: 9423,
            parts: 32,
            center: [0., -0.105, 0.],
            half: [0.32, 0.25, 0.32],
            impact: None,
            material: Matter::Concrete,
            power: 0.058,
            lift: 0.032,
            gravity: 0.0035,
            strength: 0.08,
            deform: 0.22,
            delay: 4,
            secondary: true,
            smoke: true,
            floor: -0.37,
            life: 64,
            intact: false,
        }
    }
}
#[derive(Clone)]
struct Polygon {
    points: Vec<Vec3>,
    neighbor: Option<usize>,
}
struct Chunk {
    part: Part,
    center: Vec3,
    radius: f32,
    bonds: BTreeMap<usize, f32>,
    escaped: usize,
}
struct Rand(u32);
impl Rand {
    fn unit(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.0 >> 8) as f32 / 16777216.
    }
}
fn plane_clip(polygons: &mut Vec<Polygon>, n: Vec3, w: f32, tag: usize, eps: f32) -> usize {
    let mut edges = vec![];
    let mut next = Vec::with_capacity(polygons.len());
    for poly in polygons.drain(..) {
        let mut points = Vec::with_capacity(poly.points.len() + 1);
        let mut prev = *poly.points.last().unwrap();
        let mut d0 = n.dot(prev) - w;
        let mut crossings = vec![];
        for &pt in &poly.points {
            let d1 = n.dot(pt) - w;
            if (d0 <= 0.) != (d1 <= 0.) {
                let q = prev.lerp(pt, d0 / (d0 - d1));
                points.push(q);
                crossings.push(q);
            }
            if d1 <= 0. {
                points.push(pt)
            }
            prev = pt;
            d0 = d1;
        }
        for edge in crossings.chunks_exact(2) {
            if edge[0].distance_squared(edge[1]) > eps * eps {
                edges.push([edge[0], edge[1]]);
            }
        }
        points.dedup_by(|a, b| a.distance_squared(*b) <= eps * eps);
        if points.len() > 2 {
            next.push(Polygon {
                points,
                neighbor: poly.neighbor,
            });
        }
    }
    // Spatial hashing joins edges without the O(N^2) walk on detailed input meshes.
    let bin = |p: Vec3| (p / (eps * 4.)).round().as_ivec3();
    let mut table: BTreeMap<[i32; 3], Vec<(usize, usize)>> = BTreeMap::new();
    for (idx, e) in edges.iter().enumerate() {
        for j in 0..2 {
            table
                .entry(bin(e[j]).to_array())
                .or_default()
                .push((idx, j));
        }
    }
    let mut used = vec![false; edges.len()];
    let mut open = 0;
    for (idx, [a, b]) in edges.iter().copied().enumerate() {
        if used[idx] {
            continue;
        }
        used[idx] = true;
        let mut ring = vec![a, b];
        let mut current = b;
        while a.distance_squared(current) > eps * eps * 16. {
            let xyz = bin(current);
            let mut found = None;
            'find: for dx in [0, -1, 1] {
                for dy in [0, -1, 1] {
                    for dz in [0, -1, 1] {
                        if let Some(q) = table.get(&[xyz.x + dx, xyz.y + dy, xyz.z + dz]) {
                            for &(id, k) in q {
                                if !used[id]
                                    && edges[id][k].distance_squared(current) < eps * eps * 16.
                                {
                                    found = Some((id, k));
                                    break 'find;
                                }
                            }
                        }
                    }
                }
            }
            let Some((id, k)) = found else { break };
            used[id] = true;
            current = edges[id][1 - k];
            ring.push(current);
        }
        if a.distance_squared(current) > eps * eps * 16. {
            open += 1;
            continue;
        }
        ring.pop();
        if ring.len() < 3 {
            continue;
        }
        let area = ring
            .iter()
            .zip(ring.iter().cycle().skip(1))
            .map(|(a, b)| a.cross(*b))
            .sum::<Vec3>();
        if area.dot(n) < 0. {
            ring.reverse()
        }
        next.push(Polygon {
            points: ring,
            neighbor: Some(tag),
        });
    }
    *polygons = next;
    open
}
fn block(center: Vec3, half: Vec3) -> Vec<Polygon> {
    let mut v = vec![];
    for i in 0..3 {
        for k in [-1., 1.] {
            let mut n = Vec3::ZERO;
            let mut a = n;
            let mut b = n;
            n[i] = k;
            a[(i + 1) % 3] = k;
            b[(i + 2) % 3] = 1.;
            let points = [n + a + b, n - a + b, n - a - b, n + a - b]
                .map(|v| center + half * v)
                .to_vec();
            v.push(Polygon {
                points,
                neighbor: None,
            })
        }
    }
    v
}
fn build_cell(source: &[Polygon], sites: &[Vec3], i: usize, o: &Plan, size: f32) -> Option<Chunk> {
    let seed = sites[i];
    let mut poly = source.to_vec();
    let mut order: Vec<_> = (0..sites.len()).filter(|j| *j != i).collect();
    order.sort_by(|a, b| {
        sites[*a]
            .distance_squared(seed)
            .total_cmp(&sites[*b].distance_squared(seed))
    });
    let mut open = 0;
    let eps = size * 0.000002;
    for j in order {
        let axis = sites[j] - seed;
        let n = axis.normalize_or_zero();
        if n == Vec3::ZERO {
            continue;
        }
        let w = n.dot((seed + sites[j]) * 0.5);
        if !poly
            .iter()
            .flat_map(|f| &f.points)
            .any(|v| n.dot(*v) > w + eps)
        {
            continue;
        }
        open += plane_clip(&mut poly, n, w, j, eps);
        if poly.is_empty() {
            return None;
        }
    }
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    for v in poly.iter().flat_map(|f| &f.points) {
        lo = lo.min(*v);
        hi = hi.max(*v)
    }
    let center = (lo + hi) * 0.5;
    let radius = center.distance(hi);
    if !radius.is_finite() || radius < eps {
        return None;
    }
    let mut triangles = vec![];
    let mut bonds = BTreeMap::new();
    let mut outer = 0;
    let deform = if o.material == Matter::Metal {
        o.deform
    } else {
        0.
    };
    // The cells must assemble into the original unbroken surface. Only
    // released pieces are bent, gradually, by the renderer.
    let bend = deform * (i as f32 * 3.37).cos();
    let normalize = |v: Vec3| ((v - center) / radius).to_array();
    for poly in poly {
        let a = poly.points[0];
        for pair in poly.points[1..].windows(2) {
            let area = (pair[0] - a).cross(pair[1] - a).length() * 0.5;
            if area < eps * eps {
                continue;
            }
            triangles.push([a, pair[0], pair[1]].map(normalize));
            if let Some(j) = poly.neighbor {
                *bonds.entry(j).or_insert(0.) += area
            } else {
                outer += 1
            }
        }
    }
    if triangles.is_empty() {
        return None;
    }
    Some(Chunk {
        part: Part {
            triangles,
            outer,
            bend,
        },
        center,
        radius,
        bonds,
        escaped: open,
    })
}
fn mesh_source(p: &Project, o: &Plan) -> Res<Vec<Polygon>> {
    if let Some(slot) = o.slot {
        let m = p.scene.all().nth(slot).ok_or("Unknown mesh slot")?;
        let pose = m.pose(o.frame).transform();
        let g = m.geometry(o.frame, p.fps);
        if g.faces.len().saturating_mul(o.parts) > 2_500_000 {
            return Err("Fracture budget exceeds 2.5M face/site pairs. Simplify the source or reduce parts.".into());
        }
        Ok(g.faces
            .iter()
            .map(|f| Polygon {
                points: f.map(|i| pose(g.vertices[i as usize])).to_vec(),
                neighbor: None,
            })
            .collect())
    } else {
        Ok(block(Vec3::from(o.center), Vec3::from(o.half)))
    }
}

pub fn apply(p: &mut Project, o: Plan, active: &mut dyn FnMut() -> bool) -> Res<Value> {
    if !(2..=192).contains(&o.parts)
        || o.frame >= p.frames
        || o.start >= p.frames
        || o.delay > 24
        || o.life < 2
        || o.life > 20480
        || !(0.0..=1.).contains(&o.strength)
        || !(0.0..=1.).contains(&o.deform)
        || !(0.0..=2.).contains(&o.power)
        || o.gravity.abs() > 0.5
        || o.lift.abs() > 1.
        || o.floor.abs() > 16.
        || o.center
            .iter()
            .chain(o.impact.iter().flatten())
            .any(|v| v.abs() > 16.)
        || o.half.iter().any(|v| !(0.001..=8.).contains(v))
    {
        return Err("Invalid fracture parameters".into());
    }
    let source = mesh_source(p, &o)?;
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    for v in source.iter().flat_map(|f| &f.points) {
        lo = lo.min(*v);
        hi = hi.max(*v)
    }
    let size = (hi - lo).max_element();
    if !size.is_finite() || size <= 1e-6 {
        return Err("Degenerate fracture mesh".into());
    }
    let impact = o.impact.map(Vec3::from).unwrap_or((hi + lo) * 0.5);
    let mut rng = Rand(o.seed);
    let mut sites = vec![];
    for i in 0..o.parts {
        let q = if o.material == Matter::Glass {
            let angle = i as f32 * 2.3999631;
            let x = ((i as f32 + 0.3) / o.parts as f32).sqrt();
            Vec3::new(
                0.5 + 0.51 * angle.cos() * x,
                0.5 + 0.51 * angle.sin() * x,
                0.5 + rng.unit() * 0.01,
            )
        } else {
            Vec3::new(rng.unit(), rng.unit(), rng.unit())
        };
        let pos = lo + (hi - lo) * q;
        sites.push(if i % 5 == 0 {
            pos.lerp(impact.clamp(lo, hi), 0.45)
        } else {
            pos
        });
    }
    let mut result = vec![];
    let mut total = 0usize;
    let mut open = 0;
    for i in 0..sites.len() {
        if !active() {
            return Err("Fracture cancelled".into());
        }
        if let Some(chunk) = build_cell(&source, &sites, i, &o, size) {
            total += chunk.part.triangles.len();
            open += chunk.escaped;
            if total > 250_000 {
                return Err("Fracture exceeds 250,000 triangles".into());
            }
            result.push((i, chunk))
        }
    }
    let count = result.len();
    if count < 2 {
        return Err("Source had no separable fragments".into());
    }
    // The cut face area is the structural bond. Propagate travel time from the
    // closest piece and delay the release of well-supported interior cells.
    let key = result
        .iter()
        .min_by(|a, b| {
            a.1.center
                .distance(impact)
                .total_cmp(&b.1.center.distance(impact))
        })
        .unwrap()
        .0;
    let mut times = vec![f32::INFINITY; sites.len()];
    times[key] = 0.;
    let mut processed = BTreeSet::new();
    let mut bonds = 0;
    for _ in 0..count {
        let Some((i, c)) = result
            .iter()
            .filter(|(i, _)| !processed.contains(i))
            .min_by(|a, b| times[a.0].total_cmp(&times[b.0]))
        else {
            break;
        };
        processed.insert(*i);
        if !times[*i].is_finite() {
            times[*i] = c.center.distance(impact) / size;
        }
        for (&j, area) in &c.bonds {
            if *i < j {
                bonds += 1
            }
            let resistance = (area / (c.radius * c.radius)).min(2.);
            times[j] = times[j].min(
                times[*i] + sites[*i].distance(sites[j]) / size * (1. + resistance * o.strength),
            );
        }
    }
    let high = times
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .fold(0.001f32, f32::max);
    let mut groups: BTreeMap<usize, Vec<Chunk>> = BTreeMap::new();
    for (i, c) in result {
        let dt = (o.delay as f32 * (times[i] / high)).round() as usize;
        groups.entry(dt).or_default().push(c);
    }
    let sys = Arc::make_mut(
        p.simulation
            .get_or_insert_with(|| Arc::new(System::default())),
    );
    let mut names = vec![];
    let mut timeline = vec![];
    if !sys.colliders.iter().any(|c| {
        let [x, y, z] = c.rotation.map(f32::to_radians);
        let n = glam::Quat::from_euler(glam::EulerRot::YXZ, y, x, z)
            * Vec3::from(c.normal).normalize_or_zero();
        c.shape == crate::colliders::Shape::Plane
            && n.y > 0.9999
            && (c.origin()[1] - o.floor).abs() < 0.0001
            && c.marker.is_empty()
            && c.start <= o.start
            && c.end.is_none()
            && c.velocity == [0.; 3]
            && !c.water
    }) {
        sys.colliders.push(Collider {
            center: Some([0., o.floor, 0.]),
            ..Default::default()
        });
    }
    let mut add = vec![];
    for (delay, cells) in groups {
        let t = o.start + delay;
        if t >= p.frames {
            return Err("Fracture extends beyond project: extend timeline first".into());
        }
        let label = format!("{}_{}", o.name, delay);
        let (color, metal, roughness, bounce) = match o.material {
            Matter::Metal => ([0.36, 0.38, 0.41, 1.], 0.8, 0.27, 0.48),
            Matter::Glass => ([0.47, 0.83, 1., 0.58], 0.25, 0.12, 0.25),
            Matter::Concrete => ([0.35, 0.29, 0.225, 1.], 0.05, 0.89, 0.27),
        };
        let mut points = vec![];
        let mut velocities = vec![];
        let mut sizes = vec![];
        let mut parts = vec![];
        for c in cells {
            let outward = (c.center - impact).normalize_or_zero();
            let resistance =
                (c.bonds.values().sum::<f32>() / (c.radius * c.radius * 8.)).clamp(0., 1.);
            let power = o.power * (0.58 + rng.unit() * 0.72) * (1. - o.strength * resistance);
            let v = outward * power + Vec3::Y * o.lift * (0.72 + 0.52 * rng.unit());
            points.push(c.center.to_array());
            velocities.push(v.to_array());
            sizes.push(c.radius);
            parts.push(c.part)
        }
        let mat = Material {
            illuminate: 1.,
            roughness,
            metal,
            rim: if o.material == Matter::Glass {
                2.2
            } else {
                0.05
            },
            turbulence: 0.18,
            distortion: if o.material == Matter::Glass {
                0.16
            } else {
                0.
            },
            ..Default::default()
        };
        let renderer = Renderer {
            kind: Kind::Mesh,
            fragments: Some(Arc::new(parts)),
            fade_out: 0.27,
            material: mat,
            ..Default::default()
        };
        let mut e = Emitter {
            name: label.clone(),
            count: points.len() as u32,
            points,
            sizes,
            color,
            renderers: vec![renderer],
            life: o.life as f32,
            start: t,
            seed: o.seed.wrapping_add(delay as u32),
            ..Default::default()
        };
        if o.intact && t > 0 {
            let mut still = e.clone();
            still.start = 0;
            still.life = t as f32;
            still.name = format!("{label}_hold");
            still.renderers[0].fade_out = 0.;
            if let Some(f) = still.renderers[0].fragments.as_mut() {
                for part in Arc::make_mut(f) {
                    part.bend = 0.;
                }
            }
            add.push(still)
        }
        e.velocities = velocities;
        e.collide = true;
        e.bounce = bounce;
        e.friction = 0.35;
        e.gravity[1] = -o.gravity;
        e.drag = 0.018;
        e.collision_radius = (e.sizes.iter().copied().sum::<f32>() / e.count as f32) * 0.39;
        e.spawn=serde_json::from_value(json!([{"op":"set","target":"spin","value":"vec3(rand(-0.31,0.31),rand(-0.25,0.25),rand(-0.18,0.18))"}])).map_err(|e|e.to_string())?;
        timeline.push(json!({"frame":t,"emitter":label,"count":e.count}));
        names.push(label.clone());
        add.push(e);
        if o.secondary {
            let q = json!({"name":format!("{label}_chips"),"on":"collision","source":label,"count":3,"life":14,
                "shape":"hemisphere","size":0.013,"size_spread":0.6,"speed":0.016,"speed_spread":0.63,"gravity":[0,-0.0018,0],
                "color":color,"spin":[0.29,0.41,0.33],"renderers":[{"kind":"mesh","primitive":"shard","fade_out":0.6,"material":{"illuminate":1}}]});
            add.push(serde_json::from_value(q).map_err(|e| e.to_string())?)
        }
        if o.smoke {
            let q = json!({"name":format!("{label}_powder"),"on":"collision","source":label,"count":2,"life":21,
                "shape":"hemisphere","size":0.035,"size_spread":0.4,"speed":0.009,"drag":0.11,
                "color":[0.32,0.25,0.16,0.3],"update":[{"op":"add","target":"size","value":0.0035}],
                "renderers":[{"kind":"volume","steps":6,"fade_out":0.9,"material":{"turbulence":1.3,"illuminate":1}}]});
            add.push(serde_json::from_value(q).map_err(|e| e.to_string())?)
        }
    }
    sys.emitters.extend(add);
    let compiled = crate::simulation::compile(sys)?;
    Ok(
        json!({"parts":count,"triangles":total,"connections":bonds,"open_sections":open,
        "emitters":names,"timeline":timeline,"material":o.material,"compiled":compiled,
        "note":if open>0{"Open mesh section(s): boundary edges are preserved without fabricated caps."}else{"Sections closed."}}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clipped_volume_and_closed_cuts() {
        let src = block(Vec3::ZERO, Vec3::ONE);
        let sites = [-Vec3::X * 0.5, Vec3::X * 0.5];
        let mut volume = 0.;
        for i in 0..2 {
            let q = build_cell(&src, &sites, i, &Plan::default(), 2.).unwrap();
            assert_eq!(q.escaped, 0);
            assert!((q.bonds[&(1 - i)] - 4.).abs() < 0.001);
            for f in &q.part.triangles {
                let [a, b, c] = f.map(|v| Vec3::from(v) * q.radius + q.center);
                volume += a.dot(b.cross(c)) / 6.;
            }
        }
        assert!((volume - 8.).abs() < 0.001);
    }
    #[test]
    fn intact_metal_bends_only_after_release_and_floor_matches() {
        let mut p = Project::default();
        let mut s = System::default();
        s.colliders.push(Collider {
            center: Some([0., -1., 0.]),
            ..Default::default()
        });
        p.simulation = Some(Arc::new(s));
        let o = Plan {
            start: 5,
            material: Matter::Metal,
            intact: true,
            parts: 7,
            ..Default::default()
        };
        apply(&mut p, o, &mut || true).unwrap();
        let sys = p.simulation.unwrap();
        assert_eq!(sys.colliders.len(), 2);
        let mut count = (0, 0);
        for e in &sys.emitters {
            if let Some(parts) = &e.renderers[0].fragments {
                if e.name.ends_with("_hold") {
                    assert!(parts.iter().all(|p| p.bend == 0.));
                    count.0 += parts.len();
                } else {
                    assert!(parts.iter().any(|p| p.bend.abs() > 0.00001));
                    count.1 += parts.len();
                }
            }
        }
        assert_eq!(count, (7, 7));
    }
    #[test]
    fn fracture_produces_replayable_gravity_and_chips() {
        let mut p = Project::default();
        let plan = Plan {
            parts: 13,
            delay: 3,
            ..Default::default()
        };
        let result = apply(&mut p, plan.clone(), &mut || true).unwrap();
        assert_eq!(result["parts"], 13);
        assert_eq!(result["open_sections"], 0);
        let mut q = Project::default();
        apply(&mut q, plan, &mut || true).unwrap();
        assert_eq!(p.simulation, q.simulation);
        assert!(p.valid());
    }
}
