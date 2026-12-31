// SPDX-License-Identifier: GPL-3.0-only
//! Optional material.detail pages. Adaptive streaming leaves the authored
//! base intact. Full-frame streaming fixes its stride before layout.
use super::{
    atlas::{Analysis, Layout, Page, tile_for},
    bundle::Tier,
    source::Input,
    *,
};
use image::{GenericImage, RgbaImage};

pub(super) const MAX_PIXELS: u32 = 96 << 20;
const MAX_DETAIL_PAGES: usize = 96;
const MAX_ENCODED: u64 = 120 << 20;
const PAGE_AREA: u32 = 4 << 20;

#[derive(Debug, Deserialize, Serialize, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
enum Mode {
    #[default]
    Adaptive,
    AllFrames,
}

#[derive(Debug, Deserialize, Default)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Options {
    layers: Option<Vec<String>>,
    mode: Mode,
    rate: Option<u32>,
    edge: Option<u32>,
    pixels: Option<u32>,
}
#[derive(Debug, Clone, Deserialize, Serialize)]
pub(super) struct Spec {
    pub layers: Vec<String>,
    #[serde(default)]
    mode: Mode,
    pub rate: u32,
    pub edge: u32,
    pub pixels: u32,
}
impl Spec {
    pub fn all_frames(&self, name: &str) -> bool {
        self.mode == Mode::AllFrames && self.layers.iter().any(|id| id == name)
    }
    pub fn fixed_samples(&self, l: &Input, s: &Analysis, c: &Clock) -> BTreeSet<u32> {
        let first = s.first_visible;
        let last = (s.last_visible + 1).min(l.last());
        let mut ids = (first..=last)
            .step_by(self.rate as usize)
            .collect::<BTreeSet<_>>();
        ids.insert(last);
        if ids.len() == 1 {
            // A one-frame flash at the very end of a longer sequence.
            ids.insert(first.saturating_sub(1).max(l.first));
        }
        // Additional explicit pins may subdivide an interval, never drop
        // original samples or shift their presentation time.
        ids.extend(
            c.keep
                .iter()
                .filter(|&&id| (l.first..=l.last()).contains(&id))
                .copied(),
        );
        if let Some(hit) = c.impact.filter(|id| (first..=last).contains(id)) {
            ids.insert(hit);
        }
        ids
    }
    fn check(&self) -> Res<()> {
        if !(1..=4).contains(&self.rate)
            || !(8..=2048).contains(&self.edge)
            || !(4096..=MAX_PIXELS).contains(&self.pixels)
            || !(1..=8).contains(&self.layers.len())
            || self.layers.iter().collect::<BTreeSet<_>>().len() != self.layers.len()
        {
            return Err(
                "Expected unique detail layers, rate 1..4, edge 8..2048 and pixels 4096..100663296"
                    .into(),
            );
        }
        Ok(())
    }
}
impl Options {
    pub fn resolve(
        self,
        layers: &[Input],
        tiers: &[(String, Budget)],
        warnings: &mut Vec<String>,
    ) -> Res<Spec> {
        let ids = match self.layers {
            Some(ids) => ids,
            None if layers.len() == 1 => vec![layers[0].name.clone()],
            _ => {
                return Err(
                    "Name the layers for high-resolution streaming in detail.layers".into(),
                );
            }
        };
        let spec = Spec {
            layers: ids,
            mode: self.mode,
            rate: self.rate.unwrap_or(2),
            edge: self.edge.unwrap_or(1024),
            pixels: self.pixels.unwrap_or(MAX_PIXELS),
        };
        spec.check()?;
        if !tiers.iter().any(|(tier, _)| tier == "high") {
            return Err("detail requires the high tier".into());
        }
        for name in &spec.layers {
            if !layers.iter().any(|l| l.name == *name && l.len > 1) {
                return Err(format!("Unknown or static detail layer: {name}"));
            }
        }
        if spec.layers.len() > 2 {
            warnings.push("Prefer one or two main detail layers. Simultaneous streams can compete for page residency.".into());
        }
        Ok(spec)
    }
}
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub(super) struct Atlas {
    pub grid: [u32; 2],
    pub tile: [u32; 2],
    pub rate: u32,
    pub textures: Vec<String>,
    pub ids: Vec<u32>, // time samples, excluding repeated seam and tail cells
}
impl Atlas {
    pub fn dimensions(&self) -> [u32; 2] {
        [self.grid[0] * self.tile[0], self.grid[1] * self.tile[1]]
    }
    pub fn slots(&self) -> usize {
        (self.grid[0] * self.grid[1]) as usize
    }
    pub fn pixels(&self) -> u32 {
        let [w, h] = self.dimensions();
        w * h * self.textures.len() as u32
    }
    pub fn id(&self, page: usize, cell: usize) -> u32 {
        self.ids[(page * (self.slots() - 1) + cell).min(self.ids.len() - 1)]
    }
    pub fn material(&self) -> Value {
        json!({"pages":self.textures,"atlas":self.grid,"rate":self.rate})
    }
    /// At the shared boundary either page gives the same exact texel. Pick
    /// the right page so its adjacent sample is also immediately available.
    pub fn locate(&self, position: f64) -> (usize, usize, usize, f64) {
        let x = (position * self.rate as f64).clamp(0., (self.ids.len() - 1) as f64);
        let index = x.floor() as usize;
        let stride = self.slots() - 1;
        let page = (index / stride).min(self.textures.len() - 1);
        let a = index - page * stride;
        let b = if index + 1 == self.ids.len() {
            a
        } else {
            a + 1
        };
        (page, a, b, x.fract())
    }
}
fn source_ids(p: &Page, rate: u32) -> Vec<u32> {
    let mut ids = vec![p.ids[0]];
    for pair in p.ids.windows(2) {
        for sub in 1..=rate {
            // Ties go to the next frame. Whole base frames match exactly.
            ids.push(pair[0] + ((pair[1] - pair[0]) * sub + rate / 2) / rate);
        }
    }
    ids
}
fn name(p: &Page, idx: usize) -> String {
    format!("D_{}_{idx:02}.png", p.material)
}
/// Find the fewest identically sized sheets for a material. For a column
/// count, the tallest legal grid gives the minimum page count. Trim the grid
/// to the smallest height preserving it, including the repeated endpoint.
fn grid(n: u32, [w, h]: [u32; 2], page_area: u32) -> Option<([u32; 2], u32)> {
    let mut best = None;
    for x in 1..=n.min(4096 / w).min(256) {
        let rows = (4096 / h).min(page_area / (x * w * h)).min(256);
        if x * rows < 2 {
            continue;
        }
        let count = (n - 1).div_ceil(x * rows - 1);
        let y = (1 + (n - 1).div_ceil(count)).div_ceil(x);
        let score = (count, x * y, (x * w).abs_diff(y * h), [x, y]);
        if best.is_none_or(|old| score < old) {
            best = Some(score)
        }
    }
    best.map(|(count, _, _, grid)| (grid, count))
}
fn arrange_one(
    l: &Layout,
    spec: &Spec,
    quota: u32,
    pages: usize,
    page_area: u32,
) -> Res<Vec<Atlas>> {
    let area = [l.crop[2], l.crop[3]];
    let end = spec.edge.min(area[0].max(area[1]));
    let sequences: Vec<_> = l.pages.iter().map(|p| source_ids(p, spec.rate)).collect();
    let fits = |edge: u32| {
        let tile = tile_for(area, edge);
        let (mut sum, mut count) = (0u64, 0);
        for seq in &sequences {
            let ([x, y], n) = grid(seq.len() as u32, tile, page_area)?;
            sum += u64::from(x * y * tile[0] * tile[1]) * n as u64;
            count += n as usize;
            if sum > quota as u64 || count > pages {
                return None;
            }
        }
        Some(tile)
    };
    let (mut lo, mut hi) = (0, end + 1);
    while hi > lo + 1 {
        let middle = (lo + hi) / 2;
        if fits(middle).is_some() {
            lo = middle
        } else {
            hi = middle
        }
    }
    if lo < l.tile[0].max(l.tile[1]) {
        return Err(format!(
            "Insufficient detail budget for {}. Raise detail edge/pixels, lower rate or choose fewer detail layers.",
            l.name
        ));
    }
    let tile = fits(lo).ok_or("Detail grid did not converge")?;
    l.pages
        .iter()
        .zip(sequences)
        .map(|(p, ids)| {
            let (grid, count) =
                grid(ids.len() as u32, tile, page_area).ok_or("No valid detail page grid")?;
            Ok(Atlas {
                tile,
                grid,
                rate: spec.rate,
                ids,
                textures: (0..count as usize).map(|i| name(p, i)).collect(),
            })
        })
        .collect()
}
/// Distribute both resource caps. At least one detail sheet per selected
/// material is essential. Return unused quotas from small layers to the pool.
fn arrange(plan: &Plan, t: &mut Tier, spec: &Spec, page_area: u32) -> Res<()> {
    let mut chunks = Vec::new();
    for (i, l) in t.layers.iter().enumerate() {
        if !spec.layers.contains(&l.name) {
            continue;
        }
        let n = l
            .pages
            .iter()
            .map(|p| 1 + (p.ids.len() - 1) * spec.rate as usize)
            .sum::<usize>();
        let size = [l.crop[2], l.crop[3]];
        let [w, h] = tile_for(size, spec.edge.min(size[0].max(size[1])));
        let cost = (w as f64 * h as f64 * n as f64).max(1.);
        let weight = cost.powf(0.74) * plan.layers[i].weight;
        chunks.push((i, weight, cost / weight, l.pages.len()));
    }
    chunks.sort_by(|a, b| a.2.total_cmp(&b.2));
    let mut pixels = spec.pixels;
    let mut pages = MAX_DETAIL_PAGES - chunks.iter().map(|s| s.3).sum::<usize>();
    for (index, &(i, weight, _, base)) in chunks.iter().enumerate() {
        let sum = chunks[index..].iter().map(|s| s.1).sum::<f64>();
        let share = weight / sum;
        let quota = (pixels as f64 * share).floor() as u32;
        let bound = base + (pages as f64 * share).floor() as usize;
        let l = &mut t.layers[i];
        let extra = arrange_one(l, spec, quota, bound, page_area)?;
        pages += base;
        for (p, atlas) in l.pages.iter_mut().zip(extra) {
            pixels -= atlas.pixels();
            pages -= atlas.textures.len();
            p.detail = Some(atlas);
        }
    }
    Ok(())
}

