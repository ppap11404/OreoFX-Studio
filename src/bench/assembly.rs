// SPDX-License-Identifier: GPL-3.0-only
//! CPU model rasterization, one nearest-depth map per stage, independent FX
//! clocks and camera transforms. Work only on transient project clones; all
//! source data, including animated emitters, remain editable on the parent.
use super::*;
use crate::layers::{Content, Pose};
use glam::{EulerRot, Vec2, Vec4};
use raster::{Surface, pack, read};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Pass {
    Color,
    Id,
    Depth,
    Receivers,
    Occlusion,
    Material(model::Mode),
}

/// Mandatory depth boundary for each FX ray in effect world coordinates.
/// Export and preview use the same path. An empty pixel is always transparent
/// to the geometry test, even when transformed far away from the solver.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipDepth {
    side: usize,
    data: Vec<f32>,
}
impl ClipDepth {
    pub fn blocked(&self, x: usize, y: usize, depth: f32) -> bool {
        x < self.side && y < self.side && depth < self.data[y * self.side + x]
    }
    pub fn words(&self, width: u32, offset: f32, scale: f32) -> Res<Vec<[f32; 4]>> {
        if self.side != width as usize || !offset.is_finite() || !scale.is_finite() || scale <= 0. {
            return Err("舞台遮挡深度的尺寸或变换不匹配".into());
        }
        Ok(self
            .data
            .iter()
            .map(|&z| [((z - offset) / scale).clamp(-1e8, 1e8), 0., 0., 0.])
            .collect())
    }
}

/// Pixel coordinates refer to cell centers. ax,ay is the projected target,
/// pivot identifies the source point in the local effect image and zoom is
/// the effective rendered scale of that image in the target frame.
#[derive(Clone, Copy)]
struct Projection {
    anchor: Vec3,
    pivot: Vec2,
    zoom: f32,
    depth_origin: f32,
    depth_scale: f32,
    bias: f32,
}
impl Projection {
    fn identity(n: usize, zoom: f32) -> Self {
        Self {
            anchor: Vec3::new(n as f32 * 0.5, n as f32 * 0.5, 0.),
            pivot: Vec2::splat(n as f32 * 0.5),
            zoom: 1.,
            depth_origin: 0.,
            depth_scale: 2. / (n as f32 * zoom).max(1e-6),
            bias: 0.,
        }
    }
    fn mount(m: &Mount, n: usize, inner: &Project, f: usize, cam: &Camera, anchor: Vec3) -> Self {
        let lens = inner.evaluated(f);
        let (right, up, eye) = lens.basis();
        let (pivot, depth_origin) = if let Some(pt) = m.origin {
            let pt = Vec3::from(pt);
            let uv = Vec2::new(
                1. + lens.pan + right.dot(pt) * lens.zoom,
                1. + lens.offset - up.dot(pt) * lens.zoom,
            ) * 0.5;
            (uv, pt.dot(eye))
        } else {
            (m.pivot.into(), 0.)
        };
        let zoom = m.size * cam.zoom / m.framing.map_or(lens.zoom, |v| v[0]);
        Self {
            anchor,
            pivot: pivot * n as f32,
            zoom,
            depth_origin,
            depth_scale: 2. / (n as f32 * lens.zoom * zoom).max(1e-6),
            bias: m.depth_bias,
        }
    }
    fn to_screen(&self, pt: Vec2) -> Vec2 {
        self.anchor.truncate() + (pt - self.pivot) * self.zoom
    }
    fn to_source(&self, pt: Vec2) -> Vec2 {
        self.pivot + (pt - self.anchor.truncate()) / self.zoom
    }
    fn clip(self, surface: &Surface, n: usize) -> Option<Arc<ClipDepth>> {
        if surface.z.is_empty() {
            return None;
        }
        let ss = surface.cam.width;
        let aa = ss / n;
        let mut present = false;
        let mut data = vec![-f32::MAX; n * n];
        for y in 0..n {
            for x in 0..n {
                let pos = self.to_screen(Vec2::new(x as f32 + 0.5, y as f32 + 0.5));
                if pos.min_element() < 0. || pos.max_element() >= n as f32 {
                    continue;
                }
                let u = (pos * aa as f32).as_uvec2();
                let idx = (u.y as usize).min(ss - 1) * ss + (u.x as usize).min(ss - 1);
                let z = surface.z[idx];
                // See-through glass can tint RGB but must not cut a solid
                // hole out of smoke. Contact shadows carry no depth either.
                if z > -f32::MAX && surface.rgba[idx][3] >= 128 {
                    let z = z / aa as f32;
                    data[y * n + x] =
                        self.depth_origin + (z - self.anchor.z) * self.depth_scale - self.bias;
                    present = true;
                }
            }
        }
        present.then(|| Arc::new(ClipDepth { side: n, data }))
    }

