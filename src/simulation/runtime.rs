// SPDX-License-Identifier: GPL-3.0-only
//! Replay exactly the simulation for the requested frame. No dependency on
//! camera pose, zoom, output resolution, visibility or arrival order of draws.
use super::*;
use compiler::Program;
use dynamics::StepError;
use std::{
    collections::VecDeque,
    mem::size_of,
    sync::{Mutex, OnceLock},
};

const CACHE_BYTES: usize = 192 * 1024 * 1024;
const INTERVAL: usize = 8;
const MAX_PROJECTS: usize = 3;
type Entry = (Arc<Snapshot>, usize);
static CACHE: OnceLock<Mutex<VecDeque<Run>>> = OnceLock::new();

struct Run {
    model: Arc<System>,
    mesh: Vec<crate::mesh::Collider>,
    stage: Option<Arc<crate::bench::Stage>>,
    fps: u16,
    seed: u32,
    fields: u64,
    obstacles: u64,
    program: Program,
    initial_budget: BudgetHistory,
    checkpoints: BTreeMap<usize, Entry>,
    current: Option<Entry>,
    device: String,
    fallback: Option<String>,
}
impl Run {
    fn new(p: &Project, s: &Arc<System>) -> Res<Self> {
        let program = Program::new(s)?;
        // Strict mode fails up front. Auto opens the device lazily on the
        // first frame that really contains enough programmable particles.
        let device = if s.backend == Backend::Gpu {
            kernel::device().map_err(|err| format!("Requested GPU backend unavailable: {err}"))?
        } else {
            String::new()
        };
        Ok(Self {
            model: s.clone(),
            mesh: if program.uses_mesh {
                p.scene.all().cloned().collect()
            } else {
                vec![]
            },
            stage: if program.uses_stage {
                p.stage.clone()
            } else {
                None
            },
            fps: p.fps,
            seed: if s.seed == 0 { p.seed } else { s.seed },
            fields: if program.uses_fields {
                crate::field::signature(p)
            } else {
                0
            },
            obstacles: if program.uses_colliders {
                crate::colliders::signature(p)
            } else {
                0
            },
            program,
            initial_budget: BudgetHistory::new(),
            checkpoints: BTreeMap::new(),
            current: None,
            device,
            fallback: None,
        })
    }
    // Render passes, directional previews and material adjustments must all
    // share the same states. Compare the complete new system with only the
    // two presentation fields substituted, so future dynamics fields
    // invalidate the run automatically. The common path is pointer-only.
    fn same_dynamics(&self, s: &Arc<System>) -> bool {
        if Arc::ptr_eq(&self.model, s) {
            return true;
        }
        if self.model.emitters.len() != s.emitters.len() {
            return false;
        }
        let mut copy = (**s).clone();
        for (a, b) in copy.emitters.iter_mut().zip(&self.model.emitters) {
            if a.renderers.len() > 16 || !a.renderers.iter().all(|r| r.valid()) {
                return false;
            }
            a.renderers.clone_from(&b.renderers);
            a.visible = b.visible;
        }
        copy == *self.model
    }
    fn matches(&self, p: &Project, s: &Arc<System>) -> bool {
        if self.fps != p.fps || (s.seed == 0 && self.seed != p.seed) || !self.same_dynamics(s) {
            return false;
        }
        if self.program.uses_mesh && !self.mesh.iter().eq(p.scene.all()) {
            return false;
        }
        if self.program.uses_stage && self.stage != p.stage {
            return false;
        }
        if self.program.uses_fields && crate::field::signature(p) != self.fields {
            return false;
        }
        if self.program.uses_colliders && crate::colliders::signature(p) != self.obstacles {
            return false;
        }
        true
    }
    fn bytes(&self) -> usize {
        self.checkpoint_bytes()
            + self.current.as_ref().map_or(0, |(s, n)| {
                if self.checkpoints.contains_key(&s.frame) {
                    0
                } else {
                    *n
                }
            })
    }
    fn checkpoint_bytes(&self) -> usize {
        self.checkpoints.values().map(|x| x.1).sum()
    }
    fn trim(&mut self, budget: usize) {
        while self.checkpoint_bytes() > budget || self.checkpoints.len() > 24 {
            self.checkpoints.pop_first();
        }
    }
    fn seek(
        &mut self,
        p: &Project,
        frame: usize,
        active: &mut dyn FnMut() -> bool,
    ) -> Result<Arc<Snapshot>, StepError> {
        let checkpoint = self.checkpoints.range(..=frame).next_back().map(|(_, s)| s);
        let current = self.current.as_ref().filter(|v| v.0.frame <= frame);
        let cached = checkpoint
            .into_iter()
            .chain(current)
            .max_by_key(|x| x.0.frame);
        if let Some((s, _)) = cached
            && s.frame == frame
        {
            return Ok(s.clone());
        }
        let start = cached.map_or(0, |s| s.0.frame + 1);
        let restored = cached
            .filter(|x| {
                self.current
                    .as_ref()
                    .is_none_or(|v| !Arc::ptr_eq(&v.0, &x.0))
            })
            .map(|x| x.0.frame);
        let mut s = if let Some((snap, _)) = cached {
            let a = snap.clone();
            self.current = None;
            Arc::unwrap_or_clone(a)
        } else {
            self.current = None;
            Snapshot::initial(&self.program, self.initial_budget)
        };
        for i in start..=frame {
            if !active() {
                return Err("Simulation cancelled".into());
            }
            s.frame = i;
            s.profile = Profile {
                backend: if self.model.backend == Backend::Gpu {
                    "gpu".into()
                } else {
                    "cpu".into()
                },
                requested_backend: self.model.backend,
                peer_backend: "inactive",
                backend_reason: match self.model.backend {
                    Backend::Auto if self.fallback.is_some() => "gpu_unavailable",
                    Backend::Auto => "auto_small",
                    _ => "explicit",
                },
                device: self.device.clone(),
                fallback: self.fallback.clone(),
                restored,
                ..Default::default()
            };
            let elapsed = std::time::Instant::now();
            dynamics::advance(
                p,
                &self.model,
                &self.program,
                &mut s,
                self.seed,
                self.model.backend != Backend::Cpu && self.fallback.is_none(),
                active,
            )
            .map_err(|err| err.at(i))?;
            s.profile.advance_us = elapsed.elapsed().as_micros() as u64;
            s.profile.host_phase_us = s.profile.advance_us.saturating_sub(s.profile.gpu_us);
            s.profile.update_backend = if s.profile.gpu_particles > 0 {
                if s.profile.cpu_particles > 0 {
                    "mixed"
                } else {
                    "gpu"
                }
            } else if s.profile.cpu_particles > 0 {
                "cpu"
            } else {
                "no_update"
            };
            if s.profile.dispatches > 0 || self.model.backend == Backend::Gpu {
                s.profile.gpu_buffer_bytes = kernel::UPDATE_BYTES
                    + if s.profile.peer_dispatches != 0 {
                        kernel::PEER_BYTES
                    } else {
                        0
                    };
                s.profile.gpu_readback_bytes = kernel::READBACK_BYTES;
            }
            if self.model.backend == Backend::Auto && s.profile.dispatches > 0 {
                let mixed = s.profile.cpu_particles > 0 || s.profile.peer_backend == "cpu";
                s.profile.backend = if mixed { "mixed" } else { "gpu" }.into();
                s.profile.backend_reason = if mixed { "auto_mixed" } else { "auto_compute" };
            }
            s.profile.live = s.particles.len();
            s.profile.events = s.events.len();
            s.profile.deferred = s.deferred.values().map(Vec::len).sum();
            s.budget.advance(i, &s.profile);
            if i % INTERVAL == 0 || i == frame {
                let bytes = s.bytes();
                self.trim(CACHE_BYTES.saturating_sub(bytes));
                let save = i % INTERVAL == 0 && bytes <= CACHE_BYTES / 2;
                s.profile.checkpoint_bytes = self.checkpoint_bytes() + if save { bytes } else { 0 };
                s.profile.checkpoint_count = self.checkpoints.len() + save as usize;
                if i == frame {
                    let result = Arc::new(s);
                    if save {
                        self.checkpoints.insert(i, (result.clone(), bytes));
                    }
                    self.current = Some((result.clone(), bytes));
                    return Ok(result);
                }
                if save {
                    self.checkpoints.insert(i, (Arc::new(s.clone()), bytes));
                }
            }
        }
        unreachable!("uncached forward range includes the target frame")
    }
    fn replay_after_failure(
        &mut self,
        err: StepError,
        p: &Project,
        frame: usize,
        active: &mut dyn FnMut() -> bool,
    ) -> Res<Arc<Snapshot>> {
        if self.model.backend != Backend::Auto || self.fallback.is_some() {
            return Err(err.message());
        }
        let StepError::Device(message) = err else {
            return Err(err.message());
        };
        // Never splice CPU states onto a prefix from a failed device. A
        // partially updated frame may have already dispatched other emitters.
        self.fallback = Some(message);
        self.device.clear();
        self.current = None;
        self.checkpoints.clear();
        self.initial_budget = BudgetHistory::new();
        self.seek(p, frame, active).map_err(StepError::message)
    }
}

