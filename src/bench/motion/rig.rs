// SPDX-License-Identifier: GPL-3.0-only
//! Motion Desk's canonical chains and rest-space retargeting with two-link IK.
use super::*;
fn alias(s: &str) -> String {
    let short = s.rsplit(':').next().unwrap_or(s);
    let mut n = short
        .to_ascii_lowercase()
        .chars()
        .filter(|x| x.is_alphanumeric())
        .collect::<String>();
    if let Some(t) = n.strip_prefix("mixamorig") {
        n = t.trim_start_matches(|c: char| c.is_numeric()).to_string()
    }
    let label = match n.as_str() {
        "hips" | "bhips" | "hip" | "pelvis" => "pelvis",
        "spine" | "spine01" | "bspine" => "spine_01",
        "spine1" | "spine02" => "spine_02",
        "spine2" | "chest" | "bchest" | "spine03" | "upperchest" => "spine_03",
        "neck" | "neck01" | "bneck" => "neck_01",
        "head" | "bhead" => "Head",
        "root" => "root",
        _ => "",
    };
    if !label.is_empty() {
        return label.into();
    }
    for (side, long) in [("l", "left"), ("r", "right")] {
        let k = n
            .strip_prefix(long)
            .or_else(|| n.strip_suffix(long))
            .or_else(|| n.strip_suffix(side))
            .or_else(|| n.strip_prefix(side));
        if let Some(k) = k {
            let a = match k.trim_start_matches('b') {
                "clavicle" | "shoulder" => "clavicle",
                "upperarm" | "arm" => "upperarm",
                "lowerarm" | "forearm" => "lowerarm",
                "hand" | "wrist" => "hand",
                "upleg" | "thigh" | "upperleg" => "thigh",
                "leg" | "lowerleg" | "shin" | "calf" => "calf",
                "foot" | "ankle" => "foot",
                "toe" | "toebase" | "all" => "ball",
                _ => "",
            };
            if !a.is_empty() {
                return format!("{a}_{side}");
            }
        }
    }
    s.to_string()
}
fn rot(m: Mat4) -> Quat {
    let s = Vec3::new(m.x_axis.length(), m.y_axis.length(), m.z_axis.length());
    if s.min_element() < 1e-8 {
        Quat::IDENTITY
    } else {
        m.to_scale_rotation_translation().1.normalize()
    }
}
fn pos(m: Mat4) -> Vec3 {
    m.w_axis.truncate()
}
impl Rig {
    pub fn identify(&mut self) {
        for &i in &self.order {
            if self.bones.contains(&i) {
                self.map.entry(alias(&self.names[i])).or_insert(i);
            }
        }
        let pt = |i: usize| pos(self.bind[i]);
        let mut hi = Vec3::splat(-f32::MAX);
        let mut lo = Vec3::splat(f32::MAX);
        for &i in &self.bones {
            lo = lo.min(pt(i));
            hi = hi.max(pt(i))
        }
        for mesh in &self.geometry {
            for v in &mesh.vertices {
                let (k, inv) = mesh.joints[v.indices[0]];
                let p = (self.bind[k] * inv).transform_point3(v.point);
                lo = lo.min(p);
                hi = hi.max(p)
            }
        }
        self.size = (hi.y - lo.y).max(0.001);
        self.center = (lo + hi) * 0.5;
        if !self.map.contains_key("pelvis") || !self.map.contains_key("upperarm_l") {
            let mut children = vec![vec![]; self.names.len()];
            for &i in &self.bones {
                if let Some(p) = self.parent[i] {
                    children[p].push(i)
                }
            }
            let chain = |mut k: usize| {
                let mut list = vec![k];
                while children[k].len() == 1 && list.len() < 25 {
                    k = children[k][0];
                    list.push(k)
                }
                list
            };
            let mut forks = (0..self.names.len())
                .filter(|i| children[*i].len() >= 3)
                .collect::<Vec<_>>();
            forks.sort_by(|i, j| pt(*i).y.total_cmp(&pt(*j).y));
            if let Some(&hip) = forks.iter().find(|&&i| {
                children[i]
                    .iter()
                    .filter(|&&j| pt(j).y < pt(i).y + self.size * 0.04)
                    .count()
                    >= 2
                    && children[i]
                        .iter()
                        .any(|&j| pt(j).y > pt(i).y + self.size * 0.018)
            }) {
                self.map.entry("pelvis".into()).or_insert(hip);
                let torso = chain(
                    *children[hip]
                        .iter()
                        .max_by(|a, b| pt(**a).y.total_cmp(&pt(**b).y))
                        .unwrap(),
                );
                let chest = *torso.last().unwrap();
                if children[chest].len() >= 3 {
                    let neck = chain(
                        *children[chest]
                            .iter()
                            .min_by(|a, b| {
                                (pt(**a).x - pt(chest).x)
                                    .abs()
                                    .total_cmp(&(pt(**b).x - pt(chest).x).abs())
                            })
                            .unwrap(),
                    );
                    for (k, b) in [
                        ("spine_01", torso[0]),
                        ("spine_03", chest),
                        ("neck_01", neck[0]),
                        ("Head", *neck.get(1).unwrap_or(&neck[0])),
                    ] {
                        self.map.entry(k.into()).or_insert(b);
                    }
                    for (s, sign) in [("l", 1.), ("r", -1.)] {
                        for (parent, skip, legs) in [(hip, torso[0], true), (chest, neck[0], false)]
                        {
                            let path = chain(
                                *children[parent]
                                    .iter()
                                    .filter(|&&i| i != skip)
                                    .max_by(|a, b| {
                                        (pt(**a).x * sign).total_cmp(&(pt(**b).x * sign))
                                    })
                                    .unwrap(),
                            );
                            let keys: &[&str] = if legs {
                                &["thigh", "calf", "foot", "ball"]
                            } else if path.len() >= 4 {
                                &["clavicle", "upperarm", "lowerarm", "hand"]
                            } else {
                                &["upperarm", "lowerarm", "hand"]
                            };
                            for (&k, &b) in keys.iter().zip(&path) {
                                self.map.entry(format!("{k}_{s}")).or_insert(b);
                            }
                        }
                    }
                }
            }
        }
        if let Some(&i) = self.map.get("pelvis") {
            self.center.x = pt(i).x;
            self.center.z = pt(i).z
        }
    }
    pub fn find(&self, name: &str) -> Option<usize> {
        self.map
            .get(name)
            .copied()
            .or_else(|| self.names.iter().position(|v| v.eq_ignore_ascii_case(name)))
            .or_else(|| self.map.get(&alias(name)).copied())
    }
    pub fn matrices(&self, p: &[Pose]) -> Vec<Mat4> {
        let mut world = vec![Mat4::IDENTITY; p.len()];
        for &id in &self.order {
            world[id] = self.parent[id].map_or(Mat4::IDENTITY, |i| world[i]) * p[id].local()
        }
        world
    }
    fn set_pos(&self, p: &mut [Pose], w: &[Mat4], i: usize, v: Vec3) {
        let local = self.parent[i].map_or(v, |j| w[j].inverse().transform_point3(v));
        if local.is_finite() {
            p[i].p = local
        }
    }
    fn aim(&self, p: &mut [Pose], w: &mut Vec<Mat4>, a: usize, b: usize, desired: Vec3) {
        let from = (pos(w[b]) - pos(w[a])).normalize_or_zero();
        let to = desired.normalize_or_zero();
        if from == Vec3::ZERO || to == Vec3::ZERO {
            return;
        }
        let parent = self.parent[a].map_or(Quat::IDENTITY, |j| rot(w[j]));
        p[a].q = (parent.inverse() * Quat::from_rotation_arc(from, to) * rot(w[a])).normalize();
        *w = self.matrices(p)
    }
    pub fn retarget(&self, s: &Rig, src: &[Pose]) -> Vec<Pose> {
        let mut p = self.rest.clone();
        let common = s.names.len() == self.names.len() && s.names == self.names;
        if common {
            return src.to_vec();
        }
        let same = s.map.len() >= 50
            && self.bones.len() == 66
            && s.find("pelvis") == self.find("pelvis")
            && self
                .bones
                .iter()
                .all(|i| s.names.get(*i) == Some(&self.names[*i]));
        if same {
            for &b in &self.bones {
                p[b] = src[b]
            }
            return p;
        }
        let sw = s.matrices(src);
        let mut w = self.bind.clone();
        let mut source = vec![None; self.names.len()];
        for (name, &id) in &self.map {
            if let Some(j) = s.find(name) {
                source[id] = Some(j)
            }
        }
        for &i in &self.order {
            let par = self.parent[i].map_or(Mat4::IDENTITY, |x| w[x]);
            if let Some(j) = source[i] {
                let delta = rot(sw[j]) * rot(s.bind[j]).inverse();
                p[i].q = (rot(par).inverse() * delta * rot(self.bind[i])).normalize();
                if self.map.get("pelvis") == Some(&i) {
                    let new = pos(self.bind[i])
                        + (pos(sw[j]) - pos(s.bind[j])) * (self.size / s.size).clamp(0.01, 100.);
                    self.set_pos(&mut p, &w, i, new);
                }
            }
            w[i] = par * p[i].local()
        }
        for side in ["l", "r"] {
            for (b, c) in [
                ("upperarm", "lowerarm"),
                ("lowerarm", "hand"),
                ("thigh", "calf"),
                ("calf", "foot"),
            ] {
                let (a, b) = (format!("{b}_{side}"), format!("{c}_{side}"));
                if let (Some(x), Some(y), Some(r), Some(t)) =
                    (self.find(&a), self.find(&b), s.find(&a), s.find(&b))
                {
                    self.aim(&mut p, &mut w, x, y, pos(sw[t]) - pos(sw[r]))
                }
            }
        }
        p
    }
    pub fn shift_root(&self, p: &mut [Pose], delta: Vec3) {
        let Some(i) = self.find("pelvis").or_else(|| self.find("root")) else {
            return;
        };
        let w = self.matrices(p);
        self.set_pos(p, &w, i, pos(w[i]) + delta)
    }
    pub fn pin(
        &self,
        p: &mut [Pose],
        end: usize,
        goal: Vec3,
        pole: Option<Vec3>,
        lock: Option<Quat>,
    ) -> Res<f32> {
        let b = self.parent[end].ok_or("IK 末端没有父骨")?;
        let a = self.parent[b].ok_or("需要三节骨链")?;
        let mut w = self.matrices(p);
        let orig = pos(w[a]);
        let axis = (goal - orig).normalize_or_zero();
        let u = pos(w[b]).distance(orig);
        let v = pos(w[end]).distance(pos(w[b]));
        if u.min(v) < 1e-7 || axis == Vec3::ZERO {
            return Err("IK 目标或链长度无效".into());
        }
        let d = (goal - orig).length().clamp((u - v).abs() + 1e-8, u + v);
        let x = (u * u - v * v + d * d) / (2. * d);
        let h = (u * u - x * x).max(0.).sqrt();
        let ref_pos = pole.unwrap_or(pos(w[b])) - orig;
        let mut bend = ref_pos - axis * axis.dot(ref_pos);
        if bend.length() < self.size * 1e-4 {
            bend = Vec3::Z - axis * axis.z;
            if bend.length_squared() < 1e-6 {
                bend = axis.any_orthonormal_vector()
            }
        }
        self.aim(p, &mut w, a, b, axis * x + bend.normalize() * h);
        let remain = goal - pos(w[b]);
        self.aim(p, &mut w, b, end, remain);
        if let Some(q) = lock {
            p[end].q = (rot(w[b]).inverse() * q).normalize()
        }
        Ok(pos(w[end]).distance(goal))
    }
}
