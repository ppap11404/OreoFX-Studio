// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use signals::{Burst, Signal};
use spatial::{Color, Light};

pub(super) struct Palette {
    pub flame: [u8; 3],
    pub smoke: [u8; 3],
    pub top: [u8; 3],
    pub dark: [u8; 3],
    pub mean: [u8; 3],
}
pub(super) struct Analysis {
    pub src: Source,
    pub coverage: Signal,
    pub fire: Signal,
    pub smoke: Signal,
    pub wave: Signal,
    pub particles: Signal,
    pub branches: Signal,
    pub lobes: Vec<signals::Lobe>,
    pub bursts: Vec<Burst>,
    pub light: Light,
    pub palette: Palette,
    pub family: &'static str,
    pub confidence: f32,
    pub bounds: [f32; 2],
    pub center: [f32; 2],
    pub aspect: f32,
    pub flow: [f32; 2],
    pub transition: Option<usize>,
    pub onset: usize,
    pub end: usize,
}
impl Analysis {
    pub fn scan(src: Source) -> Self {
        let has = src.has;
        let rows = &src.rows;
        let coverage = Signal::new(rows.iter().map(|r| r.coverage).collect(), 1e-9, 0.03);
        let weight = |i: usize| {
            if has.timing || has.bounds {
                coverage.level[i].sqrt()
            } else {
                1.
            }
        };
        let signal = |sample: fn(&source::Row) -> f32, min, typical| {
            Signal::new(
                rows.iter()
                    .enumerate()
                    .map(|(i, r)| sample(r) * weight(i))
                    .collect(),
                min,
                typical,
            )
        };
        let fire = signal(|r| r.fire, 0.045, 0.41);
        let smoke = signal(|r| r.smoke, 0.105, 0.62);
        let mut wave = Signal::new(
            rows.iter()
                .enumerate()
                .map(|(i, r)| {
                    let stable = rows[i.saturating_sub(1)..=(i + 1).min(src.last())]
                        .iter()
                        .filter(|v| v.spatial.outer_ring > 0.19)
                        .count()
                        >= 2;
                    let outer = if stable { r.spatial.outer_ring } else { 0. };
                    let value = r.annulus().max(outer);
                    if value < 0.16 { 0. } else { value * weight(i) }
                })
                .collect(),
            if fire.present { 0.30 } else { 0.32 },
            0.76,
        );
        if wave.present {
            // Ignore disconnected noise in the late smoke when timing a ring.
            wave.first = wave.peak;
            wave.last = wave.peak;
            while wave.first > 0 && wave.level[wave.first - 1] >= 0.22 {
                wave.first -= 1;
            }
            while wave.last < src.last() && wave.level[wave.last + 1] >= 0.22 {
                wave.last += 1;
            }
        }
        let particles = signal(|r| r.specks.max(r.spatial.fragments) as f32, 1.6, 9.);
        let branches = signal(|r| r.branches as f32, 1.6, 6.);
        let lobes = signals::lobes(&src, &branches);
        let bursts = signals::bursts(&src, &coverage);
        let light = Light::from(&src);
        let transition = if fire.present && smoke.present {
            (fire.peak + 1..src.len()).find(|&i| {
                rows[i].smoke > rows[i].fire * 1.2 && rows[i].smoke > 0.18 && weight(i) > 0.15
            })
        } else {
            None
        };
        let mut mean = Color::default();
        let mut dark = Color::default();
        let mut top = Color::default();
        let mut hot = Color::default();
        let mut neutral = Color::default();
        let mut core = Color::default();
        let mut bounds = [0f32; 2];
        let mut center = [0.; 2];
        let mut m = 0.;
        let mut flow = [0.; 2];
        let mut motion_weight = 0.;
        let mut aspect = 0.;
        let mut aspect_weight = 0.;
        for (i, r) in rows.iter().enumerate() {
            let w = weight(i);
            if has.colors
                && (r.brightness > 0.
                    || r.mean_rgb != [0; 3]
                    || (has.timing || has.bounds) && w > 0.)
            {
                mean.add(r.mean_rgb, w);
                dark.add(r.shadow_rgb, w);
                top.add(r.highlight_rgb, w * (0.1 + r.brightness));
                hot.add(r.spatial.fire.rgb().unwrap_or(r.mean_rgb), w * r.fire);
                core.add(r.highlight_rgb, w * r.fire.powi(2) * r.brightness);
                neutral.add(r.spatial.smoke.rgb().unwrap_or(r.mean_rgb), w * r.smoke);
            }
            if let Some(c) = r.center {
                let e = r.extent();
                for j in 0..2 {
                    bounds[j] = bounds[j].max(e[j]);
                    center[j] += c[j] * w * w;
                }
                m += w * w;
                aspect += r.aspect().min(6.) * w;
                aspect_weight += w;
            }
            if r.motion > 0.0001 {
                flow[0] += w * r.flow_px[0];
                flow[1] += w * r.flow_px[1];
                motion_weight += w;
            }
        }
        center = center.map(|x| x / m.max(1e-9));
        aspect /= aspect_weight.max(1e-9);
        flow = flow.map(|v| v / motion_weight.max(1e-9));
        let mean = mean.rgb().unwrap_or([0; 3]);
        let palette = Palette {
            mean,
            top: if fire.present { core.rgb() } else { None }
                .or_else(|| top.rgb())
                .unwrap_or(mean),
            dark: dark.rgb().unwrap_or(mean),
            flame: hot.rgb().unwrap_or(mean),
            smoke: neutral.rgb().unwrap_or(mean),
        };
        let onset = if has.timing {
            coverage.level.iter().position(|&s| s >= 0.005).unwrap_or(0)
        } else {
            src.event("onset").unwrap_or(0)
        };
        let end = if has.timing {
            coverage
                .level
                .iter()
                .rposition(|&s| s >= 0.005)
                .unwrap_or(src.last())
        } else {
            src.event("last_visible").unwrap_or(src.last())
        };
        let mut result = Self {
            src,
            coverage,
            fire,
            smoke,
            wave,
            particles,
            branches,
            lobes,
            bursts,
            light,
            palette,
            family: "unknown",
            confidence: 0.,
            bounds,
            center,
            aspect,
            flow,
            transition,
            onset,
            end,
        };
        (result.family, result.confidence) = result.classify();
        result
    }
    fn classify(&self) -> (&'static str, f32) {
        let has = self.src.has;
        if !has.design() {
            return ("unknown", 0.);
        }
        let [red, green, blue] = self.palette.mean.map(f32::from);
        let cold = has.colors && blue > red + 18. && green > red + 7.;
        let bright = has.colors && blue > 180. && green > 130.;
        let water = cold && red > 80. && (blue - green).abs() <= 24. && blue < 233. && green > 142.;
        let ball = has.bounds && (0.77..=1.25).contains(&self.aspect);
        let long = self.src.len() >= 16;
        let spray = self.particles.present || self.branches.max > 3.;
        let rough = self.src.rows.iter().any(|r| r.complexity > 1.7);
        if self.fire.present && (self.fire.max > 0.13 || self.transition.is_some()) {
            return (
                "explosion",
                (self.fire.confidence + 0.1 * f32::from(self.transition.is_some()))
                    .clamp(0.42, 0.9),
            );
        }
        if water && has.bounds {
            let side = self.src.side();
            let shift = (self.center[0] - self.src.size[0] as f32 * 0.5).abs() / side;
            if self.aspect < 0.59 && (shift > 0.045 || self.flow[0].abs() / side > 0.002) {
                return ("jet", 0.67);
            }
            if self.smoke.present && self.flow[1] / side < -0.0005 && self.branches.max < 2.6 {
                return ("underwater", 0.65);
            }
            if spray && rough {
                return ("splash", 0.62);
            }
        }
        if cold && ball && long && (bright || self.wave.present || !spray) {
            return ("energy", if bright { 0.76 } else { 0.58 });
        }
        if cold && self.aspect > 1.72 && (spray || self.flow[1] < -0.2) {
            return ("jet", 0.55);
        }
        if cold && self.aspect > 0. && self.aspect < 0.94 && spray && rough {
            return ("splash", 0.58);
        }
        if self.wave.present && (self.wave.max >= 0.54 || self.aspect < 0.68) {
            return ("wave", self.wave.confidence.min(0.84));
        }
        if cold && long && (self.particles.present || self.flow[1] < -0.15) && self.smoke.present {
            return ("underwater", 0.46);
        }
        if self.smoke.present || has.colors && green > red + 16. && green > blue + 15. {
            return ("smoke", self.smoke.confidence.clamp(0.41, 0.83));
        }
        if cold && bright && has.bounds && ball {
            return ("energy", 0.45);
        }
        if self.branches.present || self.particles.present {
            return ("explosion", 0.38);
        }
        ("unknown", 0.)
    }
    pub fn filamentary(&self) -> bool {
        if !self.src.has.shape || !self.wave.present || !self.particles.present {
            return false;
        }
        if self.src.has.bounds {
            let canvas = self.src.size[0] as f32 * self.src.size[1] as f32;
            let fill = self.coverage.max * canvas / (self.bounds[0] * self.bounds[1]).max(1.);
            return fill < 0.235 && self.branches.max >= 3. && self.wave.max > 0.44;
        }
        false
    }
    pub fn report(&self, elevation: f32) -> Value {
        let has = self.src.has;
        let mut report = json!({"schema":"oreofx.decomposition/1","features":self.src.names,"size":self.src.size,
            "frame_count":self.src.len(),"threshold":self.src.threshold,"input":if self.src.from_profile{"profile"}else{"images"},
            "method":"2D visual estimates. Confidence is heuristic evidence, not a probability or physical inversion."});
        let mut warnings = Vec::new();
        if has.timing {
            report["timing"] = json!({"duration_ms":self.src.duration,"first_visible":self.onset,"last_visible":self.end,
                "coverage":self.coverage.json()});
        }
        if has.bounds {
            report["bounds"] = json!({"max_size_px":self.bounds,"mean_center_px":self.center,"mean_height_over_width":self.aspect});
            if self.src.rows.iter().any(|r| r.clipped) {
                warnings.push("Clipped reference bounds are lower limits.");
            }
        }
        if has.motion {
            report["motion"] = json!({"mean_flow_px_per_frame":self.flow,"positive_y":"down"});
        }
        if has.timing || has.events {
            report["bursts"] = json!(self.bursts);
        }
        if has.events {
            report["events"] = json!(
                self.src
                    .events
                    .iter()
                    .map(|e| json!({"kind":e.kind,"frame":e.frame}))
                    .collect::<Vec<_>>()
            );
        }
        if has.material {
            report["components"]["fire"] = self.fire.json();
            report["components"]["smoke"] = self.smoke.json();
            report["warm_to_neutral_frame"] = json!(self.transition);
            warnings.push("Warm light and neutral smoke overlap. Colors alone cannot identify fuel, vapor or translucent surfaces.");
        }
        if has.shape {
            report["components"]["shockwave"] = self.wave.json();
            report["components"]["branches"] = self.branches.json();
            report["components"]["particles"] = self.particles.json();
            report["components"]["branches"]["angles_clockwise_from_up_deg"] =
                json!(self.lobes.iter().map(|l| l.angle_deg).collect::<Vec<_>>());
            report["components"]["branches"]["directions"] = json!(self.lobes);
            if self.wave.present {
                let r = &self.src.rows[self.wave.peak];
                if r.spatial.ring > 0.16 && r.spatial.thickness > 0. && r.spatial.thickness < 1. {
                    report["components"]["shockwave"]["relative_thickness"] =
                        json!(r.spatial.thickness);
                }
            }
            warnings.push("Branches are silhouette peaks. Detached bright fragments can also be dither or foam. A hollow rim can be a dome.");
        }
        if has.colors {
            let c = &self.palette;
            report["colors"] = json!({"mean_rgb":c.mean,"high_rgb":c.top,"low_rgb":c.dark});
            if has.material && self.fire.present {
                report["colors"]["warm_rgb"] = json!(c.flame);
            }
            if has.material && self.smoke.present {
                report["colors"]["neutral_rgb"] = json!(c.smoke);
            }
            let sun = self.light.sun(elevation);
            report["main_light"] = json!({"confidence":self.light.confidence,"observations":self.light.observations,
                "screen_clockwise_from_up_deg":self.light.angle,"sun_degrees":sun,"camera_elevation_deg":elevation,
                "status":if sun.is_some(){"estimated"}else{"unknown"}});
            if self.src.from_profile {
                warnings.push("Profiles do not contain spatial luminance. Reopen the original images for a light estimate.");
            } else if sun.is_none() {
                warnings.push(
                    "Not enough consistent non-emissive shading. Existing sun direction retained.",
                );
            } else {
                warnings.push("A raised light on the front hemisphere is assumed. Backlighting and self-emission can reverse the estimate.");
            }
            if self.src.corner_matte {
                warnings.push("An opaque corner color was detected. Specify matte only when the reference has a flat background.");
            }
        }
        if has.design() {
            report["family"] = json!({"suggested":self.family,"confidence":self.confidence});
            if self.confidence < 0.6 {
                warnings.push("Family is ambiguous. Set family explicitly when liquid, vapor or energy is known.");
            }
        }
        if self.src.len() == 1 {
            warnings.push("Still image. No temporal evolution was measured.");
        }
        report["uncertainty"] = json!(warnings);
        report
    }
}
