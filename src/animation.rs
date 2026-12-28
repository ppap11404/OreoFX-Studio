// SPDX-License-Identifier: GPL-3.0-only

//! Sorted sparse keys keep long timelines and undo snapshots compact.
use crate::project::{MAX_FRAMES, Project};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Default)]
pub enum Ease {
    #[default]
    Smooth,
    Linear,
    Hold,
    Bezier,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Key {
    pub frame: usize,
    pub percent: u16,
    pub ease: Ease,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handles: Option<[f32; 4]>,
}
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(try_from = "Vec<Key>", into = "Vec<Key>")]
pub struct Track(Vec<Key>);
pub const DEFAULT_BEZIER: [f32; 4] = [0.33, 0., 0.67, 1.];
fn valid_handles([a, b, c, d]: [f32; 4]) -> bool {
    (0.0..=1.).contains(&a)
        && (a..=1.).contains(&c)
        && (-2.0..=3.).contains(&b)
        && (-2.0..=3.).contains(&d)
}
pub fn bezier([x1, y1, x2, y2]: [f32; 4], t: f32) -> f32 {
    if t <= 0. || t >= 1. {
        return t.clamp(0., 1.);
    }
    let cubic = |u: f32, a: f32, b: f32| 3. * u * (1. - u) * (a * (1. - u) + b * u) + u * u * u;
    let (mut lo, mut hi) = (0., 1.);
    for _ in 0..17 {
        let u = (lo + hi) * 0.5;
        if cubic(u, x1, x2) < t {
            lo = u;
        } else {
            hi = u;
        }
    }
    cubic((lo + hi) * 0.5, y1, y2)
}
impl TryFrom<Vec<Key>> for Track {
    type Error = String;
    fn try_from(mut keys: Vec<Key>) -> Result<Self, String> {
        keys.sort_by_key(|k| k.frame);
        if keys.iter().any(|k| {
            k.frame >= MAX_FRAMES
                || k.percent > KEY_MAX
                || k.handles.is_some_and(|h| !valid_handles(h))
        }) || keys.windows(2).any(|pair| pair[0].frame == pair[1].frame)
        {
            return Err("关键帧越界或重复".into());
        }
        Ok(Self(keys))
    }
}
impl From<Track> for Vec<Key> {
    fn from(t: Track) -> Self {
        t.0
    }
}
impl Track {
    fn lookup(&self, f: usize) -> Result<usize, usize> {
        self.0.binary_search_by_key(&f, |k| k.frame)
    }
    pub fn has(&self, f: usize) -> bool {
        self.lookup(f).is_ok()
    }
    pub fn frames(&self) -> impl DoubleEndedIterator<Item = usize> + '_ {
        self.0.iter().map(|k| k.frame)
    }
    pub fn set(&mut self, f: usize, v: u16, ease: Ease) {
        let key = Key {
            frame: f,
            percent: v.min(KEY_MAX),
            ease,
            handles: self.lookup(f).ok().and_then(|i| self.0[i].handles),
        };
        match self.lookup(f) {
            Ok(i) => self.0[i] = key,
            Err(i) => self.0.insert(i, key),
        }
    }
    pub fn remove(&mut self, f: usize) {
        if let Ok(i) = self.lookup(f) {
            self.0.remove(i);
        }
    }
    pub fn ease(&self, f: usize) -> Ease {
        self.lookup(f).map_or(Ease::Smooth, |i| self.0[i].ease)
    }
    pub fn percent(&self, f: usize) -> u16 {
        self.lookup(f).map_or(0, |i| self.0[i].percent)
    }
    pub(crate) fn integral(&self, local: usize) -> f32 {
        if self.0.is_empty() {
            return local as f32;
        }
        // Each renderer or UI thread owns a small, bounded playback cache.
        thread_local! {
            static CACHED:std::cell::RefCell<std::collections::VecDeque<(Track,Vec<f32>)>>=const{std::cell::RefCell::new(std::collections::VecDeque::new())};
        }
        CACHED.with(|cell| {
            let mut entries = cell.borrow_mut();
            let pos = if let Some(idx) = entries.iter().position(|(key, _)| key == self) {
                idx
            } else {
                if entries.len() >= 32 {
                    entries.pop_front();
                }
                entries.push_back((self.clone(), vec![0.]));
                entries.len() - 1
            };
            let sums = &mut entries[pos].1;
            while sums.len() <= local {
                let k = sums.len() - 1;
                sums.push(sums[k] + self.sample(k as f32 + 0.5) * 0.01);
            }
            sums[local]
        })
    }
    pub fn sample(&self, f: f32) -> f32 {
        let n = self.0.partition_point(|k| k.frame as f32 <= f);
        if n == 0 {
            return self.0.first().map_or(100., |k| k.percent as f32);
        }
        let a = &self.0[n - 1];
        let Some(b) = self.0.get(n) else {
            return a.percent as f32;
        };
        let u = (f - a.frame as f32) / (b.frame - a.frame) as f32;
        (a.percent as f32
            + (b.percent as f32 - a.percent as f32)
                * match a.ease {
                    Ease::Linear => u,
                    Ease::Hold => 0.,
                    Ease::Smooth => u * u * (3. - 2. * u),
                    Ease::Bezier => bezier(a.handles.unwrap_or(DEFAULT_BEZIER), u),
                })
        .clamp(0., KEY_MAX as f32)
    }
    pub fn handles(&self, f: usize) -> [f32; 4] {
        self.lookup(f)
            .ok()
            .and_then(|i| self.0[i].handles)
            .unwrap_or(DEFAULT_BEZIER)
    }
    pub fn set_handles(&mut self, f: usize, h: [f32; 4]) -> Result<(), String> {
        let i = self.lookup(f).map_err(|_| "没有关键帧")?;
        if !valid_handles(h) {
            return Err("贝塞尔横向控制点需依次位于 0 到 1 之间，纵向范围为 -2 到 3".into());
        }
        self.0[i].ease = Ease::Bezier;
        self.0[i].handles = Some(h);
        Ok(())
    }
    pub fn keys(&self) -> &[Key] {
        &self.0
    }
    pub fn insert_key(&mut self, k: Key) {
        match self.lookup(k.frame) {
            Ok(i) => self.0[i] = k,
            Err(i) => self.0.insert(i, k),
        }
    }
    pub fn retime(
        &self,
        selected: &[usize],
        target: usize,
        factor: f32,
        delta: i32,
        length: usize,
        copy: bool,
    ) -> Result<(Self, Vec<usize>), String> {
        let mut list = self.clone();
        let mut block = Vec::new();
        for &at in selected {
            let i = self.lookup(at).map_err(|_| "关键帧不存在")?;
            block.push(self.0[i].clone());
        }
        if !copy {
            let chosen = selected
                .iter()
                .copied()
                .collect::<std::collections::BTreeSet<_>>();
            list.0.retain(|key| !chosen.contains(&key.frame));
        }
        let frames = list.paste(&block, target, factor, delta, length, false)?;
        Ok((list, frames))
    }
    pub fn paste(
        &mut self,
        keys: &[Key],
        target: usize,
        factor: f32,
        delta: i32,
        length: usize,
        replace: bool,
    ) -> Result<Vec<usize>, String> {
        let start = keys.iter().map(|k| k.frame).min().ok_or("请先选中关键帧")?;
        if !(0.001..=10000.).contains(&factor) {
            return Err("关键帧倍率超出范围".into());
        }
        let mut block = Vec::with_capacity(keys.len());
        let mut frames = std::collections::BTreeSet::new();
        for mut k in keys.iter().cloned() {
            k.frame = target.saturating_add(((k.frame - start) as f32 * factor).round() as usize);
            if k.frame >= length.min(MAX_FRAMES) {
                return Err("关键帧超出时间轴".into());
            }
            if (!replace && self.has(k.frame)) || !frames.insert(k.frame) {
                return Err("关键帧重叠，请扩大间距".into());
            }
            k.percent = (k.percent as i32)
                .saturating_add(delta)
                .clamp(0, KEY_MAX as i32) as u16;
            block.push(k);
        }
        if replace {
            self.0.retain(|k| !frames.contains(&k.frame));
        }
        self.0.extend(block);
        self.0.sort_unstable_by_key(|k| k.frame);
        Ok(frames.into_iter().collect())
    }
    pub fn stretched(&self, from: usize, to: usize) -> Self {
        let mut dst = Self::default();
        for mut k in self.0.iter().cloned() {
            k.frame = ((k.frame as f32 * to as f32 / from.max(1) as f32).round() as usize)
                .min(MAX_FRAMES - 1);
            dst.insert_key(k);
        }
        dst
    }
    pub fn shape(points: &[(usize, u16)]) -> Self {
        let mut t = Self::default();
        for &(i, v) in points {
            t.set(i, v, Ease::Smooth);
        }
        t
    }
}
pub const KEY_MAX: u16 = 1000;
pub const NAMES: [&str; 97] = [
    "火光",
    "烟量",
    "辉光",
    "火星数量",
    "拖尾长度",
    "波环亮度",
    "波环半径",
    "波环厚度",
    "火舌破碎",
    "烟团卷边",
    "细节强度",
    "烟雾受光",
    "镜头缩放",
    "水平角偏移",
    "喷发强度",
    "扩散",
    "升腾",
    "翻滚",
    "放射",
    "侧风偏移",
    "余热时长",
    "光源方位偏移",
    "自阴影",
    "俯角偏移",
    "垂直偏移",
    "粒径",
    "下坠",
    "波环持续帧数",
    "余烬亮度",
    "中焰亮度",
    "火芯亮度",
    "烟色亮度",
    "消散速度",
    "张角",
    "二段强度",
    "二段规模",
    "三段强度",
    "三段规模",
    "涡旋细节",
    "分支变化",
    "烟内透光",
    "暗部层次",
    "电流强度",
    "地面电环",
    "落地电弧",
    "球面游丝",
    "电环半径",
    "球心高度",
    "球体半径",
    "弧线粗细",
    "曲折程度",
    "分叉密度",
    "辉光强度",
    "跳动速率",
    "电弧组数",
    "电流颜色",
    "云内闪电",
    "烟雾遮挡",
    "云内透光",
    "白闪强度",
    "黑闪强度",
    "白烟抬升",
    "穹顶半径",
    "穹顶高度",
    "环流速度",
    "光丝密度",
    "光丝长度",
    "内核规模",
    "成束程度",
    "穹顶亮度",
    "外沿色",
    "光丝色",
    "内核色",
    "水平构图",
    "燃料供给",
    "初始温度",
    "燃烧速率",
    "冷却速率",
    "热膨胀",
    "局部湍流",
    "旋流强度",
    "影响半径",
    "中心 X",
    "中心 Y",
    "中心 Z",
    "风力 X",
    "风力 Y",
    "风力 Z",
    "细丝密度",
    "内部散射",
    "软阴影",
    "氧气供应",
    "平流修正",
    "涡量级联",
    "氧气混合",
    "多次散射",
    "细节重建",
];
pub const SIM: usize = 14;
pub type Curves = Vec<Track>;
// Existing embedded scenes store just the channels known at capture.
pub fn read_tracks<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Curves, D::Error> {
    let mut v = Curves::deserialize(d)?;
    if v.len() == 92 {
        v.resize_with(NAMES.len(), Track::default);
    }
    Ok(v)
}
pub fn tracks() -> Curves {
    vec![Track::default(); NAMES.len()]
}
pub fn simulation(i: usize) -> bool {
    (SIM..20).contains(&i)
        || (32..=39).contains(&i)
        || (74..=87).contains(&i)
        || (91..=94).contains(&i)
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Effects {
    pub wave: bool,
    #[serde(default)]
    pub vapor: bool,
    #[serde(default = "default_vapor_lift")]
    pub vapor_lift: f32,
    pub intensity: f32,
    pub radius: f32,
    pub width: f32,
    pub duration: u16,
    pub fan: f32,
    pub size: f32,
    pub trail: f32,
    pub gravity: f32,
    pub enabled: [bool; 2],
    pub delay: [usize; 2],
    pub gain: [f32; 2],
    pub scale: [f32; 2],
}
fn default_vapor_lift() -> f32 {
    0.8
}
impl Default for Effects {
    fn default() -> Self {
        Self {
            wave: false,
            vapor: false,
            vapor_lift: default_vapor_lift(),
            intensity: 0.76,
            radius: 0.78,
            width: 1.,
            duration: 16,
            fan: 1.,
            size: 1.,
            trail: 1.,
            gravity: 1.,
            enabled: [false, false],
            delay: [12, 24],
            gain: [0.9, 0.8],
            scale: [0.77, 0.58],
        }
    }
}
impl Effects {
    pub fn valid(&self) -> bool {
        (1..=180).contains(&self.duration)
            && (3..MAX_FRAMES - 1).contains(&self.delay[0])
            && (self.delay[0] + 1..MAX_FRAMES).contains(&self.delay[1])
            && self.gain.iter().all(|v| (0.01..=8.).contains(v))
            && self.scale.iter().all(|v| (0.06..=6.).contains(v))
            && [
                (self.vapor_lift, 0., 2.),
                (self.intensity, 0., 10.),
                (self.radius, 0.04, 6.5),
                (self.width, 0.05, 15.),
                (self.fan, 0.05, 6.),
                (self.size, 0.06, 15.),
                (self.trail, 0., 15.),
                (self.gravity, 0., 15.),
            ]
            .iter()
            .all(|&(v, a, b)| (a..=b).contains(&v))
    }
    pub fn stage(&self, n: usize) -> (usize, f32, f32) {
        if n == 0 {
            (0, 1., 1.)
        } else {
            (
                self.delay[n - 1] as usize,
                if self.enabled[n - 1] {
                    self.gain[n - 1]
                } else {
                    0.
                },
                self.scale[n - 1],
            )
        }
    }
}
impl Project {
    // Keep a short hold-key pulse on one bolt even when seeking backwards.
    // The camera, volume and appearance curves still advance each frame.
    pub fn flash_anchor(&self, frame: usize) -> usize {
        let white = &self.curves[59];
        if self.electric.white_flash <= 0.
            || (white.sample(frame as f32) == 0.
                && (self.electric.black_flash <= 0. || self.curves[60].sample(frame as f32) == 0.))
        {
            return frame;
        }
        (frame.saturating_sub(2)..=frame)
            .rev()
            .find(|&t| white.has(t) && white.percent(t) > 0 && white.ease(t) == Ease::Hold)
            .unwrap_or(frame)
    }
    pub fn evaluated(&self, frame: usize) -> Self {
        let mut p = self.clone();
        let k = |i: usize| self.curves[i].sample(frame as f32) * 0.01;
        p.fire *= k(0);
        p.smoke *= k(1);
        p.shading.glow *= k(2);
        p.shading.sparks *= k(3);
        p.fx.trail *= k(4);
        p.fx.intensity *= k(5);
        p.fx.radius *= k(6);
        p.fx.width *= k(7);
        p.fx.vapor_lift *= k(61);
        p.shading.breakup *= k(8);
        p.shading.billows *= k(9);
        p.detail *= k(10);
        p.light *= k(11);
        p.zoom = (p.zoom * k(12)).max(0.1);
        p.yaw += self.scene.angle() + (k(13) - 1.) * 180.;
        p.spread = (p.spread * k(15)).max(0.02);
        p.lift *= k(16);
        p.curl *= k(17);
        p.spikes *= k(18);
        p.wind += k(19) - 1.;
        p.shading.warmth = (p.shading.warmth * k(20)).max(0.05);
        p.shading.sun += (k(21) - 1.) * 180.;
        p.shading.shadow *= k(22);
        p.elevation = (p.elevation + (k(23) - 1.) * 90.).max(0.);
        p.offset += (k(24) - 1.) * 0.5;
        p.fx.size *= k(25);
        p.fx.gravity *= k(26);
        p.fx.duration = (p.fx.duration as f32 * k(27)).round().max(1.) as u16;
        let tint = |c: [u8; 3], i| c.map(|v| (v as f32 * k(i)).round() as u8);
        p.shading.ember = tint(p.shading.ember, 28);
        p.flame = tint(p.flame, 29);
        p.shading.core = tint(p.shading.core, 30);
        p.ash = tint(p.ash, 31);
        p.orb.radius *= k(62);
        p.orb.height *= k(63);
        p.orb.spin *= k(64);
        p.orb.density *= k(65);
        p.orb.streak *= k(66);
        p.orb.core *= k(67);
        p.orb.breakup *= k(68);
        p.orb.power *= k(69);
        p.orb.rim = tint(p.orb.rim, 70);
        p.orb.tint = tint(p.orb.tint, 71);
        p.orb.hot = tint(p.orb.hot, 72);
        p.pan += (k(73) - 1.) * 0.5;
        let v = &mut p.fluid;
        v.fuel *= k(74);
        v.heat *= k(75);
        v.burn *= k(76);
        v.cool *= k(77);
        v.expansion *= k(78);
        v.eddy *= k(79);
        v.swirl += k(80) - 1.;
        v.radius *= k(81);
        for i in 0..3 {
            v.center[i] += k(82 + i) - 1.;
            v.wind[i] += k(85 + i) - 1.;
        }
        v.micro *= k(88);
        v.bounce *= k(89);
        v.penumbra *= k(90);
        v.oxygen *= k(91);
        v.transport = (v.transport * k(92)).clamp(0., 1.);
        v.cascade = (v.cascade * k(93)).clamp(0., 2.);
        v.mixing = (v.mixing * k(94)).clamp(0., 2.);
        v.scattering = (v.scattering * k(95)).clamp(0., 2.);
        v.reconstruction = (v.reconstruction * k(96)).clamp(0., 2.);
        p.decay *= k(32);
        p.fx.fan *= k(33);
        for n in 0..2 {
            p.fx.gain[n] *= k(34 + 2 * n);
            p.fx.scale[n] = (p.fx.scale[n] * k(35 + 2 * n)).max(0.01);
        }
        p.vortex *= k(38);
        p.variation *= k(39);
        p.scatter *= k(40);
        p.depth *= k(41);
        let anchor = self.flash_anchor(frame);
        let bolt = |i: usize| self.curves[i].sample(anchor as f32) * 0.01;
        p.electric.power *= bolt(42);
        p.electric.ring *= bolt(43);
        p.electric.radial *= bolt(44);
        p.electric.shell *= bolt(45);
        p.electric.radius *= bolt(46);
        p.electric.height *= bolt(47);
        p.electric.shell_radius *= bolt(48);
        p.electric.width *= bolt(49);
        p.electric.roughness *= bolt(50);
        p.electric.branches *= bolt(51);
        p.electric.glow *= k(52);
        p.electric.speed *= bolt(53);
        p.electric.count *= bolt(54);
        p.electric.color = tint(p.electric.color, 55);
        p.electric.cloud *= bolt(56);
        p.electric.occlusion *= k(57);
        p.electric.scatter *= k(58);
        p.electric.white_flash = (p.electric.white_flash * k(59)).min(1.);
        p.electric.black_flash = (p.electric.black_flash * k(60)).min(1.);
        p
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interpolation_and_io() {
        let mut t = Track::default();
        assert_eq!(t.sample(8.), 100.);
        t.set(4, 0, Ease::Hold);
        t.set(12, 200, Ease::Linear);
        t.set(20, 0, Ease::Smooth);
        t.set(28, 128, Ease::Smooth);
        for (x, y) in [
            (0., 0.),
            (11.99, 0.),
            (12., 200.),
            (14., 150.),
            (22., 20.),
            (59., 128.),
        ] {
            assert_eq!(t.sample(x), y);
        }
        let raw = serde_json::to_string(&t).unwrap();
        assert_eq!(t, serde_json::from_str(&raw).unwrap());
        for bad in [
            raw.replace("28,", &format!("{MAX_FRAMES},")),
            raw.replace("28,", "20,"),
            raw.replace("200", "1001"),
        ] {
            assert!(serde_json::from_str::<Track>(&bad).is_err());
        }
    }
    #[test]
    fn cache_and_stages() {
        let p = Project::default();
        for i in 0..NAMES.len() {
            let mut b = p.clone();
            b.curves[i].set(33, 0, Ease::Linear);
            assert_eq!(p.same_simulation(&b), !simulation(i));
        }
        let mut b = p.clone();
        b.fx.delay = [20, 12];
        assert!(!b.valid());
        b.fx.delay = [12, 25];
        assert!(!p.same_simulation(&b));
    }
}