impl Snapshot {
    fn initial(prog: &Program, budget: BudgetHistory) -> Self {
        let n = prog.emitters.len();
        Self {
            frame: 0,
            particles: vec![],
            events: vec![],
            profile: Profile::default(),
            budget,
            next_id: 1,
            ordinals: vec![0; n],
            deferred: BTreeMap::new(),
            contexts: prog
                .emitters
                .iter()
                .map(|c| c.vars.defaults.clone())
                .collect(),
            globals: prog.globals.defaults.clone(),
            carry: vec![0.; n],
            markers: vec![Mat4::IDENTITY; n],
        }
    }
    fn bytes(&self) -> usize {
        let mut n = size_of::<Self>() + self.particles.capacity() * size_of::<Particle>();
        for q in &self.particles {
            n += q.path.capacity() * size_of::<Vec3>() + q.attrs.capacity() * size_of::<Vec4>();
        }
        let ev = |e: &Event| {
            size_of::<Event>()
                + e.event.len()
                + e.emitter.len()
                + e.attrs.data.capacity() * size_of::<Vec4>()
        };
        n += self.events.iter().map(ev).sum::<usize>();
        n += self
            .deferred
            .values()
            .flatten()
            .map(|(_, e)| ev(e))
            .sum::<usize>();
        n += self
            .contexts
            .iter()
            .map(|r| r.capacity() * size_of::<Vec4>())
            .sum::<usize>();
        n
    }
}

