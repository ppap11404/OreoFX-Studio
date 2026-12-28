// SPDX-License-Identifier: GPL-3.0-only
//! Local animation references. Pixels are only used for comparisons and
//! measurements. Project files retain camera, color and key edits, never paths
//! from an external asset or untrusted input.

mod decode;
mod fit;
mod metrics;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) use tests::Temp;

pub(crate) use decode::source_over;
pub use decode::{Input, LoadOptions};
pub use fit::{Fit, Mode, Signal, Target};
use image::{RgbaImage, imageops};
use metrics::Sample;
pub use metrics::Stats;
use serde::Serialize;
use std::{fs, io::Write, path::Path};

type Res<T> = Result<T, String>;
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[derive(Serialize)]
pub struct Profile {
    pub name: String,
    pub format: &'static str,
    pub size: [u32; 2],
    pub frame_count: usize,
    pub duration_ms: f64,
    pub threshold: u8,
    pub black_matte: bool,
    pub matte: Option<[u8; 3]>,
    /// Near-matching opaque corners in the first unmodified frame. A suggestion
    /// only. We never remove a background without explicit user input.
    pub corner_matte: Option<[u8; 3]>,
    pub first_visible: Option<usize>,
    pub last_visible: Option<usize>,
    pub peak_frame: Option<usize>,
    pub max_radius: f32,
    pub gradient: [[u8; 3]; 5],
}

pub struct Clip {
    pub profile: Profile,
    pub samples: Vec<Sample>,
    /// Time boundaries in milliseconds. Some GIFs have variable frame delays.
    ends: Vec<f64>,
    /// Preview copies only. Measurements have already run at source resolution.
    pub pixels: Vec<RgbaImage>,
}
impl Clip {
    pub fn page(&self, start: usize, count: usize) -> Res<serde_json::Value> {
        if start >= self.samples.len() || !(1..=512).contains(&count) {
            return Err("起始索引须在参考范围内，每页 1 至 512 帧".into());
        }
        let end = (start + count).min(self.samples.len());
        Ok(serde_json::json!({
            "profile": self.profile,
            "frames": &self.samples[start..end],
            "next_start": (end<self.samples.len()).then_some(end),
        }))
    }
    pub fn export(&self, dest: &Path) -> Res<()> {
        let mut bytes = Vec::new();
        if dest
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("json"))
        {
            #[derive(Serialize)]
            struct Report<'a> {
                profile: &'a Profile,
                frames: &'a [Sample],
            }
            serde_json::to_writer_pretty(
                &mut bytes,
                &Report {
                    profile: &self.profile,
                    frames: &self.samples,
                },
            )
            .map_err(err)?;
        } else if dest
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("csv"))
        {
            writeln!(bytes,"index,source_number,duration_ms,canvas_width,canvas_height,x,y,width,height,center_x,center_y,radius,coverage,brightness,peak_alpha,clipped,mean_r,mean_g,mean_b,gradient_0,gradient_1,gradient_2,gradient_3,gradient_4").map_err(err)?;
            let stops = self
                .profile
                .gradient
                .map(|[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}"))
                .join(",");
            for s in &self.samples {
                let [x, y, w, h] = s.stats.bounds.unwrap_or_default();
                let xy = s
                    .stats
                    .center
                    .map(|[x, y]| format!("{x:.3},{y:.3}"))
                    .unwrap_or_else(|| ",".to_string());
                let [r, g, b] = s.stats.mean_rgb;
                let [cw, ch] = self.profile.size;
                writeln!(bytes,"{},{},{:.6},{cw},{ch},{x},{y},{w},{h},{xy},{:.3},{:.8},{:.8},{},{},{r},{g},{b},{stops}",s.index,s.source_number,s.duration_ms,s.stats.radius,s.stats.coverage,s.stats.brightness,s.stats.peak_alpha,s.stats.clipped).map_err(err)?;
            }
        } else {
            return Err("参考分析仅可写入新的 JSON 或 CSV 文件".into());
        }
        let mut output = fs::File::create_new(dest).map_err(err)?;
        if let Err(e) = output.write_all(&bytes).and_then(|_| output.flush()) {
            drop(output);
            let _ = fs::remove_file(dest);
            return Err(err(e));
        }
        Ok(())
    }
    /// Precisely match the project preview coordinates for wide or tall assets.
    pub fn square(&self, index: usize, side: u32) -> Res<RgbaImage> {
        let source = self.pixels.get(index).ok_or("未缓存参考帧")?;
        let image = resize(source.clone(), side);
        let mut square = RgbaImage::new(side, side);
        let x = i64::from((side - image.width()) / 2);
        let y = i64::from((side - image.height()) / 2);
        imageops::replace(&mut square, &image, x, y);
        Ok(square)
    }
}

/// Resample in premultiplied space so transparent RGB cannot bleed into edges.
pub(crate) fn resize(mut image: RgbaImage, side: u32) -> RgbaImage {
    let (w, h) = image.dimensions();
    let longest = w.max(h);
    if longest == side {
        return image;
    }
    let scale = |n: u32| ((n * side + longest / 2) / longest).max(1);
    for c in image.pixels_mut() {
        let a = u32::from(c.0[3]);
        for channel in &mut c.0[..3] {
            *channel = ((u32::from(*channel) * a + 127) / 255) as u8;
        }
    }
    let mut result = imageops::resize(&image, scale(w), scale(h), imageops::FilterType::Triangle);
    for c in result.pixels_mut() {
        let a = u32::from(c.0[3]).max(1);
        for channel in &mut c.0[..3] {
            *channel = ((u32::from(*channel) * 255 + a / 2) / a).min(255) as u8;
        }
    }
    result
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Sync {
    #[default]
    Stretch,
    Index,
    Time,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Timing {
    pub sync: Sync,
    pub offset: i32,
    pub looping: bool,
}
impl Timing {
    pub fn index(self, clip: &Clip, p: &crate::project::Project, f: usize) -> usize {
        let n = clip.samples.len();
        let t = f.clamp(p.first, p.last) - p.first;
        let span = (p.last - p.first).max(1);
        let index = match self.sync {
            Sync::Stretch => (t * (n - 1) + span / 2) / span,
            Sync::Index => t,
            Sync::Time => {
                let mut ms = t as f64 * 1000. / f64::from(p.fps.max(1));
                if self.looping {
                    ms = (ms + 1e-6).rem_euclid(clip.profile.duration_ms);
                } else {
                    ms += 1e-6;
                }
                clip.ends.partition_point(|&e| e <= ms).min(n - 1)
            }
        } as i64
            + i64::from(self.offset);
        if self.looping {
            index.rem_euclid(n as i64) as usize
        } else {
            index.clamp(0, n as i64 - 1) as usize
        }
    }
}
