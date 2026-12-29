// SPDX-License-Identifier: GPL-3.0-only
//! Bake time expressions into native parameter tracks, pose keys and solver data.
use super::{expression::Scope, script::Program, *};
use crate::{
    animation::{Ease, KEY_MAX, Track},
    layers::{Content, Pose},
    particles::Channel,
    procedural::{Field, MAX_KEYS as FIELD_LIMIT},
};

fn timing(p: &Project, s: &mut Scope, frame: usize, first: usize, last: usize) {
    s.insert(
        "t".into(),
        (frame - first) as f64 / (last - first).max(1) as f64,
    );
    s.insert("frame".into(), frame as f64);
    s.insert("seconds".into(), frame as f64 / p.fps as f64);
    for (name, track) in spec::PARAMS.iter().zip(p.curves.iter()) {
        s.insert(format!("curve.{name}"), track.sample(frame as f32) as f64);
    }
}

fn apply_pose(mut pose: Pose, args: &Value, ease: Ease) -> Res<Pose> {
    pose.position = field(args, "position", pose.position)?;
    pose.rotation = field(args, "rotation", pose.rotation)?;
    pose.scale = field(args, "scale", pose.scale)?;
    pose.opacity = field(args, "opacity", pose.opacity)?;
    pose.gain = field(args, "gain", pose.gain)?;
    pose.tint = field(args, "tint", pose.tint)?;
    pose.ease = ease;
    if !pose.valid() {
        return Err("Pose out of bounds (position ±16, rotation ±7200°, scale .01..16, opacity 0..1, gain 0..10)".into());
    }
    Ok(pose)
}

