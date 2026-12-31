// SPDX-License-Identifier: GPL-3.0-only
//! Retain a small histogram per *pair* of frames while scanning. Unbounded
//! 4K sequences never become a vector of decoded images.
use super::{source::Input, *};
use image::RgbaImage;

const BINS: u32 = 28;
// A raw 4-channel page, including row filters and deflate overhead on an
// incompressible image, must fit under Forge's 16 MiB PNG limit.
const PAGE_PIXELS: u32 = 4_000_000;
#[derive(Clone)]
pub(super) struct Analysis {
    pub crop: [u32; 4],
    pub clipped: usize,
    pub visible: usize,
    pub first_visible: u32,
    pub last_visible: u32,
    pub brightest: u32,
    pub fullest: u32,
    pub hashes: Vec<String>,
    // cumulative change with a nonzero time cost even through still holds
    pub cost: Vec<f64>,
}
fn measure(img: &RgbaImage, bounds: &mut [u32; 4]) -> (Vec<u64>, u64, u64, bool) {
    let w = img.width();
    let h = img.height();
    let mut cells = vec![0; (BINS * BINS * 4) as usize];
    let cols: Vec<_> = (0..w).map(|x| x * BINS / w).collect();
    let mut coverage = 0;
    let mut light = 0;
    let mut clipped = false;
    for (y, row) in img.rows().enumerate() {
        let y = y as u32;
        let at = (y * BINS / h) * BINS;
        for (x, p) in row.enumerate() {
            let a = u64::from(p[3]);
            if a == 0 {
                continue;
            }
            let i = ((at + cols[x]) * 4) as usize;
            let x = x as u32;
            bounds[0] = bounds[0].min(x);
            bounds[1] = bounds[1].min(y);
            bounds[2] = bounds[2].max(x + 1);
            bounds[3] = bounds[3].max(y + 1);
            clipped |= a >= 4 && (x == 0 || y == 0 || x + 1 == w || y + 1 == h);
            coverage += a;
            light += (54 * p[0] as u64 + 183 * p[1] as u64 + 19 * p[2] as u64) * a;
            for c in 0..3 {
                cells[i + c] += u64::from(p[c]) * a;
            }
            cells[i + 3] += a * 255;
        }
    }
    (cells, coverage, light, clipped)
}

pub(super) fn analyze(input: &Input, mut tick: impl FnMut(usize) -> Res<()>) -> Res<Analysis> {
    let [w, h] = input.size;
    let mut bounds = [w, h, 0, 0];
    let mut prev: Vec<u64> = vec![];
    let mut max_area = 0;
    let mut max_light = 0;
    let mut data = Analysis {
        crop: [0; 4],
        clipped: 0,
        visible: 0,
        first_visible: input.last(),
        last_visible: input.first,
        brightest: input.first,
        fullest: input.first,
        hashes: Vec::with_capacity(input.len),
        cost: Vec::with_capacity(input.len),
    };
    for i in 0..input.len {
        tick(i)?;
        let (img, hash) = input.image(i, None)?;
        data.hashes.push(hash);
        let (cells, area, light, clipped) = measure(&img, &mut bounds);
        data.clipped += usize::from(clipped);
        data.visible += usize::from(area > 0);
        if area > 0 {
            let id = input.first + i as u32;
            data.first_visible = data.first_visible.min(id);
            data.last_visible = id;
        }
        if area > max_area {
            max_area = area;
            data.fullest = input.first + i as u32;
        }
        if light > max_light {
            max_light = light;
            data.brightest = input.first + i as u32;
        }
        let change: u64 = prev.iter().zip(&cells).map(|(a, b)| a.abs_diff(*b)).sum();
        data.cost.push((change as f64).sqrt());
        prev = cells;
    }
    if max_area == 0 {
        return Err(format!("Layer {} is transparent throughout", input.name));
    }
    // One crop for the entire layer keeps both the texel lattice and the
    // physical anchor invariant when the playback moves to the next page.
    let [l, t, r, b] = bounds;
    let x = l.saturating_sub(2);
    let y = t.saturating_sub(2);
    data.crop = [x, y, (r + 2).min(w) - x, (b + 2).min(h) - y];
    let mean = (data.cost.iter().sum::<f64>() / input.len as f64).max(1.);
    let mut acc = 0.;
    for v in data.cost.iter_mut().skip(1) {
        acc += 0.28 + (*v / mean).min(12.);
        *v = acc;
    }
    Ok(data)
}

