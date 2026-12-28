// SPDX-License-Identifier: GPL-3.0-only
//! Entries reference native tracks. The same editable source drives the card,
//! the animated preview, module_insert and full resolution output.
use super::*;

pub(super) struct Builtin {
    pub id: &'static str,
    title: &'static str,
    tags: &'static str,
    description: &'static str,
    source: &'static str,
    selection: &'static [u32],
    focus: usize,
}
macro_rules! item {
    ($id:literal, $title:literal,$tags:literal,$note:literal,$src:literal,[$($n:literal),*],$at:literal)=>{
        Builtin{id:$id,title:$title,tags:$tags,description:$note,source:$src,selection:&[$($n),*],focus:$at}
    }
}
pub(super) const BUILTINS: &[Builtin] = &[
    item!(
        "scene-splash",
        "水面爆炸",
        "scene studio4 liquid splash water",
        "74 帧水柱和回落余浪。",
        "Splash",
        [],
        18
    ),
    item!(
        "scene-underwater",
        "水下爆炸",
        "scene studio4 liquid underwater bubble",
        "85 帧气腔上浮，达到水面时触发白雾与涟漪。",
        "Underwater",
        [],
        32
    ),
    item!(
        "scene-stream",
        "液体喷射",
        "scene studio4 liquid stream jet water",
        "89 帧变压水束和连续落点水花。",
        "Stream",
        [],
        37
    ),
    item!(
        "water-column",
        "水柱",
        "liquid splash water",
        "只添加水柱和回落水面。",
        "Splash",
        [1],
        18
    ),
    item!(
        "water-cavity",
        "水下气腔",
        "liquid bubble underwater",
        "气腔与水面模拟层，可另加破面联动。",
        "Underwater",
        [1],
        32
    ),
    item!(
        "water-jet",
        "喷射水束",
        "liquid stream jet",
        "带喷口速度曲线的水束。",
        "Stream",
        [1],
        37
    ),
    item!(
        "vapor7",
        "腾空白烟 · 7 帧",
        "wave white shock smoke",
        "白色蒸汽环迅速抬升。适合爆发第一帧叠在地面。",
        "CrownStorm",
        [1],
        2
    ),
    item!(
        "shock-dust",
        "贴地尘环",
        "wave dust ground",
        "缓慢向外扩散的冲击波。与腾空白烟错开两帧。",
        "GroundSurge",
        [0],
        12
    ),
    item!(
        "vapor-wide",
        "长尾蒸汽",
        "wave white vapor",
        "宽而慢的冷凝白汽，可单独缩短。",
        "WhiteSurge",
        [0],
        16
    ),
    item!(
        "bolt-flash",
        "反相电弧",
        "electric lightning flash",
        "白色亮芯转黑色残影。以 start 控制落雷时刻。",
        "CrownStorm",
        [2],
        31
    ),
    item!(
        "cloud-charge",
        "带电积云",
        "scene mesh cloud smoke electric",
        "云内放电和烟雾遮挡保存在同一体积层。",
        "StormBank",
        [],
        42
    ),
    item!(
        "ion-bloom",
        "离子电爆",
        "scene mesh electric plasma fire",
        "炽热气团与电弧。宜留出高光余量。",
        "IonBloom",
        [],
        20
    ),
    item!(
        "crown",
        "蘑菇云",
        "smoke mushroom explosion",
        "快速膨胀的火球、抬升的烟柱和翻卷的云冠。",
        "Crown61",
        [0],
        23
    ),
    item!(
        "crown-mist",
        "长尾蘑菇云",
        "smoke mushroom mist",
        "保留后段的低密度雾化消散。",
        "Mist91",
        [0],
        39
    ),
    item!(
        "shock-fragments",
        "地面碎屑",
        "particles debris burst",
        "用初速和重力控制散落。",
        "CrownStorm",
        [3],
        10
    ),
    item!(
        "afterglow",
        "冷色余电",
        "particles electric cold",
        "细小电荷粒子，适合在主闪之后出现。",
        "CrownStorm",
        [4],
        31
    ),
    item!(
        "jets",
        "三向喷流",
        "emitters jets fire",
        "注入当前主流体，共享速度场。须开启主层烟火。",
        "EmberDrift",
        [1, 2, 3],
        11
    ),
    item!(
        "embers",
        "火星与余烬",
        "particles sparks embers",
        "向外爆发的碎火与缓慢跟随烟流的余烬。",
        "EmberDrift",
        [4, 5],
        16
    ),
    item!(
        "orb",
        "超时空球",
        "orb chrono field",
        "带侵蚀的半球护罩。可叠加细粒子。",
        "ChronoOrb",
        [0],
        35
    ),
    item!(
        "orbit",
        "环绕星尘",
        "particles orbit swirl",
        "循环粒子和细丝。旋转随轨道，光照固定。",
        "Vortex",
        [3, 4, 5],
        9
    ),
    item!(
        "sparks",
        "飞溅火星",
        "particles sparks",
        "标准程序化粒子，适合配合开火。",
        "particles",
        [1],
        8
    ),
    item!(
        "trail",
        "彗星尾迹",
        "particles trail",
        "单独控制寿命、颜色、轨迹和衰减。",
        "trail",
        [1],
        18
    ),
    item!(
        "jet",
        "共享喷口",
        "emitter jet fire",
        "独立位置和速度，可再用 procedural_apply 驱动。",
        "jet",
        [1],
        8
    ),
    item!(
        "plume",
        "翻滚浓烟",
        "smoke plume",
        "独立体积烟雾，适合延迟数帧叠加。",
        "smoke",
        [1],
        25
    ),
    item!(
        "flame",
        "独立火焰",
        "fire flames",
        "单独火舌层，适合与烟分开调色。",
        "fire",
        [1],
        10
    ),
    item!(
        "scene-embers",
        "多源爆燃",
        "scene fire jets",
        "完整工程，包含三个发射源、粒子与冲击波。",
        "EmberDrift",
        [],
        14
    ),
    item!(
        "scene-storm",
        "雷暴蘑菇云",
        "scene electric mushroom",
        "完整工程，包含内外电弧、白烟与落尘。",
        "CrownStorm",
        [],
        33
    ),
    item!(
        "scene-chrono",
        "超时空穹顶",
        "scene orb chrono",
        "完整节点图、遮罩和电光。",
        "ChronoGate",
        [],
        35
    ),
    item!(
        "scene-vortex",
        "离子漩涡",
        "scene particles vortex loop",
        "完整循环工程，八层粒子及合成设置。",
        "Vortex",
        [],
        9
    ),
    item!(
        "scene-muzzle8",
        "炮口烈焰 · 八面",
        "scene studio3 muzzle shot fire directions",
        "绘制八面固定光照的炮口焰，七个独立喷口加短促的火星。",
        "Muzzle8",
        [],
        3
    ),
    item!(
        "scene-cinder",
        "赤砂爆燃",
        "scene studio3 explosion fire smoke jets",
        "八支放射火舌和碎片转成上浮的烟团，保留尾帧淡出。",
        "Cinder",
        [],
        9
    ),
    item!(
        "scene-vapor7",
        "腾空白烟 · 独立七帧",
        "scene studio3 smoke vapor shock wave",
        "独立的白色汽环在七帧内升起和散开，导出区间 0 到 6。",
        "Vapor7",
        [],
        2
    ),
    item!(
        "scene-jade",
        "青萤环流",
        "scene studio3 plasma electric field particles",
        "环形体积场驱动青色离子涡流，边缘带分叉电弧。",
        "Jade",
        [],
        17
    ),
    item!(
        "scene-shift",
        "极夜折跃场",
        "scene studio3 orb chrono time electric",
        "紫蓝穹顶和场强脉冲，85 帧，覆盖峰值在第 35 帧。",
        "Shift",
        [],
        35
    ),
];

