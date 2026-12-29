// SPDX-License-Identifier: GPL-3.0-only
//! Optimize in displayed pixels, not in supersampled render pixels.
//! The optional audit runs the native compositor, PAL and transparency paths.
//! No intermediate files, interpolation of hidden RGB, or project retiming.

use super::*;
use crate::{control::shp, fx_render::Kind, layers::Content};
use image::{Rgba, RgbaImage};
use std::collections::{BTreeSet, HashMap};

type Color = [u8; 4];
type Palette = [[u8; 3]; 256];
const MAX_SAMPLES: usize = 12;
const PIXEL_LIMIT: usize = 16 * 1024 * 1024;

struct Options {
    side: usize,
    indexed: bool,
    diffusion: u8,
    strength: f32,
    preview: bool,
    frames: Vec<usize>,
}

fn review_frames(p: &Project) -> Vec<usize> {
    let (a, b) = (p.first, p.last);
    if b - a < MAX_SAMPLES {
        return (a..=b).collect();
    }
    // Isolated frames cannot distinguish a moving edge from a dither toggle.
    // Include short windows around the first burst, body and dissipation.
    let onset = p
        .simulation
        .as_ref()
        .and_then(|s| {
            s.emitters
                .iter()
                .filter(|e| e.enabled && e.visible && e.on.is_empty() && e.start <= b)
                .map(|e| e.start)
                .min()
        })
        .unwrap_or(a);
    let burst = if p.stack.backwards {
        p.frames.saturating_sub(onset + 3)
    } else {
        onset + 2
    };
    let mut frames = BTreeSet::from([a, b]);
    for mid in [
        burst.clamp(a + 1, b - 1),
        a + (b - a) / 2,
        a + (b - a) * 4 / 5,
    ] {
        frames.extend(mid - 1..=mid + 1);
    }
    frames.into_iter().collect()
}

impl Options {
    fn read(p: &Project, a: &Value) -> Res<Self> {
        let side = field(a, "pixels", 0usize)?;
        let strength = field(a, "strength", 1f32)?;
        if !(24..=2048).contains(&side) || !(0.0..=1.).contains(&strength) {
            return Err("Expected pixels 24..2048 and strength 0..1".into());
        }
        let indexed = field(a, "indexed", false)?;
        let preview = field(a, "preview", false)?;
        let supplied = |k: &str| a.get(k).is_some();
        let audit = field(
            a,
            "audit",
            preview || supplied("frames") || supplied("palette"),
        )?;
        if !audit && (preview || supplied("frames") || supplied("palette")) {
            return Err("preview, frames and palette require an audit".into());
        }
        if !indexed && (supplied("palette") || supplied("diffusion")) {
            return Err("palette and diffusion require indexed=true".into());
        }
        let diffusion = field(a, "diffusion", 30u8)?;
        if diffusion > 100 {
            return Err("Expected diffusion 0..100".into());
        }
        let frames = if audit {
            let mut f = field(a, "frames", review_frames(p))?;
            f.sort_unstable();
            if f.is_empty()
                || f.len() > MAX_SAMPLES
                || f.windows(2).any(|pair| pair[0] == pair[1])
                || f[0] < p.first
                || f[f.len() - 1] > p.last
            {
                return Err(format!(
                    "Select 1..{MAX_SAMPLES} distinct frames in the export interval {}..{}",
                    p.first, p.last
                ));
            }
            if side * side * f.len() > PIXEL_LIMIT {
                return Err(format!(
                    "Choose at most {} audit frames at {side} px",
                    PIXEL_LIMIT / (side * side)
                ));
            }
            f
        } else {
            vec![]
        };
        Ok(Self {
            side,
            indexed,
            diffusion,
            strength,
            preview,
            frames,
        })
    }

    fn need(&self) -> f32 {
        (1. - self.side as f32 / 420.).clamp(0., 1.) * self.strength
    }

