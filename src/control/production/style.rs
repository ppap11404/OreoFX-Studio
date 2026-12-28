// SPDX-License-Identifier: GPL-3.0-only
//! Accepted references become local, blendable statistics. Source images
//! are never included in a library entry. Timed looks follow clip duration.
use super::*;
use phase::{Frame, Scan};
use serde::{Deserialize, Serialize};
#[derive(Clone, Default, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Look {
    rgb: [f32; 3],
    opacity: f32,
    contrast: f32,
    width: f32,
    peak: f32,
    tail: f32,
    stages: [[f32; 4]; 6],
}
impl Look {
    fn of(frames: &[Frame]) -> Res<Self> {
        let peak = frames
            .iter()
            .max_by(|a, b| a.mass.total_cmp(&b.mass))
            .ok_or("没有可供学习的画面")?;
        if peak.mass <= 0. {
            return Err("空白素材没有可用风格".into());
        }
        let first = frames.first().unwrap().frame;
        let span = (frames.last().unwrap().frame - first).max(1) as f32;
        let mut l = Self {
            peak: (peak.frame - first) as f32 / span,
            tail: frames.last().unwrap().mass / peak.mass,
            ..Default::default()
        };
        let mut w = 0.;
        let mut weight = [0.; 6];
        for r in frames {
            let a = r.mass;
            w += a;
            for j in 0..3 {
                l.rgb[j] += a * r.rgb[j]
            }
            l.opacity += a * r.opacity;
            l.contrast += a * r.contrast;
            l.width = l.width.max(r.width);
            let z = (r.frame - first) as f32 / span * 5.;
            for (i, q) in l.stages.iter_mut().enumerate() {
                let m = (1. - (z - i as f32).abs()).max(0.) * a;
                weight[i] += m;
                for (u, b) in q.iter_mut().zip([r.rgb[0], r.rgb[1], r.rgb[2], r.opacity]) {
                    *u += m * b
                }
            }
        }
        for c in &mut l.rgb {
            *c /= w
        }
        l.contrast /= w;
        l.opacity /= w;
        for (i, q) in l.stages.iter_mut().enumerate() {
            if weight[i] < w * 0.004 {
                *q = [l.rgb[0], l.rgb[1], l.rgb[2], l.opacity]
            } else {
                for v in q {
                    *v /= weight[i]
                }
            }
        }
        Ok(l)
    }
    fn valid(&self) -> bool {
        self.rgb
            .iter()
            .chain(self.stages.iter().flatten())
            .chain(
                [
                    self.opacity,
                    self.contrast,
                    self.width,
                    self.peak,
                    self.tail,
                ]
                .iter(),
            )
            .all(|x| (0.0..=1.001).contains(x))
    }
    fn distance(&self, o: &Self) -> f32 {
        let overall = self
            .rgb
            .iter()
            .zip(o.rgb)
            .map(|(x, y)| (x - y).abs())
            .sum::<f32>()
            / 3.;
        let timed = self
            .stages
            .iter()
            .flatten()
            .zip(o.stages.iter().flatten())
            .map(|(x, y)| (x - y).abs())
            .sum::<f32>()
            / 24.;
        overall * 0.31
            + timed * 0.46
            + (self.opacity - o.opacity).abs() * 0.14
            + (self.contrast - o.contrast).abs() * 0.09
    }
    fn merge(&mut self, b: &Self, w: f32) {
        for (a, b) in self.rgb.iter_mut().zip(b.rgb) {
            *a += w * b
        }
        for (a, b) in self
            .stages
            .iter_mut()
            .flatten()
            .zip(b.stages.iter().flatten())
        {
            *a += w * b
        }
        self.opacity += w * b.opacity;
        self.contrast += w * b.contrast;
        self.width += w * b.width;
        self.peak += w * b.peak;
        self.tail += w * b.tail;
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    version: String,
    id: String,
    title: String,
    tags: Vec<String>,
    source: String,
    samples: usize,
    look: Look,
}
const SHELF: &str = "styles";
const VERSION: &str = "OreoStyle/1";
fn entry(dir: &Path, id: &str) -> Res<Entry> {
    let path = storage::child(dir, &format!("{}.json", storage::key(id)?))?;
    let item: Entry = storage::load(&path, 1 << 17)?;
    if item.version != VERSION || item.id != id || !item.look.valid() {
        return Err("无法识别风格".into());
    }
    Ok(item)
}
pub(super) fn learn(h: &Host, a: &Value, p: &Project) -> Res<Response> {
    let id = storage::key(a["id"].as_str().ok_or("id")?)?.to_string();
    let title = storage::text(a["title"].as_str().unwrap_or(&id), 128)?;
    let tags: Vec<String> = field(a, "tags", vec![])?;
    if tags.len() > 24 || tags.iter().any(|t| storage::text(t, 40).is_err()) {
        return Err("最多 24 个短标签".into());
    }
    let mut rows = vec![];
    let reference = a.get("path").is_some();
    if reference {
        vision::describe_with(h, a, p, |_, _, _, img| {
            rows.push(phase::measure(rows.len(), img))
        })?;
    } else {
        rows = phase::scan(h, p, a, false)?.rows
    }
    let item = Entry {
        version: VERSION.into(),
        id: id.clone(),
        title,
        tags,
        source: if reference {
            "reference".into()
        } else {
            storage::fingerprint(p)?
        },
        samples: rows.len(),
        look: Look::of(&rows)?,
    };
    let path = storage::shelf(h, SHELF, true)?
        .unwrap()
        .join(format!("{id}.json"));
    storage::new_json(&path, &item)?;
    reply(json!({"file":storage::relative(h,&path)?,"profile":item}))
}
fn load(h: &Host, a: &Value) -> Res<Look> {
    let ids: Vec<String> = read(&a["styles"])?;
    if ids.is_empty() || ids.len() > 8 {
        return Err("指定 1..8 个风格".into());
    }
    let weights: Vec<f32> = field(a, "weights", vec![1.; ids.len()])?;
    let sum = weights.iter().sum::<f32>();
    if ids.len() != weights.len()
        || !sum.is_finite()
        || sum <= 0.
        || weights.iter().any(|&w| w < 0.)
    {
        return Err("风格权重需逐项匹配且合计大于零".into());
    }
    let dir = storage::shelf(h, SHELF, false)?.ok_or("没有已学习的风格")?;
    let mut l = Look::default();
    for (id, w) in ids.iter().zip(weights) {
        l.merge(&entry(&dir, id)?.look, w / sum)
    }
    Ok(l)
}
pub(super) fn catalog(h: &Host, a: &Value) -> Res<Response> {
    let mut items = vec![];
    let q = a["query"].as_str().unwrap_or("").to_lowercase();
    if let Some(dir) = storage::shelf(h, SHELF, false)? {
        for path in storage::listed(&dir, "json")? {
            let id = path.file_stem().unwrap().to_string_lossy();
            if let Ok(item) = entry(&dir, &id)
                && (q.is_empty()
                    || format!("{} {} {}", item.id, item.title, item.tags.join(" "))
                        .to_lowercase()
                        .contains(&q))
            {
                items.push(item)
            }
        }
    }
    let total = items.len();
    let start = int(a, "start", 0);
    reply(
        json!({"profiles":items.into_iter().skip(start).take(int(a,"count",24).clamp(1,64)).collect::<Vec<_>>(),"total":total}),
    )
}
fn adjust(p: &Project, b: &Look, goal: &Look, amount: f32, alpha: bool) -> Project {
    let mut q = p.clone();
    let f = &mut q.finish;
    let bias = |x: f32, y: f32| 1. + amount * (((x + 0.06) / (y + 0.06)).clamp(0.42, 2.35) - 1.);
    f.contrast = (f.contrast * bias(goal.contrast, b.contrast).powf(0.42)).clamp(0.12, 2.8);
    f.palette = (0..6)
        .map(|i| {
            let a = b.stages[i];
            let t = goal.stages[i];
            let base = if p.finish.palette.is_empty() {
                [1.; 4]
            } else {
                let list = &p.finish.palette;
                list[(list.len() - 1) * i / 5]
            };
            std::array::from_fn(|k| {
                let gain = if k == 3 {
                    if alpha { bias(t[k], a[k]) } else { 1. }
                } else {
                    0.43 * bias(goal.rgb[k], b.rgb[k]) + 0.57 * bias(t[k], a[k])
                };
                (base[k] * gain).clamp(0., 4.)
            })
        })
        .collect();
    q
}
pub(super) fn apply(h: &Host, a: &Value, p: &mut Project, read_only: bool) -> Res<Response> {
    let strength = field(a, "strength", 0.8f32)?;
    if !(0.0..=1.).contains(&strength) {
        return Err("strength 0..1".into());
    }
    let target = load(h, a)?;
    let scan = |q: &Project| -> Res<Look> {
        let Scan { rows, .. } = phase::scan(h, q, a, false)?;
        Look::of(&rows)
    };
    let initial = scan(p)?;
    let before = initial.distance(&target);
    let mut result = initial.clone();
    let mut best = before;
    let mut tuned = p.clone();
    if !read_only {
        for t in [strength, strength * 0.5] {
            let q = adjust(p, &initial, &target, t, a["match_alpha"] == true);
            protect(p, &q, a)?;
            let look = scan(&q)?;
            let loss = look.distance(&target);
            if loss + 0.00001 < best {
                result = look;
                tuned = q;
                best = loss
            }
            if best < before * 0.67 {
                break;
            }
        }
        *p = tuned;
    }
    reply(
        json!({"before":before,"after":best,"improved":best<before,"dry_run":a["dry_run"]==true,"original":initial,"target":target,"measured":result,
       "grade":p.finish,"timing_modified":false,"note":"Distance uses color, time-varying color, opacity and contrast. Timing is measured independently."}),
    )
}
