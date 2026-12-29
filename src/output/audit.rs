// SPDX-License-Identifier: GPL-3.0-only
//! Observe the frames the exporter actually uses. The scope spans a single
//! export job on its worker, including subpasses and motion-blur samples.
//! A preview on another worker must not contaminate these numbers.
use crate::simulation::{BUDGET_KINDS, BudgetHistory, Profile, Snapshot};
use serde::{Deserialize, Serialize};
use std::{cell::RefCell, collections::BTreeMap, marker::PhantomData, rc::Rc};

thread_local! {static CURRENT:RefCell<Option<Scope>>=const{RefCell::new(None)};}
#[derive(Default)]
struct Scope {
    summary: Summary,
    frame: Option<Summary>,
}
#[derive(Default, Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
pub(crate) struct Metrics {
    /// Counts of sampled output states, not how many times the solver ran.
    particle_samples: usize,
    refinement_samples: usize,
    peak_live: usize,
    peak_draw_instances: usize,
    peak_mesh_instances: usize,
    peak_vertices: usize,
    peak_mesh_faces: usize,
    peak_gpu_particles: usize,
    peak_cpu_particles: usize,
    peak_gpu_buffer_bytes: usize,
    peak_active_bricks: u32,
    peak_refined_bricks: u32,
    truncated_inspection_samples: usize,
}
impl Metrics {
    /// A resumed frame contributes the exact samples and peaks of its
    /// original draw. Never infer particle counts from the decoded image.
    pub(crate) fn replay(&self) {
        record(|s| {
            let m = &mut s.metrics;
            m.particle_samples = m.particle_samples.saturating_add(self.particle_samples);
            m.refinement_samples = m.refinement_samples.saturating_add(self.refinement_samples);
            m.truncated_inspection_samples = m
                .truncated_inspection_samples
                .saturating_add(self.truncated_inspection_samples);
            m.peak_live = m.peak_live.max(self.peak_live);
            m.peak_draw_instances = m.peak_draw_instances.max(self.peak_draw_instances);
            m.peak_mesh_instances = m.peak_mesh_instances.max(self.peak_mesh_instances);
            m.peak_vertices = m.peak_vertices.max(self.peak_vertices);
            m.peak_mesh_faces = m.peak_mesh_faces.max(self.peak_mesh_faces);
            m.peak_gpu_particles = m.peak_gpu_particles.max(self.peak_gpu_particles);
            m.peak_cpu_particles = m.peak_cpu_particles.max(self.peak_cpu_particles);
            m.peak_gpu_buffer_bytes = m.peak_gpu_buffer_bytes.max(self.peak_gpu_buffer_bytes);
            m.peak_active_bricks = m.peak_active_bricks.max(self.peak_active_bricks);
            m.peak_refined_bricks = m.peak_refined_bricks.max(self.peak_refined_bricks);
        })
    }
}
#[derive(Default, Serialize, Clone)]
pub(crate) struct Summary {
    #[serde(flatten)]
    metrics: Metrics,
    first_gpu_error: Option<String>,
    pub degraded: bool,
    warnings: BTreeMap<&'static str, Issue>,
    #[serde(skip)]
    histories: BTreeMap<u64, Coverage>,
}
// Coverage belongs to one export and one dynamics run. Multiple directions
// and exposure samples can draw the same frame. Only the first such draw
// converts a previously unseen source frame into a directly observed one.
#[derive(Default, Clone)]
struct Coverage {
    totals: [usize; BUDGET_KINDS],
    drawn: Vec<u64>,
}
impl Coverage {
    fn insert(&mut self, frame: usize) -> bool {
        let index = frame / 64;
        if self.drawn.len() <= index {
            self.drawn.resize(index + 1, 0);
        }
        let bit = 1u64 << (frame % 64);
        let fresh = self.drawn[index] & bit == 0;
        self.drawn[index] |= bit;
        fresh
    }
}
#[derive(Serialize, Clone)]
struct Issue {
    first: usize,
    last: usize,
    samples: usize,
    #[serde(skip_serializing_if = "zero")]
    prior_frames: usize,
    peak: usize,
}
fn zero(n: &usize) -> bool {
    *n == 0
}
impl Issue {
    fn new(frame: usize) -> Self {
        Self {
            first: frame,
            last: frame,
            samples: 0,
            prior_frames: 0,
            peak: 0,
        }
    }
}
impl Summary {
    fn flag(&mut self, frame: usize, code: &'static str, n: usize) {
        if n == 0 {
            return;
        }
        self.degraded = true;
        let row = self
            .warnings
            .entry(code)
            .or_insert_with(|| Issue::new(frame));
        row.first = row.first.min(frame);
        row.last = row.last.max(frame);
        row.samples += 1;
        row.peak = row.peak.max(n);
    }
    pub fn message(&self) -> String {
        self.warnings
            .keys()
            .map(|&k| match k {
                "particle_backend_fallback" => "粒子回退至 CPU",
                "refinement_capacity" => "局部细化容量不足",
                "contact_limit" => "单帧反弹达到上限",
                "particle_limit" => "粒子数量达到上限",
                "event_limit" => "事件达到上限",
                "event_depth" => "事件链达到深度上限",
                _ => "请检查渲染报告",
            })
            .collect::<Vec<_>>()
            .join(" · ")
    }
}
pub(crate) struct Observe(Option<Scope>, PhantomData<Rc<()>>);
impl Observe {
    pub fn begin() -> Self {
        Self(CURRENT.replace(Some(Scope::default())), PhantomData)
    }
    pub fn report(&self) -> Summary {
        CURRENT.with_borrow(|v| v.as_ref().map(|s| s.summary.clone()).unwrap_or_default())
    }
}
impl Drop for Observe {
    fn drop(&mut self) {
        CURRENT.set(self.0.take())
    }
}
/// Only clean frames can enter a reusable disk checkpoint. Keep observing the
/// parent job directly so degraded frames share one prefix history, even when
/// they are deliberately omitted from the resumable cache.
pub(crate) fn checkpoint<T>(draw: impl FnOnce() -> T) -> (T, Option<Metrics>) {
    CURRENT.with_borrow_mut(|v| {
        if let Some(s) = v {
            s.frame = Some(Summary::default());
        }
    });
    let result = draw();
    let metrics = CURRENT.with_borrow_mut(|v| {
        let sample = v.as_mut()?.frame.take()?;
        (!sample.degraded).then_some(sample.metrics)
    });
    (result, metrics)
}
fn record(f: impl Fn(&mut Summary)) {
    CURRENT.with_borrow_mut(|s| {
        if let Some(s) = s {
            f(&mut s.summary);
            if let Some(frame) = &mut s.frame {
                f(frame);
            }
        }
    })
}
pub(crate) fn particles(snapshot: &Snapshot) {
    particle_sample(
        snapshot.frame,
        &snapshot.profile,
        snapshot.particles.len(),
        &snapshot.budget,
    )
}
fn particle_sample(frame: usize, profile: &Profile, live: usize, history: &BudgetHistory) {
    record(|s| {
        let m = &mut s.metrics;
        m.particle_samples += 1;
        m.peak_live = m.peak_live.max(live);
        m.peak_gpu_buffer_bytes = m.peak_gpu_buffer_bytes.max(profile.gpu_buffer_bytes);
        m.peak_gpu_particles = m.peak_gpu_particles.max(profile.gpu_particles);
        m.peak_cpu_particles = m.peak_cpu_particles.max(profile.cpu_particles);
        m.truncated_inspection_samples += usize::from(profile.truncated_records > 0);
        if let Some(error) = &profile.fallback {
            s.first_gpu_error
                .get_or_insert_with(|| error.chars().take(480).collect());
        }
        if history.totals.iter().all(|item| item.frames == 0) {
            return;
        }
        s.degraded = true;
        let seen = s.histories.entry(history.run).or_default();
        let fresh = seen.insert(frame);
        for (i, (code, direct)) in profile.budget_issues().into_iter().enumerate() {
            let total = history.totals[i];
            if total.frames == 0 {
                continue;
            }
            let row = s
                .warnings
                .entry(code)
                .or_insert_with(|| Issue::new(total.first));
            row.first = row.first.min(total.first);
            row.last = row.last.max(total.last);
            row.peak = row.peak.max(total.peak);
            row.prior_frames += total.frames.saturating_sub(seen.totals[i]);
            seen.totals[i] = seen.totals[i].max(total.frames);
            if direct > 0 {
                row.samples += 1;
                if fresh {
                    row.prior_frames = row.prior_frames.saturating_sub(1);
                }
            }
        }
    })
}
pub(crate) fn refinement(frame: usize, active: u32, selected: u32) {
    record(|s| {
        let m = &mut s.metrics;
        m.refinement_samples += 1;
        m.peak_active_bricks = m.peak_active_bricks.max(active);
        m.peak_refined_bricks = m.peak_refined_bricks.max(selected);
        s.flag(
            frame,
            "refinement_capacity",
            active.saturating_sub(selected) as usize,
        )
    })
}
pub(crate) fn instances(count: usize, instances: usize, vertices: usize, faces: usize) {
    record(|s| {
        let m = &mut s.metrics;
        m.peak_draw_instances = m.peak_draw_instances.max(count);
        m.peak_vertices = m.peak_vertices.max(vertices);
        m.peak_mesh_instances = m.peak_mesh_instances.max(instances);
        m.peak_mesh_faces = m.peak_mesh_faces.max(faces);
    });
}
#[test]
fn reports_limits_separately_from_debug_trace_truncation_and_previews() {
    let outer = Observe::begin();
    let mut prof = Profile {
        dropped_events: 3,
        truncated_records: 3,
        ..Default::default()
    };
    let mut history = BudgetHistory::new();
    history.advance(3, &prof);
    particle_sample(3, &prof, 44, &history);
    assert!(!outer.report().degraded);
    {
        let inner = Observe::begin();
        refinement(4, 29, 22);
        assert_eq!(inner.report().warnings["refinement_capacity"].peak, 7);
        assert!(inner.report().degraded);
    }
    std::thread::spawn(|| refinement(2, 90, 8)).join().unwrap();
    assert!(!outer.report().degraded);
    prof.dropped_particles = 17;
    history.advance(9, &prof);
    let at_nine = history;
    history.advance(12, &prof);
    particle_sample(12, &prof, 22, &history);
    particle_sample(9, &prof, 12, &at_nine);
    let s = outer.report();
    assert_eq!(s.metrics.peak_live, 44);
    assert_eq!(s.warnings["particle_limit"].first, 9);
    assert_eq!(s.warnings["particle_limit"].last, 12);
    assert_eq!(s.warnings["particle_limit"].prior_frames, 0);
    assert_eq!(s.warnings["particle_limit"].samples, 2);
    assert!(s.message().contains("粒子"));
}