    fn tune(&self, p: &mut Project) -> Res<Value> {
        let small = self.need();
        let strength = self.strength;
        let mut tuned = 0;
        let mut volumes = 0;
        let mut bright_sprites = 0;
        let radius = (if self.indexed { 0.52 } else { 0.37 }) * strength + 0.48 * small;
        let pulse = p.electric.enabled
            || p.simulation.as_ref().is_some_and(|s| {
                s.emitters.iter().any(|e| {
                    e.enabled
                        && e.visible
                        && (e.life <= 2. || e.renderers.iter().any(|r| r.enabled && r.negative))
                })
            });
        if strength > 0. {
            let q = &mut p.finish;
            if small > 0. {
                q.supersample = q.supersample.max((1024 / p.size).min(3));
            }
            q.detail = q.detail.max(small * 0.76);
            if !pulse {
                q.temporal = q.temporal.max(small * 0.15);
            }
            let floor = if self.indexed {
                0.16 - 0.08 * (self.diffusion as f32 / 100.)
            } else {
                0.073
            };
            if q.toe >= 0. {
                q.toe = q.toe.max(small * floor);
            }
            if q.contrast >= 1. {
                q.contrast = q.contrast.max(1. + 0.09 * small);
            }
            let scale = q.supersample.min(1024 / p.size).max(1);
            let side = self.side as f32;
            let high = (p.size * scale) as f32 / side;
            // min_pixels is a radius on the *pre-resolve* raster. Multiplying
            // by only the project width would shrink sparks whenever we add AA.
            if let Some(system) = &mut p.simulation {
                for e in &mut Arc::make_mut(system).emitters {
                    if !e.enabled || !e.visible {
                        continue;
                    }
                    if e.renderers.is_empty() {
                        e.renderers.push(Renderer::default())
                    }
                    let fixed_size = e.size > 0.
                        && e.sizes.is_empty()
                        && e.spawn
                            .iter()
                            .chain(&e.update)
                            .chain(&e.event)
                            .chain(&e.collision)
                            .chain(&e.after)
                            .all(|op| {
                                op.target != "size"
                                    && op.target != "particle.size"
                                    && op.op != "call"
                            });
                    for r in e.renderers.iter_mut().filter(|r| r.enabled && r.scale > 0.) {
                        match r.kind {
                            Kind::Sprite | Kind::Ribbon | Kind::Beam => {
                                r.min_pixels = r.min_pixels.max((radius * high).min(16.));
                                // The sprite renderer conserves energy when expanding a tiny
                                // footprint. At 30% diffusion, alpha below 58 never survives.
                                // Give small, bright, bare sprites a render-only size floor
                                // as well. Bound it with projected population and absolute
                                // scale so a dense emitter cannot become one white disk.
                                let m = &r.material;
                                if self.indexed
                                    && fixed_size
                                    && r.kind == Kind::Sprite
                                    && r.scale >= 0.5
                                    && m.emission > 0.
                                    && m.texture.is_none()
                                    && m.mask.is_none()
                                    && m.radius_attr.is_empty()
                                    && e.color[3] * m.tint[3] >= 0.48
                                    && matches!(
                                        m.blend,
                                        fx_render::Blend::Add
                                            | fx_render::Blend::Over
                                            | fx_render::Blend::Screen
                                    )
                                {
                                    let aim = (radius * (1.05 - 0.001 * self.diffusion as f32))
                                        .min(side * 0.14 / (e.count.max(1) as f32).sqrt());
                                    let scale = (aim / (e.size * p.zoom * side * 0.5)).min(6.);
                                    if r.scale < scale {
                                        r.scale = scale;
                                        bright_sprites += 1;
                                    }
                                }
                                tuned += 1;
                            }
                            Kind::Volume if small > 0. && r.material.turbulence > 0. => {
                                // Keep large rolls. Octaves too narrow for the displayed
                                // diameter cause isolated dots at the edge of local smoke.
                                let diameter =
                                    e.size * r.scale * p.zoom * side * r.aspect[0].min(r.aspect[1]);
                                let ceiling =
                                    (diameter * 0.26).clamp(1.35, 12.) + (1. - small) * 4.;
                                let m = &mut r.material;
                                m.frequency = m.frequency.min(ceiling);
                                let readable = (diameter / (2. * m.frequency)).max(1.).log2();
                                m.octaves = m
                                    .octaves
                                    .min((1. + readable + (1. - small) * 3.).ceil() as usize);
                                volumes += 1;
                            }
                            _ => {}
                        }
                    }
                }
            }
            // Only appearance parameters. Never change a jet, gas step, field,
            // particle trajectory, locked strip, brightness curve, camera or sun.
            let solo = p.stack.solo();
            if p.stack.base_active() && !p.stack.base.locked {
                tune_cloud(p, small);
            }
            for l in &mut p.stack.layers {
                if !l.strip.enabled || l.strip.locked || (solo && !l.strip.solo) {
                    continue;
                }
                match &mut l.content {
                    Content::Particles(e) => {
                        let magnification = (p.zoom * l.strip.pose.scale).max(0.01);
                        e.size = e.size.max(radius * 512. / side / magnification).min(256.);
                        tuned += 1;
                    }
                    Content::Effect(inner) => tune_cloud(inner, small),
                    _ => {}
                }
            }
        }
        if !p.valid() {
            return Err("Optimization exceeds project limits".into());
        }
        let q = &p.finish;
        Ok(json!({
            "pixels":self.side, "indexed":self.indexed, "min_radius":radius,
            "tuned_renderers":tuned, "volume_renderers":volumes, "bright_sprite_scales_raised":bright_sprites,
            "flash_guard":pulse, "retimed":false,
            "finish":{"supersample":q.supersample,"detail":q.detail,"temporal":q.temporal,"toe":q.toe,"contrast":q.contrast},
            "suggested_diffusion":self.indexed.then_some(self.diffusion)
        }))
    }
}
fn tune_cloud(p: &mut Project, need: f32) {
    if need <= 0. || p.stack.base.locked {
        return;
    }
    let headroom = (1. - need).powi(3);
    let sh = &mut p.shading;
    if sh.show_fire {
        sh.breakup = sh.breakup.min(0.9 + 9.1 * headroom);
    }
    if sh.show_smoke {
        sh.billows = sh.billows.min(1.27 + 8.73 * headroom);
        sh.shadow = sh.shadow.max(need * 0.35);
    }
    if sh.show_smoke || sh.show_fire {
        p.detail = p.detail.min(0.88 + 8.12 * headroom);
    }
}