fn mandatory(input: &Input, a: &Analysis, c: &Clock, b: Budget) -> BTreeSet<u32> {
    // A transparent interval must remain dark right up to ignition. Preserve
    // both sides of the outer alpha transitions, not just the clip endpoints.
    let mut keep = BTreeSet::from([
        input.first,
        input.last(),
        a.brightest,
        a.fullest,
        a.first_visible.saturating_sub(1).max(input.first),
        a.first_visible,
        a.last_visible,
        (a.last_visible + 1).min(input.last()),
    ]);
    let active = input.first..=input.last();
    keep.extend(c.keep.iter().copied().filter(|i| active.contains(i)));
    if let Some(at) = c.impact {
        // Even with zero extra impact frames, the actual contact is always
        // represented. Preserve its immediate predecessor for sharp onsets.
        keep.extend(
            at.saturating_sub(1).max(input.first)
                ..=at
                    .saturating_add(b.impact_frames.saturating_sub(1) as u32)
                    .min(input.last()),
        );
    }
    keep
}
/// Weighted interval bisection preserves the busiest transitions and bounds
/// gaps on long, nearly stationary smoke tails.
fn pick(mut chosen: BTreeSet<u32>, cost: &[f64], first: u32, count: usize) -> Vec<u32> {
    let at = |id: u32| cost[(id - first) as usize];
    while chosen.len() < count {
        let Some((&lo, &hi)) = chosen
            .iter()
            .zip(chosen.iter().skip(1))
            .filter(|(x, y)| **y > **x + 1)
            .max_by(|(a, b), (c, d)| (at(**b) - at(**a)).total_cmp(&(at(**d) - at(**c))))
        else {
            break;
        };
        let mid = (at(lo) + at(hi)) / 2.;
        let cut = cost.partition_point(|v| *v < mid) as u32 + first;
        let i = cut.clamp(lo + 1, hi - 1);
        let j = i.saturating_sub(1).max(lo + 1);
        chosen.insert(if (at(i) - mid).abs() < (at(j) - mid).abs() {
            i
        } else {
            j
        });
    }
    chosen.into_iter().collect()
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(super) struct Page {
    pub ids: Vec<u32>,
    pub grid: [u32; 2],
    pub texture: String,
    pub material: String,
    pub end: u32, // exclusive, or the shared boundary sample of the next page
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<detail::Atlas>,
}
impl Page {
    pub fn dimensions(&self, tile: [u32; 2]) -> [u32; 2] {
        [self.grid[0] * tile[0], self.grid[1] * tile[1]]
    }
    pub fn pixels(&self, tile: [u32; 2]) -> u32 {
        let [w, h] = self.dimensions(tile);
        w * h
    }
    pub fn keys(&self) -> Vec<[f64; 2]> {
        self.ids
            .iter()
            .enumerate()
            .map(|(i, &id)| {
                [
                    (id - self.ids[0]) as f64 / (self.end - self.ids[0]) as f64,
                    i as f64 / self.ids.len() as f64,
                ]
            })
            .collect()
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(super) struct Layout {
    pub name: String,
    pub crop: [u32; 4],
    pub canvas: [u32; 2],
    pub scale: f64,
    pub anchor: [f64; 2],
    pub stage: String,
    pub pass: u8,
    pub sensitivity: String,
    pub tile: [u32; 2],
    pub selected: Vec<u32>,
    pub pages: Vec<Page>,
}
impl Layout {
    pub fn pixels(&self) -> u32 {
        self.pages.iter().map(|p| p.pixels(self.tile)).sum()
    }
    pub fn offset(&self) -> [f64; 2] {
        std::array::from_fn(|i| {
            (self.crop[i] as f64 + 0.5 * self.crop[2 + i] as f64 - self.anchor[i]) * self.scale
        })
    }
    pub fn size(&self, radius: f64) -> [f64; 2] {
        std::array::from_fn(|i| self.crop[2 + i] as f64 * self.scale / (60. * radius))
    }
}

pub(super) fn tile_for(area: [u32; 2], edge: u32) -> [u32; 2] {
    let m = area[0].max(area[1]);
    area.map(|x| ((x * edge + m / 2) / m).max(1))
}
fn grid(n: u32, [w, h]: [u32; 2]) -> Option<[u32; 2]> {
    (1..=n)
        .map(|x| [x, n.div_ceil(x)])
        .filter(|[x, y]| x * w <= 4096 && y * h <= 4096 && x * w * y * h <= PAGE_PIXELS)
        .min_by_key(|[x, y]| (x * y, (x * w).abs_diff(y * h)))
}
fn ranges(n: usize, count: usize) -> impl Iterator<Item = (usize, usize)> {
    (0..count).map(move |i| (i * (n - 1) / count, (i + 1) * (n - 1) / count))
}
fn candidate(n: usize, count: usize, tile: [u32; 2], quota: u32) -> Option<u32> {
    let mut total = 0;
    for (l, r) in ranges(n, count) {
        let [x, y] = grid((1 + r - l) as u32, tile)?;
        total += x * y * tile[0] * tile[1];
        if total > quota {
            return None;
        }
    }
    Some(total)
}
fn min_pages(len: usize) -> usize {
    (len - 1).div_ceil(31).max(1)
}
fn layout(
    input: &Input,
    a: &Analysis,
    ids: Vec<u32>,
    max_pages: usize,
    quota: u32,
    b: Budget,
) -> Res<Layout> {
    let n = ids.len();
    let area = [a.crop[2], a.crop[3]];
    let end = b.edge.min(area[0].max(area[1]));
    let mut best = None;
    for count in min_pages(n)..=max_pages.min((n - 1).max(1)) {
        let mut lo = 0;
        let mut hi = end + 1;
        while hi > lo + 1 {
            let mid = (lo + hi) / 2;
            if candidate(n, count, tile_for(area, mid), quota).is_some() {
                lo = mid
            } else {
                hi = mid
            }
        }
        if lo == 0 {
            continue;
        }
        let pixels = candidate(n, count, tile_for(area, lo), quota).unwrap();
        let score = (lo, std::cmp::Reverse(count), std::cmp::Reverse(pixels));
        if best.is_none_or(|v| score > v) {
            best = Some(score)
        }
        if lo == end {
            break;
        }
    }
    let (edge, std::cmp::Reverse(count), _) =
        best.ok_or("Pixel budget too small for these required frames")?;
    let tile = tile_for(area, edge);
    let pages = ranges(n, count)
        .enumerate()
        .map(|(i, (l, r))| {
            let material = format!("B_{}_{i:02}", input.name);
            Page {
                ids: ids[l..=r].to_vec(),
                grid: grid((1 + r - l) as u32, tile).unwrap(),
                texture: format!("{material}.png"),
                material,
                detail: None,
                end: if r + 1 == n { ids[r] + 1 } else { ids[r] },
            }
        })
        .collect();
    Ok(Layout {
        name: input.name.clone(),
        stage: input.stage.clone(),
        pass: input.pass,
        sensitivity: input.sensitivity.clone(),
        crop: a.crop,
        canvas: input.size,
        scale: input.scale,
        anchor: input.anchor,
        tile,
        selected: ids,
        pages,
    })
}
/// Distribute the pixel cap by motion duration and footprint. Once a layer
/// reaches 1:1 source texels the rest of its share returns to the pool.
fn quotas(plan: &Plan, stats: &[Analysis], counts: &[usize], budget: Budget) -> Res<Vec<u32>> {
    let mut shares = Vec::new();
    let mut caps = Vec::new();
    let base: Vec<_> = counts
        .iter()
        .map(|&n| ((n + min_pages(n)) * 2) as u32)
        .collect();
    let mut remain = budget
        .pixels
        .checked_sub(base.iter().sum())
        .ok_or("Too few atlas pixels for this many samples")?;
    for ((l, s), &n) in plan.layers.iter().zip(stats).zip(counts) {
        let a = [s.crop[2], s.crop[3]];
        let [w, h] = tile_for(a, budget.edge.min(a[0].max(a[1])));
        let cap =
            (w as u64 * h as u64 * (n + min_pages(n)) as u64 * 11 / 10).min(budget.pixels as u64);
        shares.push((cap as f64).powf(0.74) * l.weight);
        caps.push(cap as u32);
    }
    let mut out = base;
    for _ in 0..=counts.len() {
        let sum: f64 = shares.iter().sum();
        if sum == 0. || remain == 0 {
            break;
        }
        let pool = remain;
        for i in 0..out.len() {
            let add = ((pool as f64 * shares[i] / sum).floor() as u32)
                .min(caps[i].saturating_sub(out[i]))
                .min(remain);
            out[i] += add;
            remain -= add;
            if out[i] >= caps[i] {
                shares[i] = 0.;
            }
        }
        if remain == pool {
            break;
        }
    }
    Ok(out)
}

pub(super) fn arrange(
    plan: &Plan,
    stats: &[Analysis],
    b: Budget,
    detail: Option<&detail::Spec>,
) -> Res<Vec<Layout>> {
    let mut required = Vec::new();
    let mut targets = Vec::new();
    for (layer, s) in plan.layers.iter().zip(stats) {
        let uniform = detail.filter(|d| d.all_frames(&layer.name));
        let set = match uniform {
            Some(d) => d.fixed_samples(layer, s, &plan.clock),
            None => mandatory(layer, s, &plan.clock, b),
        };
        if set.len() > 512 {
            return Err("At most 512 distinct required frames per layer".into());
        }
        targets.push(if uniform.is_some() {
            set.len()
        } else {
            b.frames.min(layer.len).max(set.len())
        });
        required.push(set);
    }
    let mut pages: Vec<_> = required.iter().map(|s| min_pages(s.len())).collect();
    if pages.iter().sum::<usize>() > MAX_PAGES {
        return Err("Required frames exceed 32 atlas pages. Split the effect.".into());
    }
    while pages.iter().sum::<usize>() < MAX_PAGES {
        let Some(i) = (0..pages.len())
            .filter(|&i| pages[i] < min_pages(targets[i]))
            .max_by(|&i, &j| {
                let score = |k: usize| plan.layers[k].weight * targets[k] as f64 / pages[k] as f64;
                score(i).total_cmp(&score(j))
            })
        else {
            break;
        };
        pages[i] += 1;
    }
    let counts: Vec<_> = targets
        .iter()
        .zip(&pages)
        .map(|(&n, &p)| n.min(1 + 31 * p))
        .collect();
    let shares = quotas(plan, stats, &counts, b)?;
    let mut spare = MAX_PAGES - pages.iter().sum::<usize>();
    let mut result = Vec::new();
    for (i, keep) in required.into_iter().enumerate() {
        let l = &plan.layers[i];
        let ids = pick(keep, &stats[i].cost, l.first, counts[i]);
        let cap = pages[i] + spare.min(shares[i].div_ceil(PAGE_PIXELS) as usize + 1);
        let item = layout(l, &stats[i], ids, cap, shares[i], b)?;
        spare -= item.pages.len() - pages[i];
        result.push(item);
    }
    Ok(result)
}