#[test]
fn cut_or_cached_frame_keeps_earlier_simulation_limits() -> Result<(), String> {
    use crate::{project::Project, simulation::snapshot};
    let mut p = Project::default();
    p.simulation = Some(std::sync::Arc::new(
        serde_json::from_value(serde_json::json!({
            "backend":"cpu","max_particles":1,
            "emitters":[{"name":"flash","count":20,"life":30}]
        }))
        .unwrap(),
    ));
    // A diagnostic may have populated all checkpoints before the export.
    let later = snapshot(&p, 16)?;
    assert_eq!(later.profile.dropped_particles, 0);
    let cut = Observe::begin();
    crate::fx_render::render_pass(&p, 16, 64, "particles", &mut || true)?;
    let s = cut.report();
    assert!(s.degraded);
    assert_eq!(s.metrics.particle_samples, 1);
    assert_eq!(s.metrics.peak_live, 1);
    let warning = &s.warnings["particle_limit"];
    assert_eq!((warning.first, warning.last, warning.peak), (0, 0, 19));
    assert_eq!((warning.samples, warning.prior_frames), (0, 1));
    let full = Observe::begin();
    for t in 0..=16 {
        particles(snapshot(&p, t)?.as_ref());
    }
    let s = full.report();
    let warning = &s.warnings["particle_limit"];
    assert_eq!(s.metrics.particle_samples, 17);
    assert_eq!((warning.samples, warning.prior_frames), (1, 0));
    assert!(
        serde_json::to_value(warning)
            .unwrap()
            .get("prior_frames")
            .is_none()
    );
    Ok(())
}

