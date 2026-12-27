// SPDX-License-Identifier: GPL-3.0-only

use super::{Graph, Op, source_ids};
use crate::{
    animation::Track,
    layers::{Blend, Stack},
    post::Post,
    project::MAX_FRAMES,
};
use serde::{Deserialize, Serialize};

#[derive(Copy, Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Template {
    Stack,
    Energy,
    Flash,
    Dissolve,
    Stencil,
}

impl Template {
    pub const ITEMS: [(Self, &'static str, &'static str); 5] = [
        (
            Self::Stack,
            "按图层重建",
            "按当前顺序和混合模式连接全部图层。之后可自由改线。",
        ),
        (
            Self::Energy,
            "超时空辉光",
            "蓝紫染色、中心亮边与缓慢起伏的辉光",
        ),
        (
            Self::Flash,
            "爆心闪光",
            "以特效自身为遮罩，在片头叠加短促的暖白闪光",
        ),
        (
            Self::Dissolve,
            "烟尘消散",
            "用移动噪声逐步侵蚀边缘，在最后一帧完全消隐",
        ),
        (
            Self::Stencil,
            "顶层遮罩",
            "用最上方图层的不透明度裁切其余图层。只有主效果时使用径向遮罩。",
        ),
    ];
}

impl Graph {
    fn push(&mut self, op: Op, a: Option<u32>, b: Option<u32>) -> u32 {
        let id = self.add(op, [0.; 2]).expect("templates fit in MAX_NODES");
        let n = self.node_mut(id).unwrap();
        n.a = a;
        n.b = b;
        id
    }

    fn animate(&mut self, id: u32, last: usize, keys: &[(f32, u16)]) {
        let frames: Vec<_> = keys
            .iter()
            .map(|&(t, k)| ((last as f32 * t).round() as usize, k))
            .collect();
        self.node_mut(id).unwrap().curve = Track::shape(&frames);
    }

    /// Snapshot the current layer order, not pixel data. A graph continues
    /// to reference the original source strips while they are edited.
    pub fn template(stack: &Stack, kind: Template, frames: usize) -> Self {
        let mut g = Self::default();
        let mut ids = source_ids(stack).collect::<Vec<_>>();
        let cut = if kind == Template::Stencil && ids.len() > 1 {
            ids.pop()
        } else {
            None
        };
        let last = frames.clamp(2, MAX_FRAMES) - 1;
        let mut acc = None;
        for layer in ids {
            let src = g.push(Op::Layer { layer }, None, None);
            let mode = stack.get(layer).map_or(Blend::Normal, |s| s.blend);
            acc = Some(if acc.is_none() && mode != Blend::Erase {
                src
            } else {
                g.push(Op::Blend { mode, opacity: 1. }, acc, Some(src))
            });
        }
        let mut main = acc.unwrap();
        match kind {
            Template::Stack => {}
            Template::Stencil => {
                let matte = cut.map_or(
                    Op::Gradient {
                        from: [255; 4],
                        to: [255, 255, 255, 0],
                        center: [0.5; 2],
                        radius: 0.56,
                        angle: 0.,
                        radial: true,
                    },
                    |layer| Op::Layer { layer },
                );
                let b = g.push(matte, None, None);
                main = g.push(
                    Op::Mask {
                        luma: false,
                        invert: false,
                        black: 0.,
                        white: 1.,
                        amount: 1.,
                    },
                    Some(main),
                    Some(b),
                );
            }
            Template::Flash => {
                let hot = g.push(
                    Op::Gradient {
                        from: [255, 250, 210, 255],
                        to: [255, 105, 26, 0],
                        center: [0.5, 0.57],
                        radius: 0.46,
                        angle: 0.,
                        radial: true,
                    },
                    None,
                    None,
                );
                let flash = g.push(
                    Op::Mask {
                        luma: false,
                        invert: false,
                        black: 0.,
                        white: 0.87,
                        amount: 1.,
                    },
                    Some(hot),
                    Some(main),
                );
                main = g.push(
                    Op::Blend {
                        mode: Blend::Add,
                        opacity: 0.96,
                    },
                    Some(main),
                    Some(flash),
                );
                g.animate(
                    main,
                    last.min(12),
                    &[(0., 40), (0.17, 100), (0.56, 38), (1., 0)],
                );
                let post = Post {
                    bloom: 1.05,
                    radius: 0.035,
                    threshold: 0.61,
                    distortion: 0.006,
                    frequency: 1.6,
                    ..Default::default()
                };
                main = g.push(Op::Grade { post }, Some(main), None);
                g.animate(main, last.min(20), &[(0., 70), (0.2, 100), (1., 0)]);
            }
            Template::Energy => {
                let cold = g.push(
                    Op::Tint {
                        color: [112, 167, 255],
                        gain: 1.52,
                    },
                    Some(main),
                    None,
                );
                let post = Post {
                    bloom: 1.4,
                    threshold: 0.35,
                    radius: 0.066,
                    aberration: 0.004,
                    distortion: 0.004,
                    ..Default::default()
                };
                let haze = g.push(Op::Grade { post }, Some(cold), None);
                main = g.push(Op::Mix { value: 0.92 }, Some(main), Some(haze));
                g.animate(
                    main,
                    last,
                    &[(0., 58), (0.32, 100), (0.60, 74), (0.8, 100), (1., 58)],
                );
            }
            Template::Dissolve => {
                let noise = g.push(
                    Op::Noise {
                        scale: 9.,
                        velocity: [0.002, -0.0035],
                        seed: 2845,
                        contrast: 1.6,
                        octaves: 4,
                    },
                    None,
                    None,
                );
                let matte = Op::Mask {
                    luma: true,
                    invert: false,
                    black: 0.26,
                    white: 0.77,
                    amount: 1.,
                };
                main = g.push(matte, Some(main), Some(noise));
                g.animate(main, last, &[(0., 0), (0.42, 0), (0.84, 100)]);
                main = g.push(Op::Opacity { value: 1. }, Some(main), None);
                g.animate(main, last, &[(0., 100), (0.68, 100), (1., 0)]);
            }
        }
        g.push(Op::Output, Some(main), None);
        g.enabled = true;
        g.arrange();
        g
    }
}
