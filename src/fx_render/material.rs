// SPDX-License-Identifier: GPL-3.0-only
//! Linear-light material evaluation. A material can be shared by all particles in
//! a renderer, with per-particle dynamic inputs from the simulation attribute table.
use super::*;
use crate::particles::Texture;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Blend {
    #[default]
    Over,
    Add,
    Screen,
    Multiply,
    Refract,
    Erase,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Material {
    pub blend: Blend,
    pub tint: [f32; 4],
    pub emission: f32,
    pub illuminate: f32,
    pub roughness: f32,
    pub metal: f32,
    pub rim: f32,
    pub fresnel: f32,
    pub gain: f32,
    pub glow: f32,
    pub turbulence: f32,
    pub frequency: f32,
    pub octaves: usize,
    pub flow: [f32; 3],
    pub distortion: f32,
    pub dissolve: f32,
    pub edge: f32,
    pub edge_color: [f32; 3],
    pub softness: f32,
    pub depth_fade: f32,
    pub occlusion: f32,
    pub uv_scale: [f32; 2],
    pub scroll: [f32; 2],
    pub rotation: f32,
    pub normal_strength: f32,
    pub temperature: f32,
    pub temperature_attr: String,
    pub opacity_attr: String,
    pub emission_attr: String,
    pub dissolve_attr: String,
    pub radius_attr: String,
    pub mask_attr: String,
    pub mask_channel: usize,
    pub rate: f32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub texture: Option<Arc<Texture>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mask: Option<Arc<Texture>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normal_map: Option<Arc<Texture>>,
}
impl Default for Material {
    fn default() -> Self {
        Self {
            blend: Blend::Over,
            tint: [1.; 4],
            emission: 0.,
            illuminate: 0.,
            roughness: 0.63,
            metal: 0.,
            rim: 0.,
            fresnel: 2.6,
            gain: 1.,
            glow: 0.,
            turbulence: 0.,
            frequency: 4.2,
            octaves: 3,
            flow: [0.006, -0.011, 0.009],
            distortion: 0.,
            dissolve: 0.,
            edge: 0.08,
            edge_color: [1., 0.32, 0.055],
            softness: 0.55,
            depth_fade: 0.003,
            occlusion: 1.,
            uv_scale: [1., 1.],
            scroll: [0.; 2],
            rotation: 0.,
            normal_strength: 1.,
            temperature: 0.,
            temperature_attr: String::new(),
            opacity_attr: String::new(),
            emission_attr: String::new(),
            dissolve_attr: String::new(),
            radius_attr: String::new(),
            mask_attr: String::new(),
            mask_channel: 3,
            rate: 1.,
            texture: None,
            mask: None,
            normal_map: None,
        }
    }
}
impl Material {
    pub fn valid(&self) -> bool {
        self.tint
            .iter()
            .chain(&self.edge_color)
            .all(|x| (0.0..=64.).contains(x))
            && self
                .uv_scale
                .iter()
                .chain(&self.scroll)
                .chain(&self.flow)
                .all(|x| x.abs() <= 1000.)
            && [
                self.roughness,
                self.metal,
                self.softness,
                self.dissolve,
                self.edge,
            ]
            .iter()
            .all(|x| (0.0..=1.).contains(x))
            && [
                self.emission,
                self.illuminate,
                self.rim,
                self.fresnel,
                self.gain,
                self.glow,
                self.turbulence,
                self.depth_fade,
                self.occlusion,
                self.normal_strength,
                self.rate,
            ]
            .iter()
            .all(|x| (0.0..=64.).contains(x))
            && self.rotation.abs() <= 36000.
            && (0.0..=1e5).contains(&self.temperature)
            && self.distortion.abs() <= 2.
            && (0.01..=512.).contains(&self.frequency)
            && (1..=7).contains(&self.octaves)
            && self.mask_channel < 4
            && [
                &self.temperature_attr,
                &self.opacity_attr,
                &self.emission_attr,
                &self.dissolve_attr,
                &self.radius_attr,
                &self.mask_attr,
            ]
            .iter()
            .all(|s| s.len() <= 100)
    }
    pub fn attributes(&self) -> [&str; 6] {
        [
            &self.temperature_attr,
            &self.opacity_attr,
            &self.emission_attr,
            &self.dissolve_attr,
            &self.radius_attr,
            &self.mask_attr,
        ]
    }
}
pub(super) fn hash(x: u32) -> u32 {
    let x = (x ^ (x >> 16)).wrapping_mul(0x7feb352d);
    let x = (x ^ (x >> 15)).wrapping_mul(0x846ca68b);
    x ^ (x >> 16)
}
pub(super) fn unit(x: u32) -> f32 {
    (hash(x) >> 8) as f32 * (1. / 16777216.)
}
pub(super) fn noise(p: Vec3) -> f32 {
    let floor = p.floor();
    let s = p - floor;
    let f = s * s * (Vec3::splat(3.) - 2. * s);
    let [x, y, z] = floor.as_ivec3().to_array();
    let at = |i, j, k| {
        unit(
            (x.wrapping_add(i) as u32).wrapping_mul(1619)
                ^ (y.wrapping_add(j) as u32).wrapping_mul(31337)
                ^ (z.wrapping_add(k) as u32).wrapping_mul(6971),
        )
    };
    let row = |j, k| at(0, j, k) * (1. - f.x) + at(1, j, k) * f.x;
    let plane = |k| row(0, k) * (1. - f.y) + row(1, k) * f.y;
    plane(0) * (1. - f.z) + plane(1) * f.z
}
pub(super) fn fbm(mut p: Vec3, oct: usize) -> f32 {
    let mut f = 0.;
    let mut total = 0.;
    let mut amp = 1.;
    for _ in 0..oct {
        f += amp * noise(p);
        total += amp;
        amp *= 0.52;
        p = Vec3::new(p.y + p.x * 0.18, p.z - p.x * 0.14, p.x - p.y * 0.18) * 2.007
            + Vec3::new(2.43, 7.39, 4.22);
    }
    f / total
}
pub(super) fn blackbody(k: f32) -> Vec3 {
    // Approximate chromaticity in the display gamut; intensity stays independent.
    let t = k.clamp(800., 40000.) / 100.;
    let r = if t <= 66. {
        255.
    } else {
        329.69873 * (t - 60.).powf(-0.13320476)
    };
    let g = if t <= 66. {
        99.4708 * t.ln() - 161.11957
    } else {
        288.12216 * (t - 60.).powf(-0.07551485)
    };
    let b = if t >= 66. {
        255.
    } else if t <= 19. {
        0.
    } else {
        138.51773 * (t - 10.).ln() - 305.0448
    };
    let rgb = (Vec3::new(r, g, b) / 255.).clamp(Vec3::ZERO, Vec3::ONE);
    rgb * rgb
}

pub(super) struct Shade<'a> {
    pub m: &'a Material,
    pub base: Vec4,
    pub t: f32,
    pub key: f32,
    pub radius: f32,
    pub dissolve: f32,
    pub power: f32,
    pub head: f32,
    pub phase: Vec3,
}
impl<'a> Shade<'a> {
    pub fn new(p: &Particle, r: &'a Renderer, cam: &Camera) -> Self {
        let m = &r.material;
        let value = |key: &str, default: f32| {
            if key.is_empty() {
                default
            } else {
                p.value(key).x
            }
        };
        let k = value(&m.temperature_attr, m.temperature);
        let c = if k > 0. { blackbody(k) } else { Vec3::ONE };
        let life = (p.age / p.life.max(0.001)).clamp(0., 1.);
        let fade = if r.fade_in > 0. {
            smooth(0., r.fade_in, life)
        } else {
            1.
        } * if r.fade_out > 0. {
            smooth(0., r.fade_out, 1. - life)
        } else {
            1.
        };
        let alpha = value(&m.opacity_attr, 1.) * value(&m.mask_attr, 1.) * fade;
        let base = p.color * Vec4::from(m.tint) * (c * m.gain).extend(alpha);
        let radius = (p.size * r.scale * value(&m.radius_attr, 1.)).clamp(0., 100.);
        let phase = Vec3::from(m.flow) * cam.frame as f32 + Vec3::splat(unit(p.id) * 27.);
        Self {
            m,
            base,
            t: p.age,
            key: p.angle.z + m.rotation.to_radians() * p.age,
            radius,
            phase,
            dissolve: value(&m.dissolve_attr, m.dissolve).clamp(0., 1.),
            power: (m.emission * value(&m.emission_attr, 1.)).clamp(0., 1000.),
            head: (radius * cam.scale * 2.).max(1.),
        }
    }
    // Multipliers only. Volumes integrate emission, extinction and direct light
    // along the ray; a neutral texture must not light the surface a second time.
    pub fn texel(&self, uv: Vec2, normal: &mut Vec3, cam: &Camera) -> Vec4 {
        let m = self.m;
        let (mut c, mut a, mut n) = (Vec3::ONE, 1.0_f32, *normal);
        if m.texture.is_some() || m.mask.is_some() || m.normal_map.is_some() {
            let scroll = uv * Vec2::from(m.uv_scale) + Vec2::from(m.scroll) * self.t;
            let tile = scroll - scroll.floor();
            let f = (self.t * m.rate) as usize;
            let read = |t: &Texture| t.view(f % t.len(), self.head).tiled(tile.x, tile.y);
            if let Some(tex) = &m.texture {
                let sample = read(tex);
                c *= sample.truncate() / sample.w.max(1e-6);
                a *= sample.w;
            }
            if let Some(tex) = &m.mask {
                let q = read(tex);
                a *= q[m.mask_channel];
            }
            if let Some(tex) = &m.normal_map {
                let q = read(tex);
                if q.w < 1e-6 {
                    return c.extend(a);
                }
                let v = (q.truncate() / q.w.max(1e-6)).powf(0.5) * 2. - 1.;
                let tangent = cam.right - n * n.dot(cam.right);
                if tangent.length_squared() > 1e-6 {
                    let t = tangent.normalize();
                    n = (n + (t * v.x + n.cross(t) * v.y) * m.normal_strength).normalize_or_zero();
                }
            }
        }
        *normal = n;
        c.extend(a)
    }
    pub fn shade(
        &self,
        uv: Vec2,
        mut n: Vec3,
        normal_view: f32,
        cam: &Camera,
        shape: f32,
        grain: f32,
    ) -> Vec4 {
        let m = self.m;
        let mut c = self.base.truncate();
        let mut a = self.base.w * shape;
        if self.dissolve > 0. {
            let edge = m.edge.max(0.0001);
            let f = grain - self.dissolve;
            a *= smooth(-edge, edge, f) * (1. - smooth(0.96, 1., self.dissolve));
            c = c.lerp(
                Vec3::from(m.edge_color),
                1. - smooth(0., edge * 1.8, f.abs()),
            );
        }
        if m.turbulence > 0. {
            let v = (1. + (grain - 0.5) * m.turbulence).max(0.);
            a *= v;
            c *= v.sqrt();
        }
        let texel = self.texel(uv, &mut n, cam);
        c *= texel.truncate();
        a *= texel.w;
        if m.illuminate > 0. {
            let diffuse = n.dot(cam.sun).max(0.);
            let shininess = 2. + 124. * (1. - m.roughness).powi(3);
            let spec = n.dot(cam.half).max(0.).powf(shininess);
            let key = cam.key * (diffuse * (1. - m.metal * 0.68));
            let ambient = cam.fill * (0.57 + 0.43 * n.y.max(0.));
            let f0 = Vec3::splat(0.05).lerp(c, m.metal);
            let lit = c * (key + ambient) + f0 * spec * cam.key * (1. + (1. - m.roughness) * 2.);
            c = c.lerp(lit, m.illuminate.min(1.)) * m.illuminate.max(1.);
        }
        let rim = if m.rim > 0. {
            m.rim * (1. - normal_view.abs().min(1.)).powf(m.fresnel)
        } else {
            0.
        };
        (c * (1. + self.power + rim)).extend(a.clamp(0., 1.))
    }
}