#[test]
fn skipped_steps_are_counted_once_per_run_and_do_not_count_diagnostic_truncation() {
    let quiet = Profile::default();
    let clipped = Profile {
        dropped_events: 12,
        truncated_records: 12,
        ..Default::default()
    };
    let lost = Profile {
        dropped_events: 16,
        contact_limit: 2,
        depth_limited: 3,
        ..clipped.clone()
    };
    let mut a = BudgetHistory::new();
    a.advance(0, &clipped);
    let first = Observe::begin();
    particle_sample(1, &quiet, 0, &a);
    assert!(!first.report().degraded);
    a.advance(2, &lost);
    let saved = a;
    a.advance(98, &lost);
    let mut b = BudgetHistory::new();
    b.advance(2, &lost);
    for _ in 0..8 {
        particle_sample(104, &quiet, 0, &a);
        particle_sample(3, &quiet, 0, &b);
    }
    let summary = first.report();
    let row = &summary.warnings["event_limit"];
    assert_eq!((row.first, row.last, row.peak), (2, 98, 4));
    assert_eq!((row.samples, row.prior_frames), (0, 3));
    assert_eq!(summary.warnings["contact_limit"].prior_frames, 3);
    assert_eq!(summary.warnings["event_depth"].prior_frames, 3);
    assert_eq!(summary.metrics.particle_samples, 17);
    particle_sample(2, &lost, 1, &saved);
    particle_sample(2, &lost, 1, &saved);
    particle_sample(2, &lost, 1, &b);
    let summary = first.report();
    let row = &summary.warnings["event_limit"];
    assert_eq!((row.samples, row.prior_frames), (3, 1));
    assert_eq!(summary.metrics.truncated_inspection_samples, 3);
}

