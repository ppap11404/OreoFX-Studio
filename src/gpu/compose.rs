// SPDX-License-Identifier: GPL-3.0-only
use super::*;
use crate::{
    layers::{Content, Pose, Strip},
    post,
};
use std::collections::BTreeMap;

struct Pass<'a> {
    source: &'a Project,
    camera: &'a Project,
    strip: &'a Strip,
    time: usize,
    width: u32,
    pose: Pose,
    record: bool,
    flow: bool,
}
impl Gpu {
    // Input samples are integer states. Interpolate their premultiplied
    // images for the shutter, including time spent on either side of a loop.
    pub(crate) fn exposures(p: &Project, i: usize) -> BTreeMap<usize, f32> {
        let mut weights = BTreeMap::new();
        let light = p.stack.post;
        let n = if light.shutter > 0. { light.samples } else { 1 };
        let count = p.frames as f32;
        let k = p.stack.loop_blend.min(p.frames / 2) as f32;
        let i = if k > 0. { i % p.frames } else { i };
        let mut add = |time: f32, w: f32| {
            let pos = time.clamp(0., count - 1.);
            let i = pos.floor() as usize;
            *weights.entry(i).or_default() += w * (1. - pos.fract());
            if pos.fract() > 1e-4 && i + 1 < p.frames {
                *weights.entry(i + 1).or_default() += w * pos.fract();
            }
        };
        for j in 0..n {
            let offset = if n == 1 {
                0.
            } else {
                light.shutter * (j as f32 / (n - 1) as f32 - 0.5)
            };
            let time = if p.stack.backwards {
                count - 1. - i as f32 - offset
            } else {
                i as f32 + offset
            };
            let w = 1. / n as f32;
            if k == 0. {
                add(time, w);
                continue;
            }
            // Preserve the exact cycle length, blending only the overlapping
            // tail and head. The last sample flows into, not onto, frame zero.
            let phase = time.rem_euclid(count) * (count - k) / count;
            if phase < k {
                let t = phase / k;
                let f = t * t * (3. - 2. * t);
                add(count - k + phase, w * (1. - f));
                add(phase, w * f);
            } else {
                add(phase, w);
            }
        }
        weights.retain(|_, v| *v > 1e-5);
        weights
    }
    pub(super) fn composed(
        &self,
        p: &Project,
        i: usize,
        width: u32,
        active: &mut dyn FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        if width == 0 {
            if p.stack.backwards
                || !p.stack.active(&p.stack.base)
                || !p.solver()
                || !p.stack.base.covers(i, p.frames)
            {
                return Ok(Vec::new());
            }
            if p.stack.base.reverse
                || p.stack.base.speed != 1.
                || p.stack.base.rate.frames().next().is_some()
            {
                return Ok(Vec::new());
            }
            let sample = p.evaluated(i);
            return self.pass(
                Pass {
                    source: p,
                    camera: &sample,
                    strip: &p.stack.base,
                    time: i,
                    width,
                    pose: p.stack.base.sample(i, p.frames),
                    record: false,
                    flow: Self::advect(p),
                },
                &mut self.field.borrow_mut(),
                active,
            );
        }
        let weights = Self::exposures(p, i);
        let cache = p.stack.post.shutter > 0. || p.stack.loop_blend > 0;
        if cache {
            let mut recent = self.recent.borrow_mut();
            if recent.width != width || recent.project.as_ref() != Some(p) {
                recent.images.clear();
                recent.width = width;
                recent.project = Some(p.clone());
            }
        }
        let mut output = Vec::new();
        let mut total = 0.;
        for (t, w) in weights {
            let old = if cache {
                self.recent
                    .borrow()
                    .images
                    .iter()
                    .find(|s| s.0 == t)
                    .map(|s| s.1.clone())
            } else {
                None
            };
            let rgba = if let Some(data) = old {
                data
            } else {
                let mut data = self.stack_frame(p, t, width, active)?;
                p.stack.post.apply(width, t as f32, &mut data);
                if cache {
                    let mut recent = self.recent.borrow_mut();
                    recent.images.push_back((t, data.clone()));
                    while recent.images.len() > 26 {
                        recent.images.pop_front();
                    }
                }
                data
            };
            total += w;
            if output.is_empty() {
                output = rgba;
            } else {
                post::mix(&mut output, &rgba, w / total);
            }
        }
        Ok(output)
    }
    fn advect(p: &Project) -> bool {
        p.stack.layers.iter().any(|l| {
            p.stack.active(&l.strip) && matches!(&l.content,Content::Particles(e) if e.flow>0.)
        })
    }
    fn pass(
        &self,
        v: Pass<'_>,
        field: &mut Field,
        active: &mut dyn FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        let Pass {
            source: p,
            camera,
            strip,
            time,
            width,
            pose,
            record,
            flow,
        } = v;
        let i = strip.source_time(time, p.frames);
        let mut sample = p.evaluated(i);
        sample.place(camera, pose, record, false);
        if !p.solver() {
            return self.raw(
                p,
                i,
                width,
                &sample,
                Mode::Analytic,
                field,
                pose.opacity,
                false,
                active,
            );
        }
        if width == 0 && i < self.cached_frames(p) {
            return Ok(Vec::new());
        }
        if flow && self.cached_frames(p) == 0 {
            field.clear();
        }
        self.seek(p, i, false, active)?;
        let ready = self.cached_frames(p);
        // Seeking is independent of the order in which layers, directions
        // and animation frames were last requested by the editor.
        for k in ready..i {
            if !active() {
                return Err("已取消模拟".into());
            }
            let s = p.evaluated(k);
            self.raw(p, k, 0, &s, Mode::Solver, field, 1., flow, active)?;
        }
        if !active() {
            return Err("已取消模拟".into());
        }
        self.raw(
            p,
            i,
            width,
            &sample,
            Mode::Solver,
            field,
            pose.opacity,
            flow,
            active,
        )
    }
    fn stack_frame(
        &self,
        p: &Project,
        t: usize,
        width: u32,
        active: &mut dyn FnMut() -> bool,
    ) -> Result<Vec<u8>, String> {
        let stack = &p.stack;
        let camera = p.evaluated(t);
        let size = (width * width * 4) as usize;
        let mut field = self.field.borrow_mut();
        field.begin();
        field.stage_clip = p.stage_clip.clone();
        let mut layers = Vec::with_capacity(stack.layers.len() + 1);
        let mut children = self.children.borrow_mut();
        children.retain(|id, _| {
            stack.layer(*id).is_some_and(|l| {
                l.solver()
                    && stack.active(&l.strip)
                    && l.strip.covers(t, p.frames)
                    && l.strip.sample(t, p.frames).opacity > 0.
            })
        });
        if !stack
            .layers
            .iter()
            .any(|l| matches!(&l.content, Content::Vdb(_)))
        {
            self.uploaded.replace(None);
        }
        let optical = p.simulation.is_some() || p.view.record || stack.layers.iter().any(|l| {
            stack.active(&l.strip)
                && match &l.content {
                    Content::Particles(e) => e.occlusion > 0.,
                    Content::Liquid(_) => true,
                    Content::Effect(e) => {
                        e.shading.show_sparks || e.electric.enabled || e.orb.enabled
                    }
                    _ => false,
                }
        });
        let base = &stack.base;
        let mut jet;
        let source = if stack.base_active() && !stack.active(base) {
            jet = p.clone();
            jet.fluid.jets_only = true;
            jet.fx.wave = false;
            jet.shading.show_sparks = false;
            jet.electric.enabled = false;
            jet.orb.enabled = false;
            jet.shading.mushroom = false;
            jet.shading.show_fire = true;
            jet.shading.show_smoke = true;
            &jet
        } else {
            p
        };
        let coverage = stack.base_active() && base.covers(t, p.frames);
        let flow = coverage && Self::advect(p) && source.solver();
        if !flow {
            field.clear();
        }
        if coverage {
            let pose = base.sample(t, p.frames);
            let record = (optical || source.shading.show_sparks || source.orb.enabled)
                && (source.shading.show_fire || source.shading.show_smoke || source.fx.vapor);
            let mut pixels = self.pass(
                Pass {
                    source,
                    camera: &camera,
                    strip: base,
                    time: t,
                    width,
                    pose,
                    record,
                    flow,
                },
                &mut field,
                active,
            )?;
            post::tint(&mut pixels, pose);
            layers.push((0, pixels));
        }
        // March volumes before drawing transparent primitives, but preserve
        // the user's original stack order at the compositing boundary.
        for volume in [true, false] {
            for l in &stack.layers {
                let s = &l.strip;
                if !stack.active(s) || !s.covers(t, p.frames) {
                    continue;
                }
                let pose = s.sample(t, p.frames);
                if pose.opacity <= 0. {
                    continue;
                }
                let is_volume = match &l.content {
                    Content::Jet(_) => continue,
                    Content::Vdb(_) => true,
                    Content::Effect(e) => {
                        e.shading.show_fire || e.shading.show_smoke || e.fx.vapor && e.fx.wave
                    }
                    Content::Particles(_) | Content::Liquid(_) => false,
                };
                if volume != is_volume {
                    continue;
                }
                let mut pixels = match &l.content {
                    Content::Liquid(e) => self
                        .liquids
                        .borrow_mut()
                        .render(e, &camera, s, t, pose, width, &field, active)?,
                    Content::Particles(e) => {
                        let mut pixels = vec![0; size];
                        let mut cam = camera.clone();
                        cam.seed = s.seed;
                        cam.frames = s.source_frames.unwrap_or_else(|| s.length(p.frames).max(1));
                        let frame = s.source_time(t, cam.frames);
                        if flow
                            && e.flow > 0.
                            && let Some((first, last)) =
                                field.bind(base, s, t, p.frames, cam.frames, e.periodic)
                        {
                            // A reversed source or a fast strip can require velocities
                            // outside the resident snapshot window. Fill those lazily.
                            // The displayed prefix may predate a curve edit.
                            // Always resume *before* the first missing velocity.
                            if first == 0 {
                                self.reset_live();
                            } else {
                                self.seek(source, first - 1, true, active)?;
                            }
                            for k in self.cached_frames(source)..=last {
                                if !active() {
                                    return Err("已取消流场计算".into());
                                }
                                let capture = field.wants(k);
                                self.raw(
                                    source,
                                    k,
                                    0,
                                    &source.evaluated(k),
                                    Mode::Solver,
                                    &mut field,
                                    1.,
                                    capture,
                                    active,
                                )?;
                            }
                        }
                        crate::particles::draw(
                            e,
                            &cam,
                            frame,
                            s.start,
                            width,
                            pose.particle_model(),
                            &field,
                            &mut pixels,
                        )?;
                        pixels
                    }
                    Content::Vdb(v) => {
                        let i = s.source_time(t, v.len());
                        let stale = self
                            .uploaded
                            .borrow()
                            .as_ref()
                            .is_none_or(|(clip, k)| *k != i || !clip.shares_data(v));
                        if stale {
                            let frame = v.frame(i, p.grid)?;
                            self.upload(&frame)?;
                            self.uploaded.replace(Some((v.clone(), i)));
                        }
                        let mut q = camera.flat();
                        q.shading.show_smoke = true;
                        q.shading.show_fire = true;
                        q.shading.show_sparks = false;
                        q.shading.mushroom = false;
                        q.electric.enabled = false;
                        q.orb.enabled = false;
                        q.fx.wave = false;
                        q.seed = s.seed;
                        q.place(&camera, pose, optical, !v.native());
                        self.raw(
                            &q,
                            if v.native() { t } else { i },
                            width,
                            &q,
                            Mode::Volume,
                            &mut field,
                            pose.opacity,
                            false,
                            active,
                        )?
                    }
                    Content::Effect(e) => {
                        let mut q = (**e).clone();
                        q.stage_clip = p.stage_clip.clone();
                        q.grid = p.grid;
                        q.seed = s.seed;
                        let engine = if q.solver() {
                            let pending = peak_children(p).saturating_sub(children.len() + 1);
                            if let std::collections::hash_map::Entry::Vacant(slot) =
                                children.entry(s.id)
                            {
                                slot.insert(Box::new(Self::create(
                                    self.grid,
                                    self.name.clone(),
                                    self.device.clone(),
                                    self.queue.clone(),
                                    Allocation {
                                        store: self.cache.store.clone(),
                                        failed: self.failed.clone(),
                                        basis: self.cache.basis,
                                        root: false,
                                        pending,
                                    },
                                )?));
                            }
                            children[&s.id].as_ref()
                        } else {
                            self
                        };
                        engine.pass(
                            Pass {
                                source: &q,
                                camera: &camera,
                                strip: s,
                                time: t,
                                width,
                                pose,
                                record: volume && optical,
                                flow: false,
                            },
                            &mut field,
                            active,
                        )?
                    }
                    Content::Jet(_) => unreachable!(),
                };
                post::tint(&mut pixels, pose);
                layers.push((s.id, pixels));
            }
        }
        if stack.graph.enabled {
            return Ok(stack.graph.render(width, t, &layers));
        }
        let mut dst = vec![0; size];
        for s in stack.iter() {
            if let Some((_, src)) = layers.iter().find(|(id, _)| *id == s.id) {
                post::composite(&mut dst, src, s.blend);
            }
        }
        Ok(dst)
    }
}
