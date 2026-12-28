// SPDX-License-Identifier: GPL-3.0-only
//! Portable, baked GLB, MotionDesk/1 and Character Studio-compatible BVH.
use super::*;
use std::fmt::Write;
pub(in crate::bench) fn append(
    doc: &mut Value,
    bin: &mut Vec<u8>,
    dims: usize,
    data: impl IntoIterator<Item = f32>,
) -> Res<usize> {
    while bin.len() % 4 != 0 {
        bin.push(0)
    }
    let begin = bin.len();
    for v in data {
        if !v.is_finite() {
            return Err("动作包含无效姿势".into());
        }
        bin.extend(v.to_le_bytes())
    }
    let length = bin.len() - begin;
    let views = doc["bufferViews"]
        .as_array_mut()
        .ok_or("GLB 缺少缓冲视图")?;
    let k = views.len();
    views.push(json!({"buffer":0,"byteOffset":begin,"byteLength":length}));
    let a = doc["accessors"].as_array_mut().ok_or("GLB 缺少访问器")?;
    a.push(json!({"bufferView":k,"componentType":5126,"type":match dims{1=>"SCALAR",3=>"VEC3",_=>"VEC4"},"count":length/(4*dims)}));
    Ok(a.len() - 1)
}
impl Actor {
    fn baked(&self) -> Res<Vec<Vec<Pose>>> {
        let (n, _) = self.duration()?;
        if self.model()?.rig.names.len() * n > 2_000_000 {
            return Err("请缩短动作，总采样超过 200 万个关节帧".into());
        }
        (0..n).map(|i| self.poses(i as f32)).collect()
    }
    pub fn glb(&self) -> Res<Vec<u8>> {
        bake(
            self.model.as_ref().map_or(MANNEQUIN, |f| f.data.0.as_ref()),
            &self.model()?.rig,
            &self.baked()?,
            self.duration()?.1,
            self.info()["clip"].as_str().unwrap_or("Motion"),
            true,
        )
    }
}
pub(in crate::bench) fn bake(
    raw: &[u8],
    rig: &Rig,
    poses: &[Vec<Pose>],
    fps: u16,
    name: &str,
    skin: bool,
) -> Res<Vec<u8>> {
    let (mut doc, bytes) = io::split(raw)?;
    let mut bin = bytes.to_vec();
    let n = poses.len();
    let input = append(&mut doc, &mut bin, 1, (0..n).map(|i| i as f32 / fps as f32))?;
    doc["accessors"][input]["min"] = json!([0]);
    doc["accessors"][input]["max"] = json!([(n - 1) as f32 / fps as f32]);
    let mut samplers = vec![];
    let mut channels = vec![];
    for k in 0..rig.names.len() {
        let rest = rig.rest[k];
        if (!skin || !rig.bones.contains(&k)) && poses.iter().all(|p| p[k] == rest) {
            continue;
        }
        if let Some(obj) = doc["nodes"][k].as_object_mut()
            && obj.remove("matrix").is_some()
        {
            obj.insert("translation".into(), json!(rest.p.to_array()));
            obj.insert("rotation".into(), json!(rest.q.to_array()));
            obj.insert("scale".into(), json!(rest.s.to_array()));
        }
        for path in ["rotation", "translation", "scale"] {
            let output = match path {
                "translation" => append(
                    &mut doc,
                    &mut bin,
                    3,
                    poses.iter().flat_map(|p| p[k].p.to_array()),
                )?,
                "scale" if poses.iter().all(|p| p[k].s == rest.s) => continue,
                "scale" => append(
                    &mut doc,
                    &mut bin,
                    3,
                    poses.iter().flat_map(|p| p[k].s.to_array()),
                )?,
                _ => {
                    let mut last = rest.q;
                    append(
                        &mut doc,
                        &mut bin,
                        4,
                        poses.iter().flat_map(|p| {
                            let mut q = p[k].q;
                            if last.dot(q) < 0. {
                                q = -q
                            }
                            last = q;
                            q.to_array()
                        }),
                    )?
                }
            };
            let s = samplers.len();
            samplers.push(json!({"input":input,"output":output,"interpolation":"LINEAR"}));
            channels.push(json!({"sampler":s,"target":{"node":k,"path":path}}))
        }
    }
    if channels.is_empty() {
        doc.as_object_mut().unwrap().remove("animations");
    } else {
        doc["animations"] =
            json!([{"name":name,"extras":{"oreoFps":fps},"samplers":samplers,"channels":channels}]);
    }
    finish(doc, bin)
}
pub(in crate::bench) fn finish(mut doc: Value, mut bin: Vec<u8>) -> Res<Vec<u8>> {
    while bin.len() % 4 != 0 {
        bin.push(0)
    }
    doc["buffers"][0]["byteLength"] = json!(bin.len());
    let mut data = serde_json::to_vec(&doc).map_err(|e| e.to_string())?;
    while data.len() % 4 != 0 {
        data.push(b' ')
    }
    let mut glb = b"glTF".to_vec();
    glb.extend(2u32.to_le_bytes());
    glb.extend(((28 + data.len() + bin.len()) as u32).to_le_bytes());
    for (id, v) in [(b"JSON", data), (b"BIN\0", bin)] {
        glb.extend((v.len() as u32).to_le_bytes());
        glb.extend(id);
        glb.extend(v)
    }
    Ok(glb)
}
impl Actor {
    pub fn desk(&self) -> Res<Vec<u8>> {
        let (length, fps) = self.duration()?;
        if length > 1200 || fps > 120 {
            return Err("Motion Desk 限制为 1200 帧和 120 fps，请改用 GLB".into());
        }
        let source = &base()?.rig;
        let target = &self.model()?.rig;
        let mut d = Desk {
            format: "MotionDesk/1".into(),
            name: self.info()["clip"].as_str().unwrap_or("Motion").to_string(),
            length,
            fps,
            interp: "linear".into(),
            tracks: Default::default(),
            locks: vec![],
            character: self.model.clone(),
        };
        for (f, p) in self.baked()?.iter().enumerate() {
            let src = source.retarget(target, p);
            for &id in &source.bones {
                d.tracks
                    .entry(source.names[id].clone())
                    .or_default()
                    .push((f + 1, src[id].desk()))
            }
        }
        serde_json::to_vec(&d).map_err(|e| e.to_string())
    }
    pub fn bvh(&self) -> Res<String> {
        let r = &self.model()?.rig;
        let (n, fps) = self.duration()?;
        let mut items: Vec<(String, usize, usize, Vec3, bool)> = vec![];
        let mut txt = String::from("HIERARCHY\r\n");
        let mut add = |name: &str, bone: &str, parent: usize| -> Res<()> {
            let id = bone
                .split(' ')
                .find_map(|s| r.find(s))
                .ok_or_else(|| format!("角色缺少 {name}"))?;
            let mut p = r.bind[id].w_axis.truncate();
            let fake = name.ends_with("Collar")
                && name.starts_with("Left")
                && r.find("upperarm_l") == Some(id)
                || name.ends_with("Collar")
                    && name.starts_with("Right")
                    && r.find("upperarm_r") == Some(id);
            if fake {
                p = p.lerp(items[parent].3, 0.42)
            }
            items.push((name.to_string(), id, parent, p, fake));
            Ok(())
        };
        add("Hips", "pelvis", 0)?;
        for (side, s, id) in [("Left", "l", 1), ("Right", "r", 4)] {
            add(&format!("{side}Hip"), &format!("thigh_{s}"), 0)?;
            add(&format!("{side}Knee"), &format!("calf_{s}"), id)?;
            add(&format!("{side}Ankle"), &format!("foot_{s}"), id + 1)?;
        }
        add("Chest", "spine_01 spine_02 spine_03", 0)?;
        add("Neck", "neck_01 spine_03", 7)?;
        add("Head", "Head", 8)?;
        for (side, s, id) in [("Left", "l", 10), ("Right", "r", 14)] {
            add(
                &format!("{side}Collar"),
                &format!("clavicle_{s} upperarm_{s}"),
                7,
            )?;
            for (j, (name, bone)) in [
                ("Shoulder", "upperarm"),
                ("Elbow", "lowerarm"),
                ("Wrist", "hand"),
            ]
            .iter()
            .enumerate()
            {
                add(&format!("{side}{name}"), &format!("{bone}_{s}"), id + j)?;
            }
        }
        let factor = 186. / r.size;
        fn triplet(v: Vec3) -> String {
            format!("{:.6} {:.6} {:.6}", v.x, v.y, v.z)
        }
        let mut stack = vec![];
        for (i, (label, _, parent, p, _)) in items.iter().enumerate() {
            while i > 0 && stack.last() != Some(parent) {
                stack.pop();
                writeln!(txt, "{}}}\r", "  ".repeat(stack.len())).unwrap()
            }
            let tab = "  ".repeat(stack.len());
            let head = if i == 0 { "ROOT" } else { "JOINT" };
            let channels = if i == 0 {
                "6 Xposition Yposition Zposition"
            } else {
                "3"
            };
            let v = (*p - items[*parent].3) * factor;
            let _ = write!(
                txt,
                "{tab}{head} {label}\r\n{tab}{{\r\n{tab}  OFFSET {}\r\n{tab}  CHANNELS {channels} Zrotation Xrotation Yrotation\r\n",
                triplet(v)
            );
            if items.get(i + 1).is_none_or(|a| a.2 != i) {
                let tail = if label == "Head" {
                    Vec3::Y * 19.
                } else if label.ends_with("Ankle") {
                    Vec3::new(0., -7., 13.)
                } else {
                    v.normalize_or_zero() * 10.
                };
                let _ = write!(
                    txt,
                    "{tab}  End Site\r\n{tab}  {{\r\n{tab}    OFFSET {}\r\n{tab}  }}\r\n",
                    triplet(tail)
                );
            }
            stack.push(i)
        }
        while stack.pop().is_some() {
            writeln!(txt, "{}}}\r", "  ".repeat(stack.len())).unwrap()
        }
        let _ = write!(
            txt,
            "MOTION\r\nFrames: {n}\r\nFrame Time: {:.9}\r\n",
            1. / fps as f64
        );
        let mut last = vec![Vec3::ZERO; items.len()];
        for (f, pose) in self.baked()?.iter().enumerate() {
            let m = r.matrices(pose);
            let mut turns = vec![Quat::IDENTITY; items.len()];
            txt.push_str(&triplet(m[items[0].1].w_axis.truncate() * factor));
            for (i, (_, b, parent, _, fake)) in items.iter().enumerate() {
                let q = if *fake {
                    turns[*parent]
                } else {
                    m[*b].to_scale_rotation_translation().1.normalize()
                        * r.bind[*b]
                            .to_scale_rotation_translation()
                            .1
                            .normalize()
                            .inverse()
                };
                let local = if i == 0 {
                    q
                } else {
                    turns[*parent].inverse() * q
                };
                turns[i] = q;
                let (z, x, y) = local.to_euler(glam::EulerRot::ZXY);
                let mut angles = Vec3::new(z, x, y) * (180. / std::f32::consts::PI);
                if f > 0 {
                    angles += ((last[i] - angles) / 360.).round() * 360.
                }
                last[i] = angles;
                if !angles.is_finite() {
                    return Err("无效 BVH 姿势".into());
                }
                txt.push(' ');
                txt.push_str(&triplet(angles));
            }
            txt.push_str("\r\n")
        }
        Ok(txt)
    }
    pub fn max_script(&self) -> Res<String> {
        let (n, fps) = self.duration()?;
        Ok(include_str!("../../../assets/motion/Convert.ms")
            .replace("__FPS__", &fps.to_string())
            .replace("__LAST__", &(n - 1).to_string()))
    }
}
