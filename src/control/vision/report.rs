// SPDX-License-Identifier: GPL-3.0-only
use super::metrics::{Grid, Measurement};
use super::*;

/// Keep only the first, previous and penultimate area grids for temporal tests.
pub(super) struct Scan {
    pub size: [u32; 2],
    pub rows: Vec<Measurement>,
    threshold: u8,
    first: Option<Grid>,
    older: Option<Grid>,
    previous: Option<Grid>,
}
impl Scan {
    pub fn new(threshold: u8) -> Self {
        Self {
            size: [0; 2],
            rows: vec![],
            threshold,
            first: None,
            older: None,
            previous: None,
        }
    }

    pub fn push(&mut self, i: usize, frame: &RgbaImage, measured: Option<Stats>) -> Res<()> {
        let size = [frame.width(), frame.height()];
        if size.contains(&0)
            || size.iter().any(|&n| n > 8192)
            || u64::from(size[0]) * u64::from(size[1]) > 16_777_216
            || self.rows.len() >= project::MAX_FRAMES
            || i >= project::MAX_FRAMES
        {
            return Err("Invalid frame size or frame count for analysis".into());
        }
        if self.rows.is_empty() {
            self.size = size;
        }
        if size != self.size || self.rows.last().is_some_and(|m| i <= m.frame) {
            return Err("Expected ascending samples on the same canvas".into());
        }
        let stats = measured.unwrap_or_else(|| Stats::rgba(frame, self.threshold));
        let (mut row, grid) = metrics::measure(i, frame, self.threshold, stats);
        let side = size[0].max(size[1]) as f32;
        let len = self.rows.len();
        let prior_step = if len >= 2 {
            self.rows[len - 1].frame - self.rows[len - 2].frame
        } else {
            0
        };
        if let (Some(last), Some(prev)) = (self.rows.last_mut(), &self.previous) {
            let step = i - last.frame;
            if let (Some(a), Some(b)) = (last.stats.center, row.stats.center) {
                row.drift = (a[0] - b[0]).hypot(a[1] - b[1]) / side / step as f32;
            }
            prev.track(&grid, step, &mut row);
            row.flow_px = row.flow_px.map(|v| v * side);
            if let Some(older) = &self.older
                && step == 1
                && prior_step == 1
            {
                // A-B-A changes are more suggestive of a pulse than A-B-C.
                // Use a local minimum to avoid mislabelling a single hard cut.
                let back = older.distance(&grid);
                last.flicker = (last.change.min(row.change) - 0.65 * back).max(0.);
            }
        }
        if len == 0 {
            self.first = Some(grid.clone());
        }
        self.rows.push(row);
        self.older = self.previous.take();
        self.previous = Some(grid);
        Ok(())
    }

