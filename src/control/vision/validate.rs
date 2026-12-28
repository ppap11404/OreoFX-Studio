// SPDX-License-Identifier: GPL-3.0-only
//! Acceptance is based on decoded pixels. Never infer file validity from
//! render job completion, a project preview, or a manifest alone.
use super::manifest::{AssetSet, Header};
use super::*;
use serde::Deserialize;
use std::collections::BTreeSet;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Expected {
    frames: Option<usize>,
    width: Option<u32>,
    height: Option<u32>,
    format: Option<String>,
    fps: Option<f64>,
    directions: Option<usize>,
    looping: Option<bool>,
    fade: Option<bool>,
    max_alpha_mae: Option<f64>,
    max_premultiplied_rgb_mae: Option<f64>,
    max_palette_rgb_mae: Option<f64>,
    max_block_coverage_mae: Option<f64>,
}

impl Expected {
    fn verify(&self, v: &Value) -> Vec<Value> {
        let mut errors = Vec::new();
        let mut failed = |key: &str, expected: Value, actual: &Value| {
            errors.push(json!({"property":key,"expected":expected,"actual":actual}));
        };
        for (key, requested, actual) in [
            ("frames", json!(self.frames), &v["frame_count"]),
            ("width", json!(self.width), &v["size"][0]),
            ("height", json!(self.height), &v["size"][1]),
            ("directions", json!(self.directions), &v["directions"]),
            ("looping", json!(self.looping), &v["file_looping"]),
        ] {
            if !requested.is_null() && &requested != actual {
                failed(key, requested, actual);
            }
        }
        if let Some(format) = &self.format {
            let norm = |s: &str| s.to_ascii_lowercase().replace([' ', '_', '-'], "");
            let expected = match norm(format).as_str() {
                "sequence" | "pngs" => "pngsequence".to_string(),
                "shp+pal" => "shp".to_string(),
                v => v.to_string(),
            };
            if expected != norm(v["format"].as_str().unwrap_or("")) {
                failed("format", json!(format), &v["format"]);
            }
        }
        if let Some(fps) = self.fps {
            // Explicit FPS and directions.json define useful playback rates
            // for formats with no clock. A project default cannot prove it.
            if v["fps_source"] == "fallback"
                || v["fps"].as_f64().is_none_or(|n| (n - fps).abs() > 0.01)
            {
                failed("fps", json!(fps), &v["fps"]);
            }
        }
        if self.fade == Some(true) && v["tail_ratio"].as_f64().is_none_or(|n| n > 0.055) {
            failed("tail_ratio", json!({"max":0.055}), &v["tail_ratio"]);
        }
        for (key, limit) in [
            ("alpha_mae", self.max_alpha_mae),
            ("premultiplied_rgb_mae", self.max_premultiplied_rgb_mae),
            ("palette_rgb_mae", self.max_palette_rgb_mae),
            ("block_coverage_mae", self.max_block_coverage_mae),
        ] {
            let measured = &v["comparison"][key];
            if let Some(limit) = limit
                && measured.as_f64().is_none_or(|n| n > limit)
            {
                failed(key, json!({"max":limit}), measured);
            }
        }
        errors
    }
}

#[derive(Default)]
struct Transparency {
    opaque: u64,
    partial: u64,
    empty: u64,
    colors: BTreeSet<[u8; 3]>,
    palette: Option<Vec<u8>>,
}
impl Transparency {
    fn push(&mut self, img: &RgbaImage) {
        for c in img.pixels() {
            match c[3] {
                255 => self.opaque += 1,
                0 => self.empty += 1,
                _ => self.partial += 1,
            }
            if self.palette.is_some() && c[3] > 0 {
                self.colors.insert([c[0], c[1], c[2]]);
            }
        }
    }
    fn put(self, v: &mut Value) {
        v["transparency"] = json!({"opaque":self.opaque,"partial":self.partial,"transparent":self.empty,"binary":self.partial==0});
        if let Some(pal) = self.palette {
            let n = pal.chunks_exact(3).skip(1).collect::<BTreeSet<_>>().len();
            v["palette"] = json!({"bytes":pal.len(),"channel_bits":6,"transparent_index":0,
                "transparent_entry_rgb":&pal[..3].iter().map(|b|b*4).collect::<Vec<_>>(),
                "visible_entries":255,"unique_visible_colors":n,"used_visible_colors":self.colors.len()});
        }
    }
}

