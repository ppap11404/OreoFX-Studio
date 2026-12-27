// SPDX-License-Identifier: GPL-3.0-only
//! Map displayed output frames back to the exact same clock as composition.
//! The project camera is evaluated at scene time. A strip's pose/rate use
//! elapsed scene time; the effect itself uses the strip's retimed source.
use crate::{
    gpu::Gpu,
    layers::{Content, Strip},
    project::Project,
};
use std::cell::RefCell;

#[derive(Clone, Copy, PartialEq)]
struct ClockKey {
    frames: usize,
    reverse: bool,
    blend: usize,
    shutter: f32,
    samples: usize,
}

/// Source frames reachable in the selected output range. Looping can cross
/// the end of a source and high speeds can skip keys inside the min/max span.
pub(crate) struct CurveFrames {
    pub first: usize,
    pub last: usize,
    reachable: Vec<bool>,
    count: usize,
}

impl CurveFrames {
    pub fn contains(&self, frame: usize) -> bool {
        self.reachable.get(frame).copied().unwrap_or(false)
    }
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }
    pub fn is_full(&self) -> bool {
        self.count == self.reachable.len()
    }
    pub fn nearest(&self, frame: usize) -> usize {
        let f = frame.clamp(self.first, self.last);
        if self.is_empty() || self.contains(f) {
            return f;
        }
        let left = self.reachable[..f]
            .iter()
            .rposition(|v| *v)
            .unwrap_or(self.first);
        let right = self.reachable[f..]
            .iter()
            .position(|v| *v)
            .map_or(self.last, |i| f + i);
        if f - left <= right - f { left } else { right }
    }
}

thread_local! {
    // A loop or shutter maps many output frames to a shared scene frame.
    // Compute the inverse search table only when a seek/curve view needs it.
    static CLOCK: RefCell<Option<(ClockKey,Vec<usize>)>>=const{RefCell::new(None)};
}

impl Project {
    fn unblended_clock(&self) -> bool {
        self.stack.loop_blend == 0 && self.stack.post.shutter == 0.
    }
    fn linear_head(&self, frame: usize) -> usize {
        let idx = frame.min(self.frames - 1);
        if self.stack.backwards {
            self.frames - 1 - idx
        } else {
            idx
        }
    }

    /// Dominant scene time in a rendered frame. Equal-weight samples prefer
    /// the one closest to the nominal shutter center, then the earlier state.
    pub fn source_head(&self, output: usize) -> usize {
        let nominal = self.linear_head(output);
        if self.unblended_clock() {
            return nominal;
        }
        Gpu::exposures(self, output.min(self.frames - 1))
            .into_iter()
            .max_by(|(i, a), (j, b)| {
                a.total_cmp(b)
                    .then_with(|| j.abs_diff(nominal).cmp(&i.abs_diff(nominal)))
                    .then_with(|| j.cmp(i))
            })
            .map_or(nominal, |(i, _)| i)
    }

    fn for_displayed_time(&self, mut visit: impl FnMut(usize, usize)) {
        if self.unblended_clock() {
            for f in self.first..=self.last {
                visit(f, self.linear_head(f))
            }
            return;
        }
        let key = ClockKey {
            frames: self.frames,
            reverse: self.stack.backwards,
            blend: self.stack.loop_blend,
            shutter: self.stack.post.shutter,
            samples: self.stack.post.samples,
        };
        CLOCK.with(|cached| {
            let mut slot = cached.borrow_mut();
            if slot.as_ref().is_none_or(|(old, _)| *old != key) {
                *slot = Some((key, (0..self.frames).map(|i| self.source_head(i)).collect()));
            }
            if let Some((_, clock)) = slot.as_ref() {
                for f in self.first..=self.last {
                    visit(f, clock[f])
                }
            }
        });
    }

    /// Find the nearest reachable output in the active playback interval.
    /// Prefer the occurrence nearest the playhead for repeated samples.
    pub fn output_head(&self, source: usize, near: usize) -> usize {
        if self.unblended_clock() {
            return self.linear_head(source).clamp(self.first, self.last);
        }
        let mut best = (usize::MAX, usize::MAX, self.first);
        self.for_displayed_time(|output, scene| {
            best = best.min((scene.abs_diff(source), output.abs_diff(near), output));
        });
        best.2
    }