impl Builtin {
    pub(super) fn load(&self) -> Res<Pack> {
        let mut p = match self.source {
            "Crown61" | "Mist91" | "IonBloom" | "StormBank" | "ChronoOrb" | "GroundSurge"
            | "WhiteSurge" | "Muzzle8" | "Cinder" | "Vapor7" | "Jade" | "Shift" => {
                let data = match self.source {
                    "Muzzle8" => include_str!("../../../examples/Studio3/Muzzle8.json"),
                    "Cinder" => include_str!("../../../examples/Studio3/Cinder.json"),
                    "Vapor7" => include_str!("../../../examples/Studio3/Vapor7.json"),
                    "Jade" => include_str!("../../../examples/Studio3/Jade.json"),
                    "Shift" => include_str!("../../../examples/Studio3/Shift.json"),
                    "Crown61" => include_str!("../../../examples/Crown61.json"),
                    "Mist91" => include_str!("../../../examples/Mist91.json"),
                    "IonBloom" => include_str!("../../../examples/IonBloom.json"),
                    "StormBank" => include_str!("../../../examples/StormBank.json"),
                    "ChronoOrb" => include_str!("../../../examples/ChronoOrb.json"),
                    "GroundSurge" => include_str!("../../../examples/GroundSurge.json"),
                    _ => include_str!("../../../examples/WhiteSurge.json"),
                };
                serde_json::from_str::<Project>(data)
                    .map_err(err)?
                    .upgrade()
            }
            "jet" | "particles" | "trail" | "smoke" | "fire" => {
                let mut p = Project::preset(0);
                p.add_layer(self.source, 0)?;
                p
            }
            id => crate::gallery::ITEMS
                .iter()
                .find(|i| i.id == id)
                .ok_or("Missing scene")?
                .project()?,
        };
        if self.id == "vapor7" {
            let l = p.stack.layer_mut(1).unwrap();
            l.strip.end = Some(6);
            // F3..9 are seven visible source frames. The last key leaves a
            // faint wisp instead of wasting one slot on a transparent hold.
            l.strip.start = 0;
            l.strip.trim = 3;
            l.strip.fade_out = 0;
            l.strip.speed = 1.;
            l.strip.pose.position = [0., 0.35, 0.];
            l.strip.pose.scale = 1.;
            l.strip.pose.gain = 0.973;
            l.strip.pose.opacity = 0.82;
            let Content::Effect(q) = &mut l.content else {
                return Err("Missing white vapor layer".into());
            };
            q.fx.duration = 11;
            q.fx.radius = 0.744;
            q.fx.width = 0.44;
            q.fx.intensity = 0.78;
            q.fx.vapor_lift = 0.515;
            for (key, points) in [
                ("fx.vapor_lift", &[(3, 7), (4, 38), (6, 88), (9, 112)][..]),
                (
                    "fx.radius",
                    &[(3, 33), (4, 72), (5, 90), (6, 99), (7, 104), (9, 110)],
                ),
                (
                    "fx.intensity",
                    &[(3, 78), (5, 100), (6, 103), (7, 90), (8, 62), (9, 26)],
                ),
            ] {
                let axis = spec::PARAMS
                    .iter()
                    .position(|n| *n == key)
                    .ok_or("Missing vapor control")?;
                q.curves[axis] = crate::animation::Track::shape(points);
            }
        }
        Pack::build(
            self.id.to_owned(),
            self.title.to_owned(),
            self.tags.split_whitespace().map(str::to_owned).collect(),
            self.description.to_owned(),
            p,
            self.selection.to_vec(),
            self.focus,
            true,
        )
    }
}