#[test]
fn clean_checkpoint_counts_survive_replay_and_degraded_states_are_not_reused() {
    let original = Observe::begin();
    let mut history = BudgetHistory::new();
    let mut p = Profile {
        cpu_particles: 10,
        gpu_particles: 24,
        gpu_buffer_bytes: 98,
        dropped_events: 9,
        truncated_records: 9,
        ..Default::default()
    };
    history.advance(0, &p);
    let ((), saved) = checkpoint(|| {
        particle_sample(0, &p, 34, &history);
        refinement(0, 880, 880);
        instances(48, 16, 78, 90);
    });
    let expected = serde_json::to_value(original.report()).unwrap();
    let saved = saved.unwrap();
    let replay = Observe::begin();
    saved.replay();
    assert_eq!(expected, serde_json::to_value(replay.report()).unwrap());
    saved.replay();
    let aggregate = replay.report();
    assert_eq!(aggregate.metrics.particle_samples, 2);
    assert_eq!(aggregate.metrics.truncated_inspection_samples, 2);
    assert_eq!(aggregate.metrics.peak_live, 34);
    assert!(!aggregate.degraded);
    p.dropped_particles = 4;
    history.advance(1, &p);
    let ((), failed) = checkpoint(|| particle_sample(1, &p, 34, &history));
    assert!(failed.is_none());
    let ((), later) = checkpoint(|| particle_sample(2, &Profile::default(), 34, &history));
    assert!(later.is_none());
    let aggregate = replay.report();
    assert!(aggregate.degraded);
    assert_eq!(aggregate.warnings["particle_limit"].prior_frames, 0);
}
