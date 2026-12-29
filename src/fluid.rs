// SPDX-License-Identifier: GPL-3.0-only
//! Artist controls for the hot reactions and a compact wind/vortex field.
use crate::{layers::Pose, project::Project};
use glam::{Mat4, Vec3};
use serde::{Deserialize, Serialize};

// The first vector belongs to the solver checkpoint identity. The second
// belongs to relighting only. Both precede jets, so procedural stays last.
pub const SOLVER_WORDS: usize = 9;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fuel {
    #[default]
    Standard,
    Flash,
    Oil,
    Wood,
}
impl Fuel {
    // Ignition threshold, consumption rate, energy yield, smoky residue.
    fn kinetics(self) -> [f32; 4] {
        match self {
            Self::Standard => [1., 1., 1., 1.],
            Self::Flash => [0.57, 1.85, 1.18, 0.55],
            Self::Oil => [0.88, 0.76, 1.27, 1.84],
            Self::Wood => [1.19, 0.56, 0.82, 1.40],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Fluid {
    pub fuel: f32,
    pub heat: f32,
    pub burn: f32,
    pub cool: f32,
    pub expansion: f32,
    pub eddy: f32,
    pub swirl: f32,
    pub oxygen: f32,
    pub radius: f32,
    pub center: [f32; 3],
    pub wind: [f32; 3],
    pub axis: [f32; 3],
    pub micro: f32,
    pub bounce: f32,
    pub penumbra: f32,
    pub jets_only: bool,
    pub advanced: bool,
    pub transport: f32,
    pub cascade: f32,
    pub mixing: f32,
    pub scattering: f32,
    pub reconstruction: f32,
    pub sparse: bool,
    pub refinement: f32,
    pub chemistry: f32,
    pub diffusion: f32,
    pub soot: f32,
    pub material: Fuel,
    pub adaptive_steps: u32,
    pub courant: f32,
    pub front: f32,
    pub micro_roll: f32,
    pub scatter_passes: u32,
    pub phase: f32,
    pub volume_blur: f32,
    pub grain: f32,
}
impl Default for Fluid {
    fn default() -> Self {
        Self {
            fuel: 1.,
            heat: 1.,
            burn: 1.,
            cool: 1.,
            expansion: 1.,
            eddy: 0.,
            swirl: 0.,
            oxygen: 1.,
            radius: 0.65,
            center: [0., -0.15, 0.],
            wind: [0.; 3],
            axis: [0., 1., 0.],
            micro: 1.,
            bounce: 1.,
            penumbra: 1.,
            jets_only: false,
            advanced: false,
            transport: 1.,
            cascade: 1.,
            mixing: 1.,
            scattering: 1.,
            reconstruction: 1.,
            sparse: true,
            refinement: 0.,
            chemistry: 0.,
            diffusion: 0.,
            soot: 0.,
            material: Fuel::Standard,
            adaptive_steps: 1,
            courant: 2.5,
            front: 0.,
            micro_roll: 0.,
            scatter_passes: 1,
            phase: 0.,
            volume_blur: 0.,
            grain: 0.,
        }
    }
}
impl Fluid {
    /// Change only the gas model. Do not move an artist's source, override
    /// its animated fuel supply or silently change the solver resolution.
    pub fn profile(&mut self, name: &str) -> Result<(), String> {
        let model = match name {
            "burst" => Fuel::Flash,
            "oil" => Fuel::Oil,
            "wood" => Fuel::Wood,
            "cinematic" | "fast" | "mist" => Fuel::Standard,
            _ => return Err("Unknown fluid profile".into()),
        };
        self.material = model;
        self.advanced = true;
        self.sparse = true;
        self.transport = 1.;
        self.chemistry = if name == "mist" { 0. } else { 1.36 };
        self.soot = if name == "mist" { 0. } else { 1.02 };
        self.diffusion = 0.72;
        self.cascade = 1.15;
        self.mixing = 1.02;
        self.scattering = if name == "mist" { 1.27 } else { 1. };
        self.reconstruction = 1.2;
        self.refinement = if name == "fast" { 0. } else { 1.22 };
        self.front = match name {
            "fast" | "mist" => 0.,
            "burst" => 1.48,
            _ => 1.17,
        };
        self.adaptive_steps = match name {
            "fast" => 1,
            "cinematic" => 5,
            _ => 3,
        };
        self.courant = if name == "burst" { 1.55 } else { 2.25 };
        self.micro_roll = match name {
            "mist" => 0.42,
            "fast" => 0.,
            _ => 1.,
        };
        self.phase = if name == "mist" { 0.51 } else { 0.22 };
        self.scatter_passes = if name == "fast" {
            1
        } else if name == "cinematic" {
            4
        } else {
            3
        };
        self.volume_blur = if name == "fast" { 0. } else { 0.32 };
        self.grain = if name == "oil" || name == "wood" {
            1.3
        } else if name == "mist" {
            0.
        } else {
            0.63
        };
        Ok(())
    }
    pub fn valid(self) -> bool {
        [self.fuel, self.heat, self.burn, self.cool, self.expansion]
            .iter()
            .all(|v| (0.0..=6.).contains(v))
            && (0.0..=8.).contains(&self.eddy)
            && self.swirl.abs() <= 8.
            && (0.01..=3.).contains(&self.radius)
            && self.center.iter().all(|v| v.abs() <= 2.)
            && self.wind.iter().all(|v| v.abs() <= 8.)
            && self.axis.iter().all(|v| v.abs() <= 1.)
            && [self.micro, self.bounce, self.oxygen]
                .iter()
                .all(|v| (0.0..=5.).contains(v))
            && (0.0..=4.).contains(&self.penumbra)
            && (0.0..=1.).contains(&self.transport)
            && (1..=8).contains(&self.adaptive_steps)
            && (0.5..=8.).contains(&self.courant)
            && (1..=5).contains(&self.scatter_passes)
            && (-0.8..=0.8).contains(&self.phase)
            && [
                self.front,
                self.micro_roll,
                self.grain,
                self.volume_blur,
                self.cascade,
                self.mixing,
                self.scattering,
                self.reconstruction,
                self.refinement,
                self.chemistry,
                self.diffusion,
                self.soot,
            ]
            .iter()
            .all(|v| (0.0..=2.).contains(v))
    }
    pub fn simulation(mut self) -> Self {
        self.micro = 1.;
        self.bounce = 1.;
        self.penumbra = 1.;
        self.scattering = 1.;
        self.reconstruction = 1.;
        self.sparse = true;
        self.refinement = 0.;
        self.scatter_passes = 1;
        self.phase = 0.;
        self.volume_blur = 0.;
        self.grain = 0.;
        if !self.advanced {
            self.material = Fuel::Standard;
            self.front = 0.;
            self.adaptive_steps = 1;
            self.micro_roll = 0.;
            self.transport = 1.;
            self.chemistry = 0.;
            self.diffusion = 0.;
            self.soot = 0.;
            self.cascade = 1.;
            self.mixing = 1.;
        }
        if self.adaptive_steps == 1 {
            self.courant = 2.5;
        }
        self
    }
    fn solver_words(self) -> [[f32; 4]; SOLVER_WORDS] {
        if self.advanced {
            [
                [1., self.transport, self.cascade, self.mixing],
                [
                    self.scattering,
                    self.reconstruction,
                    self.sparse as u8 as f32,
                    0.,
                ],
                [self.refinement, self.chemistry, self.diffusion, self.soot],
                [0.; 4],
                [0.; 4],
                [0.; 4],
                [
                    self.adaptive_steps as f32,
                    self.simulation().courant,
                    self.front,
                    self.micro_roll,
                ],
                self.material.kinetics(),
                [
                    self.scatter_passes as f32,
                    self.phase,
                    self.volume_blur,
                    self.grain,
                ],
            ]
        } else {
            [[0.; 4]; SOLVER_WORDS]
        }
    }
}
// All renderers use the same camera expressed in the layer's local space.
// The model transform is evaluated per frame and never persisted as state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub model: Mat4,
    pub origin: f32,
    pub scale: f32,
    pub record: bool,
    pub imported: bool,
}
impl Default for View {
    fn default() -> Self {
        Self {
            model: Mat4::IDENTITY,
            origin: 0.,
            scale: 1.,
            record: false,
            imported: false,
        }
    }
}
impl Project {
    pub fn basis(&self) -> (Vec3, Vec3, Vec3) {
        let (az, ca) = self.yaw.to_radians().sin_cos();
        let (el, ce) = self.elevation.to_radians().sin_cos();
        let right = Vec3::new(ca, 0., -az);
        let eye = Vec3::new(az * ce, el, ca * ce);
        let up = eye.cross(right);
        let inv = self.view.model.transpose();
        let unit = |v| inv.transform_vector3(v).normalize_or_zero();
        (unit(right), unit(up), unit(eye))
    }
    pub fn place(&mut self, camera: &Project, pose: Pose, record: bool, imported: bool) {
        let (r, u, e) = camera.basis();
        let model = pose.model();
        let at = model.transform_point3(Vec3::ZERO);
        self.view = View {
            model,
            origin: e.dot(at),
            scale: pose.scale,
            record,
            imported,
        };
        self.pan = camera.pan + r.dot(at) * camera.zoom;
        self.offset = camera.offset - u.dot(at) * camera.zoom;
        self.zoom = camera.zoom * pose.scale;
        self.yaw = camera.yaw;
        self.elevation = camera.elevation;
    }
    pub fn render_words(&self, words: &mut Vec<[f32; 4]>, frame: usize) {
        let v = self.fluid;
        let (right, up, eye) = self.basis();
        let (a, b) = (self.shading.sun + self.yaw).to_radians().sin_cos();
        let (h, vh) = self
            .environment
            .as_ref()
            .map(|env| env.light.elevation.to_radians().sin_cos())
            .unwrap_or((0.694, 0.72));
        let sun = self
            .view
            .model
            .transpose()
            .transform_vector3(Vec3::new(a * vh, h, b * vh))
            .normalize_or_zero();
        let axis = Vec3::from(v.axis).try_normalize().unwrap_or(Vec3::Y);
        let data = [
            [v.fuel, v.heat, v.burn, v.cool],
            [v.expansion, v.eddy, v.swirl, v.oxygen],
            [v.center[0], v.center[1], v.center[2], v.radius.max(0.001)],
            [v.wind[0], v.wind[1], v.wind[2], v.micro],
            [axis.x, axis.y, axis.z, v.bounce],
            [right.x, right.y, right.z, self.pan],
            [up.x, up.y, up.z, v.penumbra],
            [
                eye.x,
                eye.y,
                eye.z,
                (self.view.record as u8 + 2 * self.stage_clip.is_some() as u8) as f32,
            ],
            [sun.x, sun.y, sun.z, self.view.imported as u8 as f32],
        ];
        words.extend(data);
        let mut solver = v.solver_words();
        solver[1][3] = self.exchange.is_some() as u8 as f32;
        if let Some(env) = &self.environment {
            let k = &env.light;
            solver[3] = Vec3::from(k.key).extend(k.exposure).to_array();
            solver[4] = Vec3::from(k.sky).extend(k.ambient).to_array();
            solver[5] = Vec3::from(k.bounce).extend(1.).to_array();
        }
        words.extend(solver);
        words.extend(self.inject_words(frame));
        words.extend(crate::procedural::words(self, frame));
    }
}
