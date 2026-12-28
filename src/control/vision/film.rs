// SPDX-License-Identifier: GPL-3.0-only
//! Frame transport shared by still contact sheets and APNG scene exports.
//! Stream time first on GPU. File sets stream one member at a time. Retain
//! prior frames only while a delayed placement or a pending view uses them.
use super::manifest::AssetSet;
use super::*;
use std::collections::{BTreeMap, BTreeSet};

pub(super) type Cache = BTreeMap<usize, Vec<RgbaImage>>;
const CACHE_BYTES: usize = 224 << 20;

pub(super) struct Film {
    project: Project,
    assets: Option<AssetSet>,
    opts: LoadOptions,
    pub format: &'static str,
    pub source: [u32; 2],
    pub scaled: [u32; 2],
    pub scale: f32,
    pub selected: Vec<usize>,
    pub views: Vec<usize>,
    pub angles: Vec<f32>,
    pub duration_ms: Vec<f64>,
    pub looping: bool,
    pub indexed: bool,
    pub frame_count: usize,
}

pub(super) fn resize(img: &RgbaImage, dims: [u32; 2], indexed: bool) -> RgbaImage {
    let [w, h] = dims;
    if indexed && w >= img.width() && h >= img.height() {
        image::imageops::resize(img, w, h, image::imageops::FilterType::Nearest)
    } else {
        resample(img, w, h)
    }
}

pub(super) fn dimensions(src: [u32; 2], scale: f32) -> Res<[u32; 2]> {
    let dims = src.map(|n| ((n as f32 * scale).round() as u32).max(1));
    if !scale.is_finite() || scale <= 0. || dims.iter().any(|&n| n > 2048) {
        return Err("Scaled sprite exceeds 2048 pixels per side. Reduce scale".into());
    }
    Ok(dims)
}

impl Film {
    pub fn open(h: &Host, a: &Value, p: &Project, frame: usize, save: bool) -> Res<Self> {
        let asset = a.get("path").is_some();
        if asset && (a.get("layer").is_some() || a.get("draft").is_some()) {
            return Err("layer and draft apply only to project renders".into());
        }
        if !asset && (a.get("palette").is_some() || a["sequence"] == true) {
            return Err("palette and sequence require path".into());
        }
        let mut project = render_project(p, a)?;
        let mut opts = options(a, p)?;
        let assets = if asset {
            Some(AssetSet::open(h, a)?)
        } else {
            None
        };
        let header = assets.as_ref().and_then(|s| s.info.as_ref());
        let default_faces = assets
            .as_ref()
            .map_or(project.scene.faces, |s| s.inputs.len());
        let faces = int(a, "directions", default_faces);
        if !matches!(faces, 1 | 8 | 16 | 32) || asset && faces != default_faces {
            return Err("Requested directions do not match the available views".into());
        }
        if a.get("views").is_some() && a.get("view").is_some() {
            return Err("Specify view or views".into());
        }
        let default_view = if asset || a.get("directions").is_some() {
            0
        } else {
            project.scene.view
        };
        let views: Vec<usize> = if let Some(v) = a.get("views") {
            read(v)?
        } else if let Some(v) = a.get("view") {
            vec![read(v)?]
        } else if a.get("directions").is_some() {
            (0..faces).collect()
        } else {
            vec![default_view]
        };
        if views.is_empty()
            || views.len() > faces
            || views.iter().any(|&v| v >= faces)
            || views.iter().copied().collect::<BTreeSet<_>>().len() != views.len()
        {
            return Err("Use distinct available view indices".into());
        }
        let mut times = Vec::new();
        let (format, source, total, first, last, poster) = if let Some(m) = header {
            if a.get("fps").is_none() {
                opts.fps = m.fps;
            }
            let count = m.last + 1 - m.first;
            ("direction set", [m.size; 2], count, 0, count - 1, count / 2)
        } else if let Some(set) = &assets {
            let clip = Clip::load(set.inputs[0].clone(), opts, |_, _| {
                !h.0.closed.load(Relaxed)
            })?;
            if a.get("fps").is_none() {
                times.extend(clip.samples.iter().map(|s| s.duration_ms));
            }
            let meta = clip.profile;
            (
                meta.format,
                meta.size,
                meta.frame_count,
                0,
                meta.frame_count - 1,
                meta.peak_frame.unwrap_or(0),
            )
        } else {
            (
                "project",
                [project.size; 2],
                project.frames,
                project.first,
                project.last,
                frame,
            )
        };
        if times.is_empty() {
            times = vec![1000. / f64::from(opts.fps); total];
        }
        let has_range = ["first", "last", "stride", "frames"]
            .iter()
            .any(|k| a.get(*k).is_some());
        let selected = if a.get("index").is_some() || !save && !has_range {
            if has_range {
                return Err("Specify index or an interval".into());
            }
            let index = int(a, "index", poster);
            if index >= total {
                return Err("index is outside the selected animation".into());
            }
            vec![index]
        } else {
            select_frames(a, first, last, total)?
        };
        let mut duration_ms = Vec::new();
        for (k, &i) in selected.iter().enumerate() {
            let end = selected.get(k + 1).copied().unwrap_or(i + 1);
            let delay = times[i..end].iter().sum::<f64>();
            if !(0.0..=65_535_000.).contains(&delay) {
                return Err("Frame delay cannot be encoded as APNG".into());
            }
            duration_ms.push(delay.max(0.01));
        }
        project.scene.faces = faces;
        let base_angle = field::<Option<f32>>(a, "yaw", None)?;
        if base_angle.is_some_and(|x| !x.is_finite() || x.abs() > 3600.) {
            return Err("Invalid unit yaw".into());
        }
        let mut angles = Vec::new();
        for &d in &views {
            project.scene.view = d;
            let angle = if let Some(x) = base_angle {
                x + header.map_or(if asset { 0. } else { project.scene.angle() }, |m| {
                    m.directions[d].offset
                })
            } else if let Some(m) = header {
                m.directions[d].angle
            } else if !asset {
                project.evaluated(project.source_head(selected[0])).yaw
            } else {
                0.
            };
            angles.push(angle.rem_euclid(360.));
        }
        let indexed = format == "SHP";
        let scale = field(a, "scale", if indexed { 1f32 } else { 0.5 })?;
        if !(0.015625..=8.).contains(&scale) {
            return Err("scale must be 1/64..8".into());
        }
        let scaled = dimensions(source, scale)?;
        let looping = field(a, "looping", true)?;
        Ok(Self {
            project,
            assets,
            opts,
            format,
            source,
            scaled,
            scale,
            selected,
            views,
            angles,
            duration_ms,
            looping,
            indexed,
            frame_count: total,
        })
    }