// Keep the two decoders in lockstep. There is no unbounded queue of source
// frames. Dropping the receiver promptly releases the producer on early errors.
fn with_source<T>(
    h: &Host,
    source: Input,
    opts: LoadOptions,
    offset: usize,
    allow_extra: bool,
    process: impl FnOnce(&mut dyn FnMut(usize) -> Res<Option<RgbaImage>>) -> Res<T>,
) -> Res<T> {
    let closed = &h.0.closed;
    std::thread::scope(|s| {
        let (tx, rx) = std::sync::mpsc::sync_channel(0);
        let worker = s.spawn(move || {
            let result = Clip::inspect(
                source,
                opts,
                |_, _| !closed.load(Relaxed),
                |i, _, _, img| {
                    if i >= offset {
                        tx.send(Ok(img.clone()))
                            .map_err(|_| "Source no longer needed".to_string())?;
                    }
                    Ok(())
                },
            );
            if let Err(reason) = result {
                let _ = tx.send(Err(reason));
            }
        });
        let result = process(&mut |i| {
            rx.recv()
                .map_err(|_| format!("Source ends before frame {i}"))?
                .map(Some)
        });
        let tail = if result.is_ok() && !allow_extra {
            rx.recv().ok()
        } else {
            None
        };
        drop(rx);
        worker.join().map_err(|_| "Source decoder failed")?;
        if let Some(extra) = tail {
            extra?;
            return Err(
                "Source has more frames than the export. Use explicit source_first for a subrange"
                    .into(),
            );
        }
        result
    })
}

fn with_project<T>(
    h: &Host,
    p: &Project,
    offset: usize,
    process: impl FnOnce(&mut dyn FnMut(usize) -> Res<Option<RgbaImage>>) -> Res<T>,
) -> Res<T> {
    if offset >= p.frames {
        return Err("source_first exceeds project range".into());
    }
    let mut lock = h.preview_gpu()?;
    let g = graphics::gpu(&h.0.gpu, &mut lock, p)?;
    let active = || !h.0.closed.load(Relaxed);
    g.prepare(p, offset);
    for i in 0..offset {
        g.frame_checked(p, i, 0, active)?;
    }
    process(&mut |i| {
        let index = offset + i;
        if index >= p.frames || (i + 1) as u64 * u64::from(p.size).pow(2) > 1_610_612_736 {
            return Err("Source comparison exceeds the project or decode limit".into());
        }
        let raw = g.frame_checked(p, index, p.size, active)?;
        RgbaImage::from_raw(p.size, p.size, raw)
            .map(Some)
            .ok_or("Invalid framebuffer".into())
    })
}

fn plays(path: &Path) -> Res<u32> {
    let mut decoder = png::Decoder::new_with_limits(
        std::io::BufReader::new(fs::File::open(path).map_err(err)?),
        png::Limits { bytes: 16 << 20 },
    );
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    decoder.read_header_info().map_err(err)?;
    decoder
        .read_info()
        .map_err(err)?
        .info()
        .animation_control
        .map(|a| a.num_plays)
        .ok_or("APNG has no animation control".into())
}

struct ResultView {
    report: Value,
    rows: Vec<metrics::Measurement>,
    comparison: compare::Comparison,
    poster: Option<RgbaImage>,
    poster_frame: Option<usize>,
}
struct Checker<'a> {
    h: &'a Host,
    a: &'a Value,
    p: &'a Project,
    header: Option<&'a Header>,
    expected: Expected,
    opts: LoadOptions,
    source: Option<AssetSet>,
}