    pub fn finish(&self, looping: bool, expect_fade: bool, details: bool) -> Res<Value> {
        let rows = &self.rows;
        let first = rows.first().ok_or("No frames to measure")?;
        let last = rows.last().unwrap();
        let samples = rows.len();
        let contiguous = samples == last.frame + 1 - first.frame;
        let visible = rows.iter().filter(|m| m.stats.center.is_some()).count();
        let peak = rows.iter().map(|m| m.stats.coverage).fold(0f32, f32::max);
        let peak_row = rows.iter().find(|m| peak > 0. && m.stats.coverage == peak);
        let peak_frame = peak_row.map(|m| m.frame);
        let (max_w, max_h) = rows
            .iter()
            .filter_map(|m| m.stats.bounds)
            .fold((0, 0), |(x, y), b| (x.max(b[2]), y.max(b[3])));
        let support = peak.max(1e-10);
        let tail = last.stats.coverage / support;
        let first_visible = rows
            .iter()
            .find(|m| m.stats.center.is_some())
            .map(|m| m.frame);
        let last_visible = rows
            .iter()
            .rev()
            .find(|m| m.stats.center.is_some())
            .map(|m| m.frame);
        let center = peak_row.and_then(|m| m.stats.center);
        let total_coverage = rows.iter().map(|m| m.stats.coverage).sum::<f32>();
        let weighted = |get: fn(&Measurement) -> f32| {
            rows.iter().map(|m| m.stats.coverage * get(m)).sum::<f32>() / total_coverage.max(1e-10)
        };
        let active = |m: &&Measurement| m.stats.coverage >= support * 0.06;
        let moving = |m: &&Measurement| m.tracked > 0;
        let tracked = rows.iter().filter(moving).count();
        let motion =
            rows.iter().filter(moving).map(|m| m.motion).sum::<f32>() / tracked.max(1) as f32;
        let max_by = |get: fn(&Measurement) -> f32| {
            rows.iter()
                .filter(active)
                .max_by(|a, b| get(a).total_cmp(&get(b)))
                .unwrap_or(first)
        };
        let washed = max_by(|m| m.overexposed);
        let branchy = max_by(|m| m.branches as f32);
        let drift = max_by(|m| m.drift);
        let pulse = max_by(|m| m.flicker);
        let max_fire = max_by(|m| m.fire * m.stats.coverage);
        let max_smoke = max_by(|m| m.smoke * m.stats.coverage);
        let seam = self
            .previous
            .as_ref()
            .unwrap()
            .distance(self.first.as_ref().unwrap());
        let mean_change =
            rows.iter().map(|r| r.change).sum::<f32>() / samples.saturating_sub(1).max(1) as f32;
        let loop_ratio = if samples >= 3 && contiguous && mean_change > 1e-5 {
            Some(seam / mean_change)
        } else {
            None
        };

        let mut issues = Vec::new();
        let mut penalty = 0f32;
        let mut issue = |code: &str,
                         severity: &str,
                         index: usize,
                         value: f32,
                         weight: f32,
                         advice: &str| {
            penalty += weight;
            issues.push(json!({"code":code,"severity":severity,"frame":index,"value":value,"penalty":weight,"advice":advice}));
        };
        if visible == 0 {
            issue(
                "empty",
                "error",
                first.frame,
                0.,
                100.,
                "没有可见像素。检查可见性、图层入点、帧段和透明度阈值。",
            );
        }
        let max_alpha = rows.iter().map(|m| m.stats.peak_alpha).max().unwrap();
        if visible > 0 && max_alpha < 24 {
            issue(
                "faint",
                "warning",
                peak_frame.unwrap(),
                max_alpha as f32 / 255.,
                6.,
                "整个片段透明度都很低。用明暗地形确认在游戏比例下仍然可读。",
            );
        }
        if visible > 0 && samples >= 8 && contiguous && mean_change < 0.00005 {
            issue(
                "static",
                "info",
                first.frame,
                mean_change,
                0.,
                "多帧画面几乎不变。检查动画、时间重映射或缓存，静态素材可忽略。",
            );
        }
        let clipped = rows
            .iter()
            .filter(|m| m.stats.clipped)
            .map(|m| m.frame)
            .collect::<Vec<_>>();
        if let Some(&i) = clipped.first() {
            let ratio = clipped.len() as f32 / visible.max(1) as f32;
            issue(
                "clipped",
                "error",
                i,
                ratio,
                22. + ratio * 15.,
                "可见像素触边。先缩小取景或修正偏移，再复核每个方向。",
            );
        }
        let holes = rows
            .iter()
            .filter(|m| {
                m.stats.center.is_none()
                    && first_visible.is_some_and(|i| i < m.frame)
                    && last_visible.is_some_and(|i| i > m.frame)
            })
            .map(|m| m.frame)
            .collect::<Vec<_>>();
        if let Some(&i) = holes.first() {
            issue(
                "interior_gap",
                "warning",
                i,
                holes.len() as f32,
                if contiguous { 10. } else { 3. },
                "可见片段之间存在空帧。复核图层衔接，有意的间歇放电可保留。",
            );
        }
        let hot_ratio = weighted(|m| m.overexposed);
        if washed.overexposed > 0.18 {
            let persistent = hot_ratio > 0.14;
            issue(
                "white_clip",
                if persistent { "warning" } else { "info" },
                washed.frame,
                washed.overexposed,
                if persistent {
                    (hot_ratio * 24.).min(20.)
                } else {
                    0.
                },
                "检查高光是否丢失内部层次。持续过亮时降低曝光、核心亮度或辉光，短暂闪白可忽略。",
            );
        }
        let uniform = |m: &&Measurement| {
            m.stats.coverage > 0.055
                && m.contrast < 0.07
                && m.local_contrast < 0.032
                && m.complexity < 1.47
                && m.branches < 2
        };
        if let Some(solid) = rows
            .iter()
            .filter(uniform)
            .max_by(|a, b| a.stats.coverage.total_cmp(&b.stats.coverage))
        {
            let count = rows.iter().filter(uniform).count();
            issue(
                "flat_mass",
                "warning",
                solid.frame,
                solid.contrast,
                if count * 2 >= visible { 10. } else { 3. },
                "大块区域轮廓和明暗变化偏少。检查发射源重叠、密度和卷吸，规则球体可忽略。",
            );
        }
        if drift.drift > 0.12 && peak > 0. {
            issue(
                "centroid_jump",
                "warning",
                drift.frame,
                drift.drift,
                (drift.drift * 32.).min(12.),
                "重心突变。检查原点、镜头或图层入点，定向喷射请结合方向复核。",
            );
        }
        if contiguous && pulse.flicker > 0.27 && peak > 0. {
            issue(
                "pulse",
                "warning",
                pulse.frame,
                pulse.flicker,
                (pulse.flicker * 15.).min(12.),
                "相邻帧出现突亮或闪烁。核对运动、脉冲曲线和透明度，有意的电闪可保留。",
            );
        }
        if contiguous && samples >= 3 {
            if let Some(pair) = rows.windows(2).find(|w| {
                w[0].stats.coverage - w[1].stats.coverage > support * 0.57
                    && w[1].stats.coverage < support * 0.1
            }) {
                issue(
                    "hard_cut",
                    "warning",
                    pair[1].frame,
                    (pair[0].stats.coverage - pair[1].stats.coverage) / support,
                    6.,
                    "可见量突然下降。检查出点与消散段，瞬发效果可保留短切。",
                );
            }
        }
        if samples >= 3 && expect_fade && !looping && tail > 0.055 {
            issue(
                "tail",
                "warning",
                last.frame,
                tail,
                (tail * 15.).clamp(3., 15.),
                "末帧残留较明显。延长消散或给最后几帧增加淡出。",
            );
        }
        if looping
            && let Some(r) = loop_ratio
            && r > 2.25
            && seam > 0.035
        {
            issue(
                "loop_seam",
                "warning",
                last.frame,
                r,
                (r * 2.).min(15.),
                "首尾变化超过平均相邻帧变化。检查首尾位姿、粒子周期和循环衔接。",
            );
        }
        let score = (100. - penalty).clamp(0., 100.);
        let mut summary = json!({
            "size":self.size,"frame_count":samples,"samples":samples,"first":first.frame,"last":last.frame,"contiguous":contiguous,
            "visible":visible,"first_visible":first_visible,"last_visible":last_visible,
            "peak_frame":peak_frame,"peak_coverage":peak,"peak_center":center,"max_width_px":max_w,"max_height_px":max_h,
            "tail_ratio":tail,"threshold":self.threshold,"clipped":!clipped.is_empty(),"clipped_count":clipped.len(),
            "clipped_frames":&clipped[..clipped.len().min(64)],"gap_count":holes.len(),"gap_frames":&holes[..holes.len().min(64)],
        });
        let signals = json!({
            "mean_rgb":peak_row.map(|m|m.stats.mean_rgb),"brightness":weighted(|m|m.stats.brightness),
            "overexposed":washed.overexposed,"mean_overexposed":hot_ratio,"contrast":weighted(|m|m.contrast),
            "local_contrast":weighted(|m|m.local_contrast),"complexity":weighted(|m|m.complexity),
            "branches":branchy.branches,"branch_frame":(branchy.branches>0).then_some(branchy.frame),
            "max_alpha":max_alpha,"mean_alpha":weighted(|m|m.mean_alpha),"opaque_fraction":weighted(|m|m.opaque_fraction),
            "motion":motion,"tracked_intervals":tracked,"drift":drift.drift,"flicker":pulse.flicker,
            "fire":weighted(|m|m.fire),"smoke":weighted(|m|m.smoke),
            "fire_peak_frame":(max_fire.fire>0.05).then_some(max_fire.frame),
            "smoke_peak_frame":(max_smoke.smoke>0.05).then_some(max_smoke.frame),
            "loop_ratio":loop_ratio,"mean_change":mean_change,"seam_delta":seam,
            "looping":looping,"expect_fade":expect_fade&&!looping,"score":score,"issues":issues
        });
        if let Value::Object(signals) = signals {
            summary.as_object_mut().unwrap().extend(signals);
        }
        if details {
            summary["frames"] = serde_json::to_value(rows).map_err(err)?;
        }
        Ok(summary)
    }
}