    pub fn feed(
        &self,
        h: &Host,
        delays: &[usize],
        mut present: impl FnMut(usize, &Cache) -> Res<()>,
    ) -> Res<()> {
        let n = self.frame_count;
        let last = *self.selected.last().unwrap();
        let mut need = vec![None; n];
        for &i in &self.selected {
            need[i] = Some(i);
            for &delay in delays {
                if delay <= i {
                    need[i - delay] = Some(i);
                }
            }
        }
        let mut expire = vec![Vec::new(); n];
        for (i, &end) in need.iter().enumerate() {
            if let Some(j) = end {
                expire[j].push(i);
            }
        }
        let requested = need.iter().filter(|x| x.is_some()).count();
        let [w, h_px] = self.source;
        let original = u64::from(w) * u64::from(h_px);
        let views = self.views.len();
        if original * (requested * views) as u64 > 1_610_612_736
            || self.assets.is_some() && original * (views * n) as u64 > 4_294_967_296
        {
            return Err("Source too large. Choose fewer views or a shorter range".into());
        }
        let bytes = (self.scaled[0] * self.scaled[1]) as usize * 4;
        let mut live = 0usize;
        if self.assets.is_some() {
            live = (views - 1) * requested;
        }
        for i in 0..=last {
            if need[i].is_some() {
                live += if self.assets.is_some() { 1 } else { views };
                if live > CACHE_BYTES / bytes {
                    return Err(
                        "Scene cache exceeds 224 MiB. Reduce scale, views, delay or frame count"
                            .into(),
                    );
                }
                live -= expire[i].len() * views;
            }
        }
        let mut cache = Cache::new();
        let mut cursor = 0;
        let mut emit = |v: usize, i: usize, img: &RgbaImage| -> Res<()> {
            if i >= n || img.dimensions() != (w, h_px) {
                return Err("Source geometry or duration changed".into());
            }
            if need[i].is_none() {
                return Ok(());
            }
            let row = cache.entry(i).or_default();
            if row.len() != v {
                return Err("Missing member in scene view set".into());
            }
            row.push(resize(img, self.scaled, self.indexed));
            if v + 1 == views && self.selected.get(cursor) == Some(&i) {
                present(cursor, &cache)?;
                for old in &expire[i] {
                    cache.remove(old);
                }
                cursor += 1;
            }
            Ok(())
        };
        let active = || !h.0.closed.load(Relaxed);
        if let Some(set) = &self.assets {
            for (v, &d) in self.views.iter().enumerate() {
                let clip = Clip::inspect(
                    set.inputs[d].clone(),
                    self.opts,
                    |_, _| active(),
                    |i, _, _, img| emit(v, i, img),
                )?;
                if clip.profile.frame_count != n {
                    return Err("Incomplete direction set".into());
                }
            }
        } else {
            let mut q = self.project.clone();
            let mut lock = h.preview_gpu()?;
            let g = graphics::gpu(&h.0.gpu, &mut lock, &q)?;
            g.prepare(&q, need.iter().position(Option::is_some).unwrap());
            for (i, item) in need.iter().enumerate().take(last + 1) {
                if item.is_none() {
                    g.frame_checked(&q, i, 0, active)?;
                    continue;
                }
                for (v, &d) in self.views.iter().enumerate() {
                    q.scene.view = d;
                    let raw = g.frame_checked(&q, i, q.size, active)?;
                    let img =
                        RgbaImage::from_raw(q.size, q.size, raw).ok_or("Invalid framebuffer")?;
                    emit(v, i, &img)?;
                }
            }
        }
        if cursor != self.selected.len() {
            return Err("Frame selection incomplete".into());
        }
        Ok(())
    }
}