impl Checker<'_> {
    fn inspect(
        &self,
        d: usize,
        input: Input,
        source: &mut dyn FnMut(usize) -> Res<Option<RgbaImage>>,
        remaining: &mut u64,
    ) -> Res<ResultView> {
        let a = self.a;
        let preview = a["preview"] == true;
        let index = field::<Option<usize>>(a, "index", None)?;
        let path = input.files[0].clone();
        let mut alpha = Transparency {
            palette: input
                .palette
                .as_ref()
                .map(|p| shp::read_palette(p))
                .transpose()?,
            ..Default::default()
        };
        let mut scan = report::Scan::new(self.opts.threshold);
        let mut comparison = compare::Comparison::default();
        let mut poster = None;
        let mut poster_frame = None;
        let mut peak = -1.;
        let mut opts = self.opts;
        if let Some(m) = self.header {
            opts.fps = m.fps;
        }
        let clip = Clip::inspect(
            input,
            opts,
            |_, _| !self.h.0.closed.load(Relaxed),
            |i, _, stats, img| {
                *remaining = remaining
                    .checked_sub(u64::from(img.width()) * u64::from(img.height()))
                    .ok_or("Total decoded export exceeds the direction-set pixel limit")?;
                let matched = source(i)?
                    .map(|src| comparison.push(i, src, img))
                    .transpose()?;
                alpha.push(img);
                scan.push(i, img, Some(stats))?;
                if preview && index.map_or(stats.coverage > peak, |n| n == i) {
                    poster = Some(compare::poster(img, matched.as_ref()));
                    poster_frame = Some(i);
                    peak = stats.coverage;
                }
                Ok(())
            },
        )?;
        if preview && poster.is_none() {
            return Err("Preview index out of bounds".into());
        }
        let fmt = clip.profile.format;
        let n = clip.samples.len();
        let loops = if fmt == "APNG" {
            Some(plays(&path)?)
        } else {
            None
        };
        let looping = field(a, "looping", loops == Some(0))?;
        let fade = field(a, "expect_fade", self.expected.fade.unwrap_or(false))?;
        let mut v = scan.finish(looping, fade, false)?;
        let fps = (n as f64 * 1e9 / clip.profile.duration_ms).round() / 1e6;
        v["direction"] = json!(d);
        v["directions"] = json!(self.header.map_or(1, |m| m.directions.len()));
        v["format"] = json!(fmt);
        v["duration_ms"] = json!(clip.profile.duration_ms);
        v["fps"] = json!(fps);
        v["fps_source"] = json!(if matches!(fmt, "APNG" | "GIF") {
            "file"
        } else if self.header.is_some() {
            "manifest"
        } else if a.get("fps").is_some() {
            "argument"
        } else {
            "fallback"
        });
        v["file_looping"] = json!(loops.map(|n| n == 0));
        v["plays"] = json!(loops);
        v["variable_rate"] = json!(
            clip.samples
                .windows(2)
                .any(|s| (s[1].duration_ms - s[0].duration_ms).abs() > 0.001)
        );
        alpha.put(&mut v);
        if !comparison.rows.is_empty() {
            let mut result = comparison.summary();
            result["against"] = json!(if self.source.is_some() {
                "source"
            } else {
                "project"
            });
            v["comparison"] = result;
        }
        let mut mismatches = self.expected.verify(&v);
        if let Some(m) = self.header {
            v["angle"] = json!(m.directions[d].angle);
            v["file"] = json!(m.directions[d].file);
            let want = if m.directions[d].file.ends_with(".png") {
                if m.first == m.last && fmt == "PNG" {
                    "PNG"
                } else {
                    "APNG"
                }
            } else if m.first == m.last && fmt == "PNG" {
                "PNG"
            } else {
                "PNG sequence"
            };
            if fmt != want
                || n != m.last + 1 - m.first
                || clip.profile.size != [m.size, m.size]
                || (fps - f64::from(m.fps)).abs() > 0.01
                || v["variable_rate"] == true
            {
                mismatches.push(json!({"property":"manifest","expected":{"size":[m.size,m.size],"frames":m.last+1-m.first,"format":want,"fps":m.fps},"actual":{"size":v["size"],"frames":n,"format":fmt,"fps":fps}}));
            }
        }
        v["valid"] = json!(
            mismatches.is_empty()
                && !v["issues"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e["severity"] == "error")
        );
        v["mismatches"] = Value::Array(mismatches);
        Ok(ResultView {
            report: v,
            rows: scan.rows,
            comparison,
            poster,
            poster_frame,
        })
    }
    fn view(&self, d: usize, input: Input, remaining: &mut u64) -> Res<ResultView> {
        let process = |source: &mut dyn FnMut(usize) -> Res<Option<RgbaImage>>| {
            self.inspect(d, input, source, remaining)
        };
        if self.a["compare_project"] == true {
            let mut q = self.p.clone();
            if let Some(info) = self.header {
                q.scene.faces = info.directions.len();
                q.scene.reverse = !info.clockwise;
                q.scene.view = d;
            }
            let offset = int(
                self.a,
                "source_first",
                self.header.map_or(q.first, |m| m.first),
            );
            with_project(self.h, &q, offset, process)
        } else if let Some(set) = &self.source {
            let offset = int(self.a, "source_first", 0);
            with_source(
                self.h,
                set.inputs[d].clone(),
                self.opts,
                offset,
                self.a.get("source_first").is_some(),
                process,
            )
        } else {
            process(&mut |_| Ok(None))
        }
    }
}

