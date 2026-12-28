// SPDX-License-Identifier: GPL-3.0-only
//! Peak-preserving envelopes and stage cues in source coordinates.
use super::*;
use std::collections::BTreeSet;

pub(super) fn peak(v: &[f32]) -> usize {
    v.iter()
        .enumerate()
        .max_by(|(i, a), (j, b)| a.total_cmp(b).then_with(|| j.cmp(i)))
        .map_or(0, |(i, _)| i)
}

/// Greedy maximum linear interpolation error. A brief flash can be shorter
/// than the uniform sampling interval, so sample it before filling the gaps.
pub(super) fn reduce(points: &[(usize, f32)], limit: usize, tolerance: f32) -> Vec<(usize, f32)> {
    if points.len() <= 2 {
        return points.to_vec();
    }
    let mut keep = BTreeSet::from([0, points.len() - 1]);
    while keep.len() < limit {
        let mut best = None;
        let mut error = tolerance;
        for (&left, &right) in keep.iter().zip(keep.iter().skip(1)) {
            let (first, lo) = points[left];
            let (last, hi) = points[right];
            for (i, &(f, v)) in points.iter().enumerate().take(right).skip(left + 1) {
                let predicted = lo + (hi - lo) * (f - first) as f32 / (last - first).max(1) as f32;
                let d = (v - predicted).abs();
                if d > error {
                    error = d;
                    best = Some(i);
                }
            }
        }
        if let Some(i) = best {
            keep.insert(i);
        } else {
            break;
        }
    }
    keep.into_iter().map(|i| points[i]).collect()
}

pub(super) struct Signal {
    pub first: usize,
    pub peak: usize,
    pub last: usize,
    pub max: f32,
    pub level: Vec<f32>,
    pub confidence: f32,
    pub present: bool,
}
impl Signal {
    pub fn new(v: Vec<f32>, minimum: f32, reference: f32) -> Self {
        let peak = peak(&v);
        let max = v[peak];
        let level: Vec<f32> = v.iter().map(|s| s / max.max(1e-9)).collect();
        let present = max >= minimum;
        let active = |x: &f32| *x >= 0.06;
        let first = level.iter().position(active).unwrap_or(0);
        let last = level.iter().rposition(active).unwrap_or(0);
        let support = level.iter().filter(|v| **v >= 0.3).count();
        let confidence =
            (max / reference.max(1e-8)).min(1.) * (0.58 + 0.32 * (support as f32 / 4.).min(1.));
        Self {
            first,
            peak,
            last,
            max,
            level,
            confidence,
            present,
        }
    }
    pub fn json(&self) -> Value {
        let mut v =
            json!({"detected":self.present,"confidence":self.confidence,"peak_signal":self.max});
        if self.present {
            let points = self.level.iter().copied().enumerate().collect::<Vec<_>>();
            v["range"] = json!([self.first, self.last]);
            v["peak_frame"] = json!(self.peak);
            v["envelope"] = json!(reduce(&points, 12, 0.045));
        }
        v
    }
}

#[derive(Clone, Copy, serde::Serialize)]
pub(super) struct Burst {
    pub onset: usize,
    pub peak: usize,
    pub strength: f32,
    pub confidence: f32,
}