#[allow(dead_code)]
pub fn snapshot(p: &Project, frame: usize) -> Res<Arc<Snapshot>> {
    snapshot_active(p, frame, &mut || true)
}
pub fn snapshot_active(
    p: &Project,
    frame: usize,
    active: &mut dyn FnMut() -> bool,
) -> Res<Arc<Snapshot>> {
    if frame >= p.frames || frame >= crate::project::MAX_FRAMES {
        return Err("Simulation frame outside project".into());
    }
    if !active() {
        return Err("Simulation cancelled".into());
    }
    let sim = p
        .simulation
        .as_ref()
        .ok_or("No simulation graph in this project")?;
    let cache = CACHE.get_or_init(|| Mutex::new(VecDeque::new()));
    let mut runs = cache.lock().unwrap_or_else(|err| {
        let mut runs = err.into_inner();
        runs.clear();
        cache.clear_poison();
        runs
    });
    let mut run = if let Some(i) = runs.iter().position(|r| r.matches(p, sim)) {
        runs.remove(i).unwrap()
    } else {
        Run::new(p, sim)?
    };
    // Keep the latest presentation for fast Arc equality on subsequent frames.
    run.model = sim.clone();
    let result = match run.seek(p, frame, active) {
        Ok(state) => Ok(state),
        Err(err) => run.replay_after_failure(err, p, frame, active),
    };
    runs.push_back(run);
    while runs.len() > MAX_PROJECTS
        || runs.len() > 1 && runs.iter().map(Run::bytes).sum::<usize>() > CACHE_BYTES
    {
        runs.pop_front();
    }
    result
}
#[cfg(test)]
pub(super) fn forget(p: &Project) {
    if let Some(cache) = CACHE.get()
        && let Some(model) = &p.simulation
    {
        cache.lock().unwrap().retain(|r| !r.matches(p, model));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_edits_and_hidden_groups_do_not_bust_a_checkpoint() {
        let mut p = Project::default();
        let s: Arc<System> = Arc::new(
            serde_json::from_value(json!({"emitters":[{"name":"head","count":2}]})).unwrap(),
        );
        p.simulation = Some(s.clone());
        let run = Run::new(&p, &s).unwrap();
        let mut edit = (*s).clone();
        edit.emitters[0].renderers.push(Default::default());
        edit.emitters[0].visible = false;
        assert!(run.matches(&p, &Arc::new(edit.clone())));
        edit.emitters[0].count = 3;
        assert!(!run.matches(&p, &Arc::new(edit)));
    }

    #[test]
    fn only_real_device_errors_in_auto_mode_discard_the_prefix() {
        let mut p = Project::default();
        let model: Arc<System> = Arc::new(
            serde_json::from_value(json!({
                "parameters":{"counter":0},
                "system_update":[{"op":"add","target":"system.counter","value":1}],
                "emitters":[{"name":"piece","duration":6,"count":6,"speed":0.1,"life":35}]
            }))
            .unwrap(),
        );
        p.simulation = Some(model.clone());
        let mut run = Run::new(&p, &model).unwrap();
        let mut yes = || true;
        let before = run
            .seek(&p, 16, &mut yes)
            .map_err(StepError::message)
            .unwrap();
        assert!(!run.checkpoints.is_empty());
        let unrelated = StepError::Other("missing marker GPU dispatch failed: example".into());
        let error = run
            .replay_after_failure(unrelated, &p, 16, &mut yes)
            .unwrap_err();
        assert!(error.contains("missing marker"));
        assert!(run.fallback.is_none());
        assert!(Arc::ptr_eq(&run.current.as_ref().unwrap().0, &before));

        let device = StepError::Device("mock adapter reset during submission".into()).at(16);
        let replay = run.replay_after_failure(device, &p, 16, &mut yes).unwrap();
        assert!(!Arc::ptr_eq(&before, &replay));
        assert_ne!(before.budget.run, replay.budget.run);
        assert_eq!(replay.budget.totals[0].frames, 17);
        assert_eq!(replay.globals[0].x, 17.);
        assert_eq!(replay.profile.backend, "cpu");
        assert_eq!(replay.profile.backend_reason, "gpu_unavailable");
        assert_eq!(replay.profile.restored, None);
        assert_eq!(replay.profile.gpu_particles, 0);
        assert_eq!(replay.profile.cpu_particles, 6);
        assert!(replay.profile.device.is_empty());
        assert!(replay.profile.fallback.as_deref().unwrap().contains("F16"));
        for (a, b) in replay.particles.iter().zip(&before.particles) {
            assert_eq!((a.id, a.pos, a.vel), (b.id, b.pos, b.vel));
        }
        for (s, _) in run.checkpoints.values() {
            assert!(s.profile.fallback.is_some());
        }

        // Exercise strict policy without requiring a physical adapter.
        run.fallback = None;
        Arc::make_mut(&mut run.model).backend = Backend::Gpu;
        let device = StepError::Device("mock adapter unavailable".into());
        let error = run
            .replay_after_failure(device, &p, 16, &mut yes)
            .unwrap_err();
        assert!(error.contains("mock adapter unavailable"));
        assert!(run.fallback.is_none());
    }
}
