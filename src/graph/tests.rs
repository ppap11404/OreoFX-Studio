// SPDX-License-Identifier: GPL-3.0-only

use super::*;
use crate::layers::{Jet, Layer, MAX_LAYERS, Strip};
use crate::particles::Emitter;
use serde_json::json;

fn particle(id: u32, blend: Blend) -> Layer {
    Layer {
        strip: Strip {
            id,
            blend,
            ..Default::default()
        },
        content: Content::Particles(Box::new(Emitter::default())),
    }
}
fn input(g: &mut Graph, layer: u32) -> u32 {
    g.add(Op::Layer { layer }, [0., 0.]).unwrap()
}
fn branch(g: &mut Graph, a: u32, op: Op, b: Option<u32>) -> u32 {
    let dst = g.add(op, [0., 0.]).unwrap();
    g.connect(Some(a), dst, 0).unwrap();
    if b.is_some() {
        g.connect(b, dst, 1).unwrap();
    }
    dst
}

#[test]
fn stack_template_follows_strip_order_even_when_gpu_inputs_are_reordered() {
    let mut stack = Stack::default();
    stack.layers.push(particle(3, Blend::Normal));
    stack.layers.push(particle(1, Blend::Screen));
    stack.layers.push(Layer {
        strip: Strip {
            id: 8,
            ..Default::default()
        },
        content: Content::Jet(Jet::default()),
    });
    stack.layers.push(particle(2, Blend::Erase));
    let g = Graph::template(&stack, Template::Stack, 32);
    let sources = vec![
        (2, vec![0, 0, 0, 62]),
        (3, vec![148, 231, 51, 75]),
        (0, vec![184, 40, 50, 100]),
        (1, vec![26, 132, 255, 87]),
    ];
    let mut expected = vec![0; 4];
    for s in stack.iter() {
        if let Some((_, src)) = sources.iter().find(|p| p.0 == s.id) {
            crate::post::composite(&mut expected, src, s.blend);
        }
    }
    assert_eq!(g.render(1, 5, &sources), expected);
    assert!(g.valid_layers([0, 1, 2, 3].into_iter()));
    assert!(!g.valid_layers([0, 1, 2].into_iter()));
    assert!(
        !g.nodes
            .iter()
            .any(|n| matches!(n.op, Op::Layer { layer: 8 }))
    );
    assert_eq!(g.render(1, 5, &[]), vec![0; 4]);
}

#[test]
fn shared_branch_is_evaluated_once_without_mutating_sources() {
    let mut g = Graph::default();
    let a = input(&mut g, 0);
    let b = branch(
        &mut g,
        a,
        Op::Tint {
            color: [255, 0, 0],
            gain: 1.,
        },
        None,
    );
    let mix = branch(&mut g, a, Op::Mix { value: 0.5 }, Some(b));
    g.route(mix).unwrap();
    let src = vec![(0, vec![80, 120, 220, 255])];
    assert_eq!(g.order().iter().filter(|&&id| id == a).count(), 1);
    assert_eq!(g.render(1, 1, &src), [80, 60, 110, 255]);
    assert_eq!(src[0].1, [80, 120, 220, 255]);
    g.node_mut(mix).unwrap().bypass = true;
    assert_eq!(g.render(1, 1, &src), src[0].1);
    assert!(!g.order().contains(&b));
    g.node_mut(mix).unwrap().bypass = false;
    g.node_mut(b).unwrap().curve = Track::shape(&[(0, 0), (1, 100)]);
    assert_eq!(g.render(1, 0, &src), src[0].1);
    assert_eq!(g.render(1, 1, &src), [80, 60, 110, 255]);
}

#[test]
fn masks_respect_coverage_luminance_inversion_and_transparent_edges() {
    let mut g = Graph::default();
    let a = input(&mut g, 0);
    let b = input(&mut g, 1);
    let mask = |luma, invert| Op::Mask {
        luma,
        invert,
        black: 0.,
        white: 1.,
        amount: 1.,
    };
    let matte = branch(&mut g, a, mask(false, false), Some(b));
    g.route(matte).unwrap();
    let mut src = vec![(0, vec![200, 50, 10, 255]), (1, vec![255, 0, 0, 128])];
    assert_eq!(g.render(1, 0, &src), [200, 50, 10, 128]);
    g.node_mut(matte).unwrap().op = mask(true, false);
    assert_eq!(g.render(1, 0, &src), [200, 50, 10, 27]);
    g.node_mut(matte).unwrap().op = mask(true, true);
    assert_eq!(g.render(1, 0, &src), [200, 50, 10, 228]);
    src[1].1 = vec![0, 0, 255, 0];
    g.node_mut(matte).unwrap().op = mask(true, false);
    assert_eq!(g.render(1, 0, &src), [0; 4]);
    g.node_mut(matte).unwrap().op = Op::Mix { value: 0.5 };
    assert_eq!(g.render(1, 0, &src), [200, 50, 10, 128]);
}