    fn blend(self, dst: &mut [Vec4], src: &[u8], n: usize) {
        let uv_min = self
            .to_screen(Vec2::splat(-1.))
            .floor()
            .clamp(Vec2::ZERO, Vec2::splat(n as f32))
            .as_uvec2();
        let uv_max = self
            .to_screen(Vec2::splat(n as f32 + 1.))
            .ceil()
            .clamp(Vec2::ZERO, Vec2::splat(n as f32))
            .as_uvec2();
        let at = |x: i32, y: i32| {
            if x < 0 || y < 0 || x >= n as i32 || y >= n as i32 {
                Vec4::ZERO
            } else {
                read(&src[(y as usize * n + x as usize) * 4..])
            }
        };
        for y in uv_min.y as usize..uv_max.y as usize {
            for x in uv_min.x as usize..uv_max.x as usize {
                let uv =
                    self.to_source(Vec2::new(x as f32 + 0.5, y as f32 + 0.5)) - Vec2::splat(0.5);
                if uv.min_element() < -1. || uv.max_element() >= n as f32 {
                    continue;
                }
                let a = uv.floor();
                let f = uv - a;
                let u = a.x as i32;
                let v = a.y as i32;
                let pixel = at(u, v)
                    .lerp(at(u + 1, v), f.x)
                    .lerp(at(u, v + 1).lerp(at(u + 1, v + 1), f.x), f.y);
                let i = y * n + x;
                dst[i] = pixel + dst[i] * (1. - pixel.w);
            }
        }
    }
    fn spill(self, surface: &mut Surface, fx: &[u8], n: usize) {
        if surface.light.spill <= 0. || surface.rgba.is_empty() {
            return;
        }
        let mut energy = Vec3::ZERO;
        let mut coverage = 0.;
        for b in fx.chunks_exact(4).step_by(7) {
            let c = read(b);
            energy += c.truncate() * c.truncate().max_element();
            coverage += c.w;
        }
        if coverage < 0.01 {
            return;
        }
        let area = (coverage * 770. / (n * n) as f32).sqrt().min(1.);
        energy *= surface.light.spill * area * 0.96 / coverage;
        let w = surface.cam.width;
        let aa = w / n;
        let center = self.anchor * aa as f32;
        let radius = (w as f32 * self.zoom).max(0.5);
        let extent = Vec2::splat(radius);
        let start = (center.truncate() - extent).max(Vec2::ZERO).as_uvec2();
        let end = (center.truncate() + extent)
            .min(Vec2::splat(w as f32))
            .as_uvec2();
        for y in start.y as usize..end.y as usize {
            for x in start.x as usize..end.x as usize {
                let i = y * w + x;
                if surface.z[i] == -f32::MAX {
                    continue;
                }
                let delta = Vec3::new(x as f32 + 0.5, y as f32 + 0.5, surface.z[i]) - center;
                let d = delta.length_squared() / (radius * radius);
                if d >= 1. {
                    continue;
                }
                let normal = surface.receiver(i);
                if normal == Vec3::ZERO {
                    continue;
                }
                let toward = Vec3::new(-delta.x, delta.y, -delta.z).normalize_or_zero();
                let diffuse = 0.10 + 0.90 * normal.dot(toward).max(0.);
                let light = energy * (diffuse * (1. - d).powi(2) / (1. + 45. * d));
                let base = read(&surface.rgba[i]);
                surface.rgba[i] = pack(base.truncate() / base.w.max(1e-7) + light, base.w);
            }
        }
    }
}
fn rotate_pose(p: &mut Pose, r: Quat, origin: Vec3) {
    let [x, y, z] = p.rotation.map(f32::to_radians);
    let (yaw, pitch, roll) = (r * Quat::from_euler(EulerRot::YXZ, y, x, z)).to_euler(EulerRot::YXZ);
    p.rotation = [pitch, yaw, roll].map(f32::to_degrees);
    // Strip transforms pivot around the solver origin. A mount can pin a
    // different 3D point, e.g. a custom mesh nozzle or an offset exhaust.
    let center = Vec3::from(crate::mesh::ORIGIN);
    p.position = (origin + r * (Vec3::from(p.position) + center - origin) - center).to_array();
}

