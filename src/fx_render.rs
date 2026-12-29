// SPDX-License-Identifier: GPL-3.0-only
//! World-space simulation renderers. A snapshot can have many consumers and
//! stays independent of output resolution, projection, material and pass selection.
mod lines;
mod material;
mod mesh;
mod shapes;
#[cfg(test)]
mod tests;
use crate::{
    field::Field,
    project::Project,
    simulation::{self, Particle},
};
use glam::{EulerRot, Quat, Vec2, Vec3, Vec3Swizzles, Vec4};
use material::*;
pub use material::{Blend, Material};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
type Res<T> = Result<T, String>;
fn particle_rotation(angle: Vec3) -> Quat {
    // dynamics stores per-axis radians after decomposing sockets and contact frames in YXZ.
    Quat::from_euler(EulerRot::YXZ, angle.y, angle.x, angle.z)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Sprite,
    Mesh,
    Ribbon,
    Beam,
    Volume,
    Decal,
    Light,
    Distortion,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Renderer {
    pub kind: Kind,
    pub enabled: bool,
    pub scale: f32,
    pub aspect: [f32; 2],
    pub stretch: f32,
    pub align: bool,
    pub fade_in: f32,
    pub fade_out: f32,
    pub taper: f32,
    pub end_width: f32,
    pub target: [f32; 3],
    pub target_marker: String,
    pub target_attr: String,
    pub segments: usize,
    pub jitter: f32,
    pub branches: usize,
    pub pulse: usize,
    pub negative: bool,
    pub tube: bool,
    pub steps: usize,
    pub density: f32,
    pub mesh: Option<usize>,
    pub primitive: String,
    pub stretch_xyz: [f32; 3],
    pub double_sided: bool,
    pub min_pixels: f32,
    pub material: Material,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fragments: Option<Arc<Vec<crate::fracture::Part>>>,
}
impl Default for Renderer {
    fn default() -> Self {
        Self {
            kind: Kind::Sprite,
            enabled: true,
            scale: 1.,
            aspect: [1.; 2],
            stretch: 0.,
            align: false,
            fade_in: 0.,
            fade_out: 0.,
            taper: 1.,
            end_width: 0.1,
            target: [0., 0.55, 0.],
            target_marker: String::new(),
            target_attr: String::new(),
            segments: 36,
            jitter: 0.,
            branches: 0,
            pulse: 2,
            negative: false,
            tube: false,
            steps: 12,
            density: 2.8,
            mesh: None,
            primitive: "shard".into(),
            stretch_xyz: [1.; 3],
            double_sided: true,
            min_pixels: 0.46,
            material: Default::default(),
            fragments: None,
        }
    }
}
impl Renderer {
    pub fn valid(&self) -> bool {
        self.material.valid()
            && self.scale >= 0.
            && self.scale <= 1024.
            && self
                .aspect
                .iter()
                .chain(&self.stretch_xyz)
                .all(|x| (0.0001..=128.).contains(x))
            && (0.0..=100.).contains(&self.stretch)
            && self.target.iter().all(|f| f.abs() < 10000.)
            && self.target_marker.len() <= 256
            && self.target_attr.len() <= 100
            && [self.fade_in, self.fade_out]
                .iter()
                .all(|x| (0.0..=1.).contains(x))
            && (1..=512).contains(&self.segments)
            && self.branches <= 48
            && (1..=240).contains(&self.pulse)
            && [
                self.taper,
                self.end_width,
                self.jitter,
                self.density,
                self.min_pixels,
            ]
            .iter()
            .all(|v| (0.0..=64.).contains(v))
            && (2..=64).contains(&self.steps)
            && self.mesh.is_none_or(|s| s < 8)
            && matches!(
                self.primitive.as_str(),
                "box" | "shard" | "shell" | "sphere" | "rock" | "missile" | "plate"
            )
            && self.fragments.as_ref().is_none_or(|f| {
                !f.is_empty()
                    && f.len() <= 1024
                    && f.iter().all(|g| g.valid())
                    && f.iter().map(|g| g.triangles.len()).sum::<usize>() <= 250_000
            })
    }
}

#[derive(Clone, Copy)]
struct Camera {
    n: usize,
    frame: usize,
    right: Vec3,
    up: Vec3,
    eye: Vec3,
    scale: f32,
    center: Vec2,
    key: Vec3,
    fill: Vec3,
    sun: Vec3,
    half: Vec3,
}
impl Camera {
    fn new(p: &Project, frame: usize, n: usize) -> Self {
        let q = p.evaluated(frame);
        let (right, up, eye) = q.basis();
        let center = (Vec2::new(q.pan, q.offset) + 1.) * (n as f32 * 0.5);
        let scale = q.zoom * n as f32 * 0.5;
        let light = q
            .environment
            .as_ref()
            .map(|e| &e.light)
            .or_else(|| q.stage.as_ref().map(|s| &s.light))
            .cloned()
            .unwrap_or_default();
        let az = if q.environment.is_some() || q.stage.is_none() {
            q.shading.sun
        } else {
            light.azimuth
        };
        // Turn the illumination into the same local frame as the camera. The
        // world/screen-space light stays fixed as the object turns.
        let (a, b) = (az + q.yaw).to_radians().sin_cos();
        let (c, d) = light.elevation.to_radians().sin_cos();
        let sun = q
            .view
            .model
            .transpose()
            .transform_vector3(Vec3::new(a * d, c, b * d))
            .normalize_or_zero();
        Self {
            n,
            frame,
            right,
            up,
            eye,
            scale,
            center,
            key: Vec3::from(light.key) * light.exposure,
            fill: Vec3::from(light.sky) * light.ambient * light.exposure,
            sun,
            half: (eye + sun).normalize_or_zero(),
        }
    }
    fn project(self, p: Vec3) -> Vec3 {
        (self.center + Vec2::new(self.right.dot(p), -self.up.dot(p)) * self.scale)
            .extend(self.eye.dot(p))
    }
    fn screen_dir(self, p: Vec3) -> Vec2 {
        Vec2::new(self.right.dot(p), -self.up.dot(p))
    }
}
fn smooth(lo: f32, hi: f32, x: f32) -> f32 {
    let f = ((x - lo) / (hi - lo).max(1e-6)).clamp(0., 1.);
    f * f * (3. - 2. * f)
}
fn from_pixel(p: &[u8]) -> Vec4 {
    let a = p[3] as f32 / 255.;
    let c = Vec3::new(p[0] as f32, p[1] as f32, p[2] as f32) / 255.;
    (c * c * a).extend(a)
}
fn pack(c: Vec4) -> [u8; 4] {
    if c.w <= 0.001961 {
        return [0; 4];
    }
    let rgb = (c.truncate() / c.w).clamp(Vec3::ZERO, Vec3::ONE);
    let v = rgb.powf(0.5).extend(c.w.clamp(0., 1.)) * 255. + 0.5;
    v.to_array().map(|x| x as u8)
}
#[derive(Clone, Copy, PartialEq)]
enum Pass {
    Beauty,
    Depth,
    Normal,
    Id,
    Velocity,
    Emission,
    Alpha,
}
struct Canvas<'a> {
    cam: Camera,
    pixels: Vec<Vec4>,
    z: Vec<f32>,
    normals: Vec<Vec3>,
    field: Option<&'a Field>,
    pass: Pass,
    cost: u64,
    category: u32,
    velocity: Vec3,
    emit: Vec3,
    under: Vec<Vec4>,
}
impl Canvas<'_> {
    fn rect(
        &mut self,
        lo: Vec2,
        hi: Vec2,
        cost: u64,
    ) -> Res<(std::ops::Range<usize>, std::ops::Range<usize>)> {
        let n = self.cam.n as f32;
        let a = lo.floor().clamp(Vec2::ZERO, Vec2::splat(n)).as_uvec2();
        let b = hi.ceil().clamp(Vec2::ZERO, Vec2::splat(n)).as_uvec2();
        self.cost += u64::from(b.x.saturating_sub(a.x)) * u64::from(b.y.saturating_sub(a.y)) * cost;
        if self.cost > 1_500_000_000 {
            return Err(format!(
                "FX overdraw budget exceeded at F{}; reduce size, particle count or volume steps. No partial image exported.",
                self.cam.frame
            ));
        }
        Ok((a.x as usize..b.x as usize, a.y as usize..b.y as usize))
    }
    fn plot(
        &mut self,
        x: usize,
        y: usize,
        z: f32,
        n: Vec3,
        mut c: Vec4,
        m: &Material,
        opaque: bool,
    ) {
        if c.w < 0.0001 || !c.is_finite() {
            return;
        }
        let idx = y * self.cam.n + x;
        let dz = z - self.z[idx];
        if dz < -0.00002 {
            return;
        }
        if !opaque && m.depth_fade > 0. {
            c.w *= smooth(-1e-5, m.depth_fade, dz);
        }
        if m.occlusion > 0.
            && let Some(f) = self.field
        {
            c.w *= f.transmission(x, y, z).powf(m.occlusion);
        }
        if c.w <= 1e-5 {
            return;
        }
        if opaque && c.w > 0.9 {
            self.z[idx] = z;
            if !self.normals.is_empty() {
                self.normals[idx] = n;
            }
        }
        let old = self.pixels[idx];
        let a = c.w.min(1.);
        let mut rgb = c.truncate().max(Vec3::ZERO);
        if self.pass != Pass::Beauty {
            rgb = match self.pass {
                Pass::Depth => Vec3::splat((0.5 + z * 0.25).clamp(0., 1.).powi(2)),
                Pass::Normal => (n * 0.5 + 0.5).powf(2.),
                Pass::Velocity => (self.velocity * 4. + 0.5)
                    .clamp(Vec3::ZERO, Vec3::ONE)
                    .powf(2.),
                Pass::Id => Vec3::new(
                    unit(self.category),
                    unit(self.category + 7919),
                    unit(self.category + 9137),
                ),
                Pass::Emission => rgb * self.emit,
                Pass::Alpha => Vec3::ONE,
                Pass::Beauty => unreachable!(),
            };
            self.pixels[idx] = rgb.extend(1.) * a + old * (1. - a);
            return;
        }
        let v = old.truncate();
        let alpha = a + old.w * (1. - a);
        self.pixels[idx] = match m.blend {
            Blend::Over | Blend::Refract => (rgb * a + v * (1. - a)).extend(alpha),
            Blend::Add => (rgb * a + v).extend(alpha),
            Blend::Screen => {
                (rgb * a + v - rgb.min(Vec3::ONE) * v.min(Vec3::ONE) * a).extend(alpha)
            }
            Blend::Multiply => {
                (v * (Vec3::ONE.lerp(rgb, a)) + rgb * a * (1. - old.w)).extend(alpha)
            }
            Blend::Erase => old * (1. - a),
        };
    }
    fn refract(&mut self, x: usize, y: usize, z: f32, offset: Vec2, amount: f32) {
        let i = y * self.cam.n + x;
        if amount <= 0. || self.pass != Pass::Beauty || self.under.is_empty() || z < self.z[i] {
            return;
        }
        let n = self.cam.n;
        let v =
            (Vec2::new(x as f32, y as f32) + offset).clamp(Vec2::ZERO, Vec2::splat((n - 1) as f32));
        let a = v.floor();
        let u = v - a;
        let (x, y) = (a.x as usize, a.y as usize);
        let at = |x: usize, y: usize| self.under[y.min(n - 1) * n + x.min(n - 1)];
        let q = at(x, y)
            .lerp(at(x + 1, y), u.x)
            .lerp(at(x, y + 1).lerp(at(x + 1, y + 1), u.x), u.y);
        self.pixels[i] = self.pixels[i].lerp(q, amount.clamp(0., 1.));
    }
}
pub(crate) fn composite(
    p: &Project,
    frame: usize,
    width: u32,
    base: Vec<u8>,
    active: &mut dyn FnMut() -> bool,
    field: Option<&Field>,
) -> Res<Vec<u8>> {
    if width == 0 || p.simulation.is_none() {
        return Ok(base);
    }
    exposed(p, frame, width, &base, Pass::Beauty, active, field)
}
fn exposed(
    p: &Project,
    frame: usize,
    width: u32,
    base: &[u8],
    pass: Pass,
    active: &mut dyn FnMut() -> bool,
    field: Option<&Field>,
) -> Res<Vec<u8>> {
    let weights = crate::gpu::Gpu::exposures(p, frame);
    if weights.len() == 1
        && let Some((&t, _)) = weights.first_key_value()
    {
        return render(p, t, width, base, pass, active, field);
    }
    let mut out = vec![Vec4::ZERO; (width * width) as usize];
    for (t, w) in weights {
        let sample = render(p, t, width, base, pass, active, field)?;
        for (o, c) in out.iter_mut().zip(sample.chunks_exact(4)) {
            *o += from_pixel(c) * w;
        }
    }
    Ok(out.into_iter().flat_map(pack).collect())
}
pub fn render_pass(
    p: &Project,
    t: usize,
    width: u32,
    name: &str,
    active: &mut dyn FnMut() -> bool,
) -> Res<Vec<u8>> {
    let pass = match name {
        "beauty" | "particles" => Pass::Beauty,
        "alpha" => Pass::Alpha,
        "depth" => Pass::Depth,
        "normals" => Pass::Normal,
        "emission" => Pass::Emission,
        "velocity" => Pass::Velocity,
        "id" => Pass::Id,
        _ => {
            return Err(
                "Expected particles, alpha, depth, normals, emission, velocity or id".into(),
            );
        }
    };
    if p.simulation.is_none() {
        return Err("No programmable particle system".into());
    }
    if width == 0 || width > 1024 {
        return Err("Invalid diagnostic size".into());
    }
    let blank = vec![0; (width * width * 4) as usize];
    if pass == Pass::Alpha {
        let mut data = exposed(p, t, width, &blank, Pass::Beauty, active, None)?;
        for px in data.chunks_exact_mut(4) {
            if px[3] > 0 {
                px[..3].fill(255);
            }
        }
        return Ok(data);
    }
    exposed(p, t, width, &blank, pass, active, None)
}
fn render(
    p: &Project,
    frame: usize,
    width: u32,
    base: &[u8],
    pass: Pass,
    active: &mut dyn FnMut() -> bool,
    field: Option<&Field>,
) -> Res<Vec<u8>> {
    let n = width as usize;
    if n == 0 || n > 1024 || base.len() != 4 * n * n {
        return Err("Invalid FX target dimensions".into());
    }
    let system = p.simulation.as_ref().ok_or("No simulation")?;
    let snapshot = simulation::snapshot_active(p, frame, active)?;
    crate::output::audit::particles(&snapshot);
    if snapshot.particles.is_empty() {
        return Ok(base.to_vec());
    }
    let cam = Camera::new(p, frame, n);
    let initial = base.chunks_exact(4).map(from_pixel).collect::<Vec<_>>();
    let wants_refraction = system.emitters.iter().any(|e| {
        e.renderers.iter().any(|r| {
            r.kind == Kind::Distortion
                || r.material.blend == Blend::Refract
                || r.material.distortion != 0.
        })
    });
    let lights = pass == Pass::Beauty
        && system.emitters.iter().any(|e| {
            e.enabled
                && e.renderers
                    .iter()
                    .any(|r| r.enabled && r.kind == Kind::Light)
        });
    let (z, normals) =
        crate::bench::scene_receivers(p, frame, width, lights)?.unwrap_or_else(|| {
            (
                vec![-f32::MAX; n * n],
                if lights {
                    vec![Vec3::ZERO; n * n]
                } else {
                    Vec::new()
                },
            )
        });
    if z.len() != n * n {
        return Err("Scene depth size does not match particle pass".into());
    }
    let mut canvas = Canvas {
        cam,
        z,
        normals,
        under: if wants_refraction {
            initial.clone()
        } else {
            vec![]
        },
        pixels: initial,
        field,
        pass,
        cost: 0,
        category: 0,
        velocity: Vec3::ZERO,
        emit: Vec3::ZERO,
    };
    let default = Renderer::default();
    let mut work = vec![];
    let mut warped = [false; 5];
    for part in &snapshot.particles {
        if !system.emitters[part.emitter].visible {
            continue;
        }
        let list = &system.emitters[part.emitter].renderers;
        let renderers = if list.is_empty() {
            std::slice::from_ref(&default)
        } else {
            list.as_slice()
        };
        for r in renderers.iter().filter(|r| r.enabled) {
            let group = match r.kind {
                Kind::Mesh => 0,
                Kind::Decal => 1,
                Kind::Light => 3,
                Kind::Distortion => 4,
                _ => 2,
            };
            if pass != Pass::Beauty && matches!(r.kind, Kind::Light | Kind::Distortion) {
                continue;
            }
            warped[group] |=
                group == 4 || r.material.distortion != 0. || r.material.blend == Blend::Refract;
            work.push((group, cam.eye.dot(part.pos), part, r));
            if work.len() > 1_000_000 {
                return Err("One frame exceeds 1M draw instances".into());
            }
        }
    }
    work.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
    let instance_count = work.len();
    let mut meshes = mesh::Batch::default();
    let mut last_group = 0;
    for (i, (group, _, part, r)) in work.into_iter().enumerate() {
        // Freeze the preceding passes once, never the result of another warp in
        // the same pass. This includes other emitters on transparent projects.
        if group != last_group && wants_refraction {
            if warped[group] {
                canvas.under.copy_from_slice(&canvas.pixels);
            }
            last_group = group;
        }
        if i % 128 == 0 && !active() {
            return Err("FX render cancelled".into());
        }
        let s = Shade::new(part, r, &cam);
        if s.radius <= 1e-9 || s.base.w <= 1e-5 {
            continue;
        }
        canvas.velocity = part.vel;
        canvas.category = part.emitter as u32 + 1;
        canvas.emit = Vec3::splat(s.power / (1. + s.power));
        match r.kind {
            Kind::Mesh => meshes.draw(&mut canvas, p, part, r, &s)?,
            Kind::Ribbon | Kind::Beam => lines::draw(&mut canvas, p, part, r, &s)?,
            _ => shapes::draw(&mut canvas, part, r, &s)?,
        }
    }
    crate::output::audit::instances(
        instance_count,
        meshes.instances,
        meshes.vertices,
        meshes.faces,
    );
    let mut out = Vec::with_capacity(base.len());
    for (original, c) in base.chunks_exact(4).zip(canvas.pixels) {
        if pass != Pass::Beauty || c.w <= 0.001961 || c.truncate().max_element() <= 0.8 * c.w {
            out.extend_from_slice(&pack(c));
        } else if from_pixel(original) == c {
            out.extend_from_slice(original);
        } else {
            out.extend_from_slice(&pack(highlights(c)));
        }
    }
    Ok(out)
}

/// Smooth shoulder in straight linear color. Preserve bright color gradients
/// without tone-mapping unchanged pixels in the underlying image.
fn highlights(c: Vec4) -> Vec4 {
    let rgb = c.truncate() / c.w;
    let peak = rgb.max_element();
    let k = 0.8;
    if peak <= k {
        return c;
    }
    let shoulder = |v: f32| {
        if v <= k {
            v
        } else {
            k + (1. - k) * (v - k) / ((v - k) + (1. - k))
        }
    };
    let chroma = rgb * (shoulder(peak) / peak);
    let lum = Vec3::new(shoulder(rgb.x), shoulder(rgb.y), shoulder(rgb.z));
    (chroma.lerp(lum, 0.54 * smooth(0.8, 3.5, peak)) * c.w).extend(c.w)
}
