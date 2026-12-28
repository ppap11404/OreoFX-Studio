// SPDX-License-Identifier: GPL-3.0-only
//! File interchange between an unattended render process, MCP and the
//! interactive editor. The gallery is replaced atomically. Each human action
//! is a separate event, so a running search can never overwrite feedback.
use crate::{control::storage, project::Project};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

type Res<T> = Result<T, String>;
pub(crate) const SCHEMA: &str = "OreoFX.gallery.1";
pub(crate) const FILE: &str = "gallery.json";
pub(crate) const ACTIONS: [&str; 5] = ["select", "keep", "reject", "adjust", "note"];
pub(crate) const ADJUSTMENTS: [(&str, &str); 16] = [
    ("more_foam", "泡沫更多"),
    ("less_foam", "泡沫更少"),
    ("more_spray", "水滴更碎"),
    ("less_spray", "水流更连贯"),
    ("more_ripples", "加强涟漪"),
    ("less_ripples", "减弱涟漪"),
    ("more_smoke", "烟更浓"),
    ("less_smoke", "烟更薄"),
    ("brighter", "更亮"),
    ("darker", "更暗"),
    ("stronger", "冲击更强"),
    ("softer", "更柔和"),
    ("larger", "范围更大"),
    ("smaller", "范围更小"),
    ("faster", "更快"),
    ("slower", "更慢"),
];

#[derive(Clone, Serialize, Deserialize, Debug)]
pub(crate) struct Card {
    pub id: String,
    pub label: String,
    pub parent: Option<String>,
    pub round: usize,
    pub revision: String,
    pub grid: u32,
    pub score: f64,
    pub passed: bool,
    pub verified: bool,
    pub poster: usize,
    pub notes: Vec<String>,
    pub stats: Value,
    pub changes: Value,
}
impl Card {
    pub fn path(&self, dir: &Path, suffix: &str) -> Res<PathBuf> {
        storage::child(dir, &format!("{}{}", self.id, suffix))
    }
    pub fn project(&self, dir: &Path) -> Res<Project> {
        let p = crate::editor::load_project(&self.path(dir, ".json")?)?;
        if storage::fingerprint(&p)? != self.revision {
            return Err("候选工程已被改动，请用普通工程打开以检查差异".into());
        }
        Ok(p)
    }
}
#[derive(Clone, Serialize, Deserialize, Debug)]
pub(crate) struct Gallery {
    pub schema: String,
    pub version: String,
    pub run: String,
    pub title: String,
    pub task: String,
    pub state: String,
    pub base_revision: String,
    pub fps: u16,
    pub first: usize,
    pub last: usize,
    pub frames: Vec<usize>,
    pub width: u32,
    pub planned: usize,
    pub cards: Vec<Card>,
    pub ranking: Vec<String>,
    pub top: Vec<String>,
    pub trend: Vec<f64>,
    pub brief: Value,
    pub message: String,
    pub elapsed_ms: u64,
}
impl Gallery {
    pub fn load(dir: &Path) -> Res<Self> {
        let g: Self = storage::load(&storage::child(dir, FILE)?, 8 * 1024 * 1024)?;
        if g.schema != SCHEMA
            || g.run.is_empty()
            || g.run.len() > 96
            || g.cards.len() > 128
            || g.planned > 128
            || g.first > g.last
            || g.last >= crate::project::MAX_FRAMES
            || g.frames.is_empty()
            || g.frames.len() > 48
            || !g.frames.windows(2).all(|p| p[0] < p[1])
            || g.frames[0] < g.first
            || g.frames.last() > Some(&g.last)
            || !(1..=300).contains(&g.fps)
            || !(64..=384).contains(&g.width)
            || g.cards.iter().enumerate().any(|(i, c)| {
                c.id != format!("v{:03}", i + 1)
                    || c.label.chars().count() > 100
                    || !c.score.is_finite()
                    || !c.stats.is_object()
                    || !c.changes.is_object()
                    || !g.frames.contains(&c.poster)
                    || c.revision.len() != 64
            })
            || g.ranking.len() != g.cards.len()
            || g.top.len() > 12
            || g.ranking
                .iter()
                .chain(g.top.iter())
                .any(|id| g.find(id).is_err())
        {
            return Err("候选清单损坏或格式无法识别".into());
        }
        Ok(g)
    }
    pub fn publish(&self, dir: &Path) -> Res<()> {
        crate::editor::session::write_json(&dir.join(FILE), self, false).map_err(|e| e.to_string())
    }
    pub fn find(&self, id: &str) -> Res<&Card> {
        self.cards
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| format!("找不到候选 {id}"))
    }
    pub fn feedback(&self, dir: &Path) -> Res<Vec<Feedback>> {
        let mut responses = vec![];
        for f in storage::listed(dir, "feedback")?
            .into_iter()
            .rev()
            .take(256)
        {
            if let Ok(e) = storage::load::<Feedback>(&f, 16384)
                && e.run == self.run
                && e.valid(self).is_ok()
            {
                responses.push(e)
            }
        }
        responses.sort_by_key(|e| std::cmp::Reverse(e.time_ms));
        Ok(responses)
    }
    pub fn pick(&self, dir: &Path) -> Res<&Card> {
        // A later rejection also invalidates a previous selection of the
        // same project via an alternate precision check.
        let events = self.feedback(dir)?;
        let mut rejected = std::collections::BTreeSet::new();
        let mut seen = std::collections::BTreeSet::new();
        for event in &events {
            if !matches!(event.action.as_str(), "reject" | "keep" | "select") {
                continue;
            }
            let card = self.find(&event.id)?;
            if !seen.insert(&card.revision) {
                continue;
            }
            if event.action == "select" {
                return Ok(card);
            }
            if event.action == "reject" {
                rejected.insert(&card.revision);
            }
        }
        self.top
            .iter()
            .chain(&self.ranking)
            .filter_map(|id| self.find(id).ok())
            .find(|c| !rejected.contains(&c.revision))
            .ok_or_else(|| "暂无可用候选，请明确选择一个方案".into())
    }
    pub fn submit(
        &self,
        dir: &Path,
        id: &str,
        action: &str,
        note: &str,
        tags: Vec<String>,
        against: Option<String>,
    ) -> Res<Feedback> {
        let feedback = Feedback {
            run: self.run.clone(),
            id: id.to_owned(),
            action: action.to_owned(),
            note: note.trim().to_owned(),
            tags,
            against,
            time_ms: (storage::stamp() / 1_000_000) as u64,
        };
        feedback.valid(self)?;
        storage::new_json(
            &dir.join(format!("{}.feedback", storage::fresh_id("review"))),
            &feedback,
        )?;
        Ok(feedback)
    }
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub(crate) struct Feedback {
    pub run: String,
    pub id: String,
    pub action: String,
    pub note: String,
    pub tags: Vec<String>,
    pub against: Option<String>,
    pub time_ms: u64,
}
impl Feedback {
    fn valid(&self, g: &Gallery) -> Res<()> {
        g.find(&self.id)?;
        if let Some(other) = &self.against {
            g.find(other)?;
            if other == &self.id {
                return Err("对照方案和选定方案必须不同".into());
            }
        }
        if !ACTIONS.contains(&self.action.as_str())
            || self.note.chars().count() > 1200
            || self.tags.len() > 10
            || self
                .tags
                .iter()
                .any(|t| !ADJUSTMENTS.iter().any(|x| x.0 == t))
            || (matches!(self.action.as_str(), "note" | "adjust")
                && self.note.is_empty()
                && self.tags.is_empty())
        {
            return Err("请检查反馈类型、调整方向和文字内容".into());
        }
        Ok(())
    }
}