/// Detect separated bursts, not just the three largest local maxima of a
/// noisy flame. Secondary stages need a material dip before the new rise.
pub(super) fn bursts(src: &Source, coverage: &Signal) -> Vec<Burst> {
    if !src.has.timing && !src.has.events {
        return vec![];
    }
    let n = src.len();
    let first = src
        .event("onset")
        .unwrap_or_else(|| coverage.level.iter().position(|v| *v >= 0.005).unwrap_or(0));
    let mut raw = vec![0.; n];
    for (i, row) in src.rows.iter().enumerate() {
        let area = if src.has.timing {
            coverage.level[i].sqrt()
        } else {
            0.
        };
        let energy = if src.has.colors {
            0.28 + 0.72 * row.brightness
        } else {
            1.
        };
        let warm = if src.has.material {
            0.42 + 0.58 * row.fire
        } else {
            1.
        };
        raw[i] = area * energy * warm;
    }
    for e in &src.events {
        if matches!(e.kind.as_str(), "flash" | "warm_peak" | "peak_light") {
            raw[e.frame] = raw[e.frame].max(if src.has.timing {
                0.58 * coverage.level[e.frame].sqrt()
            } else {
                1.
            });
        }
    }
    if raw.iter().all(|v| *v <= 0.) {
        let idx = src.event("peak_coverage").unwrap_or(first);
        return vec![Burst {
            onset: first,
            peak: idx,
            strength: 1.,
            confidence: 0.35,
        }];
    }
    let smooth = (0..n)
        .map(|i| (2. * raw[i] + raw[i.saturating_sub(1)] + raw[(i + 1).min(n - 1)]) * 0.25)
        .collect::<Vec<_>>();
    let max = smooth[peak(&smooth)].max(1e-9);
    let mut hits: Vec<Burst> = Vec::new();
    for i in first..n {
        let v = smooth[i];
        if v < max * 0.16 || i > 0 && smooth[i - 1] >= v || i + 1 < n && smooth[i + 1] > v {
            continue;
        }
        let mut onset = first;
        let mut confidence = 0.76;
        if let Some(prev) = hits.last_mut() {
            let valley = (prev.peak..i)
                .min_by(|&a, &b| smooth[a].total_cmp(&smooth[b]).then_with(|| b.cmp(&a)))
                .unwrap();
            let dip = 1. - smooth[valley] / v.min(smooth[prev.peak]).max(1e-8);
            if i - prev.peak < 3 || dip < 0.30 || v - smooth[valley] < 0.14 * max {
                if v > smooth[prev.peak] {
                    prev.peak = i;
                    prev.strength = v / max;
                }
                continue;
            }
            onset = valley.max(i.saturating_sub(4));
            confidence = (0.3 + 0.65 * dip).min(0.9);
        }
        hits.push(Burst {
            onset,
            peak: i,
            strength: v / max,
            confidence,
        });
    }
    if hits.is_empty() {
        hits.push(Burst {
            onset: first,
            peak: peak(&raw),
            strength: 1.,
            confidence: 0.50,
        });
    }
    if hits.len() > 3 {
        hits[1..]
            .sort_by(|a, b| (b.strength * b.confidence).total_cmp(&(a.strength * a.confidence)));
        hits.truncate(3);
        hits.sort_by_key(|b| b.peak);
    }
    hits
}

#[derive(serde::Serialize)]
pub(super) struct Lobe {
    pub angle_deg: f32,
    pub radius_px: f32,
    pub confidence: f32,
    pub first: usize,
    pub peak: usize,
    pub last: usize,
}

/// Persistent angular peaks avoid treating detached noise specks as emitters.
/// Angles follow the vision convention, clockwise from the top of the image.
pub(super) fn lobes(src: &Source, branches: &Signal) -> Vec<Lobe> {
    if !branches.present {
        return vec![];
    }
    let mut hist = [0f32; 72];
    for (row, &weight) in src.rows.iter().zip(&branches.level) {
        if weight < 0.35 {
            continue;
        }
        for tip in &row.tips {
            let strength = (tip.prominence_px / tip.radius_px.max(1.)).clamp(0., 1.) * weight;
            let b = (tip.angle_deg.rem_euclid(360.) * 0.2) as usize % 72;
            for (j, k) in [0.35, 0.7, 1., 0.7, 0.35].into_iter().enumerate() {
                hist[(b + 70 + j) % 72] += k * strength;
            }
        }
    }
    let mut angles = vec![];
    let peak = hist[peak(&hist)];
    while angles.len() < (branches.max.round() as usize).clamp(1, 8) && peak > 0. {
        let best = super::signals::peak(&hist);
        if hist[best] < peak * 0.28 {
            break;
        }
        angles.push(best as f32 * 5. + 2.5);
        for j in 0..9 {
            hist[(best + 68 + j) % 72] = 0.;
        }
    }
    let mut result = Vec::new();
    for angle_deg in angles {
        let mut first = src.last();
        let mut peak = 0;
        let mut last = 0;
        let mut weighted_radius = 0.;
        let mut max = 0.;
        let mut mass = 0.;
        let mut seen = 0;
        for (i, row) in src.rows.iter().enumerate() {
            if branches.level[i] < 0.2 {
                continue;
            }
            let Some(tip) = row
                .tips
                .iter()
                .filter(|t| {
                    ((t.angle_deg - angle_deg + 180.).rem_euclid(360.) - 180.).abs() <= 12.5
                })
                .max_by(|a, b| a.prominence_px.total_cmp(&b.prominence_px))
            else {
                continue;
            };
            let weight = tip.prominence_px * branches.level[i];
            if weight <= 0. {
                continue;
            }
            weighted_radius += weight * tip.radius_px;
            mass += weight;
            first = first.min(i);
            last = i;
            seen += 1;
            if weight > max {
                max = weight;
                peak = i;
            }
        }
        if mass > 0. {
            let confidence = (seen as f32 / (last + 1 - first) as f32).sqrt()
                * (0.35 + 0.55 * (seen as f32 / 5.).min(1.));
            result.push(Lobe {
                angle_deg,
                radius_px: weighted_radius / mass,
                confidence,
                first,
                peak,
                last,
            });
        }
    }
    result
}
