// SPDX-License-Identifier: GPL-3.0-only
//! World-space connections. The emitting geometry and obstacle masks are
//! sampled by the same code in preview, export, diagnostics and event baking.
use super::*;
use crate::mesh::{Collider, Geometry, Mask, Role, Scene, SurfaceSampler};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub mesh: String,
    #[serde(default)]
    pub normals: bool,
    #[serde(default)]
    pub inherit: f32,
}
impl Source {
    pub fn find<'a>(&self, scene: &'a Scene) -> Option<&'a Collider> {
        // Selecting or adding a mesh changes its numeric slot. Never follow
        // that slot to an unrelated collider or pick an ambiguous instance.
        let mut matches = scene
            .enabled()
            .filter(|c| c.role != Role::Solid && c.mesh.name == self.mesh);
        let c = matches.next()?;
        matches.next().is_none().then_some(c)
    }
    pub fn valid(&self) -> bool {
        !self.mesh.trim().is_empty()
            && self.mesh.len() <= 1024
            && (0.0..=2.).contains(&self.inherit)
    }
}

pub(super) struct Binding<'a> {
    meshes: &'a [Collider],
    obstacles: Option<&'a crate::colliders::Obstacles>,
    link: Option<(&'a coupling::Link, &'a Strip)>,
    dynamic: bool,
    mask: Option<Mask>,
    mask_frame: Option<usize>,
    emitter: Option<&'a Collider>,
    sampler: SurfaceSampler<'a>,
}
impl<'a> Binding<'a> {
    pub fn new(input: &'a Inputs) -> Self {
        Self {
            meshes: &input.meshes,
            obstacles: input.obstacles.as_ref(),
            link: input
                .exchange
                .as_ref()
                .map(|(link, base)| (link.as_ref(), base)),
            dynamic: input.meshes.iter().any(Collider::animated)
                || input.obstacles.as_ref().is_some_and(|o| o.animated()),
            mask: None,
            mask_frame: None,
            emitter: input.emitter.as_ref(),
            sampler: Default::default(),
        }
    }
    // Pool entries own a single constant mask across seeks and fractional
    // forecasts. Animated occupancy always follows the source frame.
    pub fn resume(&mut self, cached: &mut Option<Mask>) {
        if !self.dynamic {
            self.mask = cached.take();
        }
    }
    pub fn save(self, cached: &mut Option<Mask>) {
        if !self.dynamic {
            *cached = self.mask;
        }
    }
    // A seek can restore a World without running a step. Recreate moving
    // occupancy at the requested tick and keep static masks across seeks.
    pub fn occupancy(&mut self, t: usize, fps: u16) -> Result<Option<&Mask>, String> {
        if self.meshes.is_empty() && self.obstacles.is_none() {
            return Ok(None);
        }
        if self.mask.is_none() || self.dynamic && self.mask_frame != Some(t) {
            let mut mask = Mask::scene(self.meshes, super::OCCUPANCY_GRID, t, fps);
            if let Some(obstacles) = self.obstacles {
                obstacles.raster(&mut mask, t)?;
            }
            self.mask = Some(mask);
            self.mask_frame = Some(t);
        }
        Ok(self.mask.as_ref().filter(|m| m.solid_words().is_some()))
    }
    pub fn advance(
        &mut self,
        world: &mut World,
        e: &Liquid,
        s: &Strip,
        fps: u16,
        scratch: &mut Scratch,
    ) -> Result<(), String> {
        let k = world.next;
        let t = s.start + k;
        self.occupancy(t, fps)?;
        let mask = self
            .mask
            .as_ref()
            .map(|m| (m, s.pose_at(k).particle_model()));
        let mut emitter = self
            .emitter
            .filter(|_| k < e.duration as usize)
            .map(|object| {
                let a = object.pose(t);
                let b = object.pose(t + 1);
                let from = s.pose_at(k).particle_model().inverse();
                let to = s.pose_at(k + 1).particle_model().inverse();
                let transform = |p: crate::mesh::Pose, m: Mat4| {
                    let [x, y, z] = p.rotation.map(f32::to_radians);
                    m * Mat4::from_scale_rotation_translation(
                        Vec3::splat(p.scale),
                        glam::Quat::from_euler(glam::EulerRot::ZYX, z, y, x),
                        Vec3::from(crate::mesh::ORIGIN) + Vec3::from(p.offset),
                    )
                };
                Feed {
                    current: object.geometry(t, fps),
                    next: object.geometry(t + 1, fps),
                    from: transform(a, from),
                    to: transform(b, to),
                    sampler: &mut self.sampler,
                    power: [a.power, b.power],
                    clearance: if e.collision && object.role == Role::Both {
                        0.024 * from.x_axis.truncate().length()
                    } else {
                        0.
                    },
                }
            });
        if let Some((link, base)) = self.link
            && let Some(&scene) = link.clock.get(k)
        {
            let model = base.pose_at(scene).model().inverse()
                * s.pose_at(scene.saturating_sub(s.start)).particle_model();
            link.feed(scene, world, model, e);
        }
        world.step(e, scratch, mask, emitter.as_mut())
    }
}

pub(super) struct Feed<'a, 'b> {
    current: &'a Geometry,
    next: &'a Geometry,
    from: Mat4,
    to: Mat4,
    power: [f32; 2],
    sampler: &'b mut SurfaceSampler<'a>,
    clearance: f32,
}
impl Feed<'_, '_> {
    pub fn birth(
        &mut self,
        source: &Source,
        d: &mut solver::Drop,
        axis: Vec3,
        phase: f32,
    ) -> Option<()> {
        let power = self.power[0] + (self.power[1] - self.power[0]) * phase;
        if power <= 0. {
            return None;
        }
        let mut key = d.id ^ 0xe5a69331;
        let (idx, local, w) = self.sampler.sample(self.current, || {
            key = key.wrapping_add(0x9e3779b9);
            solver::unit(key)
        })?;
        // Interpolate barycentric samples only across compatible faces. ABC
        // clips with changing topology still inherit the rigid transform.
        let next = match self.next.faces.get(idx) {
            Some(f) if f == &self.current.faces[idx] => {
                f.map(|i| Vec3::from(self.next.vertices[i as usize]))
            }
            _ => local,
        };
        let a = local.map(|p| self.from.transform_point3(p));
        let b = next.map(|p| self.to.transform_point3(p));
        let center = |p: [Vec3; 3]| p[0] * w.x + p[1] * w.y + p[2] * w.z;
        let (p, q) = (center(a), center(b));
        let out = if source.normals {
            let v = |i: usize| a[i].lerp(b[i], phase);
            (v(1) - v(0)).cross(v(2) - v(0)).try_normalize()?
        } else {
            axis
        };
        d.p = p.lerp(q, phase) + out * self.clearance;
        if source.normals {
            d.v = glam::Quat::from_rotation_arc(axis, out) * d.v;
        }
        d.v = d.v * power + (q - p).clamp_length_max(0.22) * source.inherit;
        Some(())
    }
}