#[derive(Default)]
struct Motion {
    previous: HashMap<u32, glam::Vec2>,
    displacements: Vec<f32>,
    blended: bool,
}
impl Motion {
    fn measure(
        &mut self,
        h: &Host,
        p: &Project,
        side: usize,
        frame: usize,
        adjacent: bool,
    ) -> Res<()> {
        let Some(s) = &p.simulation else {
            return Ok(());
        };
        if !adjacent {
            self.previous.clear();
        }
        // One representative exposure for a stable ID when shutter/loop mixing
        // combines several simulation instants. This is a trajectory diagnostic,
        // not an estimate of the visibility of occluded fragments.
        let times = Gpu::exposures(p, frame);
        self.blended |= times.len() > 1;
        let (&t, _) = times
            .iter()
            .max_by(|(_, a), (_, b)| a.total_cmp(b))
            .ok_or("No exposure")?;
        let state = simulation::snapshot_active(p, t, &mut || h.inspecting())?;
        let q = p.evaluated(t);
        let (right, up, _) = q.basis();
        let half = side as f32 * 0.5;
        let center = (glam::Vec2::new(q.pan, q.offset) + 1.) * half;
        let mut current = HashMap::new();
        for particle in &state.particles {
            let e = &s.emitters[particle.emitter];
            if !e.enabled
                || !e.visible
                || particle.color.w <= 0.
                || (!e.renderers.is_empty()
                    && !e.renderers.iter().any(|r| {
                        r.enabled
                            && r.scale > 0.
                            && !matches!(r.kind, Kind::Light | Kind::Distortion)
                    }))
            {
                continue;
            }
            let point =
                glam::Vec2::new(right.dot(particle.pos), -up.dot(particle.pos)) * q.zoom * half
                    + center;
            if point.min_element() < 0. || point.max_element() >= side as f32 {
                continue;
            }
            if let Some(previous) = self.previous.get(&particle.id) {
                self.displacements.push(previous.distance(point));
            }
            current.insert(particle.id, point);
        }
        self.previous = current;
        Ok(())
    }
    fn report(mut self, p: &Project, o: &Options) -> Value {
        let n = self.displacements.len();
        let p95 = if n == 0 {
            None
        } else {
            let (_, v, _) = self
                .displacements
                .select_nth_unstable_by((n * 95).div_ceil(100) - 1, f32::total_cmp);
            Some(*v)
        };
        let threshold = (o.side as f32 * 0.023).max(2.);
        let subsamples = p95.map(|v| ((v / threshold).ceil() as usize).clamp(1, 4));
        let fps = subsamples.map(|k| k * p.fps as usize);
        let count = subsamples.map(|k| k * (p.last - p.first + 1));
        json!({
            "stable_id_pairs":n,"particle_step_p95_px":p95,"particle_step_limit_px":threshold,
            "representative_exposure":self.blended, "project_fps":p.fps,
            "suggested_samples_per_frame":subsamples,
            "same_duration_frames":count,"same_duration_fps":fps,
            "retime_within_limits":fps.zip(count).map(|(fps,n)|fps<=300&&n<=project::MAX_FRAMES),
            "basis":"Projected centers on adjacent frames, before occlusion. Re-simulate at the corresponding time scale if increasing fps. No timeline or velocity edits."
        })
    }
}

fn reduced(raw: Vec<u8>, width: u32, o: &Options) -> Res<Vec<Color>> {
    if width as usize == o.side || (o.indexed && width as usize == 2 * o.side) {
        return Ok(shp::sample(&raw, width as usize, width as usize != o.side));
    }
    let rgba = RgbaImage::from_raw(width, width, raw).ok_or("Invalid RGBA audit frame")?;
    let image = crate::reference::resize(rgba, o.side as u32);
    Ok(bytemuck::cast_slice(image.as_raw()).to_vec())
}

fn palette(frames: &[Vec<Color>]) -> Palette {
    // Same alpha-weighted six-bit histogram as render_shp.
    let mut histogram = vec![0u64; 1 << 18];
    for &[r, g, b, a] in frames.iter().flatten() {
        if a != 0 {
            histogram[((r as usize >> 2) << 12) | ((g as usize >> 2) << 6) | (b as usize >> 2)] +=
                a as u64;
        }
    }
    shp::palette(&histogram)
}

#[derive(Default)]
struct Totals {
    alpha: u64,
    resolved: u64,
    tile_error: u64,
    edge_alpha: u64,
    edge_resolved: u64,
    thin: u64,
    thin_kept: u64,
    rgb_error: u64,
    retained: u64,
    static_edge: u64,
    toggles: u64,
    overlap: u64,
    union: u64,
    pairs: usize,
    used: BTreeSet<u8>,
    clipped: Vec<usize>,
    dropped: Vec<usize>,
    frames: Vec<Value>,
}

fn ratio(n: u64, d: u64) -> Option<f64> {
    (d > 0).then_some(n as f64 / d as f64)
}

