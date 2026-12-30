// SPDX-License-Identifier: GPL-3.0-only
//! Read the installed bytes, not the source images. A bounded CPU preview
//! verifies frame selection and registration without executing any shader.
use super::{
    atlas::{Layout, Page},
    bundle::{self, FileInfo, Report, Tier},
    *,
};
use image::{Rgba, RgbaImage};

fn validate_report(r: &Report) -> Res<()> {
    let c = &r.clock;
    if r.schema != SCHEMA
        || r.tiers.is_empty()
        || r.tiers.keys().any(|t| !TIERS.contains(&t.as_str()))
        || c.first > c.last
        || c.last > 16_000_000
        || c.last - c.first >= MAX_INPUT_FRAMES as u32
        || !(1..=54000).contains(&c.duration)
        || !(0.01..=64.).contains(&r.radius)
        || !(0.01..=1000.).contains(&c.fps)
        || !(0.01..=1000.).contains(&c.ticks_per_second)
        || c.duration != ((c.period() * c.ticks_per_second / c.fps).round() as u32).max(1)
        || r.binding["effect"] != r.effect
        || !identifier(&r.effect)
    {
        return Err("Invalid bake report clock, schema, binding or tiers".into());
    }
    let mut bind = r.binding.clone();
    bind.as_object_mut()
        .ok_or("Invalid binding")?
        .remove("effect");
    spec::validate("battlefx_plan", &json!({"binding":bind}), true)?;
    binding_for(&r.effect, Some(bind), true)?;
    Ok(())
}
fn valid_layout(c: &Clock, radius: f64, l: &Layout) -> Res<u32> {
    let invalid = || format!("Invalid atlas mapping for {}", l.name);
    let [x, y, w, h] = l.crop;
    if storage::key(&l.name)?.len() > 32
        || l.canvas.iter().any(|v| !(1..=8192).contains(v))
        || x >= l.canvas[0]
        || y >= l.canvas[1]
        || w == 0
        || h == 0
        || w > l.canvas[0] - x
        || h > l.canvas[1] - y
        || l.pages.is_empty()
        || l.pages.len() > MAX_PAGES
        || l.tile.iter().any(|v| !(1..=1792).contains(v))
        || !(0.0001..=1024.).contains(&l.scale)
        || l.pass > 3
        || !matches!(l.stage.as_str(), "ground" | "body" | "world")
        || !matches!(
            l.sensitivity.as_str(),
            "none" | "shake" | "flash" | "distortion"
        )
        || l.anchor.iter().any(|v| v.abs() > 65536.)
        || l.offset().iter().any(|v| v.abs() > 65536.)
        || l.size(radius).iter().any(|v| !(0.0001..=32.).contains(v))
    {
        return Err(invalid());
    }
    let mut unique = Vec::new();
    let mut px = 0;
    for (i, p) in l.pages.iter().enumerate() {
        let expected = format!("B_{}_{i:02}", l.name);
        if p.ids.is_empty()
            || p.ids.len() > 32
            || p.material != expected
            || p.texture != format!("{expected}.png")
            || p.ids.windows(2).any(|w| w[0] >= w[1])
            || p.ids[0] < c.first
            || *p.ids.last().unwrap() > c.last
            || p.grid.iter().any(|n| !(1..=32).contains(n))
            || p.grid[0] * p.grid[1] < (p.ids.len() as u32)
            || p.dimensions(l.tile).iter().any(|d| *d > 4096)
            || p.end <= p.ids[0]
            || p.end != p.ids.last().unwrap() + u32::from(i + 1 == l.pages.len())
            || (i > 0 && l.pages[i - 1].end != p.ids[0])
        {
            return Err(invalid());
        }
        px += p.pixels(l.tile);
        unique.extend_from_slice(&p.ids[usize::from(i != 0)..]);
    }
    if unique != l.selected || unique.len() > 512 {
        return Err(invalid());
    }
    for id in c.keep.iter().chain(c.impact.iter()) {
        if (unique[0]..=*unique.last().unwrap()).contains(id) && unique.binary_search(id).is_err() {
            return Err("Missing protected frame".into());
        }
    }
    Ok(px)
}
fn validate_tier(r: &Report, name: &str, tier: &Tier) -> Res<()> {
    tier.budget.validate()?;
    if tier.layers.is_empty()
        || tier.layers.len() > 8
        || tier.layers.iter().map(|l| l.pages.len()).sum::<usize>() > MAX_PAGES
    {
        return Err("Too many layers or atlas pages".into());
    }
    let mut seen = BTreeSet::new();
    let mut pixels = 0u64;
    for l in &tier.layers {
        if !seen.insert(l.name.to_ascii_lowercase()) || l.tile.iter().any(|n| *n > tier.budget.edge)
        {
            return Err("Duplicate layer or oversized tile".into());
        }
        pixels += valid_layout(&r.clock, r.radius, l)? as u64;
    }
    if pixels != u64::from(tier.pixels) || tier.pixels > tier.budget.pixels {
        return Err("Atlas pixel budget mismatch".into());
    }
    detail::validate(name == "high", tier, r)
}
fn checked(dir: &Path, name: &str, f: &FileInfo, limit: u64) -> Res<Vec<u8>> {
    let file = storage::child(dir, name)?;
    if f.bytes > limit || file.metadata().map_err(err)?.len() != f.bytes {
        return Err(format!("Size mismatch: {name}"));
    }
    let data = fs::read(file).map_err(err)?;
    if source::hash_bytes(&data) != f.sha256 {
        return Err(format!("SHA-256 mismatch: {name}"));
    }
    Ok(data)
}
fn atlas(dir: &Path, t: &Tier, l: &Layout, p: &Page) -> Res<RgbaImage> {
    load_sheet(dir, t, &p.texture, p.dimensions(l.tile))
}
fn load_sheet(dir: &Path, t: &Tier, texture: &str, dimensions: [u32; 2]) -> Res<RgbaImage> {
    let entry = t.files.get(texture).ok_or("Missing atlas file")?;
    source::decode(
        &checked(dir, texture, entry, MAX_PAGE_BYTES as u64)?,
        dimensions,
    )
}
fn project_dir(dir: &Path, key: &str) -> Res<PathBuf> {
    if !TIERS.contains(&key) {
        return Err("Expected high, medium or low".into());
    }
    let subdir = dir.join(key);
    if !subdir.is_dir() || subdir.canonicalize().map_err(err)? != subdir {
        return Err("Missing or redirected tier folder".into());
    }
    Ok(subdir)
}
fn source_check(h: &Host, dir: &Path, r: &Report) -> Res<usize> {
    #[derive(Deserialize)]
    struct Index {
        directory: String,
        #[serde(default)]
        embedded: bool,
        files: Vec<String>,
        sha256: Vec<String>,
    }
    let rows: Vec<Index> = storage::load(&storage::child(dir, "Sources.json")?, 16 << 20)?;
    if rows.len() != r.sources.len() {
        return Err("Inconsistent source index".into());
    }
    let mut count = 0;
    for row in rows {
        let input = if row.embedded {
            if row.directory != "Frames" || !r.source_files.contains_key("Project.oreofx.json") {
                return Err("Unexpected embedded frames path".into());
            }
            let frames = dir.join("Frames");
            if !frames.is_dir() || frames.canonicalize().map_err(err)? != frames {
                return Err("Missing or redirected frames folder".into());
            }
            frames
        } else {
            storage::directory(h, &row.directory, false)?
        };
        if row.files.len() != row.sha256.len() || row.files.is_empty() {
            return Err("Invalid source list".into());
        }
        for (name, sha) in row.files.iter().zip(row.sha256) {
            count += 1;
            if count > MAX_INPUT_FRAMES || !h.inspecting() {
                return Err("Excessive inputs or cancelled".into());
            }
            let path = storage::child(&input, name)?;
            if !path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("png"))
                || source::hash_bytes(&source::png_bytes(&path)?) != sha
            {
                return Err(format!("Source changed: {name}"));
            }
        }
    }
    Ok(count)
}
// Re-reading decimal values may move the last f64 bit. Only JSON numbers
// use tolerance; the on-disk byte hashes must still match exactly.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            (x.as_f64().unwrap() - y.as_f64().unwrap()).abs() <= 1e-10
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, p)| y.get(k).is_some_and(|q| same(p, q)))
        }
        _ => a == b,
    }
}
pub(super) fn verify(
    dir: &Path,
    r: &Report,
    tier: Option<&str>,
    active: impl Fn() -> bool,
) -> Res<()> {
    validate_report(r)?;
    if tier.is_some_and(|k| !r.tiers.contains_key(k)) {
        return Err("Missing tier".into());
    }
    for name in ["Recipe.json", "Sources.json", "Motion.json"] {
        if !r.source_files.contains_key(name) {
            return Err("Incomplete recipe".into());
        }
    }
    for (name, f) in &r.source_files {
        if !matches!(
            name.as_str(),
            "Recipe.json" | "Sources.json" | "Motion.json" | "Project.oreofx.json"
        ) {
            return Err("Unexpected receipt path".into());
        }
        checked(dir, name, f, storage::MAX_FILE)?;
    }
    for (name, t) in &r.tiers {
        if tier.is_some_and(|wanted| name != wanted) {
            continue;
        }
        let subdir = project_dir(dir, name)?;
        validate_tier(r, name, t)?;
        let expected = bundle::texts(r, t)?;
        if t.files.len()
            != t.layers.iter().map(|l| l.pages.len()).sum::<usize>()
                + expected.len()
                + detail::totals(t).0
        {
            return Err("Unexpected number of files".into());
        }
        for (file, bytes) in expected {
            let entry = t
                .files
                .get(&file)
                .ok_or_else(|| format!("Missing {file}"))?;
            let actual = checked(&subdir, &file, entry, 256 << 10)?;
            if bytes != actual
                && (file != "BattleFX.json"
                    || !same(
                        &serde_json::from_slice(&actual).map_err(err)?,
                        &bundle::spec(r, t),
                    ))
            {
                return Err(format!("Unexpected dependency bytes in {name}/{file}"));
            }
        }
        for l in &t.layers {
            let mut prev: Option<RgbaImage> = None;
            let mut last_hd: Option<(u32, RgbaImage)> = None;
            let mut visible = false;
            for p in &l.pages {
                if !active() {
                    return Err("Cancelled".into());
                }
                let sheet = atlas(&subdir, t, l, p)?;
                visible |= sheet.as_raw().chunks_exact(4).any(|p| p[3] > 0);
                if let Some(image) = prev.take()
                    && tile(&sheet, p, l, 0) != image
                {
                    return Err(format!("Seam between {} atlas pages", l.name));
                }
                prev = Some(tile(&sheet, p, l, p.ids.len() - 1));
                if let Some(d) = &p.detail {
                    for (i, texture) in d.textures.iter().enumerate() {
                        if !active() {
                            return Err("Cancelled".into());
                        }
                        let hd = load_sheet(&subdir, t, texture, d.dimensions())?;
                        for slot in 0..d.slots() {
                            let id = d.id(i, slot);
                            let pixels = cell(&hd, d.grid, d.tile, slot);
                            if let Some((old_id, old)) = last_hd.as_ref() {
                                if (slot == 0 && *old_id != id) || (*old_id == id && *old != pixels)
                                {
                                    return Err(format!(
                                        "Broken detail seam or repeated source at {texture}:{slot}"
                                    ));
                                }
                            }
                            last_hd = Some((id, pixels));
                        }
                    }
                }
            }
            if !visible {
                return Err("Invisible output layer".into());
            }
        }
    }
    Ok(())
}
fn tile(img: &RgbaImage, p: &Page, l: &Layout, idx: usize) -> RgbaImage {
    cell(img, p.grid, l.tile, idx)
}
fn cell(img: &RgbaImage, grid: [u32; 2], [w, h]: [u32; 2], idx: usize) -> RgbaImage {
    image::imageops::crop_imm(
        img,
        idx as u32 % grid[0] * w,
        idx as u32 / grid[0] * h,
        w,
        h,
    )
    .to_image()
}
fn sample(img: &RgbaImage, u: f64, v: f64) -> [f64; 4] {
    let x = (u * img.width() as f64 - 0.5).clamp(0., (img.width() - 1) as f64);
    let y = (v * img.height() as f64 - 0.5).clamp(0., (img.height() - 1) as f64);
    let mut out = [0.; 4];
    for (j, fy) in [(y.floor(), 1. - y.fract()), (y.ceil(), y.fract())] {
        for (i, fx) in [(x.floor(), 1. - x.fract()), (x.ceil(), x.fract())] {
            let c = img.get_pixel(i as u32, j as u32);
            for k in 0..4 {
                out[k] += fx * fy * c[k] as f64 / 255.;
            }
        }
    }
    for i in 0..3 {
        out[i] *= out[3]
    }
    out
}
fn sprite(h: &Host, root: &Path, t: &Tier, frame: f64, edge: u32, detail: bool) -> Res<Response> {
    let mut lo = [0f64; 2];
    let mut hi = [0f64; 2];
    for l in &t.layers {
        for i in 0..2 {
            let a = (l.crop[i] as f64 - l.anchor[i]) * l.scale;
            lo[i] = lo[i].min(a);
            hi[i] = hi[i].max(a + l.crop[i + 2] as f64 * l.scale);
        }
    }
    let z = edge as f64 / (hi[0] - lo[0]).max(hi[1] - lo[1]);
    let w = ((hi[0] - lo[0]) * z).round().max(1.) as u32;
    let height = ((hi[1] - lo[1]) * z).round().max(1.) as u32;
    let mut ordered: Vec<_> = t.layers.iter().collect();
    ordered.sort_by_key(|l| {
        (
            match l.stage.as_str() {
                "ground" => 0,
                "body" => 1,
                _ => 2,
            },
            l.pass,
        )
    });
    let mut out = RgbaImage::new(w, height);
    let mut samples = Vec::new();
    for l in ordered {
        if !h.inspecting() {
            return Err("Cancelled".into());
        }
        let Some(page) = l
            .pages
            .iter()
            .find(|p| p.ids[0] as f64 <= frame && frame < p.end as f64)
        else {
            continue;
        };
        let i = page.ids.partition_point(|&id| id as f64 <= frame) - 1;
        let j = (i + 1).min(page.ids.len() - 1);
        let f = if i == j {
            0.
        } else {
            (frame - page.ids[i] as f64) / (page.ids[j] - page.ids[i]) as f64
        };
        let (a, b, f) = if let Some(d) = page.detail.as_ref().filter(|_| detail) {
            let (index, lo, hi, mix) = d.locate(i as f64 + f);
            let texture = &d.textures[index];
            let sheet = load_sheet(root, t, texture, d.dimensions())?;
            samples.push(json!({"layer":l.name,"source":[d.id(index,lo),d.id(index,hi)],"mix":mix,"texture":texture,"detail":true}));
            (
                cell(&sheet, d.grid, d.tile, lo),
                cell(&sheet, d.grid, d.tile, hi),
                mix,
            )
        } else {
            let sheet = atlas(root, t, l, page)?;
            samples.push(json!({"layer":l.name,"source":[page.ids[i],page.ids[j]],"mix":f,"texture":page.texture}));
            (tile(&sheet, page, l, i), tile(&sheet, page, l, j), f)
        };
        for (x, y, p) in out.enumerate_pixels_mut() {
            let u = (((x as f64 + 0.5) / z + lo[0]) / l.scale + l.anchor[0] - l.crop[0] as f64)
                / l.crop[2] as f64;
            let v = (((y as f64 + 0.5) / z + lo[1]) / l.scale + l.anchor[1] - l.crop[1] as f64)
                / l.crop[3] as f64;
            if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
                continue;
            }
            let q = sample(&a, u, v);
            let r = sample(&b, u, v);
            let src = |k: usize| q[k] * (1. - f) + r[k] * f;
            let left = p[3] as f64 / 255. * (1. - src(3));
            let alpha = src(3) + left;
            if alpha > 0. {
                let c = |k: usize| ((src(k) * 255. + p[k] as f64 * left) / alpha).round() as u8;
                *p = Rgba([c(0), c(1), c(2), (alpha * 255.).round() as u8]);
            }
        }
    }
    let sum = out
        .as_raw()
        .chunks_exact(4)
        .map(|p| p[3] as u64)
        .sum::<u64>();
    Ok((
        json!({"source":"atlas_preview","frame":frame,"samples":samples,"size":[w,height],"visible":sum>0,
        "anchor":[-lo[0]*z,-lo[1]*z],"alpha_sum":sum}),
        graphics::png(out)?,
    ))
}
pub(super) fn inspect(h: &Host, name: &str, a: &Value) -> Res<Response> {
    let dir = storage::directory(h, a["path"].as_str().ok_or("Expected bake path")?, false)?;
    let report: Report = storage::load(&storage::child(&dir, bundle::REPORT)?, 8 << 20)?;
    let pick = a["tier"].as_str();
    if name == "battlefx_frame" {
        validate_report(&report)?;
        let key = pick
            .or_else(|| TIERS.into_iter().find(|t| report.tiers.contains_key(*t)))
            .ok_or("No baked tiers")?;
        let tier = report.tiers.get(key).ok_or("Tier not found")?;
        validate_tier(&report, key, tier)?;
        let c = &report.clock;
        let frame = a["frame"].as_f64().ok_or("Expected source frame")?;
        let width = int(a, "width", 512);
        if !(c.first as f64..(c.last + 1) as f64).contains(&frame) || !(64..=1024).contains(&width)
        {
            return Err("Source frame outside the clip or invalid width".into());
        }
        return sprite(
            h,
            &project_dir(&dir, key)?,
            tier,
            frame,
            width as u32,
            a["detail"] != false,
        );
    }
    verify(&dir, &report, pick, || h.inspecting())?;
    let mut tiers = json!({});
    for (k, t) in &report.tiers {
        if pick.is_none_or(|name| name == k) {
            tiers[k] = t.summary();
        }
    }
    let count = if a["verify_sources"] == true {
        Some(source_check(h, &dir, &report)?)
    } else {
        None
    };
    reply(
        json!({"verified":true,"schema":report.schema,"clock":report.clock,"tiers":tiers,"sources_checked":count,
        "warnings":report.warnings,"render_audit":report.render_audit,"next":"battlefx_frame → Forge fx_validate"}),
    )
}
