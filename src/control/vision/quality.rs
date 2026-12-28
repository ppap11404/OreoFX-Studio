// SPDX-License-Identifier: GPL-3.0-only
use super::*;

pub(super) fn analyze(h: &Host, a: &Value, p: &Project) -> Res<Value> {
    let mut q = render_project(p, a)?;
    let width = field(a, "width", q.size.min(256))?;
    if !(64..=1024).contains(&width) || width % 8 != 0 {
        return Err("width must be 64..1024 in multiples of 8".into());
    }
    let threshold = field(a, "threshold", 4u8)?;
    if threshold == 0 {
        return Err("threshold must be 1..255".into());
    }
    let indices = select_frames(a, q.first, q.last, q.frames)?;
    let faces = int(a, "directions", 1);
    if !matches!(faces, 1 | 8 | 16 | 32)
        || indices.len() * faces > project::MAX_FRAMES * 2
        || (indices.len() * faces) as u64 * u64::from(width).pow(2) > 1_610_612_736
    {
        return Err("Analysis too large. Reduce width or sample fewer frames with stride.".into());
    }
    let first = indices[0];
    let last = *indices.last().unwrap();
    let looping = field(a, "looping", q.stack.apng_loop)?;
    let fade = field(a, "expect_fade", !looping && last == q.frames - 1)?;
    let mut scans = (0..faces)
        .map(|_| report::Scan::new(threshold))
        .collect::<Vec<_>>();
    if faces > 1 {
        q.scene.faces = faces;
        q.scene.view = 0;
    }
    let mut lock = h.preview_gpu()?;
    let g = graphics::gpu(&h.0.gpu, &mut lock, &q)?;
    g.prepare(&q, first);
    let live = || !h.0.closed.load(Relaxed);
    for i in 0..=last {
        if !live() {
            return Err("Session ended".into());
        }
        if indices.binary_search(&i).is_err() {
            g.frame_checked(&q, i, 0, live)?;
            continue;
        }
        for (d, scan) in scans.iter_mut().enumerate() {
            if faces > 1 {
                q.scene.view = d;
            }
            let raw = g.frame_checked(&q, i, width, live)?;
            let frame = RgbaImage::from_raw(width, width, raw).ok_or("Unexpected framebuffer")?;
            scan.push(i, &frame, None)?;
        }
    }
    drop(lock);
    let mut result = if faces == 1 {
        scans[0].finish(looping, fade, true)?
    } else {
        let mut reports = Vec::new();
        for (d, scan) in scans.iter().enumerate() {
            let mut item = scan.finish(looping, fade, false)?;
            item["direction"] = json!(d);
            reports.push(item);
        }
        let mut combined = directions(reports);
        let focus = int(&combined, "worst_direction", 0);
        combined["frames"] = serde_json::to_value(&scans[focus].rows).map_err(err)?;
        combined["detail_direction"] = json!(focus);
        combined
    };
    result["grid"] = json!(q.grid);
    result["project_frames"] = json!(q.frames);
    result["width"] = json!(width);
    result["directions"] = json!(faces);
    result["sampled"] =
        json!(indices.len() < q.last + 1 - q.first || indices[0] != q.first || last != q.last);
    result["fps"] = json!(q.fps);
    Ok(result)
}

/// Rotation moves the projection of a fixed 3D offset along an ellipse.
/// Fit x and y independently as DC + first harmonic before reporting anchor
/// instability. A directional muzzle flash need not be centered in every view.
pub(super) fn directions(reports: Vec<Value>) -> Value {
    let n = reports.len();
    let worst = reports
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            a["score"]
                .as_f64()
                .unwrap_or(0.)
                .total_cmp(&b["score"].as_f64().unwrap_or(0.))
        })
        .map_or(0, |(i, _)| i);
    let widths = reports
        .iter()
        .map(|r| r["max_width_px"].as_f64().unwrap_or(0.))
        .collect::<Vec<_>>();
    let average = widths.iter().sum::<f64>() / n as f64;
    let variation = (widths.iter().map(|w| (w - average).powi(2)).sum::<f64>() / n as f64).sqrt()
        / average.max(1.);
    let centers = reports
        .iter()
        .map(|r| read::<[f64; 2]>(&r["peak_center"]).ok())
        .collect::<Vec<_>>();
    let mut residual = None;
    let mut worst_anchor = None;
    let mut origin = None;
    let mut issues = Vec::new();
    let mut clipped = false;
    let mut max_w = 0;
    let mut max_h = 0;
    for (i, r) in reports.iter().enumerate() {
        if let Some(items) = r["issues"].as_array() {
            for item in items {
                let mut v = item.clone();
                v["direction"] = json!(i);
                issues.push(v);
            }
        }
        clipped |= r["clipped"] == true;
        max_w = max_w.max(int(r, "max_width_px", 0));
        max_h = max_h.max(int(r, "max_height_px", 0));
    }
    if n >= 4 && centers.iter().all(Option::is_some) {
        let mut a = [[0.; 2]; 3];
        let angle = |i: usize| (std::f64::consts::TAU * i as f64 / n as f64).sin_cos();
        for (i, c) in centers.iter().enumerate() {
            let (sin, cos) = angle(i);
            for k in 0..2 {
                let v = c.unwrap()[k] / n as f64;
                a[0][k] += v;
                a[1][k] += v * 2. * cos;
                a[2][k] += v * 2. * sin;
            }
        }
        origin = Some(a[0]);
        let mut max = 0.;
        for (i, c) in centers.iter().enumerate() {
            let (sin, cos) = angle(i);
            let dv = |k: usize| c.unwrap()[k] - (a[0][k] + a[1][k] * cos + a[2][k] * sin);
            let d = dv(0).hypot(dv(1));
            if d >= max {
                max = d;
                worst_anchor = Some(i);
            }
        }
        residual = Some(max);
        let side = reports[0]["size"][0].as_f64().unwrap_or(1.);
        if max > side * 0.075 {
            let i = worst_anchor.unwrap();
            issues.push(json!({"code":"direction_anchor","direction":i,"severity":"warning","frame":reports[i]["peak_frame"],
                "value":max,"advice":"峰值重心偏离旋转投影。检查挂点与各面时序，遮挡也可能改变重心。"}));
        }
    }
    if variation > 0.38 {
        let i = widths
            .iter()
            .enumerate()
            .max_by(|a, b| (a.1 - average).abs().total_cmp(&(b.1 - average).abs()))
            .map_or(0, |p| p.0);
        issues.push(json!({"code":"direction_extent","direction":i,"severity":"info","frame":reports[i]["peak_frame"],
            "value":variation,"advice":"各面宽度变化大。检查统一画布和裁切，长条定向效果可能属于正常透视。"}));
    }
    let mut out = json!({
        "size":reports[0]["size"],"frame_count":reports[0]["frame_count"],"directions":n,
        "max_width_px":max_w,"max_height_px":max_h,"clipped":clipped,
        "score":reports[worst]["score"],"worst_direction":worst,"width_cv":variation,
        "anchor_fit_center":origin,"anchor_max_residual_px":residual,"anchor_worst_direction":worst_anchor,
        "issues":issues
    });
    out["views"] = Value::Array(reports);
    out
}