impl Totals {
    fn frame(&mut self, frame: usize, w: usize, src: &[Color], dst: &[Color], indices: &[u8]) {
        let mut alpha = 0;
        let mut resolved = 0;
        let mut clipped = false;
        let tiles = w.div_ceil(4);
        let mut errors = vec![0i32; tiles * tiles];
        for (i, (&a, &b)) in src.iter().zip(dst).enumerate() {
            if a[3] == 0 && b[3] == 0 {
                continue;
            }
            let x = i % w;
            let y = i / w;
            let old = a[3] as u64;
            let new = b[3] as u64;
            alpha += old;
            resolved += new;
            errors[y / 4 * tiles + x / 4] += new as i32 - old as i32;
            if new > 3 && (x == 0 || y == 0 || x + 1 == w || y + 1 == w) {
                clipped = true
            }
            if (8..=247).contains(&old) {
                self.edge_alpha += old;
                self.edge_resolved += new;
            }
            if new > 0 {
                if !indices.is_empty() {
                    self.used.insert(indices[i]);
                }
                self.retained += 1;
                for j in 0..3 {
                    self.rgb_error += a[j].abs_diff(b[j]) as u64;
                }
            }
            // Thin, luminous details. Count pixels, not particles: these may
            // be line ends, isolated sparks, glints or bright silhouette tips.
            let peak = a[0].max(a[1]).max(a[2]);
            if peak >= 160 && old * peak as u64 >= 24 * 255 {
                let mut neighbors = 0;
                for row in y.saturating_sub(1)..=(y + 1).min(w - 1) {
                    for col in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                        if (row != y || col != x) && src[row * w + col][3] >= 32 {
                            neighbors += 1
                        }
                    }
                }
                if neighbors <= 3 {
                    self.thin += 1;
                    self.thin_kept += u64::from(new > 0);
                }
            }
        }
        if clipped {
            self.clipped.push(frame)
        }
        if alpha > 0 && resolved == 0 {
            self.dropped.push(frame)
        }
        self.alpha += alpha;
        self.resolved += resolved;
        self.tile_error += errors
            .into_iter()
            .map(|v| v.unsigned_abs() as u64)
            .sum::<u64>();
        self.frames.push(json!({"frame":frame,"rgba_alpha_px":alpha as f64/255.,"output_alpha_px":resolved as f64/255.}));
    }
    fn adjacent(&mut self, a: &[Color], b: &[Color], out_a: &[Color], out_b: &[Color]) {
        self.pairs += 1;
        for ((p, q), (x, y)) in a.iter().zip(b).zip(out_a.iter().zip(out_b)) {
            self.overlap += p[3].min(q[3]) as u64;
            self.union += p[3].max(q[3]) as u64;
            if (8..=247).contains(&p[3]) && (8..=247).contains(&q[3]) && p[3].abs_diff(q[3]) <= 8 {
                self.static_edge += 1;
                self.toggles += u64::from(x[3].abs_diff(y[3]) >= 128);
            }
        }
    }
    fn report(&self, indexed: bool) -> Value {
        json!({
            "rgba_alpha_px":self.alpha as f64/255., "output_alpha_px":self.resolved as f64/255.,
            "coverage_ratio":ratio(self.resolved,self.alpha),
            "edge_coverage_ratio":ratio(self.edge_resolved,self.edge_alpha),
            "block4_relative_error":ratio(self.tile_error,self.alpha),
            "fine_bright_pixels":self.thin,"fine_bright_survival":ratio(self.thin_kept,self.thin),
            "used_palette_entries":if indexed{Some(self.used.len())}else{None},
            "palette_mae_8bit":if indexed{ratio(self.rgb_error,self.retained*3)}else{None},
            "adjacent_pairs":self.pairs,"rgba_temporal_iou":ratio(self.overlap,self.union),
            "steady_edge_pixels":self.static_edge, "dither_toggles":if indexed{Some(self.toggles)}else{None},
            "dither_flicker_rate":if indexed{ratio(self.toggles,self.static_edge)}else{None},
            "clipped_frames":self.clipped,"lost_frames":self.dropped,"frames":self.frames,
        })
    }
}

struct Sheet {
    image: RgbaImage,
    side: u32,
    columns: Vec<&'static str>,
}
impl Sheet {
    fn new(o: &Options) -> Self {
        let side = (o.side as u32).clamp(56, 192);
        let columns = if o.indexed {
            vec!["IN", "IN PAL", "OUT", "OUT PAL"]
        } else {
            vec!["IN", "OUT"]
        };
        let mut image = RgbaImage::from_pixel(
            54 + (side + 4) * columns.len() as u32,
            21 + (side + 4) * o.frames.len() as u32,
            Rgba([22, 26, 31, 255]),
        );
        for (i, label) in columns.iter().enumerate() {
            let x = 54 + (side + 4) * i as u32 + (side - label.len() as u32 * 8) / 2;
            stamp(
                &mut image,
                x,
                5,
                label,
                if i >= columns.len() / 2 {
                    [126, 216, 197]
                } else {
                    [215, 221, 227]
                },
            );
        }
        for (row, f) in o.frames.iter().enumerate() {
            stamp(
                &mut image,
                4,
                21 + row as u32 * (side + 4) + (side - 10) / 2,
                &format!("F{f:02}"),
                [184, 194, 205],
            );
        }
        Self {
            image,
            side,
            columns,
        }
    }
    fn tile(&mut self, row: usize, col: usize, w: usize, pixels: &[Color]) -> Res<()> {
        let x0 = 54 + (self.side + 4) * col as u32;
        let y0 = 21 + (self.side + 4) * row as u32;
        let image = RgbaImage::from_raw(w as u32, w as u32, bytemuck::cast_slice(pixels).to_vec())
            .ok_or("Malformed preview")?;
        let image = if w as u32 > self.side {
            crate::reference::resize(image, self.side)
        } else {
            image
        };
        let pad = (self.side - image.width()) / 2;
        for (x, y, pixel) in image.enumerate_pixels() {
            let bg = if (x / 8 + y / 8) % 2 == 0 {
                [49u32, 57, 65]
            } else {
                [63, 73, 83]
            };
            let a = pixel[3] as u32;
            let mut out = [255; 4];
            for k in 0..3 {
                out[k] = ((pixel[k] as u32 * a + bg[k] * (255 - a) + 127) / 255) as u8;
            }
            self.image.put_pixel(x0 + pad + x, y0 + pad + y, Rgba(out));
        }
        Ok(())
    }
}