impl Stage {
    pub(super) fn rasterize(
        &self,
        p: &Project,
        i: usize,
        w: u32,
        hidden: bool,
        pass: Pass,
    ) -> Res<Surface> {
        if w == 0 || w > 4096 {
            return Err("舞台像素尺寸超限".into());
        }
        let mut c = Self::cam(p, i, w);
        let aa = if w <= 640 && self.model.as_ref().is_none_or(|v| v.settings.smooth) {
            2
        } else {
            1
        };
        c.width *= aa;
        let mut light = p
            .environment
            .as_ref()
            .map_or_else(|| self.light.clone(), |env| env.light.clone());
        if p.environment.is_some() {
            light.azimuth = p.evaluated(i).shading.sun;
        }
        let mut dst = Surface::new(c, light, hidden);
        if hidden {
            return Ok(dst);
        }
        dst.pass = match pass {
            Pass::Material(mode) => Some(mode),
            Pass::Receivers | Pass::Occlusion | Pass::Id | Pass::Depth => Some(model::Mode::Lit),
            _ => None,
        };
        if pass == Pass::Id {
            dst.ids = vec![0; dst.z.len()];
        }
        if matches!(pass, Pass::Receivers | Pass::Occlusion)
            || (pass == Pass::Color
                && (dst.light.occlusion > 0.
                    || (dst.light.spill > 0. && self.all_mounts().next().is_some())))
        {
            dst.receivers = vec![[0; 3]; dst.z.len()];
        }
        let (marks, placed) = self.posed(i, p.fps, &c)?;
        let shadow = self.shadow && pass == Pass::Color;
        if let Some(v) = &self.model {
            let parent = v
                .settings
                .attach_bone
                .as_ref()
                .map(|b| {
                    marks
                        .get(&format!("bone:{b}"))
                        .copied()
                        .ok_or("角色缺少挂点")
                })
                .transpose()?;
            dst.object_id = 2;
            v.draw(i, p.fps, &mut dst, shadow, parent)?;
        }
        if let Some(a) = &self.actor {
            dst.object_id = 1;
            a.draw(i, p.fps, &mut dst, shadow)?;
        }
        for (index, (name, obj)) in self.objects.iter().enumerate() {
            if !obj.visible {
                continue;
            }
            // Keep sockets and parent transforms even when the mesh is gone.
            dst.phase = obj.phase.as_ref().map(|phase| phase.sample(i));
            if let Some(phase) = dst.phase {
                if phase.progress <= 0. {
                    continue;
                }
                if phase.progress >= 1. {
                    dst.phase = None;
                }
            }
            dst.cam = placed[name];
            dst.object_id = index as u32 + 3;
            match &obj.source {
                ObjectSource::Actor(a) => a.draw(i, p.fps, &mut dst, shadow)?,
                ObjectSource::Model(v) => v.draw(i, p.fps, &mut dst, shadow, None)?,
            }
        }
        dst.phase = None;
        dst.cam = c;
        if pass == Pass::Occlusion || (pass == Pass::Color && dst.light.occlusion > 0.) {
            dst.ambient_contact(pass == Pass::Occlusion);
        }
        Ok(dst)
    }
    fn scoped_project(&self, p: &Project, m: Option<&Mount>) -> Project {
        let mut q = p.clone();
        q.retain_obstacles();
        q.stage = None;
        q.simulation = None;
        q.stage_clip = None;
        if self.all_mounts().next().is_none() {
            return q;
        }
        let all = |v: &Mount, id: u32| v.layers.is_empty() || v.layers.contains(&id);
        let selected = |id: u32| match m {
            Some(v) => all(v, id),
            None => !self.all_mounts().any(|v| all(v, id)),
        };
        // Evaluate solo state against the original stack, not just this
        // subset, and carry shared injectors with the primary simulation.
        let solo = p.stack.solo();
        let gate = |s: &mut crate::layers::Strip, id: u32| {
            s.enabled &= selected(id) && (!solo || s.solo);
        };
        gate(&mut q.stack.base, 0);
        for l in &mut q.stack.layers {
            let id = if matches!(l.content, Content::Jet(_)) {
                0
            } else {
                l.strip.id
            };
            gate(&mut l.strip, id);
        }
        if m.is_none() || m.is_some_and(|m| !m.layers.is_empty()) {
            // A user-selected subset must not reactivate independent
            // generator nodes or a mask belonging to another mount.
            q.stack.graph.enabled = false;
        }
        q
    }
    pub(super) fn mounted_lens(
        p: &Project,
        q: &mut Project,
        m: &Mount,
        i: usize,
        frame: Mat4,
        cam: &Camera,
    ) {
        if let Some([z, x, y]) = m.framing {
            q.zoom = z;
            q.pan = x;
            q.offset = y;
        }
        // The camera runs on global time. Only the effect changes its clock.
        let camera = p.evaluated(i);
        q.yaw = camera.yaw - p.scene.angle();
        q.elevation = camera.elevation;
        q.curves[13] = Default::default();
        q.curves[23] = Default::default();
        if m.follow_rotation {
            let rot = cam.turn.conjugate()
                * scene::rotation(frame)
                * Quat::from_rotation_y(-m.heading.to_radians());
            let origin = Vec3::from(m.origin.unwrap_or(crate::mesh::ORIGIN));
            let apply = |strip: &mut crate::layers::Strip| {
                rotate_pose(&mut strip.pose, rot, origin);
                if !strip.keys.is_empty() {
                    // Evaluate authored Euler curves first. Composing every
                    // key with a socket rotation can wrap through ±180°;
                    // interpolating those wrapped keys changes the pose.
                    let local = strip.local(i.saturating_sub(m.start));
                    let mut exact = strip.pose_at(local);
                    rotate_pose(&mut exact, rot, origin);
                    for pose in strip.keys.values_mut() {
                        rotate_pose(pose, rot, origin);
                    }
                    strip.keys.insert(local, exact);
                }
            };
            apply(&mut q.stack.base);
            for layer in &mut q.stack.layers {
                if !matches!(layer.content, Content::Jet(_)) {
                    apply(&mut layer.strip);
                }
            }
        } else {
            let mut yaw = m.heading;
            if m.follow_yaw {
                let forward = cam.turn.conjugate() * frame.transform_vector3(Vec3::Z);
                if forward.x.hypot(forward.z) > 1e-7 {
                    yaw -= forward.x.atan2(forward.z).to_degrees();
                }
            }
            q.yaw = (q.yaw + yaw).rem_euclid(360.);
        }
    }
    /// Grouping mounts at the scene boundary lets all classic systems share
    /// one simulation implementation. Programmable emitters render later
    /// in effect world coordinates and use their own per-particle depth.
    pub(crate) fn assemble(
        &self,
        p: &Project,
        i: usize,
        w: u32,
        mut render: impl FnMut(&Project, usize) -> Res<Vec<u8>>,
    ) -> Res<Vec<u8>> {
        let hidden = self.output == Output::Effects && !self.holdout;
        let mut surface = if w > 0 {
            Some(self.rasterize(p, i, w, hidden, Pass::Color)?)
        } else {
            None
        };
        let n = w as usize;
        if self.output == Output::Models {
            return Ok(surface.map_or_else(Vec::new, |s| s.finish(n, vec![], None, self.output)));
        }
        let cam = Self::cam(p, i, w);
        let mut anchors = BTreeMap::new();
        let mut passes = Vec::new();
        if !self.all_mounts().any(|m| m.layers.is_empty()) {
            passes.push((None, Mat4::IDENTITY, Vec3::ZERO));
        }
        for m in self.all_mounts().filter(|m| m.active_at(i)) {
            let t = m.anchor_time(i);
            if let std::collections::btree_map::Entry::Vacant(slot) = anchors.entry(t) {
                slot.insert(self.markers(t, p.fps, &cam)?);
            }
            let target = if m.target.is_empty() {
                "center"
            } else {
                &m.target
            };
            let matrix = *anchors[&t]
                .get(target)
                .ok_or_else(|| format!("找不到目标 {target}"))?;
            let anchor = cam.project(m.pose(&cam, matrix).w_axis.truncate());
            passes.push((Some(m), matrix, anchor));
        }
        // Nearest instances over the back ones; the source order resolves
        // ties. Explicit foreground mounts are always drawn last.
        passes.sort_by(|a, b| {
            a.0.is_some_and(|m| m.front)
                .cmp(&b.0.is_some_and(|m| m.front))
                .then_with(|| a.2.z.total_cmp(&b.2.z))
        });
        let mut image = vec![];
        for (m, matrix, pos) in passes {
            let mut q = self.scoped_project(p, m);
            if !q.stack.base_active()
                && !q.stack.layers.iter().any(|l| q.stack.active(&l.strip))
                && !(q.stack.graph.enabled && q.stack.graph.has_generator())
            {
                continue;
            }
            let (f, mapping) = match m {
                Some(m) => {
                    let f = i - m.start;
                    Self::mounted_lens(p, &mut q, m, i, matrix, &cam);
                    (f, Projection::mount(m, n, &q, f, &cam, pos))
                }
                None => (i, Projection::identity(n, cam.zoom)),
            };
            if !m.is_some_and(|v| v.front)
                && let Some(surface) = &surface
            {
                q.stage_clip = mapping.clip(surface, n);
            }
            let pixels = render(&q, f)?;
            if w == 0 {
                continue;
            }
            if pixels.len() != n * n * 4 {
                return Err("舞台特效返回的像素数量与画布不一致".into());
            }
            if m.is_some()
                && self.output == Output::Composite
                && let Some(surface) = &mut surface
            {
                mapping.spill(surface, &pixels, n);
            }
            if image.is_empty() {
                image.resize(n * n, Vec4::ZERO);
            }
            mapping.blend(&mut image, &pixels, n);
        }
        let Some(mut surface) = surface else {
            return Ok(vec![]);
        };
        if self.output == Output::Effects {
            surface.rgba.clear();
            surface.z.clear();
        }
        let mut fx = Vec::with_capacity(image.len() * 4);
        for c in image {
            fx.extend_from_slice(&pack(c.truncate() / c.w.max(1e-8), c.w));
        }
        Ok(surface.finish(n, fx, None, self.output))
    }
}

