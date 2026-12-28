// SPDX-License-Identifier: GPL-3.0-only
//! Self-contained, editable examples are available even if the portable EXEs
//! are moved away from examples/. No reference images or file paths embedded.
use crate::project::Project;
pub struct Example {
    pub id: &'static str,
    pub title: &'static str,
    pub note: &'static str,
    pub focus: usize,
    pub layer: u32,
    data: &'static str,
    pub card: &'static [u8],
}
macro_rules! example {
    ($name:literal,$title:literal,$note:literal,$frame:literal,$layer:literal) => {
        Example {
            id: $name,
            title: $title,
            note: $note,
            focus: $frame,
            layer: $layer,
            data: include_str!(concat!("../examples/", $name, ".json")),
            card: include_bytes!(concat!("cards/", $name, ".png")),
        }
    };
}
pub const ITEMS: [Example; 7] = [
    example!("EmberDrift", "多源爆燃", "共享喷流 · 余烬", 14, 0),
    example!("CrownStorm", "雷暴蘑菇云", "白烟 · 云内电弧", 33, 0),
    example!("ChronoGate", "超时空穹顶", "侵蚀遮罩 · 节点", 35, 0),
    example!("Vortex", "离子漩涡", "粒子 · 无缝循环", 9, 4),
    example!("Splash", "水面爆炸", "水柱 · 水冠 · 回浪", 18, 1),
    example!("Underwater", "水下爆炸", "气腔 · 上浮 · 破面", 32, 1),
    example!("Stream", "液体喷射", "变压水束 · 落点", 37, 1),
];
impl Example {
    pub fn project(&self) -> Result<Project, String> {
        let p: Project = serde_json::from_str(self.data).map_err(|e| e.to_string())?;
        if !p.valid() || self.focus >= p.frames || p.stack.get(self.layer).is_none() {
            return Err("示例内容不完整".into());
        }
        Ok(p)
    }
}
#[test]
fn all_gallery_examples_are_ready_to_edit() {
    for e in &ITEMS {
        let p = e.project().unwrap();
        assert!(p.visible() && !p.stack.layers.is_empty());
        assert_eq!(
            ::image::load_from_memory(e.card)
                .unwrap()
                .to_rgba8()
                .dimensions(),
            (128, 128)
        );
    }
}
