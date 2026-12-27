// SPDX-License-Identifier: GPL-3.0-only

//! Optional, non-destructive image graph. Port A is always the primary
//! image. Ports have stable node ids; layer ids live in a separate namespace.

use crate::{
    animation::Track,
    layers::{Blend, Content, Stack},
    post::Post,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

mod render;
mod templates;
pub use templates::Template;
#[cfg(test)]
mod tests;

pub const MAX_NODES: usize = 96;
const LIMIT: f32 = 100_000.;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Graph {
    pub enabled: bool,
    pub nodes: Vec<Node>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub id: u32,
    pub op: Op,
    #[serde(default)]
    pub position: [f32; 2],
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(default)]
    pub bypass: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub a: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub b: Option<u32>,
    #[serde(default, skip_serializing_if = "empty_track")]
    pub curve: Track,
}

fn empty_track(t: &Track) -> bool {
    t.keys().is_empty()
}

#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", deny_unknown_fields)]
pub enum Op {
    Layer {
        layer: u32,
    },
    Empty,
    Solid {
        color: [u8; 3],
        opacity: f32,
    },
    Gradient {
        from: [u8; 4],
        to: [u8; 4],
        center: [f32; 2],
        radius: f32,
        radial: bool,
        angle: f32,
    },
    Noise {
        seed: u32,
        scale: f32,
        octaves: u32,
        contrast: f32,
        velocity: [f32; 2],
    },
    Tint {
        color: [u8; 3],
        gain: f32,
    },
    Opacity {
        value: f32,
    },
    Grade {
        post: Post,
    },
    Blend {
        mode: Blend,
        opacity: f32,
    },
    Mask {
        luma: bool,
        invert: bool,
        black: f32,
        white: f32,
        amount: f32,
    },
    Mix {
        value: f32,
    },
    Output,
}
impl Op {
    pub fn inputs(self) -> usize {
        match self {
            Self::Layer { .. }
            | Self::Empty
            | Self::Solid { .. }
            | Self::Gradient { .. }
            | Self::Noise { .. } => 0,
            Self::Opacity { .. } | Self::Tint { .. } | Self::Grade { .. } | Self::Output => 1,
            Self::Blend { .. } | Self::Mask { .. } | Self::Mix { .. } => 2,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Layer { .. } => "图层",
            Self::Empty => "透明",
            Self::Solid { .. } => "纯色",
            Self::Gradient { .. } => "渐变",
            Self::Noise { .. } => "动态噪声",
            Self::Tint { .. } => "染色",
            Self::Opacity { .. } => "不透明度",
            Self::Grade { .. } => "后期",
            Self::Blend { .. } => "叠加",
            Self::Mask { .. } => "遮罩",
            Self::Mix { .. } => "交叉混合",
            Self::Output => "最终输出",
        }
    }
    fn valid(self) -> bool {
        let unit = |v: f32| (0.0..=1.).contains(&v);
        match self {
            Self::Layer { .. } | Self::Empty | Self::Output => true,
            Self::Solid { opacity, .. } | Self::Blend { opacity, .. } => unit(opacity),
            Self::Opacity { value } | Self::Mix { value } => unit(value),
            Self::Mask {
                amount,
                black,
                white,
                ..
            } => unit(amount) && unit(black) && unit(white) && black < white,
            Self::Tint { gain, .. } => (0.0..=10.).contains(&gain),
            Self::Grade { post } => post.valid() && post.shutter == 0.,
            Self::Gradient {
                center,
                radius,
                angle,
                ..
            } => {
                center.iter().all(|x| x.abs() <= 4.)
                    && (0.001..=8.).contains(&radius)
                    && angle.abs() <= 7200.
            }
            Self::Noise {
                scale,
                octaves,
                velocity,
                contrast,
                ..
            } => {
                (0.1..=256.).contains(&scale)
                    && (1..=6).contains(&octaves)
                    && velocity.iter().all(|x| x.abs() <= 1.)
                    && (0.0..=20.).contains(&contrast)
            }
        }
    }
}

pub fn source_ids(stack: &Stack) -> impl Iterator<Item = u32> + '_ {
    std::iter::once(0).chain(
        stack
            .layers
            .iter()
            .filter(|l| !matches!(l.content, Content::Jet(_)))
            .map(|l| l.strip.id),
    )
}

