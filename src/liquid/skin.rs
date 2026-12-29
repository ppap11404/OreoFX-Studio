// SPDX-License-Identifier: GPL-3.0-only
//! Surface nets over a particle kernel field. No camera dependencies. Only
//! intersected cells produce vertices. The same surface feeds sprites and GLB.
use super::{
    solver::{Phase, World},
    *,
};
use serde_json::json;
pub struct Skin {
    pub pos: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    pub faces: Vec<[u32; 3]>,
    pub dx: f32,
}
const EDGES: [(usize, usize); 12] = [
    (0, 1),
    (0, 2),
    (0, 4),
    (1, 3),
    (1, 5),
    (2, 3),
    (2, 6),
    (4, 5),
    (4, 6),
    (3, 7),
    (5, 7),
    (6, 7),
];
fn corner(i: usize) -> Vec3 {
    Vec3::new((i & 1) as f32, ((i >> 1) & 1) as f32, ((i >> 2) & 1) as f32)
}
impl Skin {
    pub(super) fn build(
        w: &World,
        n: usize,
        strength: f32,
        bubbles: bool,
        barrier: Option<Barrier<'_>>,
    ) -> Self {
        let mut out = Self {
            pos: vec![],
            normals: vec![],
            faces: vec![],
            dx: 0.,
        };
        let mut lo = Vec3::splat(1e5);
        let mut hi = Vec3::splat(-1e5);
        let filter = |d: &&solver::Drop| {
            d.phase == if bubbles { Phase::Bubble } else { Phase::Water }
                && !barrier.is_some_and(|barrier| barrier.blocks(d.p))
        };
        let mut largest = 0.018f32;
        for d in w.drops.iter().filter(filter) {
            lo = lo.min(d.p);
            hi = hi.max(d.p);
            largest = largest.max(d.r)
        }
        if hi.x < lo.x {
            return out;
        }
        let padding = largest * 3.2;
        let dx = ((hi - lo).max_element() + 2. * padding).max(0.6) / (n - 8) as f32;
        out.dx = dx;
        let origin = lo - Vec3::splat(padding + dx * 4.);
        let dims = ((hi + Vec3::splat(padding) - origin) / dx)
            .ceil()
            .as_uvec3()
            + glam::UVec3::splat(4);
        let [sx, sy, sz] = dims.to_array().map(|q| (q as usize).min(n));
        let slab = sx * sy;
        let mut density = vec![0f32; slab * sz];
        let mut active = Vec::new();
        let power = strength.clamp(0.02, 3.);
        for d in w.drops.iter().filter(filter) {
            let o = (d.p - origin) / dx;
            let r = (d.r / dx * (2.05 + 0.4 * power)).clamp(1.46, 5.5);
            let t = 1. / r.powi(2);
            let a = (o - r).floor().max(Vec3::ONE).as_uvec3();
            let b = (o + r)
                .ceil()
                .min(Vec3::new(sx as f32, sy as f32, sz as f32) - 2.)
                .as_uvec3();
            let m = (d.r / dx * 2.05).clamp(0.13, 1.)
                * (0.69 + power * 0.38)
                * ((d.life - d.age) / 7.).clamp(0., 1.);
            for z in a.z..=b.z {
                let az = 1. - (o.z - z as f32).powi(2) * t;
                for y in a.y..=b.y {
                    let ay = az - (o.y - y as f32).powi(2) * t;
                    if ay <= 0. {
                        continue;
                    }
                    let base = slab * z as usize + sx * y as usize;
                    for x in a.x..=b.x {
                        let w = ay - (o.x - x as f32).powi(2) * t;
                        if w <= 0. {
                            continue;
                        }
                        if barrier.is_some_and(|barrier| {
                            barrier.blocks(origin + Vec3::new(x as f32, y as f32, z as f32) * dx)
                        }) {
                            continue;
                        }
                        let i = base + x as usize;
                        let d = &mut density[i];
                        let old = *d;
                        *d += w * w * w * m;
                        if old < 0.43 && *d >= 0.43 {
                            active.push(i as u32)
                        }
                    }
                }
            }
        }
        let delta = [0, 1, sx, sx + 1, slab, slab + 1, slab + sx, slab + sx + 1];
        let mut corners = Vec::with_capacity(active.len() * 4);
        for &k in &active {
            for a in delta {
                corners.push(k - a as u32)
            }
        }
        corners.sort_unstable();
        corners.dedup();
        let mut lookup = vec![0u32; density.len()];
        let mut quads = Vec::new();
        for &index in &corners {
            let i = index as usize;
            let value = delta.map(|k| density[i + k] - 0.43);
            if value.iter().all(|&x| x >= 0.) {
                continue;
            }
            let mut center = Vec3::ZERO;
            let mut count = 0;
            for (a, b) in EDGES {
                if (value[a] < 0.) != (value[b] < 0.) {
                    center += corner(a).lerp(corner(b), value[a] / (value[a] - value[b]));
                    count += 1;
                }
            }
            if count == 0 {
                continue;
            }
            let coord = Vec3::new((i % sx) as f32, (i / sx % sy) as f32, (i / slab) as f32);
            out.pos.push(origin + (coord + center / count as f32) * dx);
            lookup[i] = out.pos.len() as u32;
            for (a, b, c) in [(1, sx, slab), (2, slab, 1), (4, 1, sx)] {
                if (value[0] < 0.) != (value[a] < 0.) {
                    let (left, right) = if value[0] >= 0. { (b, c) } else { (c, b) };
                    quads.push([
                        index,
                        index - left as u32,
                        index - (left + right) as u32,
                        index - right as u32,
                    ])
                }
            }
        }
        out.normals.resize(out.pos.len(), Vec3::ZERO);
        for q in quads {
            let k = q.map(|i| lookup[i as usize]);
            if k.contains(&0) {
                continue;
            }
            let [a, b, c, d] = k.map(|i| i - 1);
            for [x, y, z] in [[a, b, c], [a, c, d]] {
                let [i, j, k] = [x, y, z].map(|v| v as usize);
                let face = (out.pos[j] - out.pos[i]).cross(out.pos[k] - out.pos[i]);
                if face.length_squared() < 1e-19 {
                    continue;
                }
                for u in [i, j, k] {
                    out.normals[u] += face
                }
                out.faces.push([x, y, z]);
            }
        }
        for n in &mut out.normals {
            *n = n.try_normalize().unwrap_or(Vec3::Y)
        }
        out
    }
    pub fn bytes(&self, ext: &str, e: &Liquid) -> Result<Vec<u8>, String> {
        if self.faces.is_empty() {
            return Err("当前帧没有可重建的液面，请换一帧或切换气泡相".into());
        }
        if ext == "obj" {
            use std::io::Write;
            let mut b = Vec::new();
            for p in &self.pos {
                writeln!(b, "v {} {} {}", p.x, p.y, p.z).unwrap()
            }
            for n in &self.normals {
                writeln!(b, "vn {} {} {}", n.x, n.y, n.z).unwrap()
            }
            for k in &self.faces {
                let [a, b1, c] = k.map(|i| i + 1);
                writeln!(b, "f {a}//{a} {b1}//{b1} {c}//{c}").unwrap()
            }
            return Ok(b);
        }
        if ext != "glb" {
            return Err("请选择 .glb 或 .obj".into());
        }
        let mut bin = Vec::new();
        let mut lo = Vec3::splat(1e5);
        let mut hi = -lo;
        for p in &self.pos {
            lo = lo.min(*p);
            hi = hi.max(*p);
            bin.extend_from_slice(bytemuck::bytes_of(&p.to_array()))
        }
        let len = bin.len();
        for n in &self.normals {
            bin.extend_from_slice(bytemuck::bytes_of(&n.to_array()))
        }
        bin.extend_from_slice(bytemuck::cast_slice(&self.faces));
        let [r, g, b] = e.color.map(|c| (c as f32 / 255.).powf(2.2));
        let mut doc=serde_json::to_vec(&json!({
        "asset":{"version":"2.0","generator":concat!("Oreo Workbench ",env!("CARGO_PKG_VERSION")," / surface nets")},"scene":0,
        "scenes":[{"nodes":[0]}],"nodes":[{"mesh":0,"name":"Liquid surface"}],
        "meshes":[{"primitives":[{"attributes":{"POSITION":0,"NORMAL":1},"indices":2,"material":0}]}],
        "materials":[{"doubleSided":true,"alphaMode":"BLEND","pbrMetallicRoughness":{"baseColorFactor":[r,g,b,e.opacity.clamp(0.1,1.)],"metallicFactor":0.,"roughnessFactor":0.16}}],
        "buffers":[{"byteLength":bin.len()}],
        "bufferViews":[{"buffer":0,"byteOffset":0,"byteLength":len},{"buffer":0,"byteOffset":len,"byteLength":len},{"buffer":0,"byteOffset":2*len,"byteLength":self.faces.len()*12}],
        "accessors":[{"bufferView":0,"componentType":5126,"count":self.pos.len(),"type":"VEC3","min":lo.to_array(),"max":hi.to_array()},
             {"bufferView":1,"componentType":5126,"count":self.normals.len(),"type":"VEC3"},
             {"bufferView":2,"componentType":5125,"count":self.faces.len()*3,"type":"SCALAR"}]
      })).map_err(|e|e.to_string())?;
        while doc.len() % 4 != 0 {
            doc.push(b' ')
        }
        let mut glb = b"glTF".to_vec();
        glb.extend(2u32.to_le_bytes());
        glb.extend(((28 + doc.len() + bin.len()) as u32).to_le_bytes());
        for (id, v) in [(b"JSON", doc), (b"BIN\0", bin)] {
            glb.extend((v.len() as u32).to_le_bytes());
            glb.extend(id);
            glb.extend(v)
        }
        Ok(glb)
    }
}
pub(crate) fn extract(
    p: &Project,
    id: u32,
    frame: usize,
    n: usize,
    bubbles: bool,
) -> Result<(Skin, Liquid), String> {
    if !(40..=192).contains(&n) {
        return Err("网格分辨率 40..192".into());
    }
    let layer = p.stack.layer(id).ok_or("缺少液体图层")?;
    let Content::Liquid(e) = &layer.content else {
        return Err("需要液体图层".into());
    };
    let s = &layer.strip;
    if frame < s.start || frame > s.last(p.frames) {
        return Err("当前时间不在液体图层范围内".into());
    }
    let (target, fraction) = display_clock(s, frame, p.layer_source_length(id));
    let input = Inputs::new(e, s, p);
    let mut w = World::new(e, s.seed);
    let mut scratch = Scratch::default();
    let mut binding = binding::Binding::new(&input);
    for i in 0..=target {
        binding.advance(&mut w, &e.at(i), s, p.fps, &mut scratch)?
    }
    if fraction > 0.0001 {
        let mut next = w.clone();
        binding.advance(&mut next, &e.at(target + 1), s, p.fps, &mut scratch)?;
        w = interpolate(&w, &next, fraction);
    }
    let barrier = binding
        .occupancy(
            s.start + s.source_time(frame, p.layer_source_length(id)),
            p.fps,
        )?
        .map(|mask| Barrier {
            mask,
            model: s.pose_at(s.local(frame)).particle_model(),
        });
    let skin = Skin::build(&w, n, e.hydro.sheet.max(0.75), bubbles, barrier);
    Ok((skin, e.at(target)))
}