pub(super) fn totals(t: &Tier) -> (usize, u32) {
    t.layers
        .iter()
        .flat_map(|l| &l.pages)
        .filter_map(|p| p.detail.as_ref())
        .fold((0, 0), |(n, px), a| (n + a.textures.len(), px + a.pixels()))
}

pub(super) fn validate(high: bool, t: &Tier, report: &bundle::Report) -> Res<()> {
    let spec = t.detail.as_ref();
    if let Some(s) = spec {
        s.check()?;
        if !high
            || s.layers
                .iter()
                .any(|name| !t.layers.iter().any(|l| *name == l.name))
        {
            return Err("Invalid detail tier or layers".into());
        }
    }
    let mut count = 0;
    let mut pixels = 0u64;
    for l in &t.layers {
        let mut common = None;
        let enabled = spec.is_some_and(|s| s.layers.contains(&l.name));
        for p in &l.pages {
            if enabled != p.detail.is_some() {
                return Err("Unexpected or missing detail".into());
            }
            let Some(d) = &p.detail else { continue };
            let s = spec.ok_or("Missing detail spec")?;
            let [x, y] = d.grid;
            let invalid = || format!("Invalid detail mapping: {}", p.material);
            let edge = d.tile[0].max(d.tile[1]);
            if d.rate != s.rate
                || p.ids.len() < 2
                || d.ids != source_ids(p, d.rate)
                || !(1..=256).contains(&x)
                || !(1..=256).contains(&y)
                || x * y < 2
                || d.textures.len() != (d.ids.len() - 1).div_ceil(d.slots() - 1)
                || edge < l.tile[0].max(l.tile[1])
                || edge > s.edge
                || edge > l.crop[2].max(l.crop[3])
                || d.tile != tile_for([l.crop[2], l.crop[3]], edge)
                || common.is_some_and(|tile| tile != d.tile)
                || d.dimensions().iter().any(|&v| v > 4096)
                || d.dimensions()[0] * d.dimensions()[1] > PAGE_AREA
                || d.textures
                    .iter()
                    .enumerate()
                    .any(|(i, path)| path != &name(p, i))
            {
                return Err(invalid());
            }
            common = Some(d.tile);
            count += d.textures.len();
            if count > MAX_DETAIL_PAGES {
                return Err("Too many detail pages".into());
            }
            pixels += u64::from(d.pixels());
        }
        if spec.is_some_and(|s| s.all_frames(&l.name)) {
            let info = report
                .sources
                .iter()
                .find(|v| v["name"] == l.name)
                .ok_or("Missing source for all_frames")?;
            let id = |v: &Value| {
                v.as_u64()
                    .and_then(|i| u32::try_from(i).ok())
                    .ok_or("Missing source range")
            };
            let first = id(&info["visible_range"][0])?;
            let last = id(&info["visible_range"][1])?;
            let end = id(&info["last"])?;
            if first < report.clock.first || last < first || last > end || end > report.clock.last {
                return Err("Invalid source range".into());
            }
            let ids = l
                .pages
                .iter()
                .filter_map(|p| p.detail.as_ref())
                .flat_map(|a| a.ids.iter().copied())
                .collect::<BTreeSet<_>>();
            if (first..=(last + 1).min(end)).any(|i| !ids.contains(&i)) {
                return Err("Missing source sample in all_frames stream".into());
            }
        }
    }
    if pixels > u64::from(spec.map_or(0, |s| s.pixels)) {
        return Err("Detail pixel budget exceeded".into());
    }
    let mut packed = 0;
    for (name, entry) in &t.files {
        if name.ends_with(".png") {
            if entry.bytes > MAX_PAGE_BYTES as u64 {
                return Err("Oversize page".into());
            }
            packed += entry.bytes;
        }
    }
    if packed > MAX_ENCODED {
        return Err("Encoded PNG budget exceeded".into());
    }
    Ok(())
}

