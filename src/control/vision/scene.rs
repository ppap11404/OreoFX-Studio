// SPDX-License-Identifier: GPL-3.0-only
//! Game-scale inspection of a live project or the pixels of a shipped asset.
//! All overlays, grids and mounting points stay outside the source project.
use super::film::{Cache, Film};
use super::*;
use crate::reference::source_over;
use serde::Deserialize;
use std::collections::BTreeMap;

type Point = [f32; 2];
#[derive(Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Placement {
    offset: Point,
    scale: f32,
    opacity: f32,
    delay: usize,
}
impl Default for Placement {
    fn default() -> Self {
        Self {
            offset: [0.; 2],
            scale: 1.,
            opacity: 1.,
            delay: 0,
        }
    }
}

fn within(p: Point, limit: f32) -> bool {
    p.iter().all(|v| v.is_finite() && v.abs() <= limit)
}
fn pivot(p: Point) -> bool {
    p.iter().all(|v| (0.0..=1.).contains(v))
}
fn add(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}
fn corner(x: Point, pivot: Point, img: &RgbaImage) -> [i32; 2] {
    [
        (x[0] - pivot[0] * img.width() as f32).round() as i32,
        (x[1] - pivot[1] * img.height() as f32).round() as i32,
    ]
}

fn screenshot(h: &Host, a: &Value, w: u32, height: u32) -> Res<RgbaImage> {
    normal(&a["background_path"])?;
    let path = h.path(
        &json!({"path":a["background_path"]}),
        false,
        &["png", "jpg", "jpeg", "webp"],
    )?;
    if fs::metadata(&path).map_err(err)?.len() > 128 << 20 {
        return Err("Background file exceeds 128 MiB".into());
    }
    let mut reader = image::ImageReader::open(path).map_err(err)?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(128 << 20);
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(err)?;
    use image::ImageDecoder;
    let (iw, ih) = decoder.dimensions();
    if iw < w
        || ih < height
        || u64::from(iw) * u64::from(ih) > 16_777_216
        || decoder.total_bytes() > 128 << 20
    {
        return Err("Background must cover one tile at 1:1 and fit in 16 megapixels".into());
    }
    let [x, y] = field(a, "background_origin", [(iw - w) / 2, (ih - height) / 2])?;
    if x > iw - w || y > ih - height {
        return Err("Background crop lies outside the screenshot".into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 << 20);
    decoder.set_limits(limits).map_err(err)?;
    let img = image::DynamicImage::from_decoder(decoder).map_err(err)?;
    Ok(img.crop_imm(x, y, w, height).into_rgba8())
}

struct Registration {
    center: Point,
    unit: String,
    scale: f32,
    frames: Vec<usize>,
    custom: BTreeMap<usize, RgbaImage>,
    unit_pivot: Point,
    mount: String,
    offsets: Vec<Point>,
}
impl Registration {
    fn parse(h: &Host, a: &Value, f: &Film, center: Point) -> Res<Self> {
        let path = a.get("unit_path");
        let unit = field(
            a,
            "unit",
            if path.is_some() { "custom" } else { "none" }.to_owned(),
        )?;
        let scale = field(a, "unit_scale", 1f32)?;
        let unit_pivot = field(a, "unit_pivot", [0.5, 0.5])?;
        if !matches!(unit.as_str(), "tank" | "bunker" | "none" | "custom")
            || !(0.03125..=8.).contains(&scale)
            || !pivot(unit_pivot)
        {
            return Err("unit must be none, tank, bunker or custom. unit_scale is 1/32..8. unit_pivot is normalized".into());
        }
        if path.is_some() != (unit == "custom")
            || path.is_none()
                && ["unit_frame", "unit_frames", "unit_palette", "unit_pivot"]
                    .iter()
                    .any(|k| a.get(*k).is_some())
        {
            return Err("Custom unit options require unit_path".into());
        }
        let mount = field(a, "mount", "center".to_string())?;
        if mount != "center" && (mount != "muzzle" || !matches!(unit.as_str(), "tank" | "bunker")) {
            return Err(
                "Use mount=center or built-in mount=muzzle. Custom units accept mount_offsets"
                    .into(),
            );
        }
        let n = f.views.len();
        let values: Vec<f32> = field(a, "mount_offsets", vec![0.; n * 2])?;
        let offsets: Vec<Point> = values.chunks_exact(2).map(|s| [s[0], s[1]]).collect();
        if values.len() != n * 2 || offsets.iter().any(|&v| !within(v, 4096.)) {
            return Err("mount_offsets requires one dx,dy pixel pair per selected view".into());
        }
        let mut custom = BTreeMap::new();
        let mut frames = Vec::new();
        if let Some(path) = path {
            normal(path)?;
            if a.get("unit_frames").is_some() && a.get("unit_frame").is_some() {
                return Err("Choose unit_frame or unit_frames".into());
            }
            frames = field(a, "unit_frames", vec![int(a, "unit_frame", 0); n])?;
            if frames.len() != n {
                return Err("unit_frames requires one unit frame per selected view".into());
            }
            let mut source = json!({"path":path});
            if let Some(palette) = a.get("unit_palette") {
                normal(palette)?;
                source["palette"] = palette.clone();
            }
            let input = h.reference_input(&source)?;
            let indexed = input.palette.is_some();
            let mut bytes = 0;
            Clip::inspect(
                input,
                LoadOptions {
                    preview: 0,
                    ..Default::default()
                },
                |_, _| !h.0.closed.load(Relaxed),
                |i, _, _, img| {
                    if frames.contains(&i) {
                        let dims = film::dimensions([img.width(), img.height()], scale)?;
                        bytes += u64::from(dims[0]) * u64::from(dims[1]) * 4;
                        if bytes > 64 << 20 {
                            return Err("Unit cache exceeds 64 MiB".into());
                        }
                        custom.insert(i, film::resize(img, dims, indexed));
                    }
                    Ok(())
                },
            )?;
            if frames.iter().any(|i| !custom.contains_key(i)) {
                return Err("Missing unit frame".into());
            }
        }
        Ok(Self {
            center,
            unit,
            scale,
            frames,
            custom,
            unit_pivot,
            mount,
            offsets,
        })
    }
    fn place(&self, img: &mut RgbaImage, view: usize, angle: f32) -> Point {
        let mut at = self.center;
        match self.unit.as_str() {
            "tank" | "bunker" => {
                let muzzle = terrain::unit(img, &self.unit, at, angle, self.scale);
                if self.mount == "muzzle" {
                    at = muzzle;
                }
            }
            "custom" => {
                let sprite = &self.custom[&self.frames[view]];
                let [x, y] = corner(at, self.unit_pivot, sprite);
                image::imageops::overlay(img, sprite, i64::from(x), i64::from(y));
            }
            _ => {}
        }
        add(at, self.offsets[view])
    }
}

struct Layout {
    width: u32,
    height: u32,
    columns: u32,
    sheet: [u32; 2],
    tile_count: usize,
    backgrounds: Vec<String>,
    base: Vec<RgbaImage>,
    mounts: Vec<Point>,
    placements: Vec<Placement>,
    registration: Registration,
    pivot: Point,
    brightness: f32,
    marker: bool,
    grid: bool,
}
impl Layout {
    fn new(h: &Host, a: &Value, f: &Film, save: bool) -> Res<Self> {
        let (w, height) = (field(a, "width", 320u32)?, field(a, "height", 240u32)?);
        if !(64..=1536).contains(&w) || !(64..=1536).contains(&height) {
            return Err("Each scene tile side must be 64..1536 pixels".into());
        }
        let custom = a.get("background_path").is_some();
        let backgrounds: Vec<String> = field(
            a,
            "backgrounds",
            vec![if custom { "custom" } else { "grass" }.into()],
        )?;
        if backgrounds.is_empty()
            || backgrounds.len() > 7
            || backgrounds.iter().any(|b| b == "custom") != custom
            || !custom && a.get("background_origin").is_some()
        {
            return Err("Use 1..7 backgrounds. Include custom with background_path".into());
        }
        let tile_count = backgrounds.len() * f.views.len();
        let tiles = tile_count * if save { 1 } else { f.selected.len() };
        if tile_count > 32 || tiles > 64 || save && f.selected.len() > 4096 {
            return Err("At most 32 scenes per frame, 64 contact sheet tiles, or 4096 animation frames. Choose fewer views or use stride".into());
        }
        let defaults = if tiles == 1 {
            1
        } else if (2..=4).contains(&backgrounds.len()) && tiles <= backgrounds.len() * 4 {
            backgrounds.len()
        } else {
            (tiles as f32 * height as f32 / w as f32).sqrt().ceil() as usize
        };
        let columns = field::<u32>(a, "columns", defaults.clamp(1, tiles) as u32)?;
        if columns == 0 || columns as usize > tiles {
            return Err("columns must fit the number of scene tiles".into());
        }
        let sheet = [columns * w, (tiles as u32).div_ceil(columns) * height];
        let pixels = u64::from(sheet[0]) * u64::from(sheet[1]);
        if sheet.iter().any(|&n| n > 4096)
            || pixels > 8_388_608
            || save && pixels * f.selected.len() as u64 > 536_870_912
        {
            return Err("Montage exceeds 4096 per side, 8 MP per image or 512 MP in total".into());
        }
        let center = field(a, "anchor", [w as f32 * 0.5, height as f32 * 0.5])?;
        let uv = field(a, "pivot", [0.5, 0.5])?;
        let brightness = field(a, "brightness", 1f32)?;
        if !within(center, 4096.) || !pivot(uv) || !(0.0..=3.).contains(&brightness) {
            return Err("Invalid anchor, normalized pivot or background brightness (0..3)".into());
        }
        let placements = field(a, "placements", vec![Placement::default()])?;
        if placements.is_empty() || placements.len() > 16 {
            return Err("Use 1..16 placements".into());
        }
        let mut workload = 0u64;
        for item in &placements {
            if !within(item.offset, 4096.)
                || !(0.0..=1.).contains(&item.opacity)
                || !(0.0625..=8.).contains(&item.scale)
                || item.delay >= f.frame_count
            {
                return Err("Placement offset must fit ±4096, delay within the source, opacity 0..1 and scale 1/16..8".into());
            }
            let [a, b] = film::dimensions(f.scaled, item.scale)?;
            workload += u64::from(a) * u64::from(b);
        }
        if workload * (f.selected.len() * f.views.len()) as u64 > 1_610_612_736 {
            return Err(
                "Too many scaled pixels. Reduce placement count, scale, views or sample count"
                    .into(),
            );
        }
        let registration = Registration::parse(h, a, f, center)?;
        let custom = if custom {
            Some(screenshot(h, a, w, height)?)
        } else {
            None
        };
        let (grid, marker) = (a["grid"] == true, a["marker"] == true);
        let terrain = backgrounds
            .iter()
            .map(|kind| terrain::ground(kind, w, height, center, custom.as_ref(), grid))
            .collect::<Res<Vec<_>>>()?;
        let mut base = Vec::new();
        let mut mounts = vec![[0.; 2]; f.views.len()];
        for (v, &angle) in f.angles.iter().enumerate() {
            for img in &terrain {
                let mut c = img.clone();
                mounts[v] = registration.place(&mut c, v, angle);
                if brightness != 1. {
                    for col in c.pixels_mut() {
                        for k in 0..3 {
                            col[k] = (col[k] as f32 * brightness).round().min(255.) as u8;
                        }
                    }
                }
                base.push(c);
            }
        }
        Ok(Self {
            width: w,
            height,
            columns,
            sheet,
            tile_count,
            backgrounds,
            base,
            mounts,
            placements,
            registration,
            pivot: uv,
            brightness,
            marker,
            grid,
        })
    }
}
struct Composite {
    overlay: RgbaImage,
    lost: u64,
    total: u64,
    clipped: bool,
    stats: Stats,
}
impl Composite {
    fn new(f: &Film, l: &Layout, cache: &Cache, v: usize, index: usize) -> Res<Self> {
        let mut overlay = RgbaImage::new(l.width, l.height);
        let (mut lost, mut total) = (0, 0);
        let mut clipped = false;
        for placement in &l.placements {
            let Some(i) = index.checked_sub(placement.delay) else {
                continue;
            };
            let raw = cache
                .get(&i)
                .and_then(|row| row.get(v))
                .ok_or("Scene source frame unavailable")?;
            let scaled;
            let img = if placement.scale == 1. {
                raw
            } else {
                scaled = film::resize(raw, film::dimensions(f.scaled, placement.scale)?, f.indexed);
                &scaled
            };
            let [x, y] = corner(add(l.mounts[v], placement.offset), l.pivot, img);
            for (u, v, pixel) in img.enumerate_pixels() {
                if pixel[3] == 0 {
                    continue;
                }
                let mut c = pixel.0;
                c[3] = (c[3] as f32 * placement.opacity).round() as u8;
                total += u64::from(c[3]);
                if let Some(back) =
                    overlay.get_pixel_mut_checked((x + u as i32) as u32, (y + v as i32) as u32)
                {
                    back.0 = source_over(back.0, c);
                } else {
                    lost += u64::from(c[3]);
                    clipped |= c[3] >= 4;
                }
            }
        }
        let stats = Stats::rgba(&overlay, 4);
        Ok(Self {
            overlay,
            lost,
            total,
            clipped,
            stats,
        })
    }
    fn draw(&self, base: &RgbaImage) -> (RgbaImage, f64, f64) {
        let mut out = base.clone();
        let (mut luma, mut difference, mut n) = (0u64, 0u64, 0u64);
        let y = |c: [u8; 4]| {
            (54 * u64::from(c[0]) + 183 * u64::from(c[1]) + 19 * u64::from(c[2]) + 128) / 256
        };
        for (target, front) in out.pixels_mut().zip(self.overlay.pixels()) {
            if front[3] == 0 {
                continue;
            }
            let bg = target.0;
            target.0 = source_over(bg, front.0);
            if front[3] >= 4 {
                n += 1;
                luma += y(target.0).abs_diff(y(bg));
                for k in 0..3 {
                    difference += u64::from(target[k].abs_diff(bg[k]));
                }
            }
        }
        (
            out,
            luma as f64 / (255 * n.max(1)) as f64,
            difference as f64 / (765 * n.max(1)) as f64,
        )
    }
}

#[derive(Default, Serialize)]
struct Visibility {
    peak_frame: Option<usize>,
    peak_coverage: f32,
    peak_bounds: Option<[u32; 4]>,
    peak_luma_delta: f64,
    peak_rgb_delta: f64,
    max_width_px: u32,
    ground_width: f32,
    visible_frames: usize,
    clipped_count: usize,
    clipped_frames: Vec<usize>,
    max_lost_alpha: f64,
}
impl Visibility {
    fn record(&mut self, i: usize, c: &Composite, luma: f64, rgb: f64) {
        if let Some([_, _, w, _]) = c.stats.bounds {
            self.visible_frames += 1;
            self.max_width_px = self.max_width_px.max(w);
            self.ground_width = self.max_width_px as f32 / 60.;
        }
        if self.peak_coverage < c.stats.coverage {
            self.peak_coverage = c.stats.coverage;
            self.peak_frame = Some(i);
            self.peak_bounds = c.stats.bounds;
            self.peak_luma_delta = luma;
            self.peak_rgb_delta = rgb;
        }
        self.max_lost_alpha = self
            .max_lost_alpha
            .max(c.lost as f64 / c.total.max(1) as f64);
        if c.clipped {
            self.clipped_count += 1;
            if self.clipped_frames.len() < 32 {
                self.clipped_frames.push(i);
            }
        }
    }
}

struct Montage {
    stats: Vec<Visibility>,
    primary: RgbaImage,
    poster_frame: Option<usize>,
    preferred: Option<usize>,
    previous: Option<RgbaImage>,
    weight: f32,
    frames: usize,
}
impl Montage {
    fn new(l: &Layout) -> Self {
        Self {
            stats: (0..l.tile_count).map(|_| Visibility::default()).collect(),
            primary: RgbaImage::from_pixel(l.sheet[0], l.sheet[1], Rgba([20, 22, 26, 255])),
            poster_frame: None,
            preferred: None,
            previous: None,
            weight: -1.,
            frames: 0,
        }
    }
    fn draw(
        &mut self,
        f: &Film,
        l: &Layout,
        k: usize,
        cache: &Cache,
        writer: Option<&mut png::Writer<&mut BufWriter<fs::File>>>,
    ) -> Res<()> {
        let index = f.selected[k];
        let mut animation;
        let (sheet, start) = if writer.is_some() {
            animation = RgbaImage::from_pixel(l.sheet[0], l.sheet[1], Rgba([20, 22, 26, 255]));
            (&mut animation, 0)
        } else {
            (&mut self.primary, k * l.tile_count)
        };
        let mut energy = 0.;
        for v in 0..f.views.len() {
            let c = Composite::new(f, l, cache, v, index)?;
            energy += c.stats.coverage;
            for b in 0..l.backgrounds.len() {
                let cell = v * l.backgrounds.len() + b;
                let (mut scene, luma, rgb) = c.draw(&l.base[cell]);
                self.stats[cell].record(index, &c, luma, rgb);
                if l.marker {
                    terrain::marker(&mut scene, l.mounts[v]);
                }
                let tile = (start + cell) as u32;
                let (x, y) = ((tile % l.columns) * l.width, (tile / l.columns) * l.height);
                image::imageops::replace(sheet, &scene, i64::from(x), i64::from(y));
            }
        }
        if let Some(w) = writer {
            let sheet = std::mem::take(sheet);
            if f.selected.len() > 1 {
                let (num, den) = delay(f.duration_ms[k]);
                w.set_frame_delay(num, den).map_err(err)?;
            }
            if self
                .preferred
                .map_or(energy > self.weight, |at| at == index)
            {
                self.weight = energy;
                self.poster_frame = Some(index);
                self.primary = sheet.clone();
            }
            // Keep terrain and units out of the subsequent PNG streams. Reuse
            // the old buffer as a delta. This is lossless for opaque scenes.
            // Preserve all RGBA bytes via SOURCE for non-opaque custom images.
            if let Some(mut previous) = self.previous.take() {
                if sheet.pixels().all(|p| p[3] == 255) {
                    for (old, current) in previous.pixels_mut().zip(sheet.pixels()) {
                        *old = if old == current {
                            Rgba([0; 4])
                        } else {
                            *current
                        };
                    }
                    w.set_blend_op(png::BlendOp::Over).map_err(err)?;
                    w.write_image_data(previous.as_raw()).map_err(err)?;
                } else {
                    w.set_blend_op(png::BlendOp::Source).map_err(err)?;
                    w.write_image_data(sheet.as_raw()).map_err(err)?;
                }
            } else {
                w.write_image_data(sheet.as_raw()).map_err(err)?;
            }
            if k + 1 < f.selected.len() {
                self.previous = Some(sheet);
            }
        }
        self.frames += 1;
        Ok(())
    }
    fn response(self, a: &Value, f: &Film, l: &Layout, save: bool) -> Res<Response> {
        if self.frames != f.selected.len() {
            return Err("Incomplete scene preview".into());
        }
        let mut issues = Vec::new();
        let scenes=self.stats.iter().enumerate().map(|(i,s)|{
            let v=i/l.backgrounds.len();
            let mut entry=json!(s);
            entry["background"]=json!(l.backgrounds[i%l.backgrounds.len()]);
            entry["view"]=json!(f.views[v]);
            entry["angle"]=json!(f.angles[v]);
            entry["mount_px"]=json!(l.mounts[v]);
            if s.clipped_count>0{issues.push(json!({"scene":i,"code":"outside_scene","frame":s.clipped_frames[0],"advice":"画面外仍有可见像素。检查挂点，或放大预览窗口。"}));}
            if s.visible_frames==0{issues.push(json!({"scene":i,"code":"invisible","advice":"没有可见效果。检查采样帧、延迟、挂点或透明度。"}));}
            else if s.peak_rgb_delta<0.028{issues.push(json!({"scene":i,"code":"low_visibility","frame":s.peak_frame,"advice":"峰值时与底图的颜色差异较小。检查亮度与透明度。"}));}
            entry
        }).collect::<Vec<_>>();
        let frame_ids = &f.selected[..f.selected.len().min(64)];
        let mut result = json!({
            "source":f.format,"source_size":f.source,"source_frames":f.frame_count,"scale":f.scale,"scaled_size":f.scaled,
            "size":l.sheet,"tile_size":[l.width,l.height],"tile_columns":l.columns,"tile_order":["frame","view","background"],
            "cell_size":[60,30],"grid":l.grid,"marker":l.marker,"brightness":l.brightness,
            "unit":l.registration.unit,"anchor":l.registration.center,"mount":l.registration.mount,"pivot":l.pivot,
        });
        result["scenes"] = Value::Array(scenes);
        result["issues"] = Value::Array(issues);
        result["frame_count"] = json!(self.frames);
        result["frames"] = json!(frame_ids);
        result["frames_truncated"] = json!(frame_ids.len() != f.selected.len());
        result["last_frame"] = json!(f.selected.last());
        result["contact_sheet"] = json!(!save && self.frames > 1);
        result["poster_frame"] = json!(self.poster_frame);
        if save {
            result["saved"] = a["out"].clone();
            result["animated"] = json!(self.frames > 1);
            result["looping"] = json!(f.looping);
            result["duration_ms"] = json!(f.duration_ms.iter().sum::<f64>());
        }
        Ok((result, graphics::png(self.primary)?))
    }
}

// APNG encodes a positive integer rational. Preserve exact frame rates such
// as 1/30 where possible. Use the longest safe denominator for variable timing.
fn delay(ms: f64) -> (u16, u16) {
    let frequency = 1000. / ms;
    if frequency >= 1. && frequency <= 65535. && (frequency - frequency.round()).abs() < 1e-6 {
        return (1, frequency.round() as u16);
    }
    let denominator = (65_535_000. / ms).floor().clamp(1., 65_535.) as u16;
    let numerator = (ms * f64::from(denominator) / 1000.)
        .round()
        .clamp(1., 65535.) as u16;
    (numerator, denominator)
}

pub(super) fn preview(
    h: &Host,
    a: &Value,
    p: &Project,
    frame: usize,
    dest: Option<&Path>,
) -> Res<Response> {
    let save = dest.is_some();
    let f = Film::open(h, a, p, frame, save)?;
    let l = Layout::new(h, a, &f, save)?;
    let mut montage = Montage::new(&l);
    if a.get("poster").is_some() {
        let at = read::<usize>(&a["poster"])?;
        if !save || !f.selected.contains(&at) {
            return Err("poster requires an out path and a frame included in the selection".into());
        }
        montage.preferred = Some(at);
    }
    let delays = l.placements.iter().map(|p| p.delay).collect::<Vec<_>>();
    if let Some(path) = dest {
        write_new(path, |file| {
            let mut encoder = png::Encoder::new(&mut *file, l.sheet[0], l.sheet[1]);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_compression(png::Compression::Fast);
            if f.selected.len() > 1
                || path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("apng"))
            {
                encoder
                    .set_animated(f.selected.len() as u32, u32::from(!f.looping))
                    .map_err(err)?;
                let (num, den) = delay(f.duration_ms[0]);
                encoder.set_frame_delay(num, den).map_err(err)?;
            }
            let mut writer = encoder.write_header().map_err(err)?;
            f.feed(h, &delays, |k, cache| {
                montage.draw(&f, &l, k, cache, Some(&mut writer))
            })?;
            writer.finish().map_err(err)
        })?;
    } else {
        f.feed(h, &delays, |k, cache| montage.draw(&f, &l, k, cache, None))?;
    }
    montage.response(a, &f, &l, save)
}
