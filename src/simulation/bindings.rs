// SPDX-License-Identifier: GPL-3.0-only
//! The displayed mesh is slot zero. Logical references follow the asset when
//! that selection changes. A caller may still explicitly replace the mesh.
use super::*;
use crate::{colliders, mesh};

impl System {
    fn map_slots(&mut self, reindex: impl Fn(&mut usize)) {
        for e in &mut self.emitters {
            if e.shape == Shape::Mesh {
                reindex(&mut e.mesh);
            }
            for r in &mut e.renderers {
                if let Some(i) = &mut r.mesh {
                    reindex(i);
                }
            }
        }
        for c in &mut self.colliders {
            if c.shape == colliders::Shape::Mesh {
                reindex(&mut c.mesh);
            }
        }
    }
    fn uses(&self, slot: usize) -> bool {
        self.emitters.iter().any(|e| {
            e.shape == Shape::Mesh && e.mesh == slot
                || e.renderers.iter().any(|r| r.mesh == Some(slot))
        }) || self
            .colliders
            .iter()
            .any(|c| c.shape == colliders::Shape::Mesh && c.mesh == slot)
    }
    pub(crate) fn check_bindings(&self, p: &Project) -> Res<()> {
        let mut marks = std::collections::HashMap::new();
        let mut check = |target: &str, frame: usize| -> Res<()> {
            if target.is_empty() {
                return Ok(());
            }
            let data = match marks.entry(frame) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    e.insert(crate::bench::world_markers(p, frame)?)
                }
            };
            if !data.contains_key(target) {
                return Err(format!("找不到场景挂点 {target}。请更换绑定或保留原模型。"));
            }
            Ok(())
        };
        let meshes = p.scene.all().count();
        for e in &self.emitters {
            check(&e.marker, e.start)?;
            if e.shape == Shape::Mesh && e.mesh >= meshes {
                return Err(format!("Missing mesh slot {} for {}", e.mesh, e.name));
            }
            for r in &e.renderers {
                if let Some(i) = r.mesh
                    && i >= meshes
                {
                    return Err(format!("Missing mesh instance slot {i}"));
                }
                check(&r.target_marker, e.start)?;
                for (key, width) in r
                    .material
                    .attributes()
                    .into_iter()
                    .map(|k| (k, 1))
                    .chain([(&*r.target_attr, 3)])
                {
                    if key.is_empty() {
                        continue;
                    }
                    let actual = self.particle_width(key).ok_or_else(|| {
                        format!("{} references unknown renderer attribute {key}", e.name)
                    })?;
                    if actual != width {
                        return Err(format!(
                            "{} renderer needs {width} component(s) for {key}, found {actual}",
                            e.name
                        ));
                    }
                }
            }
        }
        for c in &self.colliders {
            if c.shape == colliders::Shape::Mesh && c.mesh >= meshes {
                return Err(format!("Missing collider mesh {}", c.mesh));
            }
            check(&c.marker, c.start)?;
        }
        Ok(())
    }
}

impl Project {
    pub(crate) fn check_bindings(&self) -> Res<()> {
        if let Some(s) = &self.simulation {
            s.check_bindings(self)?;
        }
        Ok(())
    }
    fn reorder_slots(&mut self, old: usize, new: usize) {
        if old == new {
            return;
        }
        if let Some(s) = &mut self.simulation
            && (s.uses(old) || s.uses(new))
        {
            Arc::make_mut(s).map_slots(|slot| {
                if *slot == old {
                    *slot = new
                } else if *slot == new {
                    *slot = old
                }
            });
        }
    }
    pub(crate) fn insert_mesh(&mut self, m: mesh::Collider, append: bool) -> Res<()> {
        let n = self.scene.all().count();
        self.scene.insert(m, append)?;
        if append {
            self.reorder_slots(0, n);
        }
        Ok(())
    }
    pub(crate) fn select_mesh(&mut self, slot: usize) -> Res<()> {
        self.scene.select(slot)?;
        self.reorder_slots(0, slot);
        Ok(())
    }
    pub(crate) fn remove_mesh(&mut self) -> Res<()> {
        if self.simulation.as_ref().is_some_and(|s| s.uses(0)) {
            return Err("当前网格仍用于发射、碰撞或渲染，请先解除粒子系统的引用。".into());
        }
        let last = self.scene.others.len();
        self.scene.remove();
        self.reorder_slots(0, last);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selecting_or_appending_never_swaps_bound_geometry() -> Res<()> {
        let mut p = Project::preset(0);
        let mut a = mesh::Mesh::load(std::path::Path::new("tests/wall.obj"), 30)?;
        a.base.offset = [0., 0.36, 0.];
        let mut b = a.clone();
        b.base.offset[2] = 0.37;
        p.insert_mesh(a, false)?;
        let s=serde_json::from_value::<System>(json!({
            "emitters":[{"name":"shell","shape":"mesh","mesh":0,"renderers":[{"kind":"mesh","mesh":0}]}],
            "colliders":[{"shape":"mesh","mesh":0}]
        })).unwrap();
        p.simulation = Some(Arc::new(s));
        fn slots(p: &Project) -> (usize, Option<usize>, usize) {
            let s = p.simulation.as_ref().unwrap();
            (
                s.emitters[0].mesh,
                s.emitters[0].renderers[0].mesh,
                s.colliders[0].mesh,
            )
        }
        fn distance(p: &Project) -> f32 {
            colliders::World::build(p, 1)
                .unwrap()
                .sample(Vec3::Z * 0.8)
                .0
        }
        let d = distance(&p);
        p.insert_mesh(b, true)?;
        assert_eq!(slots(&p), (1, Some(1), 1));
        assert_eq!(distance(&p), d);
        p.select_mesh(1)?;
        assert_eq!(slots(&p), (0, Some(0), 0));
        let before = p.clone();
        assert!(p.remove_mesh().is_err());
        assert!(p == before);
        p.select_mesh(1)?;
        p.remove_mesh()?;
        assert_eq!(slots(&p), (0, Some(0), 0));
        assert_eq!(distance(&p), d);
        p.check_bindings()?;
        p.scene.remove();
        assert!(p.check_bindings().is_err());
        Ok(())
    }
}