    /// Source time may repeat, run backward, or be skipped by a speed key.
    /// Searching composed output directly avoids a double inverse picking a
    /// source occurrence outside the active playback selection.
    fn for_source_time(&self, strip: Option<(&Strip, usize)>, mut visit: impl FnMut(usize, usize)) {
        let mapping = strip.map(|(s, n)| (s, s.source_times(self.frames, n)));
        self.for_displayed_time(|output, scene| {
            if let Some((s, sources)) = &mapping {
                if s.covers(scene, self.frames) {
                    visit(output, sources[scene]);
                }
            } else {
                visit(output, scene)
            }
        });
    }
    pub(crate) fn curve_frames(&self, strip: Option<(&Strip, usize)>) -> CurveFrames {
        let len = strip.map_or(self.frames, |(_, n)| n);
        let mut frames = CurveFrames {
            first: len,
            last: 0,
            reachable: vec![false; len],
            count: 0,
        };
        self.for_source_time(strip, |_, source| {
            if !frames.reachable[source] {
                frames.reachable[source] = true;
                frames.count += 1;
                frames.first = frames.first.min(source);
                frames.last = frames.last.max(source);
            }
        });
        if frames.is_empty() {
            // The disabled panel still draws the full curve and value widgets.
            frames.first = 0;
            frames.last = len.saturating_sub(1);
        }
        frames
    }
    #[cfg(test)]
    fn curve_span(&self, strip: Option<(&Strip, usize)>) -> Option<(usize, usize)> {
        let frames = self.curve_frames(strip);
        (!frames.is_empty()).then_some((frames.first, frames.last))
    }
    pub(crate) fn layer_output_head(
        &self,
        strip: &Strip,
        source_len: usize,
        source: usize,
        near: usize,
    ) -> Option<usize> {
        let mut best = (usize::MAX, usize::MAX, self.first);
        self.for_source_time(Some((strip, source_len)), |output, local| {
            best = best.min((local.abs_diff(source), output.abs_diff(near), output));
        });
        (best.0 != usize::MAX).then_some(best.2)
    }
    pub(crate) fn shared_source(&self, id: u32) -> bool {
        self.stack
            .layer(id)
            .is_some_and(|l| matches!(l.content, Content::Jet(_)))
    }
    /// Unlike separately drawn layers, shared jets are injected during each
    /// step of the primary solver and therefore use its source clock.
    pub fn pose_head(&self, id: u32, output: usize) -> usize {
        let scene = self.source_head(output);
        if self.shared_source(id) {
            self.stack.base.source_time(scene, self.frames)
        } else {
            scene
        }
    }
    pub(crate) fn pose_output_head(&self, id: u32, source: usize, near: usize) -> Option<usize> {
        if self.shared_source(id) {
            self.layer_output_head(&self.stack.base, self.frames, source, near)
        } else {
            Some(self.output_head(source, near))
        }
    }
    pub(crate) fn nearest_strip_output(&self, strip: &Strip, near: usize) -> Option<usize> {
        let mut best = None;
        let clock = self
            .shared_source(strip.id)
            .then_some((&self.stack.base, self.frames));
        self.for_source_time(clock, |output, scene| {
            if strip.covers(scene, self.frames)
                && best.is_none_or(|i: usize| output.abs_diff(near) < i.abs_diff(near))
            {
                best = Some(output)
            }
        });
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::animation::{Ease, Track};

    #[test]
    fn jets_follow_the_primary_solver_while_regular_poses_follow_the_scene() {
        let mut p = Project::default();
        p.resize(96);
        let jet = p.add_layer("jet", 0).unwrap();
        let other = p.add_layer("particles", 0).unwrap();
        p.stack.backwards = true;
        p.stack.base.start = 21;
        p.stack.base.trim = 12;
        p.stack.base.speed = 0.5;
        p.stack.get_mut(jet).unwrap().start = 30;
        let source = p.pose_head(jet, 29);
        assert_eq!(p.pose_head(other, 29), 66);
        assert_eq!(source, 35);
        assert_eq!(p.pose_output_head(jet, source, 29), Some(29));
        assert_eq!(p.pose_output_head(other, 66, 5), Some(29));
        assert_eq!(
            p.nearest_strip_output(p.stack.get(jet).unwrap(), 90),
            Some(39)
        );
    }

    #[test]
    fn camera_pose_and_source_have_independent_clocks() {
        let mut p = Project::default();
        p.resize(96);
        p.first = 8;
        p.last = 65;
        p.stack.backwards = true;
        p.stack.base.start = 30;
        p.stack.base.end = Some(68);
        p.stack.base.trim = 7;
        p.stack.base.reverse = true;
        let s = &p.stack.base;
        let scene = p.source_head(28);
        assert_eq!(scene, 67);
        assert_eq!(s.local(scene), 37);
        let source = s.source_time(scene, 96);
        assert_eq!(source, 51);
        assert_eq!(p.output_head(scene, 0), 28);
        assert_eq!(p.layer_output_head(s, 96, source, 0), Some(28));
        assert_eq!(p.curve_span(None), Some((30, 87)));
        assert_eq!(p.curve_span(Some((s, 96))), Some((50, 88)));
        assert_eq!(p.nearest_strip_output(s, 8), Some(27));
    }

    #[test]
    fn clipped_holds_and_repeats_choose_the_nearest_reachable_occurrence() {
        let mut p = Project::default();
        p.resize(120);
        p.first = 20;
        p.last = 80;
        let mut s = Strip {
            start: 8,
            end: Some(90),
            repeat: true,
            trim: 6,
            ..Default::default()
        };
        assert_eq!(p.layer_output_head(&s, 10, 1, 60), Some(63));
        assert_eq!(p.layer_output_head(&s, 10, 1, 10), Some(23));
        s.speed = 0.;
        assert_eq!(p.layer_output_head(&s, 10, 1, 60), Some(60));
        assert_eq!(p.curve_span(Some((&s, 10))), Some((6, 6)));
        s.start = 85;
        assert_eq!(p.layer_output_head(&s, 10, 0, 70), None);
        assert_eq!(p.curve_span(Some((&s, 10))), None);
        assert_eq!(p.nearest_strip_output(&s, 70), None);
    }

    #[test]
    fn curve_frames_follow_dominant_camera_and_composed_retime() {
        let mut p = Project::default();
        p.resize(96);
        p.first = 7;
        p.last = 49;
        let mut s = Strip {
            start: 47,
            end: Some(80),
            repeat: true,
            reverse: true,
            trim: 87,
            ..Default::default()
        };
        s.rate = Track::shape(&[(0, 200), (8, 325), (19, 0), (24, 0), (32, 110)]);
        p.stack.backwards = true;
        for (blend, shutter) in [(0, 0.), (16, 1.8)] {
            p.stack.loop_blend = blend;
            p.stack.post.shutter = shutter;
            let camera = p.curve_frames(None);
            let sources = p.curve_frames(Some((&s, 96)));
            let mut expected = [false; 96];
            let mut scenes = [false; 96];
            for output in p.first..=p.last {
                let scene = p.source_head(output);
                scenes[scene] = true;
                if s.covers(scene, p.frames) {
                    expected[s.source_time(scene, 96)] = true;
                }
            }
            assert!(!sources.is_empty() && !sources.is_full());
            assert!(sources.count < sources.last - sources.first + 1);
            for frame in 0..96 {
                assert_eq!(camera.contains(frame), scenes[frame]);
                assert_eq!(sources.contains(frame), expected[frame]);
                let nearest = (0usize..96)
                    .filter(|&f| expected[f])
                    .min_by_key(|f| f.abs_diff(frame))
                    .unwrap();
                assert_eq!(sources.nearest(frame), nearest);
            }
            assert!(!sources.contains(96));
        }
    }

    #[test]
    fn blended_sources_agree_with_render_weights_and_inverse_seeks() {
        let mut p = Project::default();
        p.resize(42);
        let mut s = Strip {
            start: 3,
            end: Some(33),
            reverse: true,
            repeat: true,
            trim: 4,
            speed: 1.6,
            ..Default::default()
        };
        s.rate = Track::shape(&[(0, 50), (13, 130), (26, 28)]);
        s.rate.set(13, 130, Ease::Linear);
        for (reverse, blend, shutter) in [
            (false, 7, 0.),
            (true, 0, 3.),
            (true, 11, 2.5),
            (false, 0, 0.),
        ] {
            p.stack.backwards = reverse;
            p.stack.loop_blend = blend;
            p.stack.post.shutter = shutter;
            for f in p.first..=p.last {
                let scene = p.source_head(f);
                let weights = Gpu::exposures(&p, f);
                assert_eq!(
                    weights[&scene],
                    weights.values().copied().fold(0., f32::max)
                );
                assert_eq!(p.output_head(scene, f), f);
                if s.covers(scene, p.frames) {
                    let target = s.source_time(scene, 17);
                    assert_eq!(p.layer_output_head(&s, 17, target, f), Some(f));
                }
            }
        }
    }
}
