// SPDX-License-Identifier: GPL-3.0-only
//! Filtered reference data only. No project, path or script is ever read from a profile.
use super::*;
use crate::reference::Stats;
use image::RgbaImage;
use serde::Deserialize;

#[derive(Clone, Copy, Default)]
pub(super) struct Features {
    pub timing: bool,
    pub bounds: bool,
    pub colors: bool,
    pub shape: bool,
    pub motion: bool,
    pub material: bool,
    pub events: bool,
}
impl Features {
    fn from(names: &[String]) -> Self {
        let has = |s: &str| names.iter().any(|x| x == s);
        Self {
            timing: has("timing"),
            bounds: has("bounds"),
            colors: has("colors"),
            shape: has("shape"),
            motion: has("motion"),
            material: has("material"),
            events: has("events"),
        }
    }
    pub fn design(self) -> bool {
        self.shape || self.material || self.colors
    }
}

#[derive(Deserialize)]
pub(super) struct Tip {
    pub angle_deg: f32,
    pub prominence_px: f32,
    pub radius_px: f32,
}

#[derive(Deserialize, Default)]
#[serde(default)]
pub(super) struct Row {
    pub time_ms: f64,
    pub duration_ms: f64,
    pub coverage: f32,
    pub bounds: Option<[u32; 4]>,
    pub center: Option<[f32; 2]>,
    pub clipped: bool,
    pub brightness: f32,
    pub mean_rgb: [u8; 3],
    pub highlight_rgb: [u8; 3],
    pub shadow_rgb: [u8; 3],
    pub fire: f32,
    pub smoke: f32,
    pub complexity: f32,
    pub ring: f32,
    pub specks: usize,
    pub branches: usize,
    pub tips: Vec<Tip>,
    pub motion: f32,
    pub flow_px: [f32; 2],
    #[serde(skip)]
    pub spatial: super::spatial::Spatial,
}
impl Row {
    pub fn extent(&self) -> [f32; 2] {
        self.bounds
            .map_or([0.; 2], |[_, _, w, h]| [w as f32, h as f32])
    }
    pub fn aspect(&self) -> f32 {
        let [w, h] = self.extent();
        h / w.max(1.)
    }
    pub fn annulus(&self) -> f32 {
        self.ring.max(self.spatial.ring)
    }
}
#[derive(Deserialize)]
pub(super) struct Event {
    pub kind: String,
    pub frame: usize,
}
pub(super) struct Source {
    pub names: Vec<String>,
    pub has: Features,
    pub rows: Vec<Row>,
    pub size: [u32; 2],
    pub events: Vec<Event>,
    pub duration: f64,
    pub from_profile: bool,
    pub corner_matte: bool,
    pub threshold: u8,
}
impl Source {
    pub fn load(h: &Host, a: &Value, p: &Project) -> Res<Self> {
        let mut samples = Vec::new();
        let mut visible = false;
        let mut observe = |names: &[String], threshold: u8, stats: Stats, img: &RgbaImage| {
            let has = Features::from(names);
            visible |= stats.coverage > 0.;
            samples.push(super::spatial::measure(has, threshold, stats, img));
        };
        let mut profile = vision::describe_with(h, a, p, &mut observe)?;
        let names: Vec<String> = read(&profile["features"])?;
        let has = Features::from(&names);
        let size = read(&profile["size"])?;
        let threshold = field(&profile["profile"], "threshold", 4u8)?;
        if threshold == 0 {
            return Err("Reference threshold must be in 1..255".into());
        }
        let mut rows: Vec<Row> = serde_json::from_value(profile["frames"].take()).map_err(err)?;
        let events = if has.events {
            serde_json::from_value(profile["events"].take()).map_err(err)?
        } else {
            vec![]
        };
        let from_profile = samples.is_empty();
        if from_profile
            && ["matte", "black_matte", "palette", "sequence", "threshold"]
                .iter()
                .any(|k| a.get(*k).is_some())
        {
            return Err("Saved profiles are measured data. Apply matte/palette/sequence/threshold when reading the original images.".into());
        }
        for (r, obs) in rows.iter_mut().zip(samples) {
            r.spatial = obs;
        }
        if rows.is_empty() || rows.len() > project::MAX_FRAMES {
            return Err("Invalid reference length".into());
        }
        if rows.iter().any(|r| {
            r.specks > 20_000
                || r.branches > 18
                || r.tips.len() > 18
                || !(0.0..=1.0001).contains(&r.ring)
                || !(0.0..=1000.).contains(&r.complexity)
                || r.flow_px.iter().any(|v| !v.is_finite() || v.abs() > 32768.)
        }) {
            return Err("Invalid reference shape or motion signal".into());
        }
        if !from_profile && !visible
            || (has.timing || has.bounds) && rows.iter().all(|r| r.coverage <= 0.)
        {
            return Err("All frames are transparent at this threshold. Check the palette, matte and threshold.".into());
        }
        if has.bounds && rows.iter().any(|r| (r.coverage > 0.) != r.bounds.is_some()) {
            return Err("Reference coverage does not agree with the frame bounds.".into());
        }
        let duration = rows.last().map_or(0., |r| r.time_ms + r.duration_ms);
        let corner_matte = profile["profile"]["corner_matte"].is_array()
            && !profile["profile"]["matte"].is_array();
        Ok(Self {
            names,
            has,
            rows,
            size,
            events,
            duration,
            from_profile,
            corner_matte,
            threshold,
        })
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }
    pub fn last(&self) -> usize {
        self.len() - 1
    }
    pub fn side(&self) -> f32 {
        self.size[0].max(self.size[1]) as f32
    }
    /// Align first and last sample starts. This preserves irregular interior
    /// GIF/APNG delays as well as exact frame numbers for uniform sequences.
    pub fn relative(&self, i: usize) -> f64 {
        let last = self.rows[self.last()].time_ms;
        if self.has.timing && last > 0. {
            self.rows[i].time_ms / last
        } else {
            i as f64 / self.last().max(1) as f64
        }
    }
    pub fn at(&self, relative: f64) -> usize {
        let fraction = relative.clamp(0., 1.);
        if self.has.timing && self.rows[self.last()].time_ms > 0. {
            let t = self.rows[self.last()].time_ms * fraction;
            let i = self
                .rows
                .partition_point(|v| v.time_ms < t)
                .min(self.last());
            if i > 0 && t - self.rows[i - 1].time_ms < self.rows[i].time_ms - t {
                i - 1
            } else {
                i
            }
        } else {
            (self.last() as f64 * fraction).round() as usize
        }
    }
    pub fn event(&self, name: &str) -> Option<usize> {
        self.events.iter().find(|e| e.kind == name).map(|e| e.frame)
    }
}