pub(super) fn validate(h: &Host, a: &Value, p: &Project) -> Res<Response> {
    let set = AssetSet::open(h, a)?;
    let source = if let Some(path) = a.get("source") {
        if a["compare_project"] == true {
            return Err("Choose source or compare_project".into());
        }
        let set2 = AssetSet::open(h, &json!({"path":path}))?;
        if set.inputs.len() != set2.inputs.len() {
            return Err("Comparison direction counts differ".into());
        }
        if let (Some(m), Some(s)) = (&set.info, &set2.info)
            && m.directions
                .iter()
                .zip(&s.directions)
                .any(|(u, v)| ((u.angle - v.angle + 180.).rem_euclid(360.) - 180.).abs() > 0.01)
        {
            return Err("Direction angles differ between source and export".into());
        }
        Some(set2)
    } else {
        None
    };
    if a.get("source_first").is_some()
        && (source.is_none() && a["compare_project"] != true
            || int(a, "source_first", 0) >= project::MAX_FRAMES)
    {
        return Err("source_first requires a comparison and a valid source index".into());
    }
    if a.get("index").is_some() && a["preview"] != true {
        return Err("index requires preview=true".into());
    }
    let expected: Expected = field(a, "expected", Expected::default())?;
    if expected.fps.is_some_and(|x| !(0.001..=1000.).contains(&x))
        || [
            expected.max_alpha_mae,
            expected.max_premultiplied_rgb_mae,
            expected.max_block_coverage_mae,
            expected.max_palette_rgb_mae,
        ]
        .iter()
        .flatten()
        .any(|x| !(0.0..=1.).contains(x))
    {
        return Err("Expected loss limits must be 0..1, FPS 0.001..1000".into());
    }
    let checker = Checker {
        h,
        a,
        p,
        header: set.info.as_ref(),
        expected,
        opts: options(a, p)?,
        source,
    };
    let mut remaining = 4_294_967_296u64;
    let mut reports: Vec<Value> = Vec::new();
    let mut selected = None;
    let mut worst = (false, f64::MAX);
    let mut invalid = Vec::new();
    let mut problems = Vec::new();
    for (d, input) in set.inputs.into_iter().enumerate() {
        let mut view = checker
            .view(d, input, &mut remaining)
            .map_err(|e| format!("D{d:02}: {e}"))?;
        if let Some(first) = reports.first() {
            for key in ["format", "plays"] {
                if view.report[key] != first[key] {
                    let diff =
                        json!({"property":key,"expected":first[key],"actual":view.report[key]});
                    view.report["mismatches"].as_array_mut().unwrap().push(diff);
                    view.report["valid"] = json!(false);
                }
            }
        }
        let v = &view.report;
        let bad = v["valid"] != true;
        let score = v["score"].as_f64().unwrap_or(0.);
        if bad {
            invalid.push(d);
        }
        for item in v["mismatches"].as_array().unwrap() {
            let mut item = item.clone();
            item["direction"] = json!(d);
            problems.push(item);
        }
        reports.push(std::mem::take(&mut view.report));
        if selected.is_none() || bad && !worst.0 || bad == worst.0 && score < worst.1 {
            worst = (bad, score);
            selected = Some((d, view));
        }
    }
    let (d, view) = selected.ok_or("No export frames decoded")?;
    let mut data = if reports.len() == 1 {
        reports.pop().unwrap()
    } else {
        let mut combined = quality::directions(reports);
        combined["valid"] = json!(invalid.is_empty());
        combined["invalid_directions"] = json!(invalid);
        combined["mismatches"] = Value::Array(problems);
        combined["manifest"] = json!(set.info);
        combined["format"] = combined["views"][0]["format"].clone();
        combined["fps"] = combined["views"][0]["fps"].clone();
        combined["file_looping"] = combined["views"][0]["file_looping"].clone();
        combined
    };
    data["detail_direction"] = json!(d);
    data["frames"] = serde_json::to_value(&view.rows).map_err(err)?;
    if !view.comparison.rows.is_empty() {
        for (row, loss) in data["frames"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .zip(view.comparison.rows)
        {
            row["comparison"] = loss;
        }
    }
    let preview = if let Some(img) = view.poster {
        data["preview_frame"] = json!(view.poster_frame);
        data["preview_tiles"] = if a.get("source").is_some() || a["compare_project"] == true {
            json!([
                "source",
                "export",
                "loss (R=alpha removed, G=color x5, B=alpha added)"
            ])
        } else {
            json!(["export"])
        };
        graphics::png(img)?
    } else {
        None
    };
    Ok((data, preview))
}