impl Graph {
    pub fn node(&self, id: u32) -> Option<&Node> {
        self.nodes.iter().find(|n| n.id == id)
    }
    pub fn node_mut(&mut self, id: u32) -> Option<&mut Node> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }
    pub fn output(&self) -> Option<&Node> {
        self.nodes.iter().find(|n| n.op == Op::Output)
    }

    /// Strip layout-only changes from the preview's cache key. Preserve all
    /// of them in the saved project, including the user's inactive graph.
    pub fn visual(&mut self) {
        if !self.enabled {
            self.nodes.clear();
            return;
        }
        let used: BTreeSet<_> = self.order().into_iter().collect();
        self.nodes.retain(|n| used.contains(&n.id));
        self.nodes.sort_by_key(|n| n.id);
        for n in &mut self.nodes {
            n.position = [0.; 2];
            n.name.clear();
        }
    }

    pub fn valid_layers(&self, ids: impl Iterator<Item = u32>) -> bool {
        if self.nodes.is_empty() {
            return true;
        }
        let ids: BTreeSet<_> = ids.collect();
        self.nodes
            .iter()
            .all(|n| !matches!(n.op,Op::Layer{layer} if !ids.contains(&layer)))
    }

    pub fn valid(&self) -> bool {
        self.check().is_ok()
    }

    pub fn check(&self) -> Result<(), String> {
        if self.nodes.len() > MAX_NODES {
            return Err(format!("节点图最多容纳 {MAX_NODES} 个节点"));
        }
        let mut indices = BTreeMap::new();
        let mut outputs = 0;
        for (i, n) in self.nodes.iter().enumerate() {
            if n.id == 0 || indices.insert(n.id, i).is_some() {
                return Err("节点编号重复或为 0".into());
            }
            if n.name.chars().count() > 64
                || n.name.contains(char::is_control)
                || !n.position.iter().all(|x| x.abs() <= LIMIT)
                || !n.op.valid()
            {
                return Err(format!("节点 #{} 的名称、坐标或参数超出范围", n.id));
            }
            if n.op.inputs() == 0 && n.a.is_some() || n.op.inputs() < 2 && n.b.is_some() {
                return Err(format!("节点 #{} 没有此输入端口", n.id));
            }
            if n.curve.keys().iter().any(|key| key.percent > 100) {
                return Err(format!("节点 #{} 的强度曲线范围是 0 到 100%", n.id));
            }
            if n.op == Op::Output {
                outputs += 1;
                if n.bypass || !n.curve.keys().is_empty() {
                    return Err("输出节点不能旁路或设置曲线".into());
                }
            }
        }
        if outputs > 1 {
            return Err("只能保留一个输出节点".into());
        }
        if self.enabled && self.output().is_none_or(|n| n.a.is_none()) {
            return Err("请先将图像连到最终输出".into());
        }

        // Validate the entire graph, even disconnected or bypassed branches.
        // At most MAX_NODES nodes deep; every edge is visited once.
        fn visit(
            g: &Graph,
            i: usize,
            index: &BTreeMap<u32, usize>,
            seen: &mut [u8],
        ) -> Result<(), String> {
            match seen[i] {
                1 => return Err("连线会形成循环，请选择其他输入".into()),
                2 => return Ok(()),
                _ => seen[i] = 1,
            }
            let n = &g.nodes[i];
            for upstream in [n.a, n.b].into_iter().flatten() {
                let j = *index
                    .get(&upstream)
                    .ok_or_else(|| format!("找不到节点 #{upstream}"))?;
                if g.nodes[j].op == Op::Output {
                    return Err("最终输出不能作为其他节点的输入".into());
                }
                visit(g, j, index, seen)?;
            }
            seen[i] = 2;
            Ok(())
        }
        let mut seen = vec![0; self.nodes.len()];
        for i in 0..self.nodes.len() {
            visit(self, i, &indices, &mut seen)?;
        }
        Ok(())
    }

    /// Depth-first evaluation consumes branches as soon as possible. Shared
    /// subgraphs contribute a single image irrespective of fan-out.
    fn order(&self) -> Vec<u32> {
        fn visit(g: &Graph, id: u32, seen: &mut BTreeSet<u32>, result: &mut Vec<u32>) {
            if !seen.insert(id) {
                return;
            }
            if let Some(n) = g.node(id) {
                if let Some(a) = n.a {
                    visit(g, a, seen, result);
                }
                if !n.bypass
                    && let Some(b) = n.b
                {
                    visit(g, b, seen, result);
                }
                result.push(id);
            }
        }
        let mut result = vec![];
        if let Some(n) = self.output() {
            visit(self, n.id, &mut BTreeSet::new(), &mut result);
        }
        result
    }

    pub fn has_generator(&self) -> bool {
        self.enabled
            && self.order().iter().any(|&id| {
                self.node(id).is_some_and(|n| {
                    !n.bypass
                        && match n.op {
                            Op::Solid { opacity, .. } => opacity > 0.,
                            Op::Gradient { from, to, .. } => from[3] > 0 || to[3] > 0,
                            Op::Noise { .. } => true,
                            _ => false,
                        }
                })
            })
    }
    pub fn remove_layer(&mut self, removed: u32) {
        for n in &mut self.nodes {
            if matches!(n.op,Op::Layer{layer} if layer==removed) {
                n.op = Op::Empty;
                if n.name.is_empty() {
                    n.name = format!("已移除图层 #{removed}");
                }
            }
        }
    }

    pub fn add(&mut self, op: Op, position: [f32; 2]) -> Result<u32, String> {
        let id = (1..=MAX_NODES as u32 + 1)
            .find(|id| self.node(*id).is_none())
            .ok_or("节点已满")?;
        self.nodes.push(Node {
            id,
            op,
            position,
            name: String::new(),
            bypass: false,
            a: None,
            b: None,
            curve: Track::default(),
        });
        if let Err(err) = self.check() {
            self.nodes.pop();
            return Err(err);
        }
        Ok(id)
    }

    pub fn connect(&mut self, src: Option<u32>, dst: u32, port: usize) -> Result<(), String> {
        let mut next = self.clone();
        let n = next.node_mut(dst).ok_or("输入节点不存在")?;
        if port >= n.op.inputs() {
            return Err("目标没有此输入端口".into());
        }
        if port == 0 {
            n.a = src;
        } else {
            n.b = src;
        }
        if n.op == Op::Output && src.is_none() {
            next.enabled = false;
        }
        next.check()?;
        *self = next;
        Ok(())
    }

    pub fn route(&mut self, id: u32) -> Result<(), String> {
        if let Some(out) = self.output() {
            self.connect(Some(id), out.id, 0)?;
        } else {
            let n = self.node(id).ok_or("节点不存在")?;
            let position = [(n.position[0] + 225.).min(LIMIT), n.position[1]];
            let out = self.add(Op::Output, position)?;
            self.connect(Some(id), out, 0)?;
        }
        self.enabled = true;
        Ok(())
    }

    pub fn remove(&mut self, id: u32) {
        let Some(n) = self.node(id) else {
            return;
        };
        let bridge = n.a;
        self.nodes.retain(|n| n.id != id);
        for n in &mut self.nodes {
            if n.a == Some(id) {
                n.a = bridge;
            }
            if n.b == Some(id) {
                n.b = bridge;
            }
        }
        if self.output().is_none_or(|out| out.a.is_none()) {
            self.enabled = false;
        }
    }

    /// Longest upstream path defines a column. Disconnected branches are
    /// also laid out, so they can be brought back into the output.
    pub fn arrange(&mut self) {
        fn depth(g: &Graph, id: u32, columns: &mut BTreeMap<u32, usize>) -> usize {
            if let Some(&col) = columns.get(&id) {
                return col;
            }
            let Some(n) = g.node(id) else {
                return 0;
            };
            let col = [n.a, n.b]
                .into_iter()
                .flatten()
                .map(|i| depth(g, i, columns) + 1)
                .max()
                .unwrap_or(0);
            columns.insert(id, col);
            col
        }
        if !self.valid() {
            return;
        }
        let mut columns = BTreeMap::new();
        for n in &self.nodes {
            depth(self, n.id, &mut columns);
        }
        // Keep the primary A chain on one row, with B branches below it.
        // Place each input at its rightmost possible column. Otherwise a
        // stack of independent particle layers creates cables that pass
        // directly through intervening nodes.
        let mut ids = self.nodes.iter().map(|n| n.id).collect::<Vec<_>>();
        ids.sort_by_key(|id| std::cmp::Reverse(columns[id]));
        let mut latest = BTreeMap::new();
        for &id in &ids {
            let col = latest.get(&id).copied().unwrap_or(columns[&id]);
            columns.insert(id, col);
            let n = self.node(id).unwrap();
            for input in [n.a, n.b].into_iter().flatten() {
                let hi = latest.entry(input).or_insert(col - 1);
                *hi = (*hi).min(col - 1);
            }
        }
        fn place(
            g: &Graph,
            id: u32,
            mut row: usize,
            cols: &BTreeMap<u32, usize>,
            rows: &mut BTreeMap<u32, usize>,
        ) {
            if rows.contains_key(&id) {
                return;
            }
            while rows
                .iter()
                .any(|(other, &r)| r == row && cols[other] == cols[&id])
            {
                row += 1;
            }
            rows.insert(id, row);
            let n = g.node(id).unwrap();
            if let Some(a) = n.a {
                place(g, a, row, cols, rows);
            }
            if let Some(b) = n.b {
                place(g, b, row + 1, cols, rows);
            }
        }
        let mut rows = BTreeMap::new();
        if let Some(out) = self.output() {
            place(self, out.id, 0, &columns, &mut rows);
        }
        for id in ids {
            place(self, id, 0, &columns, &mut rows);
        }
        for n in &mut self.nodes {
            n.position = [columns[&n.id] as f32 * 218., rows[&n.id] as f32 * 120.];
        }
    }
}