#[test]
fn disconnect_and_delete_preserve_valid_graph_and_image_route() {
    let mut g = Graph::default();
    let src = input(&mut g, 8);
    let fade = branch(&mut g, src, Op::Opacity { value: 0.5 }, None);
    g.route(fade).unwrap();
    let pixels = vec![(8, vec![4, 25, 85, 255])];
    assert_eq!(g.render(1, 0, &pixels), [4, 25, 85, 128]);
    g.remove(fade);
    assert_eq!(g.render(1, 0, &pixels), [4, 25, 85, 255]);
    assert_eq!(g.output().unwrap().a, Some(src));
    g.remove_layer(8);
    assert!(g.enabled && g.valid() && g.valid_layers([0].into_iter()));
    assert_eq!(g.render(1, 0, &pixels), [0; 4]);
    let sink = g.output().unwrap().id;
    g.connect(None, sink, 0).unwrap();
    assert!(!g.enabled && g.valid());
}

#[test]
fn reject_disconnected_cycles_duplicates_bad_ports_and_invalid_parameters() {
    let mut g = Graph::default();
    let src = input(&mut g, 0);
    let n = branch(&mut g, src, Op::Opacity { value: 1. }, None);
    let m = branch(&mut g, n, Op::Mix { value: 1. }, Some(src));
    g.route(src).unwrap();
    let saved = g.clone();
    for (a, b, port) in [
        (m, n, 0),
        (n, n, 0),
        (src, n, 1),
        (src, src, 0),
        (169, n, 0),
        (g.output().unwrap().id, n, 0),
    ] {
        assert!(g.connect(Some(a), b, port).is_err());
        assert_eq!(g, saved);
    }
    assert!(g.add(Op::Output, [0.; 2]).is_err());
    assert!(
        g.add(
            Op::Mask {
                luma: false,
                invert: false,
                black: 0.5,
                white: 0.5,
                amount: 1.
            },
            [0.; 2]
        )
        .is_err()
    );
    assert!(
        g.add(
            Op::Grade {
                post: Post {
                    shutter: 1.,
                    ..Default::default()
                }
            },
            [0.; 2]
        )
        .is_err()
    );
    assert!(g.add(Op::Empty, [f32::NAN, 0.]).is_err());
    assert_eq!(g, saved);
    g.node_mut(n).unwrap().a = Some(m);
    assert!(!g.valid());
    assert_eq!(g.render(1, 0, &[]), [0; 4]);
    g = saved;
    g.nodes.push(g.nodes[0].clone());
    assert!(!g.valid());
    let bad = json!({"enabled":true,"nodes":[{"id":1,"op":{"type":"Layer","layer":0,"file":"x"}}]});
    assert!(serde_json::from_value::<Graph>(bad).is_err());
}
#[test]
fn templates_round_trip_and_remain_within_budget_for_full_stack() {
    let mut stack = Stack::default();
    for id in 1..=MAX_LAYERS {
        stack.layers.push(particle(id as u32, Blend::Normal));
    }
    let src = vec![(0, vec![80, 128, 230, 255].repeat(16 * 16))];
    for (kind, _, _) in Template::ITEMS {
        let g = Graph::template(&stack, kind, 64);
        assert!(g.enabled && g.valid() && g.valid_layers(source_ids(&stack)));
        assert!(g.nodes.len() <= MAX_NODES);
        let reload: Graph = serde_json::from_slice(&serde_json::to_vec(&g).unwrap()).unwrap();
        assert_eq!(g, reload);
        let a = g.render(16, 24, &src);
        assert_eq!(a, reload.render(16, 24, &src));
        assert_eq!(a.len(), 16 * 16 * 4);
        if kind == Template::Dissolve {
            assert!(g.render(16, 63, &src).iter().all(|v| *v == 0));
        }
        if kind == Template::Stencil {
            assert!(a.iter().all(|v| *v == 0));
        }
    }
}

#[test]
fn generated_gradient_and_noise_are_deterministic_when_scrubbing() {
    let mut g = Graph::default();
    let gradient = g
        .add(
            Op::Gradient {
                from: [255, 0, 0, 255],
                to: [0, 0, 255, 0],
                radial: false,
                center: [0.5; 2],
                angle: 0.,
                radius: 0.35,
            },
            [0.; 2],
        )
        .unwrap();
    g.route(gradient).unwrap();
    let img = g.render(32, 0, &[]);
    assert!(
        img.chunks_exact(4)
            .all(|p| p[2] == 0 && (p[3] != 0 || p[0] == 0))
    );
    let noise = g
        .add(
            Op::Noise {
                seed: 138,
                scale: 6.,
                velocity: [0.01, -0.02],
                octaves: 4,
                contrast: 1.,
            },
            [0.; 2],
        )
        .unwrap();
    g.route(noise).unwrap();
    let first = g.render(32, 0, &[]);
    assert_ne!(first, g.render(32, 5, &[]));
    assert_eq!(first, g.render(32, 0, &[]));
}

#[test]
fn preview_key_ignores_layout_decorations_and_unused_nodes() {
    let mut g = Graph::template(&Stack::default(), Template::Stack, 32);
    let mut cached = g.clone();
    cached.visual();
    g.nodes[0].position = [286., 105.];
    g.nodes[0].name = "任意新名称".into();
    g.add(Op::Empty, [0.; 2]).unwrap();
    g.visual();
    assert_eq!(g, cached);
    g.enabled = false;
    g.visual();
    assert_eq!(g, Graph::default());
}