// A small built-in legend keeps the comparison readable in headless clients.
fn stamp(img: &mut RgbaImage, x: u32, y: u32, text: &str, rgb: [u8; 3]) {
    for (i, c) in text.chars().enumerate() {
        let rows = match c {
            '0' | 'O' => [7, 5, 5, 5, 7],
            '1' => [2, 6, 2, 2, 7],
            '2' => [7, 1, 7, 4, 7],
            '3' => [7, 1, 7, 1, 7],
            '4' => [5, 5, 7, 1, 1],
            '5' => [7, 4, 7, 1, 7],
            '6' => [7, 4, 7, 5, 7],
            '7' => [7, 1, 2, 2, 2],
            '8' => [7, 5, 7, 5, 7],
            '9' => [7, 5, 7, 1, 7],
            'F' => [7, 4, 6, 4, 4],
            'P' => [7, 5, 7, 4, 4],
            'A' => [2, 5, 7, 5, 5],
            'L' => [4, 4, 4, 4, 7],
            'I' => [7, 2, 2, 2, 7],
            'N' => [5, 7, 7, 7, 5],
            'U' => [5, 5, 5, 5, 7],
            'T' => [7, 2, 2, 2, 2],
            _ => [0; 5],
        };
        for (j, bits) in rows.into_iter().enumerate() {
            for k in 0..3 {
                if bits & (4 >> k) != 0 {
                    for a in 0..2 {
                        for b in 0..2 {
                            img.put_pixel(
                                x + i as u32 * 8 + k * 2 + a,
                                y + j as u32 * 2 + b,
                                Rgba([rgb[0], rgb[1], rgb[2], 255]),
                            );
                        }
                    }
                }
            }
        }
    }
}

fn audit_variant(
    h: &Host,
    p: &Project,
    o: &Options,
    supplied: Option<&Palette>,
    sheet: &mut Option<Sheet>,
    mut motion: Option<&mut Motion>,
) -> Res<Totals> {
    let mut view = p.clone();
    // Exactly match render_animation / render_shp's current-facing choice.
    view.yaw = (view.yaw + view.scene.angle()).rem_euclid(360.);
    view.scene.faces = 1;
    view.scene.view = 0;
    let mut frames = Vec::with_capacity(o.frames.len());
    let tuned = motion.is_some();
    {
        let mut slot = h.preview_gpu()?;
        let g = graphics::gpu(&h.0.gpu, &mut slot, &view)?;
        g.prepare(&view, view.first);
        for (k, &f) in o.frames.iter().enumerate() {
            let bytes = g.frame_checked(&view, f, view.size, || h.inspecting())?;
            frames.push(reduced(bytes, view.size, o)?);
            if let Some(m) = motion.as_deref_mut() {
                m.measure(h, &view, o.side, f, k > 0 && o.frames[k - 1] + 1 == f)?;
            }
        }
    }
    let auto = if o.indexed && supplied.is_none() {
        Some(palette(&frames))
    } else {
        None
    };
    let palette = supplied.or(auto.as_ref());
    let mut stats = Totals::default();
    let mut previous = Vec::new();
    let tail = if view.shading.mushroom && view.shading.show_smoke {
        view.shading.mist_tail
    } else {
        0
    };
    for (k, (&f, src)) in o.frames.iter().zip(&frames).enumerate() {
        if !h.inspecting() {
            return Err("Audit cancelled".into());
        }
        let mut indices = vec![];
        let out = if let Some(pal) = palette {
            let keep = shp::mist_opacity(view.frames, tail, f);
            indices = shp::index(src, o.side, pal, o.diffusion as f32, keep);
            indices
                .iter()
                .map(|&i| {
                    if i == 0 {
                        [0; 4]
                    } else {
                        let [r, g, b] = pal[i as usize];
                        [4 * r, 4 * g, 4 * b, 255]
                    }
                })
                .collect::<Vec<_>>()
        } else {
            src.clone()
        };
        stats.frame(f, o.side, src, &out, &indices);
        if k > 0 && o.frames[k - 1] + 1 == f {
            stats.adjacent(&frames[k - 1], src, &previous, &out);
        }
        if let Some(sheet) = sheet {
            let base = if tuned { sheet.columns.len() / 2 } else { 0 };
            sheet.tile(k, base, o.side, src)?;
            if o.indexed {
                sheet.tile(k, base + 1, o.side, &out)?
            }
        }
        previous = out;
    }
    Ok(stats)
}

