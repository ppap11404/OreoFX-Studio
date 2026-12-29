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
    ($name:literal,$title:literal,$note:literal,$frame:literal,$layer:literal $(,$folder:literal)?) => {
        Example {
            id: $name,
            title: $title,
            note: $note,
            focus: $frame,
            layer: $layer,
            data: include_str!(concat!("../examples/", $($folder,)? $name, ".json")),
            card: include_bytes!(concat!("cards/", $name, ".png")),
        }
    };
}
pub const ITEMS: [Example; 16] = [
    example!("EmberDrift", "多源爆燃", "共享喷流 · 余烬", 14, 0),
    example!("CrownStorm", "雷暴蘑菇云", "白烟 · 云内电弧", 33, 0),
    example!("ChronoGate", "超时空穹顶", "侵蚀遮罩 · 节点", 35, 0),
    example!("Vortex", "离子漩涡", "粒子 · 无缝循环", 9, 4),
    example!("Splash", "水面爆炸", "水柱 · 水冠 · 回浪", 18, 1),
    example!("Underwater", "水下爆炸", "气腔 · 上浮 · 破面", 32, 1),
    example!("Stream", "液体喷射", "变压水束 · 落点", 37, 1),
    example!(
        "TenTwin",
        "双炮交替",
        "炮口挂点 · 抛壳",
        9,
        0,
        "Ten/Scenes/"
    ),
    example!(
        "TenNaval",
        "舰侧水爆",
        "破水 · 蒸汽回落",
        14,
        0,
        "Ten/Scenes/"
    ),
    example!(
        "TenCollapse",
        "雷达塔坍塌",
        "分段破坏 · 碎片",
        24,
        0,
        "Ten/Scenes/"
    ),
    example!(
        "TenArmor",
        "装甲爆破",
        "灼热金属 · 燃油",
        12,
        0,
        "Ten/Scenes/"
    ),
    example!(
        "TenTesla",
        "特斯拉放电",
        "白闪 · 反相残影",
        8,
        0,
        "Ten/Scenes/"
    ),
    example!(
        "TenChrono",
        "超时空传送",
        "车体显形 · 光带",
        40,
        0,
        "Ten/Scenes/"
    ),
    example!(
        "TenMushroom",
        "电暴蘑菇云",
        "闪电 · 灰烬 · 薄雾",
        23,
        0,
        "Ten/Scenes/"
    ),
    example!(
        "TenSalvo",
        "导弹齐射",
        "连续尾迹 · 命中",
        34,
        0,
        "Ten/Scenes/"
    ),
    example!(
        "TenWeapon",
        "蓄能炮",
        "蓄力 · 弹道 · 撞击",
        30,
        0,
        "Ten/Scenes/"
    ),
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
        assert!(p.visible(), "{}", e.id);
        if e.id.starts_with("Ten") {
            let system = p.simulation.as_deref().unwrap();
            assert!(!system.emitters.is_empty());
            crate::simulation::compile(system).unwrap_or_else(|err| panic!("{}: {err}", e.id));
        } else {
            assert!(!p.stack.layers.is_empty());
        }
        assert_eq!(
            ::image::load_from_memory(e.card)
                .unwrap()
                .to_rgba8()
                .dimensions(),
            (128, 128)
        );
    }
}
