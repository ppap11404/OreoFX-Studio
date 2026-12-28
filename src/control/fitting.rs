// SPDX-License-Identifier: GPL-3.0-only
//! Visual reference decomposition, editable reconstruction and bounded fitting.
//! Imported profiles contribute measurements only. The result is a native
//! project with no external asset references or implicit file writes.
use super::*;
use analysis::Analysis;
use source::Source;
mod analysis;
mod build;
mod signals;
mod source;
mod spatial;
#[cfg(test)]
mod tests;
mod tune;

pub(super) const TOOLS: &[(&str, bool, &str, &str)] = &[
    (
        "reference_decompose",
        true,
        "Estimate bursts, warm fire, neutral smoke, ring, branch headings, detached particles, flow and key light with evidence and uncertainty. Read a reference image/sequence, SHP + PAL or a saved reference_profile JSON. features: timing,bounds,colors,shape,motion,material,events. Only selected evidence is used. Estimates, not a physical inverse.",
        "path:s! palette:s sequence:b fps:i black_matte:b matte:xyz threshold:i features:strings",
    ),
    (
        "effect_match",
        false,
        "Build an editable effect from visual estimates, or adapt the current design. mode=generate replaces the whole scene (default for all features or a chosen family). mode=adapt preserves layers (default for restricted features). family=auto, explosion, smoke, wave, energy, splash, underwater or jet. Optional reference_scale in output pixels per source pixel, frames 2..20480, keys 3..64, strength (0..1], fit_iterations 0..3. Each iteration verifies a 128-grid draft on samples. 0 without preview is CPU only. Use dry_run and inspect uncertainty before applying, then optimize_parameters for a gallery.",
        "path:s! palette:s sequence:b fps:i black_matte:b matte:xyz threshold:i features:strings mode:s family:s seed:i frames:i size:size reference_scale:n strength:n keys:i fit_iterations:i width:i samples:i preview:b dry_run:b",
    ),
];

struct Settings {
    generate: bool,
    family: String,
    seed: u32,
    frames: usize,
    fps: u16,
    size: u32,
    scale: f32,
    strength: f32,
    keys: usize,
    iterations: usize,
    samples: usize,
    width: u32,
    preview: bool,
}
impl Settings {
    fn parse(a: &Value, p: &Project, b: &Analysis) -> Res<Self> {
        let src = &b.src;
        let selected = a["family"].as_str().unwrap_or("auto");
        if !matches!(
            selected,
            "auto" | "explosion" | "smoke" | "wave" | "energy" | "splash" | "underwater" | "jet"
        ) {
            return Err(
                "Expected family auto, explosion, smoke, wave, energy, splash, underwater or jet"
                    .into(),
            );
        }
        let generate = match a["mode"].as_str() {
            None => selected != "auto" || src.names.len() == 7,
            Some("generate") => true,
            Some("adapt") => false,
            _ => return Err("mode must be generate or adapt".into()),
        };
        if !generate && selected != "auto" {
            return Err("Choose mode=generate for a new family or omit family to adapt the current project.".into());
        }
        p.stack.unlocked(0)?;
        if generate && p.stack.layers.iter().any(|l| l.strip.locked) {
            return Err("Unlock all layers before replacing this project or use mode=adapt".into());
        }
        let family = if !generate {
            "current"
        } else if selected != "auto" {
            selected
        } else if b.family != "unknown" {
            b.family
        } else {
            "explosion"
        }
        .to_string();
        let seed = field(a, "seed", p.seed)?;
        let timed = src.has.timing && src.len() > 1;
        let frames = field(a, "frames", if timed { src.len() } else { p.frames })?;
        let size = field(a, "size", p.size)?;
        let inferred = if timed {
            (src.len() as f64 * 1000. / src.duration.max(0.001))
                .round()
                .clamp(1., 300.) as u16
        } else {
            p.fps
        };
        let fps = field(a, "fps", inferred)?;
        let scale = field(a, "reference_scale", size as f32 / src.side())?;
        let strength = field(a, "strength", 1f32)?;
        let keys = field(a, "keys", 14usize)?;
        let width = field(a, "width", 160u32)?;
        let samples = field(a, "samples", 8usize)?;
        let preview = field(a, "preview", false)?;
        let iterations = field(
            a,
            "fit_iterations",
            usize::from(src.has.bounds && frames <= 192),
        )?;
        if !(2..=project::MAX_FRAMES).contains(&frames)
            || !project::SIZES.contains(&size)
            || !(1..=300).contains(&fps)
            || seed > 999999
        {
            return Err("Use 2..20480 output frames, a supported project size, fps 1..300 and seed 0..999999".into());
        }
        if !(0.001..=1024.).contains(&scale)
            || !(0.0..=1.).contains(&strength)
            || strength <= 0.
            || !(3..=64).contains(&keys)
        {
            return Err(
                "Use 0.001..1024 reference_scale, strength above 0 through 1, and 3..64 keys"
                    .into(),
            );
        }
        if a.get("reference_scale").is_some() && !src.has.bounds {
            return Err("reference_scale requires bounds".into());
        }
        if iterations > 3
            || !(4..=24).contains(&samples)
            || !(64..=320).contains(&width)
            || width % 8 != 0
        {
            return Err(
                "Use fit_iterations 0..3, samples 4..24, width 64..320 divisible by 8".into(),
            );
        }
        if (iterations > 0 || preview) && frames > 512 {
            return Err("For clips over 512 frames use fit_iterations=0 without preview, then optimize_parameters or preview_animation.".into());
        }
        Ok(Self {
            generate,
            family,
            seed,
            frames,
            fps,
            size,
            scale,
            strength,
            keys,
            iterations,
            samples,
            width,
            preview,
        })
    }
    fn liquid(&self) -> bool {
        matches!(self.family.as_str(), "splash" | "underwater" | "jet")
    }
}