fn audit(h: &Host, p: &Project, q: &Project, a: &Value, o: &Options) -> Res<Response> {
    let supplied = if let Some(path) = a.get("palette") {
        let bytes = shp::read_palette(&h.path(&json!({"path":path}), false, &["pal"])?)?;
        let mut pal = [[0u8; 3]; 256];
        bytemuck::cast_slice_mut(&mut pal).copy_from_slice(&bytes);
        Some(pal)
    } else {
        None
    };
    let mut motion = Motion::default();
    let mut sheet = o.preview.then(|| Sheet::new(o));
    let original = audit_variant(h, p, o, supplied.as_ref(), &mut sheet, None)?;
    let tuned = audit_variant(h, q, o, supplied.as_ref(), &mut sheet, Some(&mut motion))?;
    let motion = motion.report(p, o);
    let full = o.frames.len() == p.last + 1 - p.first;
    let half = o.indexed && p.size as usize == o.side * 2;
    let native = half || p.size as usize == o.side;
    let method = if half {
        "shp_half"
    } else if native {
        "native"
    } else {
        "premultiplied_triangle"
    };
    let scope = if !o.indexed {
        "rgba"
    } else if supplied.is_some() {
        "custom_pal"
    } else if full {
        "all_export_frames"
    } else {
        "sampled_frames_only"
    };
    let mut warnings = vec![];
    if !native {
        warnings.push(if o.indexed {
            "Resampled preview. Use project width or half width for a native SHP comparison."
        } else {
            "Resampled RGBA preview. Verify the final animation at its in-game display size."
        });
    }
    if scope == "sampled_frames_only" {
        warnings
            .push("Auto PAL uses only the sampled frames. Check the exported clip before delivery.")
    }
    if original.alpha == 0 {
        warnings.push("Selected input frames contain no visible pixels. Check the interval, scene output and emitter timing.")
    }
    if tuned.pairs == 0 {
        warnings
            .push("No adjacent frames. Include consecutive frames to measure motion and flicker.")
    }
    if !tuned.clipped.is_empty() {
        warnings.push("Output touches the border. Check active frames and reduce zoom if needed.")
    }
    if !tuned.dropped.is_empty() {
        warnings.push("Some RGBA frames vanished after indexing. Compare higher diffusion or a larger output.")
    }
    if ratio(tuned.resolved, tuned.alpha).is_some_and(|r| r < 0.72 || r > 1.24) {
        warnings.push("Large change in alpha coverage. Review the edge and tail at game scale.");
    }
    if ratio(tuned.rgb_error, tuned.retained * 3).is_some_and(|v| v > 8.) {
        warnings.push("Large RGB quantization error. Try a custom full-sequence palette.");
    }
    if tuned.static_edge >= 32 && tuned.toggles * 12 > tuned.static_edge {
        warnings.push("Frequent binary changes on nearly stationary edges. Compare lower diffusion and inspect the fade.");
    }
    if motion["suggested_samples_per_frame"].as_u64().unwrap_or(1) > 1 {
        warnings.push("Fast projected motion. Compare extra subframe samples or a short shutter. Preserve intentional one-frame flashes.");
    }
    if ratio(tuned.resolved, original.resolved).is_some_and(|r| r < 0.8 || r > 1.3) {
        warnings
            .push("Visible area changed substantially. Compare reduced strength before accepting.");
    }
    let report = json!({
        "frames":o.frames,"full_interval":full,"estimated":!full||!native,"source_width":p.size,
        "sampling":method,"palette_scope":scope,"diffusion":o.indexed.then_some(o.diffusion),
        "native_shp_half":if native && o.indexed{Some(half)}else{None},
        "original":original.report(o.indexed),"optimized":tuned.report(o.indexed),
        "output_area_ratio":ratio(tuned.resolved,original.resolved),
        "motion":motion,"warnings":warnings,
        "preview":sheet.as_ref().map(|s|json!({"columns":s.columns,"frame_rows":o.frames,"tile_pixels":o.side.min(s.side as usize)})),
    });
    Ok((
        report,
        if let Some(s) = sheet {
            graphics::png(s.image)?
        } else {
            None
        },
    ))
}