type Pending = Vec<(String, Vec<u8>)>;
/// Hold only the bounded encoded output plus a single decoded sheet. If a
/// very noisy sequence exhausts the encoded cap, reduce the detail budget
/// before creating any detail files. Never rewrite an existing file.
fn encode(
    run: &Run<'_>,
    plan: &Plan,
    scans: &[Analysis],
    t: &Tier,
    mut available: u64,
    progress: &mut impl FnMut(f64) -> Res<()>,
) -> Res<Option<Pending>> {
    let mut files = Vec::new();
    let (pages, _) = totals(t);
    for ((l, input), analysis) in t.layers.iter().zip(&plan.layers).zip(scans) {
        let mut prev: Option<(u32, RgbaImage)> = None;
        for p in &l.pages {
            let Some(a) = &p.detail else { continue };
            let [w, h] = a.dimensions();
            let [tw, th] = a.tile;
            for (i, texture) in a.textures.iter().enumerate() {
                let mut image = RgbaImage::new(w, h);
                for slot in 0..a.slots() {
                    let id = a.id(i, slot);
                    progress((files.len() as f64 + slot as f64 / a.slots() as f64) / pages as f64)?;
                    if !queue::active(run.host) {
                        return Err("Cancelled".into());
                    }
                    if prev.as_ref().is_none_or(|(old, _)| *old != id) {
                        let index = (id - input.first) as usize;
                        let (frame, _) = input.image(index, Some(&analysis.hashes[index]))?;
                        prev = Some((id, pixels::resize(&frame, l.crop, a.tile)));
                    }
                    image
                        .copy_from(
                            &prev.as_ref().unwrap().1,
                            slot as u32 % a.grid[0] * tw,
                            slot as u32 / a.grid[0] * th,
                        )
                        .map_err(err)?;
                }
                let bytes = pixels::encode(&image)?;
                if bytes.len() > MAX_PAGE_BYTES || bytes.len() as u64 > available {
                    return Ok(None);
                }
                available -= bytes.len() as u64;
                files.push((texture.clone(), bytes));
            }
        }
    }
    Ok(Some(files))
}
pub(super) fn append(
    run: &Run<'_>,
    plan: &Plan,
    scans: &[Analysis],
    t: &mut Tier,
    root: &Path,
    warnings: &mut Vec<String>,
    mut progress: impl FnMut(f64) -> Res<()>,
) -> Res<()> {
    let Some(mut spec) = t.detail.clone() else {
        return Ok(());
    };
    let available = MAX_ENCODED
        .checked_sub(t.files.values().map(|f| f.bytes).sum())
        .ok_or("Oversized base PNGs")?;
    arrange(plan, t, &spec, PAGE_AREA)?;
    let mut high_water = 0f64;
    let files = if let Some(data) = encode(run, plan, scans, t, available, &mut |v| {
        high_water = v;
        progress(v)
    })? {
        data
    } else {
        // Leave deflate scanlines and PNG overhead sufficient headroom.
        spec.pixels = spec.pixels.min((available * 100 / 425) as u32);
        spec.check()?;
        arrange(plan, t, &spec, 4_000_000)?;
        t.detail = Some(spec.clone());
        warnings.push("Reduced detail grid to fit encoded PNG byte limit.".into());
        encode(run, plan, scans, t, available, &mut |v| {
            progress(high_water + (1. - high_water) * v)
        })?
        .ok_or("Encoded detail limit exceeded")?
    };
    for (name, bytes) in files {
        progress(1.)?;
        bundle::write(root, &name, &bytes, &mut t.files)?;
    }
    for l in &t.layers {
        if let Some(a) = &l.pages[0].detail
            && a.tile == l.tile
            && l.pages.iter().all(|p| {
                p.detail
                    .as_ref()
                    .is_some_and(|d| d.ids.iter().all(|id| p.ids.binary_search(id).is_ok()))
            })
        {
            warnings.push(format!(
                "{}: detail adds no new resolution or source samples.",
                l.name
            ))
        }
    }
    Ok(())
}