impl Program<'_> {
    fn samples(&mut self, v: &Value, scope: &Scope, len: usize, single: bool) -> Res<Vec<usize>> {
        if len == 0 {
            return Err("Layer is outside the timeline".into());
        }
        let a = self.extract(v, &["from", "to", "step"], scope)?;
        let first = field::<usize>(&a, "from", 0)?;
        let last = field::<usize>(&a, "to", if single { first } else { len - 1 })?;
        let step = field::<usize>(&a, "step", 1)?;
        if first > last || last >= len || step == 0 || step > crate::project::MAX_FRAMES {
            return Err(format!("Expected 0 <= from <= to < {len}, step 1..20480"));
        }
        let mut out: Vec<_> = (first..=last).step_by(step).collect();
        if out.last() != Some(&last) {
            out.push(last);
        }
        Ok(out)
    }

    pub(super) fn motion(&mut self, p: &mut Project, v: &Value, scope: &Scope) -> Res<u32> {
        const NAMES: &[&str] = &[
            "op", "layer", "from", "to", "step", "ease", "position", "rotation", "scale", "gain",
            "opacity", "tint",
        ];
        if !NAMES[6..].iter().any(|k| v.get(*k).is_some()) {
            return Err("Provide at least one motion channel".into());
        }
        let ease = field::<Ease>(v, "ease", Ease::Linear)?;
        if ease == Ease::Bezier {
            return Err("Pose keys support Linear, Smooth or Hold".into());
        }
        let id = self.layer_id(v, scope)?;
        p.stack.unlocked(id)?;
        let strip = p.stack.get(id).ok_or("Unknown strip")?;
        let mut frames = self.samples(v, scope, strip.length(p.frames), false)?;
        let (first, last) = (frames[0], *frames.last().unwrap());
        // Native pose keys group all channels. Preserve the original sampling of
        // unrelated channels, including old keys between the requested steps.
        frames.extend(strip.keys.range(first..=last).map(|(&f, _)| f));
        frames.sort_unstable();
        frames.dedup();
        self.reserve_keys(frames.len())?;
        let mut local = scope.clone();
        let mut keys = Vec::with_capacity(frames.len());
        for frame in frames {
            self.active()?;
            timing(p, &mut local, frame, first, last);
            let args = self.extract(v, &NAMES[6..], &local)?;
            let pose = apply_pose(strip.pose_at(frame), &args, ease)
                .map_err(|e| format!("F{frame}: {e}"))?;
            keys.push((frame, pose));
        }
        p.stack.get_mut(id).unwrap().keys.extend(keys);
        Ok(id)
    }

    pub(super) fn curve(&mut self, p: &mut Project, v: &Value, scope: &Scope) -> Res<u32> {
        let ease = field::<Ease>(v, "ease", Ease::Linear)?;
        let id = self.layer_id(v, scope)?;
        p.stack.unlocked(id)?;
        let frames = self.samples(v, scope, p.layer_source_length(id), false)?;
        self.reserve_keys(frames.len())?;
        let (first, last) = (frames[0], *frames.last().unwrap());
        let mut local = scope.clone();
        let mut track = Track::default();
        for frame in frames {
            self.active()?;
            timing(p, &mut local, frame, first, last);
            let percent = self.scalar(&v["percent"], &local)?;
            if !(0.0..=f64::from(KEY_MAX)).contains(&percent) {
                return Err(format!("F{frame}: percent must be 0..1000"));
            }
            track.set(frame, percent.round() as u16, ease);
        }
        if let Some(Content::Particles(e)) = p.stack.layer_mut(id).map(|l| &mut l.content) {
            let channel = read::<Channel>(&v["parameter"])?;
            e.curves.insert(channel, track);
        } else {
            let index = spec::PARAMS
                .iter()
                .position(|&k| k == v["parameter"])
                .ok_or("Unknown effect curve parameter")?;
            studio_api::effect_mut(p, id)?.curves[index] = track;
        }
        Ok(id)
    }

    pub(super) fn bake(&mut self, p: &mut Project, v: &Value, scope: &Scope) -> Res<u32> {
        let density = v.get("density");
        let velocity = v
            .get("velocity")
            .map(|x| {
                x.as_array()
                    .filter(|a| a.len() == 3)
                    .ok_or("Expected three velocity components")
            })
            .transpose()?;
        if density.is_none() && velocity.is_none() {
            return Err("Supply a density or velocity expression".into());
        }
        let mut args = self.extract(v, &["strip", "values"], scope)?;
        if v.get("layer").is_some() {
            let id = self.layer_id(v, scope)?;
            if !matches!(p.stack.layer(id).map(|l| &l.content), Some(Content::Jet(_))) {
                return Err("Fields require a jet layer".into());
            }
            args["id"] = json!(id);
        } else {
            args["kind"] = json!("jet");
            let mut values = json!({"radius":0.35,"density":1.,"heat":0.9,"fuel":0.64,"velocity":[0.,0.,0.],"turbulence":0.,"swirl":0.});
            if let Some(overrides) = args.get("values") {
                for (k, v) in overrides.as_object().ok_or("Expected jet values")? {
                    values[k] = v.clone();
                }
            }
            args["values"] = values;
        }
        let id = self.layer(p, args)?;
        if !p.valid() {
            return Err("Invalid jet or field strip settings".into());
        }
        let frames = self.samples(v, scope, p.layer_source_length(id), true)?;
        if frames.len() > FIELD_LIMIT {
            return Err("Use step to limit each field to 64 keys".into());
        }
        self.field_keys += frames.len();
        if self.field_keys > 128 {
            return Err("Recipe exceeds 128 field keys".into());
        }
        let grid = field(
            &self.extract(v, &["grid"], scope)?,
            "grid",
            crate::procedural::SIDE,
        )?;
        if !(crate::procedural::SIDE..=crate::procedural::MAX_SIDE).contains(&grid) {
            return Err("Field grid must be in 7..33".into());
        }
        self.field_cells += frames.len() * grid.pow(3);
        if self.field_cells > 2 * crate::procedural::MAX_CELLS {
            return Err("Recipe exceeds 1048576 lattice cells".into());
        }
        let (first, last) = (frames[0], *frames.last().unwrap());
        let mut local = scope.clone();
        let mut current = None;
        let data = Field::bake_grid(&frames, grid, |frame, [x, y, z]| {
            self.active()?;
            if Some(frame) != current {
                timing(p, &mut local, frame, first, last);
                current = Some(frame);
            }
            let r = (x * x + y * y + z * z).sqrt();
            for (name, n) in [("x", x), ("y", y), ("z", z), ("r", r)] {
                local.insert(name.into(), n);
            }
            let mut cell = [0.; 4];
            if let Some(expr) = density {
                let n = self.scalar(expr, &local)?;
                if !(0.0..=8.0).contains(&n) {
                    return Err(format!("Density {n} outside 0..8"));
                }
                cell[3] = n as f32;
            }
            if let Some(vector) = velocity {
                for i in 0..3 {
                    let n = self.scalar(&vector[i], &local)?;
                    if n.abs() > 0.25 {
                        return Err(format!("Acceleration axis {i} is {n}, expected ±0.25"));
                    }
                    cell[i] = n as f32;
                }
            }
            Ok(cell)
        })?;
        let mut summary = data.summary();
        summary["layer"] = json!(id);
        if summary["peak_density"].as_f64() == Some(0.)
            && summary["peak_acceleration"].as_f64() == Some(0.)
        {
            self.warnings
                .push(format!("Field {id} sampled to zero at all lattice points"));
        }
        self.fields.push(summary);
        let layer = p.stack.layer_mut(id).ok_or("Field layer missing")?;
        let Content::Jet(jet) = &mut layer.content else {
            return Err("Field is not a jet".into());
        };
        jet.field = Some(std::sync::Arc::new(data));
        Ok(id)
    }
}