pub(super) fn adaptive_finish(h: &Host, p: &mut Project, a: &Value) -> Res<Response> {
    let o = Options::read(p, a)?;
    let mut candidate = p.clone();
    let mut report = o.tune(&mut candidate)?;
    report["dry_run"] = json!(a["dry_run"] == true);
    let mut image = None;
    if !o.frames.is_empty() {
        let (stats, png) = audit(h, p, &candidate, a, &o)?;
        report["audit"] = stats;
        image = png;
    }
    if a["dry_run"] != true {
        *p = candidate;
    }
    Ok((report, image))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reference::Temp;

    fn demo() -> Project {
        let mut p = Project::preset(0);
        p.size = 256;
        p.grid = 128;
        p.simulation=Some(Arc::new(serde_json::from_value(json!({"emitters":[
            {"name":"spark","size":0.002,"velocity":[0.07,0.,0.],"life":10,"count":3,"renderers":[{"kind":"sprite"}]},
            {"name":"ember","size":0.025,"renderers":[{"kind":"volume","material":{"frequency":11,"turbulence":1,"octaves":7}}]},
            {"name":"hidden","visible":false}
        ]})).unwrap()));
        assert!(p.valid());
        p
    }

    #[test]
    fn idempotent_at_display_size_preserving_motion_and_exposure() -> Res<()> {
        let mut p = demo();
        p.detail = 8.;
        p.shading.billows = 8.;
        p.shading.breakup = 9.;
        p.finish.exposure = -0.75;
        p.finish.fade_out = 7;
        let before = p.clone();
        let o = Options::read(&p, &json!({"pixels":128,"indexed":true}))?;
        assert!(o.frames.is_empty());
        let report = o.tune(&mut p)?;
        assert_eq!(report["tuned_renderers"], 1);
        assert_eq!(report["volume_renderers"], 1);
        let min = p.simulation.as_ref().unwrap().emitters[0].renderers[0].min_pixels;
        assert!(
            (min / (p.finish.supersample as f32 * 2.)
                - report["min_radius"].as_f64().unwrap() as f32)
                .abs()
                < 1e-5
        );
        assert!(
            p.shading.breakup < before.shading.breakup
                && p.shading.billows < before.shading.billows
                && p.detail < before.detail
        );
        let emitters = &p.simulation.as_ref().unwrap().emitters;
        assert!(emitters[1].renderers[0].material.octaves < 7 && emitters[2].renderers.is_empty());
        assert_eq!(
            emitters[0].velocity,
            before.simulation.as_ref().unwrap().emitters[0].velocity
        );
        assert_eq!(
            (
                p.frames,
                p.fps,
                p.first,
                p.last,
                p.finish.fade_out,
                p.finish.exposure,
                p.shading.sun,
                p.zoom
            ),
            (
                before.frames,
                before.fps,
                before.first,
                before.last,
                before.finish.fade_out,
                before.finish.exposure,
                before.shading.sun,
                before.zoom
            )
        );
        assert!(p.curves == before.curves);
        let once = p.clone();
        o.tune(&mut p)?;
        assert!(p == once);
        let mut fresh = before.clone();
        Options::read(&fresh, &json!({"pixels":64,"indexed":true,"strength":0}))?
            .tune(&mut fresh)?;
        assert!(fresh == before);
        Ok(())
    }
    #[test]
    fn audit_options_and_flash_guard() -> Res<()> {
        let mut p = demo();
        p.first = 9;
        p.last = 31;
        p.stack.backwards = true;
        p.stack.base.locked = true;
        p.detail = 8.;
        Arc::make_mut(p.simulation.as_mut().unwrap()).emitters[0].life = 1.;
        let o = Options::read(&p, &json!({"pixels":96,"preview":true}))?;
        assert!((4..=12).contains(&o.frames.len()));
        assert_eq!(o.frames.first(), Some(&9));
        assert_eq!(o.frames.last(), Some(&31));
        assert!(o.frames.windows(2).any(|x| x[1] == x[0] + 1));
        let initial = p.finish.temporal;
        assert_eq!(o.tune(&mut p)?["flash_guard"], true);
        assert_eq!(p.finish.temporal, initial);
        assert_eq!(p.detail, 8.);
        for mut x in [
            json!({"frames":[10,10]}),
            json!({"frames":[8]}),
            json!({"frames":[32]}),
            json!({"frames":[]}),
            json!({"diffusion":30}),
            json!({"indexed":true,"diffusion":101}),
            json!({"preview":true,"audit":false}),
            json!({"strength":2}),
            json!({"palette":"x.pal"}),
            json!({"frames":[9,10,11,12,13,14,15,16,17,18,19,20,21]}),
            json!({"pixels":2048,"frames":[9,10,11,12,13]}),
        ] {
            if x.get("pixels").is_none() {
                x["pixels"] = json!(96)
            }
            assert!(Options::read(&p, &x).is_err(), "Unexpectedly accepted {x}");
        }
        Ok(())
    }
    #[test]
    #[ignore = "requires a GPU"]
    fn tiny_indexed_sparks_survive_without_retiming() -> Res<()> {
        let root = Temp::new();
        let h = Host::new(&root.0, false, None)?;
        let mut p = demo();
        p.stack.base.enabled = false;
        p.zoom = 1.;
        p.finish = Default::default();
        p.curves.iter_mut().for_each(|v| *v = Default::default());
        p.simulation=Some(Arc::new(serde_json::from_value(json!({
            "backend":"cpu","emitters":[
            {"name":"white","shape":"ring","radius":0.52,"count":32,"size":0.003,"velocity":[0.11,0.01,0],
            "speed":0.002,"life":13,"color":[1,0.83,0.47,0.97],"renderers":[{"kind":"sprite","fade_out":0.05,
            "material":{"emission":0.85,"glow":0.3,"softness":0.66}}]}]
        })).unwrap()));
        let before = p.clone();
        let args = json!({"pixels":128,"indexed":true,"frames":[0,1,2],"diffusion":30});
        let (r, _) = adaptive_finish(&h, &mut p, &args)?;
        assert_eq!(r["bright_sprite_scales_raised"], 1);
        let audit = &r["audit"];
        assert_eq!(audit["original"]["output_alpha_px"], 0.);
        assert!(audit["optimized"]["output_alpha_px"].as_f64().unwrap() > 25.);
        assert_eq!(audit["optimized"]["lost_frames"], json!([]));
        assert!(
            audit["motion"]["suggested_samples_per_frame"]
                .as_u64()
                .unwrap()
                > 1
        );
        for f in 0..3 {
            let a = simulation::snapshot(&before, f)?;
            let b = simulation::snapshot(&p, f)?;
            assert_eq!(a.particles.len(), b.particles.len());
            for (ref_a, ref_b) in a.particles.iter().zip(&b.particles) {
                assert_eq!(
                    (ref_a.pos, ref_a.size, ref_a.id),
                    (ref_b.pos, ref_b.size, ref_b.id)
                );
            }
        }
        let once = p.clone();
        Options::read(&p, &args)?.tune(&mut p)?;
        assert!(p == once);
        Ok(())
    }

    #[test]
    fn coverage_is_spatial_and_toggles_exclude_large_source_changes() {
        let mut sum = Totals::default();
        let a = [
            [255, 128, 0, 128],
            [255, 128, 0, 127],
            [255, 128, 0, 0],
            [255, 128, 0, 255],
        ];
        let b = [
            [255, 128, 0, 125],
            [255, 128, 0, 130],
            [255, 128, 0, 255],
            [255, 128, 0, 0],
        ];
        let aa = [[252, 128, 0, 255], [0; 4], [0; 4], [252, 128, 0, 255]];
        let bb = [[0; 4], [252, 128, 0, 255], [252, 128, 0, 255], [0; 4]];
        sum.frame(2, 2, &a, &aa, &[1, 0, 0, 1]);
        sum.adjacent(&a, &b, &aa, &bb);
        let z = sum.report(true);
        assert_eq!(z["dither_toggles"], 2);
        assert_eq!(z["dither_flicker_rate"], 1.);
        assert_eq!(z["coverage_ratio"], 1.);
        assert_eq!(z["block4_relative_error"], 0.);
        assert_eq!(z["used_palette_entries"], 1);
        assert_eq!(z["palette_mae_8bit"], 1.);
        assert!(Totals::default().report(true)["coverage_ratio"].is_null());
    }

    #[test]
    #[ignore = "requires a GPU"]
    fn mcp_audit_and_native_export_agree() -> Res<()> {
        let root = Temp::new();
        let h = Host::new(&root.0, false, None)?;
        h.call(
            "weapon_create",
            &json!({"family":"twin","size":256,"grid":128}),
        )?;
        h.call("timeline_set", &json!({"first":2,"last":9}))?;
        let inspect = || {
            h.call("project_get", &json!({"compact":true}))
                .map(|d| d.0["revision"].clone())
        };
        let before = inspect()?;
        let mut args = json!({"indexed":true,"pixels":128,"preview":true,"dry_run":true});
        let (report, png) = h.call("sprite_optimize", &args)?;
        assert_eq!(inspect()?, before);
        assert_eq!(report["audit"]["estimated"], false);
        assert_eq!(report["audit"]["palette_scope"], "all_export_frames");
        assert!(
            report["audit"]["motion"]["stable_id_pairs"]
                .as_u64()
                .unwrap()
                > 0
        );
        assert!(image::load_from_memory(&png.unwrap()).unwrap().width() > 512);
        args["dry_run"] = json!(false);
        let (committed, _) = h.call("sprite_optimize", &args)?;
        assert_eq!(
            committed["audit"]["optimized"],
            report["audit"]["optimized"]
        );
        assert_ne!(inspect()?, before);
        let p = h.view()?.p;
        let mut slot = h.preview_gpu()?;
        let g = graphics::gpu(&h.0.gpu, &mut slot, &p)?;
        let dir = root.0.join("native");
        shp::render(g, &p, &dir, None, true, 30., |_, _| true)?;
        drop(slot);
        let buf = fs::read(dir.join("FX.shp")).map_err(err)?;
        // Independently count nonzero indices from each SHP RLE frame.
        let read16 = |i: usize| u16::from_le_bytes([buf[i], buf[i + 1]]) as usize;
        for (i, f) in report["audit"]["optimized"]["frames"]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            let header = 8 + i * 24;
            let mut pos =
                u32::from_le_bytes(buf[header + 20..header + 24].try_into().unwrap()) as usize;
            let mut count = 0;
            for _ in 0..read16(header + 6) {
                let end = pos + read16(pos);
                pos += 2;
                while pos < end {
                    if buf[pos] == 0 {
                        pos += 2;
                    } else {
                        pos += 1;
                        count += 1;
                    }
                }
                assert_eq!(pos, end);
            }
            assert_eq!(f["output_alpha_px"].as_f64(), Some(count as f64));
        }
        let mut custom = json!({"pixels":128,"indexed":true,"frames":[6,7],"palette":"native/FX.pal","strength":0,"dry_run":true});
        let (q, _) = h.call("sprite_optimize", &custom)?;
        assert_eq!(q["audit"]["palette_scope"], "custom_pal");
        assert_eq!(
            q["audit"]["original"]["frames"][0],
            report["audit"]["optimized"]["frames"][4]
        );
        custom["palette"] = json!("../invalid.pal");
        assert!(h.call("sprite_optimize", &custom).is_err());
        Ok(())
    }
}