impl Card {
    pub fn still(&self, dir: &Path, size: u32) -> Res<image::RgbaImage> {
        let file = self.path(dir, ".png")?;
        let reader = std::io::BufReader::new(std::fs::File::open(file).map_err(|e| e.to_string())?);
        let mut png = png::Decoder::new(reader)
            .read_info()
            .map_err(|e| e.to_string())?;
        let info = png.info();
        if info.width != size
            || info.height != size
            || size > 384
            || info.color_type != png::ColorType::Rgba
            || info.bit_depth != png::BitDepth::Eight
        {
            return Err("无效的缩略图".into());
        }
        let mut image = image::RgbaImage::new(size, size);
        png.next_frame(image.as_mut()).map_err(|e| e.to_string())?;
        Ok(image)
    }
    pub fn movie(&self, dir: &Path, g: &Gallery) -> Res<Vec<(usize, image::RgbaImage)>> {
        let file = self.path(dir, ".anim.png")?;
        let reader = std::io::BufReader::new(std::fs::File::open(file).map_err(|e| e.to_string())?);
        let mut png = png::Decoder::new(reader)
            .read_info()
            .map_err(|e| e.to_string())?;
        let info = png.info();
        if info.width != g.width
            || info.height != g.width
            || g.width > 384
            || info.color_type != png::ColorType::Rgba
            || info.bit_depth != png::BitDepth::Eight
            || info
                .animation_control
                .is_none_or(|a| a.num_frames as usize != g.frames.len())
        {
            return Err("无效的预览动画".into());
        }
        let mut result = Vec::with_capacity(g.frames.len());
        for &frame in &g.frames {
            let mut img = image::RgbaImage::new(g.width, g.width);
            let output = png.next_frame(img.as_mut()).map_err(|e| e.to_string())?;
            if output.width != g.width || output.height != g.width {
                return Err("无效的预览尺寸".into());
            }
            result.push((frame, img));
        }
        Ok(result)
    }
}
