// SPDX-License-Identifier: GPL-3.0-only

//! Mesh assets are embedded once per project and shared across undo and render jobs.
use glam::{EulerRot, Quat, Vec3};
use serde::{Deserialize, Serialize};
use std::{path::Path, sync::Arc};
mod abc;
mod glb;
pub type Point = [f32; 3];
pub const ORIGIN: Point = [0., -0.36, 0.];
const LIMIT: usize = 200_000;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Scene {
    pub faces: usize,
    pub reverse: bool,
    pub view: usize,
    pub focus: f32,
    pub pitch: f32,
    pub wire: bool,
    pub collider: Option<Collider>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub others: Vec<Collider>,
}
impl Default for Scene {
    fn default() -> Self {
        Self {
            faces: 1,
            reverse: false,
            view: 0,
            focus: 0.,
            pitch: 0.,
            wire: true,
            collider: None,
            others: vec![],
        }
    }
}
impl Scene {
    pub fn empty(&self) -> bool {
        self == &Self::default()
    }
    pub fn angle(&self) -> f32 {
        self.view as f32 * 360. / self.faces as f32 * if self.reverse { -1. } else { 1. }
    }
    pub fn all(&self) -> impl Iterator<Item = &Collider> {
        self.collider.iter().chain(self.others.iter())
    }
    pub fn enabled(&self) -> impl Iterator<Item = &Collider> {
        self.all().filter(|c| c.enabled)
    }
    pub fn insert(&mut self, c: Collider, append: bool) -> Result<(), String> {
        if append && self.others.len() >= 7 {
            return Err("最多支持 8 个网格".into());
        }
        if let Some(old) = self.collider.replace(c)
            && append
        {
            self.others.push(old)
        }
        Ok(())
    }
    pub fn select(&mut self, i: usize) -> Result<(), String> {
        if i > self.others.len() || self.collider.is_none() {
            return Err("Unknown mesh slot".into());
        }
        if i != 0 {
            std::mem::swap(self.collider.as_mut().unwrap(), &mut self.others[i - 1])
        }
        Ok(())
    }
    pub fn remove(&mut self) {
        self.collider = self.others.pop();
    }
    pub fn valid(&self) -> bool {
        self.others.len() <= 7
            && (self.others.is_empty() || self.collider.is_some())
            && self.others.iter().all(Collider::valid)
            && matches!(self.faces, 1 | 8 | 16 | 32)
            && self.view < self.faces
            && (0.0..=1.).contains(&self.focus)
            && (-30.0..=90.).contains(&self.pitch)
            && self.collider.as_ref().is_none_or(Collider::valid)
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize, Default)]
pub struct Geometry {
    #[serde(with = "packed")]
    pub vertices: Vec<Point>,
    #[serde(with = "packed")]
    pub faces: Vec<[u32; 3]>,
}
mod packed {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use serde::{Deserialize, Deserializer, Serializer};
    use std::io::{Read, Write};
    pub fn serialize<S: Serializer, T: bytemuck::Pod>(v: &[T], s: S) -> Result<S::Ok, S::Error> {
        let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        enc.write_all(bytemuck::cast_slice(v))
            .map_err(serde::ser::Error::custom)?;
        s.serialize_str(&STANDARD.encode(enc.finish().map_err(serde::ser::Error::custom)?))
    }
    pub fn deserialize<'de, D: Deserializer<'de>, T: bytemuck::Pod>(
        d: D,
    ) -> Result<Vec<T>, D::Error> {
        use serde::de::Error;
        let encoded = String::deserialize(d)?;
        let bin = STANDARD.decode(encoded).map_err(D::Error::custom)?;
        let mut bytes = vec![];
        flate2::read::ZlibDecoder::new(&bin[..])
            .take(7200001)
            .read_to_end(&mut bytes)
            .map_err(D::Error::custom)?;
        if bytes.len() > 7200000 || bytes.len() % 12 != 0 {
            return Err(D::Error::custom("网格数据长度异常"));
        }
        Ok(bytes
            .chunks_exact(12)
            .map(bytemuck::pod_read_unaligned)
            .collect())
    }
}
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub name: String,
    pub frames: Vec<Geometry>,
}
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Mesh {
    pub name: String,
    pub clips: Vec<Clip>,
    pub fps: u16,
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pose {
    pub scale: f32,
    pub offset: Point,
    pub rotation: Point,
    pub power: f32,
}
impl Default for Pose {
    fn default() -> Self {
        Self {
            scale: 0.6,
            offset: [0.42, 0.25, 0.],
            rotation: [0.; 3],
            power: 1.,
        }
    }
}
impl Pose {
    fn valid(self) -> bool {
        (0.01..=4.).contains(&self.scale)
            && self.offset.iter().all(|x| x.abs() <= 2.)
            && self.rotation.iter().all(|x| x.abs() <= 3600.)
            && (0.0..=10.).contains(&self.power)
    }
    pub fn transform(self) -> impl Fn(Point) -> Vec3 {
        let [x, y, z] = self.rotation.map(f32::to_radians);
        let q = Quat::from_euler(EulerRot::ZYX, z, y, x);
        let center = Vec3::from(ORIGIN) + Vec3::from(self.offset);
        move |p| center + q * Vec3::from(p) * self.scale
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Role {
    Solid,
    Emit,
    Both,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Collider {
    pub mesh: Arc<Mesh>,
    pub base: Pose,
    pub keys: std::collections::BTreeMap<usize, Pose>,
    pub enabled: bool,
    pub fill: bool,
    pub role: Role,
    pub replace: bool,
    pub clip: usize,
    pub speed: f32,
    pub looping: bool,
    pub start: usize,
}
impl Mesh {
    pub fn load(path: &Path, fps: u16) -> Result<Collider, String> {
        let ext = path.extension().unwrap_or_default().to_ascii_lowercase();
        let clips = if ext == "abc" {
            abc::decode(path, fps)?
        } else {
            if path.metadata().map_err(|e| e.to_string())?.len() > 128 * 1024 * 1024 {
                return Err("模型超过 128 MiB，请先简化碰撞网格".into());
            }
            let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
            match ext.to_str() {
                Some("obj") => {
                    let mut m = Geometry::default();
                    m.obj(std::str::from_utf8(&bytes).map_err(|_| "请使用 UTF-8 OBJ")?)?;
                    vec![Clip {
                        name: "静态".into(),
                        frames: vec![m],
                    }]
                }
                Some("glb") => glb::decode(&bytes, fps)?,
                _ => return Err("请选择 OBJ、GLB 或 ABC 网格".into()),
            }
        };
        let mut mesh = Mesh {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            fps,
            clips,
        };
        mesh.normalize()?;
        Ok(Collider {
            mesh: Arc::new(mesh),
            base: Pose::default(),
            keys: Default::default(),
            enabled: true,
            fill: true,
            role: Role::Solid,
            replace: true,
            clip: 0,
            speed: 1.,
            looping: true,
            start: 0,
        })
    }
    fn normalize(&mut self) -> Result<(), String> {
        // A single origin and scale for every sample, even with varying topology.
        let mut low = Vec3::splat(f32::INFINITY);
        let mut high = -low;
        for g in self.clips.iter().flat_map(|clip| &clip.frames) {
            if !g.valid() {
                return Err("顶点或索引无效".into());
            }
            if !g.faces.is_empty() {
                for &idx in g.faces.iter().flatten() {
                    let p = Vec3::from(g.vertices[idx as usize]);
                    low = low.min(p);
                    high = high.max(p)
                }
                break;
            }
        }
        let size = (high - low).max_element();
        if !size.is_finite() || size <= 0. {
            return Err("未找到有效三角面".into());
        }
        for g in self.clips.iter_mut().flat_map(|clip| &mut clip.frames) {
            for p in &mut g.vertices {
                *p = ((Vec3::from(*p) - low) / size - (high - low) / (size * 2.)).into();
            }
            if !g.valid() {
                return Err("网格变换超出范围".into());
            }
        }
        Ok(())
    }
}
impl Geometry {
    fn valid(&self) -> bool {
        self.limit().is_ok()
            && self
                .faces
                .iter()
                .flatten()
                .all(|&i| (i as usize) < self.vertices.len())
            && self.vertices.iter().flatten().all(|x| x.abs() < 1e10)
    }
    fn obj(&mut self, src: &str) -> Result<(), String> {
        for (n, line) in src.trim_start_matches('\u{feff}').lines().enumerate() {
            let mut s = line.split('#').next().unwrap().split_whitespace();
            let error = || format!("OBJ 第 {} 行顶点或索引无效", n + 1);
            match s.next() {
                Some("v") => {
                    let mut p = [0.; 3];
                    for v in &mut p {
                        *v = s.next().ok_or_else(error)?.parse().map_err(|_| error())?;
                    }
                    self.vertices.push(p);
                }
                Some("f") => {
                    let mut first = 0;
                    let mut prev = 0;
                    let mut count = 0;
                    for token in s {
                        let i = token
                            .split('/')
                            .next()
                            .unwrap()
                            .parse::<i64>()
                            .map_err(|_| error())?;
                        let index = if i < 0 {
                            self.vertices.len() as i64 + i
                        } else {
                            i - 1
                        };
                        if !(0..self.vertices.len() as i64).contains(&index) {
                            return Err(error());
                        }
                        let next = index as u32;
                        if count == 0 {
                            first = next
                        }
                        if count >= 2 {
                            self.faces.push([first, prev, next]);
                            self.limit()?;
                        }
                        prev = next;
                        count += 1;
                    }
                    if count < 3 {
                        return Err(error());
                    }
                }
                _ => {}
            }
            self.limit()?;
        }
        Ok(())
    }
    fn limit(&self) -> Result<(), String> {
        if self.vertices.len() > LIMIT * 3 || self.faces.len() > LIMIT {
            Err("请将碰撞模型简化到 20 万三角面以内".into())
        } else {
            Ok(())
        }
    }
}
impl Collider {
    fn valid(&self) -> bool {
        self.base.valid()
            && self
                .keys
                .iter()
                .all(|(i, p)| *i < crate::project::MAX_FRAMES && p.valid())
            && self.clip < self.mesh.clips.len()
            && self.mesh.fps > 0
            && self.start < crate::project::MAX_FRAMES
            && (0.0..=8.).contains(&self.speed)
            && self
                .mesh
                .clips
                .iter()
                .all(|c| !c.frames.is_empty() && c.frames.iter().all(Geometry::valid))
    }
    pub fn pose(&self, t: usize) -> Pose {
        let Some((&a, &p)) = self.keys.range(..=t).next_back() else {
            return self
                .keys
                .first_key_value()
                .map(|(_, p)| *p)
                .unwrap_or(self.base);
        };
        let Some((&b, &q)) = self.keys.range(t + 1..).next() else {
            return p;
        };
        let k = (t - a) as f32 / (b - a) as f32;
        let mix = |u: f32, v: f32| u + (v - u) * k;
        Pose {
            scale: mix(p.scale, q.scale),
            offset: std::array::from_fn(|i| mix(p.offset[i], q.offset[i])),
            rotation: std::array::from_fn(|i| mix(p.rotation[i], q.rotation[i])),
            power: mix(p.power, q.power),
        }
    }
    pub fn geometry(&self, t: usize, fps: u16) -> &Geometry {
        let frames = &self.mesh.clips[self.clip].frames;
        let i = (t.saturating_sub(self.start) as f64 * self.speed as f64 * self.mesh.fps as f64
            / fps as f64)
            .round() as usize;
        &frames[if self.looping {
            i % frames.len()
        } else {
            i.min(frames.len() - 1)
        }]
    }
    pub fn animated(&self) -> bool {
        self.keys.len() > 1 || self.mesh.clips[self.clip].frames.len() > 1
    }
}
/// Uniform surface sampling. Only the current animated mesh sample is held.
/// Pose changes do not change the area distribution (uniform scale).
#[derive(Default)]
pub(crate) struct SurfaceSampler<'a> {
    last: Option<&'a Geometry>,
    cdf: Vec<f64>,
}
impl<'a> SurfaceSampler<'a> {
    pub(crate) fn sample(
        &mut self,
        geometry: &'a Geometry,
        mut random: impl FnMut() -> f32,
    ) -> Option<(usize, [Vec3; 3], Vec3)> {
        let triangle =
            |idx: usize| geometry.faces[idx].map(|v| Vec3::from(geometry.vertices[v as usize]));
        if self.last.is_none_or(|g| !std::ptr::eq(g, geometry)) {
            self.last = Some(geometry);
            self.cdf.clear();
            let mut total = 0.;
            for i in 0..geometry.faces.len() {
                let [a, b, c] = triangle(i);
                total += (b - a).as_dvec3().cross((c - a).as_dvec3()).length();
                self.cdf.push(total);
            }
        }
        let area = *self.cdf.last()?;
        if area <= 0. || !area.is_finite() {
            return None;
        }
        let pick = area * f64::from(random());
        let idx = self.cdf.partition_point(|&area| area <= pick);
        let a = random().sqrt();
        let b = random();
        Some((idx, triangle(idx), Vec3::new(1. - a, a * (1. - b), a * b)))
    }
}

/// Packed occupancy, voxel centers at integer coordinates. The first word enables
/// the shader's fast path for an empty domain.
pub struct Mask {
    pub words: Vec<u32>,
    n: usize,
}
impl Mask {
    // Keep the compact one-object fast path. Multiple meshes share a solid
    // bitset and a separate packed emission field with independent powers.
    pub fn scene(objects: &[Collider], n: usize, t: usize, fps: u16) -> Self {
        Self::composite(objects, n, t, fps, false)
    }
    /// When the same occupancy bits also hold procedural barriers, an
    /// emitting mesh needs a separate strength plane even if it is alone.
    pub(crate) fn composite(
        objects: &[Collider],
        n: usize,
        t: usize,
        fps: u16,
        extra: bool,
    ) -> Self {
        if objects.len() <= 1 && !(extra && objects.first().is_some_and(|c| c.role != Role::Solid))
        {
            return Self::bake(objects.first(), n, t, fps);
        }
        let mut merged = Self::bake(None, n, t, fps);
        let offset = merged.words.len();
        merged.words.resize(offset + n.pow(3).div_ceil(4), 0);
        merged.words[0] = 4;
        for c in objects {
            let mask = Self::bake(Some(c), n, t, fps);
            merged.words[0] |= mask.words[0];
            let strength = (c.pose(t).power * 25.5).round() as u32;
            for (j, &bits) in mask.words[1..].iter().enumerate() {
                if bits == 0 {
                    continue;
                }
                if c.role != Role::Emit {
                    merged.words[j + 1] |= bits
                }
                if c.role == Role::Solid || strength == 0 {
                    continue;
                }
                let mut row = bits;
                while row != 0 {
                    let i = j * 32 + row.trailing_zeros() as usize;
                    let shift = (i % 4) * 8;
                    let slot = &mut merged.words[offset + i / 4];
                    let sum = (((*slot >> shift) & 255) + strength).min(255);
                    *slot = (*slot & !(255 << shift)) | (sum << shift);
                    row &= row - 1;
                }
            }
        }
        merged
    }
    pub fn bake(c: Option<&Collider>, n: usize, t: usize, fps: u16) -> Self {
        let mut mask = Self {
            words: vec![0; 1 + n.pow(3).div_ceil(32)],
            n,
        };
        let Some(c) = c else { return mask };
        let tr = c.pose(t).transform();
        let geom = c.geometry(t, fps);
        let pts: Vec<_> = geom
            .vertices
            .iter()
            .map(|p| (tr(*p) + 1.) * (n as f32 * 0.5) - 0.5)
            .collect();
        for face in &geom.faces {
            mask.triangle(face.map(|i| pts[i as usize]));
        }
        if c.fill && c.role != Role::Emit && !pts.is_empty() {
            let lo = pts
                .iter()
                .copied()
                .fold(Vec3::splat(f32::INFINITY), Vec3::min);
            let hi = pts
                .iter()
                .copied()
                .fold(Vec3::splat(f32::NEG_INFINITY), Vec3::max);
            mask.fill(lo, hi);
        }
        mask.words[0] = match c.role {
            Role::Solid => 1,
            Role::Emit => 2,
            Role::Both => 3,
        };
        mask
    }
    pub(crate) fn grid(&self) -> usize {
        self.n
    }
    /// Occupancy without an emission plane, shared with frozen liquid probes.
    pub(crate) fn solid_words(&self) -> Option<&[u32]> {
        (self.words[0] & 1 != 0).then(|| &self.words[1..1 + self.n.pow(3).div_ceil(32)])
    }
    #[inline]
    pub(crate) fn occupied_at(&self, pos: Vec3) -> bool {
        self.solid_words()
            .is_some_and(|bits| Self::occupied_bits(bits, self.n, pos))
    }
    #[inline]
    pub(crate) fn occupied_bits(bits: &[u32], n: usize, pos: Vec3) -> bool {
        let q = (pos + 1.) * (n as f32 * 0.5);
        if !q.is_finite() || q.min_element() < 0. || q.max_element() >= n as f32 {
            return false;
        }
        let i = q.x as usize + n * (q.y as usize + n * q.z as usize);
        bits[i / 32] & (1 << (i % 32)) != 0
    }
    // Inclusive X run in a single row. Keep the emission plane untouched.
    pub(crate) fn solid_run(&mut self, y: usize, z: usize, lo: usize, hi: usize) {
        debug_assert!(lo <= hi && hi < self.n && y < self.n && z < self.n);
        self.words[0] |= 1;
        let row = (z * self.n + y) * self.n;
        let a = row + lo;
        let b = row + hi;
        let start = 1 + a / 32;
        let end = 1 + b / 32;
        let first = u32::MAX << (a % 32);
        let last = u32::MAX >> (31 - b % 32);
        if start == end {
            self.words[start] |= first & last;
        } else {
            self.words[start] |= first;
            self.words[start + 1..end].fill(u32::MAX);
            self.words[end] |= last;
        }
    }
    pub(crate) fn solid_geometry(
        &mut self,
        geom: &Geometry,
        transform: impl Fn(Point) -> Vec3,
        fill: bool,
    ) {
        let n = self.n;
        let mut part = Self::bake(None, n, 0, 30);
        let pts: Vec<_> = geom
            .vertices
            .iter()
            .map(|p| (transform(*p) + 1.) * (n as f32 * 0.5) - 0.5)
            .collect();
        for face in &geom.faces {
            part.triangle(face.map(|i| pts[i as usize]))
        }
        if fill && !pts.is_empty() {
            part.fill(
                pts.iter()
                    .copied()
                    .fold(Vec3::splat(f32::INFINITY), Vec3::min),
                pts.iter()
                    .copied()
                    .fold(Vec3::splat(f32::NEG_INFINITY), Vec3::max),
            );
        }
        self.words[0] |= 1;
        for (dst, src) in self.words[1..].iter_mut().zip(&part.words[1..]) {
            *dst |= *src
        }
    }
    fn set(&mut self, i: usize) {
        self.words[1 + i / 32] |= 1 << (i % 32);
    }
    fn get(&self, i: usize) -> bool {
        self.words[1 + i / 32] & (1 << (i % 32)) != 0
    }
    pub fn blocked(&self, pos: Point) -> bool {
        if self.words[0] & 1 == 0 {
            return false;
        }
        let d = Vec3::from(pos) - Vec3::from(ORIGIN);
        let steps = (d.abs().max_element() * self.n as f32)
            .ceil()
            .clamp(1., 4096.) as usize;
        for s in 0..=steps {
            let p =
                (Vec3::from(ORIGIN) + d * (s as f32 / steps as f32) + 1.) * (self.n as f32 * 0.5);
            if p.min_element() < 0. || p.max_element() >= self.n as f32 {
                break;
            }
            if self.get(p.x as usize + self.n * (p.y as usize + self.n * p.z as usize)) {
                return true;
            }
        }
        false
    }
    // Conservative rasterization along the dominant normal avoids cracks in thin walls.
    fn triangle(&mut self, [a, b, c]: [Vec3; 3]) {
        let v = (b - a).cross(c - a);
        let k = if v.x.abs() >= v.y.abs().max(v.z.abs()) {
            0
        } else if v.y.abs() >= v.z.abs() {
            1
        } else {
            2
        };
        if v[k].abs() < 1e-8 {
            return;
        }
        let x = (k + 1) % 3;
        let y = (k + 2) % 3;
        let end = self.n as i32 - 1;
        let lo = a.min(b).min(c);
        let hi = a.max(b).max(c);
        let span = |j: usize| {
            ((lo[j] - 0.5).ceil() as i32).max(0)..=((hi[j] + 0.5).floor() as i32).min(end)
        };
        let plane = 0.5001 * (1. + (v[x].abs() + v[y].abs()) / v[k].abs());
        let edges = [(a, b), (b, c), (c, a)].map(|(u, w)| {
            let ax = (u[y] - w[y]) * v[k].signum();
            let ay = (w[x] - u[x]) * v[k].signum();
            (
                ax,
                ay,
                -ax * u[x] - ay * u[y] + 0.5001 * (ax.abs() + ay.abs()),
            )
        });
        let s = [1, self.n, self.n * self.n];
        for j in span(y) {
            for i in span(x) {
                if edges
                    .iter()
                    .any(|(dx, dy, c)| dx * i as f32 + dy * j as f32 + c < 0.)
                {
                    continue;
                }
                let z = a[k] - ((i as f32 - a[x]) * v[x] + (j as f32 - a[y]) * v[y]) / v[k];
                for l in ((z - plane).ceil() as i32).max(0)..=((z + plane).floor() as i32).min(end)
                {
                    self.set(i as usize * s[x] + j as usize * s[y] + l as usize * s[k]);
                }
            }
        }
    }
    // Flood only the mesh bounds plus one empty cell of padding. Each stack
    // entry represents a complete run along X rather than a single voxel.
    fn fill(&mut self, lo: Vec3, hi: Vec3) {
        let n = self.n;
        let low = (lo.floor() - 2.)
            .clamp(Vec3::ZERO, Vec3::splat(n as f32 - 1.))
            .as_uvec3();
        let high = (hi.ceil() + 2.)
            .clamp(Vec3::ZERO, Vec3::splat(n as f32 - 1.))
            .as_uvec3();
        let [left, bottom, back] = low.to_array().map(|v| v as usize);
        let [right, top, front] = high.to_array().map(|v| v as usize);
        let mut seen = Self {
            n,
            words: self.words.clone(),
        };
        let mut stack = vec![];
        let mut visit = |y: usize,
                         z: usize,
                         start: usize,
                         end: usize,
                         stack: &mut Vec<(usize, usize, usize, usize)>| {
            let row = (z * n + y) * n;
            let mut x = start;
            while x <= end {
                if seen.get(row + x) {
                    x += 1;
                    continue;
                }
                let mut a = x;
                while a > left && !seen.get(row + a - 1) {
                    a -= 1
                }
                let mut b = x;
                while b < right && !seen.get(row + b + 1) {
                    b += 1
                }
                for j in a..=b {
                    seen.set(row + j);
                }
                stack.push((a, b, y, z));
                x = b + 1;
            }
        };
        for z in back..=front {
            for y in bottom..=top {
                if z == back || z == front || y == bottom || y == top {
                    visit(y, z, left, right, &mut stack)
                } else {
                    visit(y, z, left, left, &mut stack);
                    visit(y, z, right, right, &mut stack)
                }
            }
        }
        while let Some((a, b, y, z)) = stack.pop() {
            if y > bottom {
                visit(y - 1, z, a, b, &mut stack)
            }
            if y < top {
                visit(y + 1, z, a, b, &mut stack)
            }
            if z > back {
                visit(y, z - 1, a, b, &mut stack)
            }
            if z < front {
                visit(y, z + 1, a, b, &mut stack)
            }
        }
        for z in back..=front {
            for y in bottom..=top {
                let row = (z * n + y) * n;
                for i in row + left..=row + right {
                    if !seen.get(i) {
                        self.set(i)
                    }
                }
            }
        }
    }
}

// Segment contact in the mesh occupancy volume, not a visibility ray from
// the explosion centre. Use the incoming normal if a cell is fully interior.
impl Mask {
    pub(crate) fn liquid_contact(&self, a: Vec3, b: Vec3) -> Option<(f32, Vec3)> {
        if self.words[0] & 1 == 0 {
            return None;
        }
        let n = self.n as i32;
        let occupied = |q: glam::IVec3| -> bool {
            if q.min_element() < 0 || q.max_element() >= n {
                return false;
            }
            self.get((q.x + n * (q.y + n * q.z)) as usize)
        };
        let delta = b - a;
        let steps = (delta.abs().max_element() * self.n as f32)
            .ceil()
            .clamp(1., 256.) as usize;
        for j in 1..=steps {
            let t = j as f32 / steps as f32;
            let q = ((a + delta * t + 1.) * (0.5 * n as f32)).floor().as_ivec3();
            if occupied(q) {
                let mut normal = Vec3::ZERO;
                for axis in [glam::IVec3::X, glam::IVec3::Y, glam::IVec3::Z] {
                    normal += axis.as_vec3()
                        * ((occupied(q - axis) as i32 - occupied(q + axis) as i32) as f32);
                }
                if normal.length_squared() < 0.1 || normal.dot(delta) >= -0.00001 {
                    normal = -delta;
                }
                return Some(((j - 1) as f32 / steps as f32, normal.normalize_or_zero()));
            }
        }
        None
    }
}
