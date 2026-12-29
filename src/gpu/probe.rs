// SPDX-License-Identifier: GPL-3.0-only
//! Native-grid diagnostic sampling. Packed playback textures lack velocity,
//! pressure and oxygen, so a probe always seeks a full state before the frame.
use super::*;
use crate::liquid::coupling::Link;
use glam::Vec3;

pub(super) const MAX_POINTS: usize = 64 * 64 * 64;
pub(super) const STRIDE: usize = 12;
pub(super) const BYTES: u64 = (MAX_POINTS * STRIDE * 4) as u64;

pub(super) struct Probe {
    pub samples: Buffer,
    pub passes: [Kernel; 2],
}

// The UI can change a driver outside an MCP transaction. Render an immutable
// rebake and memoize it; never let recursive passes bake the same clip again.
pub(super) struct AutoExchange {
    source: Project,
    baked: Arc<Link>,
}

impl Gpu {
    pub(crate) fn current_exchange(
        &self,
        p: &Project,
        active: &mut dyn FnMut() -> bool,
    ) -> Result<Option<Project>, String> {
        let Some(old) = &p.exchange else {
            return Ok(None);
        };
        if !old.options.auto {
            return Ok(None);
        }
        let id = old.options.layer;
        if !old.enabled(p) {
            let mut edit = p.clone();
            edit.exchange = None;
            return Ok(Some(edit));
        }
        let prior = self.auto_exchange.borrow();
        let same = prior.as_ref().filter(|m| {
            let q = &m.source;
            p.last == q.last
                && p.frames == q.frames
                && p.fps == q.fps
                && p.same_simulation(q)
                // A liquid-only barrier can move without changing the gas
                // cache key or the previously baked link shared by both edits.
                && crate::colliders::Obstacles::liquid(p) == crate::colliders::Obstacles::liquid(q)
                && p.stack.base == q.stack.base
                && p.stack.layer(id) == q.stack.layer(id)
                && p.stack.solo() == q.stack.solo()
        });
        if let Some(cached) = same {
            if Arc::ptr_eq(&cached.baked, old) {
                return Ok(None);
            }
            let mut edit = p.clone();
            edit.exchange = Some(cached.baked.clone());
            return Ok(Some(edit));
        }
        drop(prior);
        if !old.stale(p) {
            // Keep the project's exact Arc (and cache identity) when the
            // stored exchange already reflects the current source.
            self.auto_exchange.replace(Some(AutoExchange {
                source: p.clone(),
                baked: old.clone(),
            }));
            return Ok(None);
        }
        let mut edit = p.clone();
        let mut settings = old.options.clone();
        settings.auto = false;
        self.exchange(&mut edit, settings, active)?;
        self.auto_exchange.replace(Some(AutoExchange {
            source: p.clone(),
            baked: edit.exchange.as_ref().unwrap().clone(),
        }));
        Ok(Some(edit))
    }
    pub(crate) fn sample_gas(
        &self,
        p: &Project,
        frame: usize,
        positions: &[Vec3],
        active: &mut dyn FnMut() -> bool,
    ) -> Result<Vec<[f32; STRIDE]>, String> {
        if !p.solver() || p.grid != self.grid || frame >= p.frames {
            return Err("Choose a live primary gas solver and a valid source frame".into());
        }
        if positions.is_empty()
            || positions.len() > MAX_POINTS
            || positions
                .iter()
                .any(|p| !p.is_finite() || p.abs().max_element() > 1.)
        {
            return Err("Expected 1..262144 gas sample coordinates in the unit cube".into());
        }
        let baked = self.current_exchange(p, active)?;
        let p = baked.as_ref().unwrap_or(p);
        if self.cached_frames(p) == 0 {
            // A diagnostic seek can switch the live project before the
            // next composited frame gets a chance to flush old velocities.
            self.field.borrow_mut().clear();
        }
        if frame > 0 {
            self.seek(p, frame - 1, true, active)?;
        } else {
            self.reset_live();
        }
        let mut history = Field::default();
        for i in self.cached_frames(p)..=frame {
            if !active() {
                return Err("Gas sampling cancelled".into());
            }
            self.raw(
                p,
                i,
                0,
                &p.evaluated(i),
                Mode::Solver,
                &mut history,
                1.,
                false,
                active,
            )?;
        }
        if self.cached_frames(p) != frame + 1 {
            return Err("Gas state is not current".into());
        }
        let mut slots = vec![[0.; STRIDE]; positions.len()];
        for (row, q) in slots.iter_mut().zip(positions) {
            row[..3].copy_from_slice(&q.to_array())
        }
        self.stage_upload("气体采样", || {
            self.queue
                .write_buffer(&self.probe.samples, 0, bytemuck::cast_slice(&slots));
        })?;
        let mut enc = self.device.create_command_encoder(&Default::default());
        let pass = &self.probe.passes[frame & 1];
        {
            let mut stage = enc.begin_compute_pass(&Default::default());
            stage.set_pipeline(&pass.pipe);
            stage.set_bind_group(0, &pass.group, &[]);
            stage.dispatch_workgroups(positions.len().div_ceil(64) as u32, 1, 1);
        }
        let bytes = (positions.len() * STRIDE * 4) as u64;
        enc.copy_buffer_to_buffer(&self.probe.samples, 0, &self.staging, 0, bytes);
        self.queue.submit([enc.finish()]);
        let data = self.read_map(&self.staging, bytes)?;
        bytemuck::cast_slice_mut::<_, u8>(&mut slots).copy_from_slice(&data);
        if slots.iter().flatten().any(|x| !x.is_finite()) {
            return Err("Non-finite gas samples".into());
        }
        Ok(slots)
    }
}
