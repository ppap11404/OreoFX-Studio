// SPDX-License-Identifier: GPL-3.0-only
//! Fingerprint the inputs actually consumed by the solver, not the project file.
//! K[t] includes K[t-1]. A delayed jet or curve edit only invalidates the suffix
//! starting where its evaluated values first change (including interpolation).
use crate::project::{Project, STAGE_WORDS};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

pub(super) type Key = [u8; 32];

pub(super) fn basis(grid: u32, adapter: &str) -> Key {
    let mut h = Sha256::new();
    h.update(b"Oreo Workbench full-state cache v10.0");
    h.update(grid.to_le_bytes());
    h.update(adapter.as_bytes());
    h.update(include_bytes!("../../volume.wgsl"));
    h.update(include_bytes!("../solver.wgsl"));
    h.update(include_bytes!("../../procedural.wgsl"));
    h.finalize().into()
}

#[derive(Default, Clone)]
pub(super) struct Chain {
    pub(super) steps: Vec<Key>,
    // The corresponding Project keeps all geometry allocations alive. Pointers
    // are only an in-memory memoization key and never part of a persistent ID.
    mesh: HashMap<usize, Key>,
}

impl Chain {
    pub(super) fn step(&mut self, basis: Key, p: &Project, i: usize, w: &[[f32; 4]]) -> Key {
        debug_assert_eq!(self.steps.len(), i);
        let mut h = Sha256::new();
        h.update(self.steps.last().copied().unwrap_or(basis));
        h.update((i as u32).to_le_bytes());
        if let Some(solids)=crate::colliders::Obstacles::gas(p){
            h.update(b"gas-obstacles-v1");
            h.update(solids.stamp());
        }
        if let Some(signature) = crate::field::gas_signature(p) {
            h.update(b"channels-v1");
            h.update(signature);
        }
        if let Some(link) = &p.exchange {
            h.update(b"coupled-v2");
            h.update((link.options.grid as u32).to_le_bytes());
            h.update(link.signature(i));
            h.update(bytemuck::bytes_of(&[
                link.options.steam,
                link.options.quench,
                link.options.impulse,
            ]));
        }
        let channel =
            |h: &mut Sha256, values: &[f32]| h.update(bytemuck::cast_slice::<f32, u8>(values));
        let words = |h: &mut Sha256, values: &[[f32; 4]]| {
            h.update(bytemuck::cast_slice::<[f32; 4], u8>(values))
        };
        // Match Settings in volume.wgsl. Omit the camera, look development,
        // output size and post-processing. Include the evaluated source tips.
        channel(&mut h, &[w[0][2], w[5][3], w[9][0], w[9][1], w[9][3]]);
        channel(&mut h, &w[1]);
        let detail = 11 + 3 * STAGE_WORDS;
        if w[detail+2][2] > 1. {
            h.update(b"rising-cap-1");
            channel(&mut h,&[w[9][2],w[detail+2][3]]);
        }
        channel(&mut h, &[w[11][3], w[detail][3]]);
        for stage in w[11..detail].chunks_exact(STAGE_WORDS) {
            let on = (0.0..14.).contains(&stage[0][0]) && stage[0][1] > 0.;
            h.update([on as u8]);
            if on {
                channel(&mut h, &[w[5][1], w[5][2], w[detail][0]]);
                words(&mut h, stage);
            }
        }
        words(&mut h, &w[detail + 4..detail + 7]);
        channel(&mut h, &w[detail + 7][..3]);
        channel(&mut h, &w[detail + 8][..3]);
        let proc_at = w.len() - crate::procedural::WORDS;
        let solver = detail + 13;
        channel(&mut h, &w[solver + 2][1..]);
        channel(&mut h, &w[solver]); // RK transport, vorticity, oxygen mixing
        words(&mut h, &w[solver + 6..solver + 8]); // CFL, adaptive front, turbulence and fuel kinetics
        // Changing the incident light, detail or empty space acceleration
        // must not invalidate a single checkpoint.
        words(&mut h, &w[solver + crate::fluid::SOLVER_WORDS..proc_at]);
        h.update([(w[proc_at][3] > 0.) as u8]);
        if w[proc_at][3] > 0. {
            words(&mut h, &w[proc_at..]);
            words(&mut h, &crate::procedural::lattice(p, i));
        }
        for item in p.scene.enabled() {
            let pose = item.pose(i);
            h.update([item.fill as u8, item.role as u8]);
            channel(&mut h, &[pose.scale, pose.power]);
            channel(&mut h, &pose.offset);
            channel(&mut h, &pose.rotation);
            let geometry = item.geometry(i, p.fps);
            let key = self
                .mesh
                .entry(std::ptr::from_ref(geometry) as usize)
                .or_insert_with(|| {
                    let mut m = Sha256::new();
                    m.update((geometry.vertices.len() as u64).to_le_bytes());
                    m.update(bytemuck::cast_slice::<_, u8>(&geometry.vertices));
                    m.update(bytemuck::cast_slice::<_, u8>(&geometry.faces));
                    m.finalize().into()
                });
            h.update(*key);
        }
        let key = h.finalize().into();
        self.steps.push(key);
        key
    }

    pub(super) fn through(
        &mut self,
        basis: Key,
        p: &Project,
        n: usize,
        active: &mut dyn FnMut() -> bool,
    ) -> Result<(), String> {
        for i in self.steps.len()..n {
            if i % 64 == 63 && !active() {
                return Err("已取消模拟".into());
            }
            self.step(basis, p, i, &p.evaluated(i).uniforms(i, 0));
        }
        Ok(())
    }
    // If an equal Project used a different Arc, don't keep memoization keys
    // for geometry allocations that might have been released.
    pub(super) fn rebind(&mut self) {
        self.mesh.clear();
    }
}