/// Fractional coverage is resolved by the color rasterizer. The depth
/// consumer uses the nearest covered sample and -MAX to denote empty space.
fn resolved(s: &Surface, x: usize, y: usize, n: usize) -> Option<(usize, f32)> {
    let aa = s.cam.width / n;
    let mut best = None;
    let mut depth = -f32::MAX;
    for dy in 0..aa {
        for dx in 0..aa {
            let k = (y * aa + dy) * s.cam.width + x * aa + dx;
            if s.z[k] > depth && s.rgba[k][3] >= 128 {
                depth = s.z[k];
                best = Some(k);
            }
        }
    }
    best.map(|k| (k, 2. * depth / (s.cam.width as f32 * s.cam.zoom)))
}
pub fn scene_depth(p: &Project, i: usize, w: u32) -> Res<Option<Vec<f32>>> {
    Ok(scene_receivers(p, i, w, false)?.map(|(depth, _)| depth))
}
/// Match the closest opaque sphere or triangle sample used by the FX
/// compositor. Normals, if requested, are in unrotated FX coordinates.
/// Emissive or unlit surfaces have a depth but no receiving normal.
pub fn scene_receivers(
    p: &Project,
    i: usize,
    w: u32,
    want_normals: bool,
) -> Res<Option<(Vec<f32>, Vec<Vec3>)>> {
    let Some(s) = &p.stage else { return Ok(None) };
    if w == 0 || !s.visual() || (s.output == Output::Effects && !s.holdout) {
        return Ok(None);
    }
    let pass = if want_normals {
        Pass::Receivers
    } else {
        Pass::Depth
    };
    let surface = s.rasterize(p, i, w, false, pass)?;
    let n = w as usize;
    let mut depth = vec![-f32::MAX; n * n];
    let mut normals = if want_normals {
        vec![Vec3::ZERO; n * n]
    } else {
        vec![]
    };
    let inv = (surface.cam.screen * surface.cam.turn).conjugate();
    for y in 0..n {
        for x in 0..n {
            if let Some((k, z)) = resolved(&surface, x, y, n) {
                depth[x + y * n] = z;
                if want_normals {
                    normals[x + y * n] = inv * surface.receiver(k).normalize_or_zero();
                }
            }
        }
    }
    Ok(Some((depth, normals)))
}
/// Depth encodes dot(position,eye) from -2 to +2 effect units, with an
/// explicit empty alpha. Object IDs are raw, little-endian RGB, no filtering.
pub fn scene_pass(p: &Project, i: usize, w: u32, pass: &str) -> Res<Vec<u8>> {
    let s = p.stage.as_ref().ok_or("尚未载入场景")?;
    let mode = match pass {
        "depth" | "mask" => Pass::Depth,
        "id" => Pass::Id,
        "models" => Pass::Color,
        "ao" => Pass::Occlusion,
        "normals" => Pass::Material(model::Mode::Normals),
        "albedo" => Pass::Material(model::Mode::Albedo),
        "emission" => Pass::Material(model::Mode::Emission),
        "roughness" => Pass::Material(model::Mode::Roughness),
        "team" => Pass::Material(model::Mode::Mask),
        _ => {
            return Err(
                "pass=depth/normals/id/models/mask/emission/albedo/roughness/team/ao".into(),
            );
        }
    };
    let dst = s.rasterize(p, i, w, false, mode)?;
    let n = w as usize;
    if !matches!(pass, "id" | "depth" | "mask") {
        return Ok(dst.finish(n, vec![], None, Output::Models));
    }
    let mut data = vec![0; n * n * 4];
    for y in 0..n {
        for x in 0..n {
            if let Some((k, z)) = resolved(&dst, x, y, n) {
                let rgba = match pass {
                    "id" => {
                        let [r, g, b, _] = dst.ids[k].to_le_bytes();
                        [r, g, b, 255]
                    }
                    "depth" => pack(Vec3::splat(0.5 + z * 0.25), 1.),
                    _ => [255; 4],
                };
                let off = 4 * (x + y * n);
                data[off..off + 4].copy_from_slice(&rgba);
            }
        }
    }
    Ok(data)
}
