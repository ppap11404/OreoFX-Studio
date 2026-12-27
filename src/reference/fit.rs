// SPDX-License-Identifier: GPL-3.0-only
use super::{Clip, Res, Stats, Timing};
use crate::animation::{Ease, KEY_MAX, Track};
use crate::project::Project;
use serde::{Deserialize, Serialize};

const ZOOM: usize = 12;
const OFFSET: usize = 24;
const PAN: usize = 73;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Frame,
    #[default]
    Clip,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Signal {
    Brightness,
    Coverage,
    #[default]
    Energy,
}
impl Signal {
    pub fn value(self, s: Stats) -> f32 {
        match self {
            Self::Brightness => s.brightness,
            Self::Coverage => s.coverage,
            Self::Energy => s.brightness * s.coverage,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Target {
    #[default]
    Auto,
    Fire,
    Smoke,
    Orb,
    Wave,
    Electric,
}
impl Target {
    pub fn resolve(self, p: &Project) -> Self {
        if self != Self::Auto {
            return self;
        }
        if p.orb.enabled {
            Self::Orb
        } else if p.shading.show_fire && p.fire > 0. {
            Self::Fire
        } else if p.shading.show_smoke && p.smoke > 0. {
            Self::Smoke
        } else if p.electric.enabled {
            Self::Electric
        } else if p.fx.wave {
            Self::Wave
        } else {
            Self::Auto
        }
    }
    fn channel(self) -> Res<usize> {
        match self {
            Self::Fire => Ok(0),
            Self::Smoke => Ok(1),
            Self::Orb => Ok(69),
            Self::Wave => Ok(5),
            Self::Electric => Ok(42),
            Self::Auto => Err("未检测到可用的主效果，请指定颜色或强度目标".into()),
        }
    }
    fn tint(self, p: &mut Project, gradient: [[u8; 3]; 5], strength: f32) -> Res<()> {
        let [a, _b, c, d, e] = gradient;
        let blend = |slot: &mut [u8; 3], new: [u8; 3]| {
            for j in 0..3 {
                slot[j] =
                    (slot[j] as f32 * (1. - strength) + new[j] as f32 * strength).round() as u8
            }
        };
        match self {
            Self::Fire => {
                blend(&mut p.shading.ember, a);
                blend(&mut p.flame, c);
                blend(&mut p.shading.core, e);
            }
            Self::Smoke => blend(&mut p.ash, c),
            Self::Orb => {
                blend(&mut p.orb.rim, a);
                blend(&mut p.orb.tint, c);
                blend(&mut p.orb.hot, e);
            }
            Self::Electric => blend(&mut p.electric.color, d),
            Self::Wave if p.fx.vapor => {
                return Err("白烟冲击波使用内置受光颜色，可拟合构图或强度".into());
            }
            Self::Wave => {
                blend(&mut p.ash, a);
                blend(&mut p.flame, c);
                blend(&mut p.shading.core, e);
            }
            Self::Auto => return Err("请先选择调色目标".into()),
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
pub struct Fit {
    pub scale: bool,
    pub center: bool,
    pub colors: bool,
    pub intensity: bool,
    pub signal: Signal,
    pub target: Target,
    pub keys: usize,
    pub strength: f32,
}
impl Default for Fit {
    fn default() -> Self {
        Self {
            scale: true,
            center: true,
            colors: false,
            intensity: false,
            signal: Signal::default(),
            target: Target::default(),
            keys: 14,
            strength: 1.,
        }
    }
}
#[derive(Default, Serialize)]
pub struct Fitted {
    pub matched: usize,
    pub skipped: usize,
    pub keys: usize,
    pub clipped: usize,
    pub limited: usize,
    pub target: Target,
    pub changed: Vec<&'static str>,
}

/// Reverse playback, repeated strips and shutter exposure can cause several
/// output frames to share one source key. Collapsing the weighted observations
/// here also restores ascending frame order before simplifying each curve.
struct Weighted(Vec<(f32, f32)>);
impl Weighted {
    fn new(p: &Project) -> Self {
        Self(vec![(0., 0.); p.frames])
    }
    fn add(&mut self, frame: usize, weight: f32, value: f32) {
        self.0[frame].0 += weight * value;
        self.0[frame].1 += weight;
    }
    fn finish(self) -> Vec<(usize, f32)> {
        self.0
            .into_iter()
            .enumerate()
            .filter_map(|(frame, (v, w))| (w > 0.).then(|| (frame, v / w)))
            .collect()
    }
}

impl Fit {
    /// Camera fit uses the actual visible silhouette at every requested time,
    /// not a static assumption about the asset's physical dimensions.
    pub fn apply(
        self,
        p: &mut Project,
        clip: &Clip,
        timing: Timing,
        mode: Mode,
        observations: &[(usize, Stats)],
    ) -> Res<Fitted> {
        if p.stack.base.locked {
            return Err("请先解锁主效果".into());
        }
        if !(2..=128).contains(&self.keys) || !(0.0..=1.).contains(&self.strength) {
            return Err("拟合强度范围 0 至 1，关键帧上限 2 至 128".into());
        }
        if !self.scale && !self.center && !self.colors && !self.intensity {
            return Err("请至少选择一项拟合内容".into());
        }
        if self.intensity && mode == Mode::Frame {
            return Err("强度曲线仅支持整段拟合".into());
        }
        if clip.profile.peak_frame.is_none() {
            return Err("参考没有可见像素".into());
        }
        let mut edited = p.clone();
        let mut report = Fitted {
            target: self.target.resolve(p),
            ..Default::default()
        };
        let mut zoom = Weighted::new(p);
        let mut pan = Weighted::new(p);
        let mut offset = Weighted::new(p);
        let mut camera_mask = vec![false; p.frames];
        let exposure = |frame: usize| {
            crate::gpu::Gpu::exposures(p, frame)
                .into_iter()
                .collect::<Vec<_>>()
        };
        let clock = if mode == Mode::Clip && (self.scale || self.center || self.intensity) {
            (p.first..=p.last)
                .map(|f| {
                    let times = exposure(f);
                    for &(t, _) in &times {
                        camera_mask[t] = true
                    }
                    times
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let blend = |a: f32, b: f32| a + self.strength * (b - a);
        if self.scale || self.center {
            if mode == Mode::Frame && observations.len() != 1 {
                return Err("请等待当前帧预览完成".into());
            }
            for &(frame, current) in observations {
                if frame >= p.frames || mode == Mode::Clip && !(p.first..=p.last).contains(&frame) {
                    return Err("拟合采样超出播放区间".into());
                }
                let index = timing.index(clip, p, frame);
                let goal = clip.samples[index].stats.square(clip.profile.size);
                let (Some([cx, cy]), Some([gx, gy])) = (current.center, goal.center) else {
                    report.skipped += 1;
                    continue;
                };
                if current.clipped || goal.clipped {
                    report.clipped += 1
                }
                let single;
                let times = if mode == Mode::Clip {
                    &clock[frame - p.first]
                } else {
                    single = exposure(frame);
                    &single
                };
                let total = times.iter().map(|&(_, w)| w).sum::<f32>().max(f32::EPSILON);
                let k = |i: usize| {
                    times
                        .iter()
                        .map(|&(at, w)| p.curves[i].sample(at as f32) * w)
                        .sum::<f32>()
                        * 0.01
                        / total
                };
                let z = (p.zoom * k(ZOOM)).max(0.1);
                let x = p.pan + (k(PAN) - 1.) * 0.5;
                let y = p.offset + (k(OFFSET) - 1.) * 0.5;
                let ratio = if self.scale {
                    let raw = goal.radius / current.radius.max(f32::EPSILON);
                    let limited = raw.clamp(0.2, 5.);
                    if limited != raw {
                        report.limited += 1
                    }
                    blend(1., limited)
                } else {
                    1.
                };
                // Scaling takes place around the projected world origin. Account
                // for it before translating, even when fitting both at once.
                let target = |at: f32, now: f32, want: f32| {
                    at + 2. * (blend(now, want) - now) - (2. * now - 1. - at) * (ratio - 1.)
                };
                let wanted = [target(x, cx, gx), target(y, cy, gy)];
                if mode == Mode::Frame {
                    if self.scale {
                        if k(ZOOM) <= f32::EPSILON {
                            return Err("当前缩放曲线为零，请先调整关键帧".into());
                        }
                        let base = z * ratio / k(ZOOM);
                        edited.zoom = base.clamp(0.1, 10.);
                        report.limited += usize::from(base != edited.zoom);
                    }
                    if self.center {
                        let bx = p.pan + wanted[0] - x;
                        let by = p.offset + wanted[1] - y;
                        edited.pan = bx.clamp(-2.5, 2.5);
                        edited.offset = by.clamp(-2.5, 2.5);
                        report.limited += usize::from(bx != edited.pan || by != edited.offset);
                    }
                } else {
                    for &(at, w) in times {
                        let percent = |i: usize| p.curves[i].sample(at as f32);
                        if self.scale {
                            let original = (p.zoom * percent(ZOOM) * 0.01).max(0.1);
                            zoom.add(at, w, (original * ratio).max(0.1) * 100. / p.zoom)
                        }
                        if self.center {
                            pan.add(at, w, percent(PAN) + 200. * (wanted[0] - x));
                            offset.add(at, w, percent(OFFSET) + 200. * (wanted[1] - y));
                        }
                    }
                }
                report.matched += 1;
            }
            if report.matched == 0 {
                return Err("没有重叠的可见帧，请检查播放区间、参考偏移或等待预览".into());
            }
            if self.scale {
                report.changed.push("zoom")
            }
            if self.center {
                report.changed.extend(["pan", "offset"])
            }
        }
        if self.colors {
            report
                .target
                .tint(&mut edited, clip.profile.gradient, self.strength)?;
            report.changed.push("colors")
        }
        if self.intensity {
            let index = report.target.channel()?;
            let base = &p.stack.base;
            let source = base.source_times(p.frames, p.frames);
            let mut mask = vec![false; p.frames];
            let mut mapped = Weighted::new(p);
            for (frame, times) in (p.first..=p.last).zip(&clock) {
                let value = self
                    .signal
                    .value(clip.samples[timing.index(clip, p, frame)].stats);
                for &(at, w) in times {
                    if base.covers(at, p.frames) {
                        mask[source[at]] = true;
                        mapped.add(source[at], w, value);
                    }
                }
            }
            let samples = mapped.finish();
            if samples.is_empty() {
                return Err("主效果片段与播放区间没有重叠".into());
            }
            let peak = samples.iter().map(|p| p.1).fold(0., f32::max);
            if peak <= 0. {
                return Err("参考在映射区间没有可用的强度变化".into());
            }
            let values = samples
                .iter()
                .map(|&(f, value)| {
                    (
                        f,
                        blend(p.curves[index].sample(f as f32), 100. * value / peak),
                    )
                })
                .collect();
            write_curve(&mut edited, index, values, self.keys, &mask, &mut report);
            report.changed.push("intensity")
        }
        if mode == Mode::Clip {
            for (channel, observations) in [(ZOOM, zoom), (PAN, pan), (OFFSET, offset)] {
                let mut values = observations.finish();
                if values.is_empty() {
                    continue;
                }
                // A downward shift may fall below the additive channel's zero.
                // Rebase only when matching the whole timeline. Partial edits
                // must leave every unselected key and base value alone.
                if channel != ZOOM
                    && p.first == 0
                    && p.last + 1 == p.frames
                    && camera_mask.iter().all(|&v| v)
                {
                    let min = values.iter().map(|s| s.1).fold(0., f32::min);
                    if min < 0. {
                        let base = if channel == PAN {
                            &mut edited.pan
                        } else {
                            &mut edited.offset
                        };
                        let old = *base;
                        *base = (old + min / 200.).max(-2.5);
                        for (_, percent) in &mut values {
                            *percent += 200. * (old - *base)
                        }
                    }
                }
                write_curve(
                    &mut edited,
                    channel,
                    values,
                    self.keys,
                    &camera_mask,
                    &mut report,
                )
            }
        }
        if !edited.valid() {
            return Err("拟合参数超出工程限制，未写入".into());
        }
        if self.strength > 0. {
            *p = edited
        }
        Ok(report)
    }
}

fn write_curve(
    p: &mut Project,
    index: usize,
    values: Vec<(usize, f32)>,
    budget: usize,
    mask: &[bool],
    report: &mut Fitted,
) {
    let track = &mut p.curves[index];
    let old = track
        .frames()
        .rev()
        .filter(|&f| mask.get(f).copied().unwrap_or(false))
        .collect::<Vec<_>>();
    for f in old {
        track.remove(f)
    }
    let mut values = values;
    for (_, v) in &mut values {
        let raw = v.round();
        *v = raw.clamp(0., KEY_MAX as f32);
        report.limited += usize::from(*v != raw);
    }
    report.keys += simplify(track, &values, budget)
}

/// Insert the largest interpolation error first. Endpoints and important
/// short flashes survive even with a tight editing budget.
fn simplify(track: &mut Track, values: &[(usize, f32)], budget: usize) -> usize {
    let mut chosen = vec![0, values.len() - 1];
    chosen.dedup();
    while chosen.len() < budget {
        let mut worst = 1.;
        let mut at = None;
        for pair in chosen.windows(2) {
            let a = pair[0];
            let b = pair[1];
            let (f0, v0) = values[a];
            let (f1, v1) = values[b];
            for (j, &(f, v)) in values[a + 1..b].iter().enumerate() {
                let linear = v0 + (v1 - v0) * (f - f0) as f32 / (f1 - f0).max(1) as f32;
                let error = (v - linear).abs();
                if error > worst {
                    worst = error;
                    at = Some(a + 1 + j)
                }
            }
        }
        let Some(i) = at else { break };
        chosen.insert(chosen.partition_point(|&v| v < i), i);
    }
    for &i in &chosen {
        let (frame, value) = values[i];
        track.set(frame, value as u16, Ease::Linear)
    }
    chosen.len()
}