pub(super) fn dispatch(h: &Host, n: &str, a: &Value, p: &mut Project, _f: usize) -> Res<Response> {
    let b = Analysis::scan(Source::load(h, a, p)?);
    if n == "reference_decompose" {
        return reply(b.report(p.elevation));
    }
    if n != "effect_match" {
        return Err("Unknown reference fitting operation".into());
    }
    let cfg = Settings::parse(a, p, &b)?;
    let mut edited = build::make(p, &b, &cfg)?;
    let (fit, png) = if cfg.iterations > 0 || cfg.preview {
        match tune::refine(h, &mut edited, p, &b, &cfg) {
            Ok(result) => result,
            Err(reason)
                if a.get("fit_iterations").is_none()
                    && !cfg.preview
                    && !h.0.closed.load(Relaxed) =>
            {
                (
                    json!({"status":"draft_unavailable","reason":reason,"verified":false}),
                    None,
                )
            }
            Err(reason) => return Err(reason),
        }
    } else {
        (json!({"status":"not_rendered","verified":false}), None)
    };
    if !edited.valid() || !edited.visible() {
        return Err(
            "Fit would create an invalid or invisible project. Try an explicit family.".into(),
        );
    }
    let focus = build::focus(&edited, &b);
    let mut notes = vec![];
    if cfg.frames < 8 {
        notes.push("Short clip. The export interval is shorter than the studio's eight-frame minimum timeline.");
    }
    if b.src.has.timing && b.src.len() > cfg.frames {
        notes.push(
            "Downsampling can merge brief bursts. Inspect the fitted keys at the new frame rate.",
        );
    }
    if !edited.stack.base_active() && !build::solo_liquid(&edited) {
        notes.push("No active main effect or single liquid layer. Adaptation is limited to scene timing, framing and explicit output settings.");
    }
    if b.src.threshold != 4 {
        notes.push("The draft uses the reference alpha threshold. Optional gallery search uses its standard alpha threshold of 4.");
    }
    if b.src.has.bounds && b.bounds[0].max(b.bounds[1]) * cfg.scale > cfg.size as f32 {
        notes.push("The scaled reference exceeds the output canvas. Reduce reference_scale to prevent cropping.");
    }
    let mut result = json!({"ok":true,"mode":if cfg.generate{"generate"}else{"adapt"},"family":cfg.family,
        "dry_run":a["dry_run"]==true,"analysis":b.report(edited.elevation),"focus_frame":focus,
        "notes":notes,"output_frames":edited.last+1-edited.first,"reference_scale":b.src.has.bounds.then_some(cfg.scale),
        "project":build::summary(&edited),"fit":fit,"next":tune::proposal(&edited,&b,&cfg)?});
    if a["dry_run"] == true {
        result["diff"] = history::difference(p, &edited, 0, 24)?;
    }
    *p = edited;
    Ok((result, png))
}
