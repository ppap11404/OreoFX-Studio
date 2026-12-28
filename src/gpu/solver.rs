// SPDX-License-Identifier: GPL-3.0-only
//! Validate the actual device limits before building a high-resolution solver.
use super::cache::budget;
use wgpu::Limits;

pub(super) fn limits(grid: u32, available: &Limits) -> Result<Limits, String> {
    // Pressure, divergence and the readback of one packed VDB channel
    // are each 512 MiB at 512³. Check *both* buffer limits; increasing
    // max_storage_buffer_binding_size alone leaves max_buffer_size at 256 MiB.
    let size = u64::from(grid).pow(3) * 4;
    if grid > available.max_texture_dimension_3d {
        return Err(format!("显卡不支持 {grid}³ 的三维纹理，请降低模拟精度"));
    }
    if size > available.max_storage_buffer_binding_size || size > available.max_buffer_size {
        return Err(format!(
            "{grid}³ 需要单个 {} MiB 存储缓冲，当前显卡最多支持 {} MiB，请降低模拟精度",
            size / budget::MIB,
            available
                .max_storage_buffer_binding_size
                .min(available.max_buffer_size)
                / budget::MIB,
        ));
    }
    let mut limits = Limits::default();
    limits.max_storage_buffer_binding_size = limits.max_storage_buffer_binding_size.max(size);
    limits.max_buffer_size = limits.max_buffer_size.max(size);
    Ok(limits)
}

pub(super) fn large_grid(
    grid: u32,
    pending: usize,
    memory: Option<budget::Memory>,
) -> Result<(), String> {
    // An unknown adapter budget must never turn a 13+ GiB request into
    // an unbounded allocation. Smaller grids keep the normal wgpu fallback.
    let memory = memory
        .filter(|m| m.budget_mib > 0)
        .ok_or_else(|| format!("无法查询显卡可用显存，{grid}³ 需要显存预算，请改用较低精度"))?;
    let budget = memory.cap(0).min(memory.dedicated_mib);
    budget::Plan::shared(grid, true, budget, pending)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{gpu::Gpu, project::Project};

    fn plume() -> Project {
        let mut p = Project::preset(0);
        p.grid = 128;
        p.size = 256;
        p.fx.wave = false;
        p.shading.show_sparks = false;
        p.fluid.advanced = true;
        p
    }

    #[test]
    fn high_grid_preflight() {
        let mut adapter = Limits::default();
        assert!(limits(512, &adapter).is_err());
        adapter.max_storage_buffer_binding_size = 512 * budget::MIB;
        assert!(limits(512, &adapter).is_err());
        adapter.max_buffer_size = 512 * budget::MIB;
        let requested = limits(512, &adapter).unwrap();
        assert_eq!(requested.max_buffer_size, 512 * budget::MIB);
        assert_eq!(requested.max_storage_buffer_binding_size, 512 * budget::MIB);
        adapter.max_texture_dimension_3d = 256;
        assert!(limits(512, &adapter).is_err());
        let mut gpu = budget::Memory {
            budget_mib: 20000,
            used_mib: 500,
            dedicated_mib: 24576,
        };
        assert!(large_grid(512, 0, None).is_err());
        assert!(large_grid(512, 0, Some(gpu)).is_ok());
        assert!(large_grid(512, 1, Some(gpu)).is_err());
        gpu.used_mib = 9000;
        assert!(large_grid(512, 0, Some(gpu)).is_err());
        gpu.used_mib = 0;
        gpu.dedicated_mib = 8192;
        assert!(large_grid(512, 0, Some(gpu)).is_err());
    }

    #[test]
    fn solver_controls_are_bounded_and_cache_safe() {
        let p = plume();
        assert!(p.valid());
        assert_eq!(p.uniforms(1, 128).len(), crate::project::UNIFORM_WORDS);
        let mut q = p.clone();
        q.fluid.scattering = 0.;
        q.fluid.sparse = false;
        q.fluid.reconstruction = 2.;
        assert!(q.valid() && p.same_simulation(&q));
        q.fluid.transport = 0.;
        assert!(!p.same_simulation(&q));
        q.fluid.transport = 1.1;
        assert!(!q.valid());
        q = p.clone();
        q.fluid.mixing = f32::NAN;
        assert!(!q.valid());
        q = p.clone();
        q.fluid.cascade = -0.1;
        assert!(!q.valid());
        let mut classic = Project::default();
        assert!(!classic.fluid.advanced);
        let other = classic.clone();
        classic.fluid.mixing = 2.;
        classic.fluid.cascade = 0.;
        assert!(classic.same_simulation(&other));
        assert_eq!(classic.uniforms(3, 192), other.uniforms(3, 192));
    }

    #[test]
    #[ignore = "GPU"]
    fn sparse_pulse_keeps_more_contrast_with_compensation() -> Result<(), String> {
        use crate::layers::Content;
        let gpu = Gpu::new(128)?;
        let mut p = plume();
        p.decay = 0.1;
        p.wind = 0.43;
        p.lift = 0.;
        p.curl = 0.;
        p.fluid.jets_only = true;
        let id = p.add_layer("jet", 0)?;
        let layer = p.stack.layer_mut(id).unwrap();
        layer.strip.end = Some(0);
        let Content::Jet(jet) = &mut layer.content else {
            unreachable!()
        };
        jet.radius = 0.09;
        jet.velocity = [0.019, 0.023, 0.];
        jet.heat = 0.;
        jet.fuel = 0.;
        jet.turbulence = 0.;
        jet.swirl = 0.;
        assert!(p.valid());
        // A one-frame cold, isolated pulse exposes numerical diffusion.
        // The packed density uses sqrt companding. Compare its normalized
        // second moment so an overall density gain cannot hide blurring.
        let concentration = |transport: f32| -> Result<f64, String> {
            let mut q = p.clone();
            q.fluid.transport = transport;
            let snap = gpu.snapshot(&q, 18, || true)?;
            let mut sum = 0.;
            let mut moment = 0.;
            for pixel in snap.packed.chunks_exact(4) {
                let d = (f64::from(pixel[0]) / 255.).powi(2);
                sum += d;
                moment += d * d;
            }
            Ok(moment / (sum * sum))
        };
        let linear = concentration(0.)?;
        let corrected = concentration(1.)?;
        eprintln!("Cold pulse concentration: linear {linear:.6}, BFECC {corrected:.6}");
        assert!(linear > 0. && corrected > linear);
        Ok(())
    }

    #[test]
    #[ignore = "GPU"]
    fn excessive_parallel_budget_is_refused_before_allocating() -> Result<(), String> {
        use crate::gpu::{Pool, cache::Config};
        let mut p = plume();
        p.grid = 512;
        p.add_layer("smoke", 2)?;
        let pool = Pool::default();
        let mut slot = pool.acquire();
        pool.configure(
            &mut slot,
            std::path::Path::new("."),
            Config {
                vram_mib: 16_000,
                ..Default::default()
            },
        )?;
        let estimate = pool.render_estimate(None, &p, 0, 12);
        assert_eq!(estimate["fits"], false);
        assert_eq!(estimate["vram_mib"]["minimum"], 25_612);
        assert!(pool.create_for(&p).is_err());
        assert!(slot.is_none());
        Ok(())
    }

    #[test]
    #[ignore = "GPU"]
    fn sparse_relighting_and_seek() -> Result<(), String> {
        let gpu = Gpu::new(128)?;
        let mut p = plume();
        assert!(gpu.frame_checked(&p, 11, 192, || false).is_err());
        let original = gpu.frame(&p, 17, 192)?;
        assert!(original.chunks_exact(4).any(|px| px[3] > 64));
        let ready = gpu.cached_frames(&p);
        for (yaw, pitch) in [(0., 30.), (90., 0.), (180., 12.), (243., 78.)] {
            let mut q = p.clone();
            q.yaw = yaw;
            q.elevation = pitch;
            for light in [0., 1.] {
                q.fluid.scattering = light;
                q.fluid.sparse = false;
                let dense = gpu.frame(&q, 17, 192)?;
                q.fluid.sparse = true;
                let sparse = gpu.frame(&q, 17, 192)?;
                let changed = dense.iter().zip(&sparse).filter(|(a, b)| a != b).count();
                assert_eq!(
                    changed, 0,
                    "empty bricks changed the ray lattice at {yaw}/{pitch}"
                );
                assert_eq!(gpu.cached_frames(&q), ready);
            }
        }
        for mode in 0..2 {
            let mut q = p.clone();
            if mode == 0 {
                q.fluid.scattering = 0.;
            } else {
                q.fluid.reconstruction = 0.;
            }
            assert!(gpu.frame(&q, 17, 192)? != original);
            assert_eq!(gpu.cached_frames(&q), ready);
        }
        // Return through an exact F15 checkpoint after another simulation.
        p.fluid.mixing = 0.;
        assert!(gpu.frame(&p, 17, 192)? != original);
        p.fluid.mixing = 1.;
        let rewind = gpu.frame(&p, 17, 192)?;
        assert!(rewind == original, "restored oxygen/thermal state diverged");
        gpu.clear_cache();
        assert!(gpu.frame(&p, 17, 192)? == original);
        Ok(())
    }

    #[test]
    #[ignore = "GPU"]
    fn reaction_and_transport_reach_simulated_fields() -> Result<(), String> {
        let gpu = Gpu::new(128)?;
        let p = plume();
        let at = 15;
        let original = gpu.snapshot(&p, at, || true)?;
        let total =
            |b: &[u8], c: usize| -> u64 { b.chunks_exact(4).map(|v| u64::from(v[c]).pow(2)).sum() };
        let mut q = p.clone();
        q.fluid.oxygen = 0.;
        let anoxic = gpu.snapshot(&q, at, || true)?;
        assert!(total(&original.packed, 1) > total(&anoxic.packed, 1));
        assert!(total(&original.packed, 2) < total(&anoxic.packed, 2));
        for axis in 0..3 {
            q = p.clone();
            match axis {
                0 => q.fluid.transport = 0.,
                1 => q.fluid.cascade = 0.,
                _ => q.fluid.mixing = 0.,
            }
            assert_eq!(gpu.cached_frames(&q), 0);
            let changed = gpu.snapshot(&q, at, || true)?;
            assert!(
                original.packed != changed.packed,
                "solver control {axis} was ignored"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
#[ignore = "GPU"]
fn adaptive_fire_and_subcell_chemistry() -> Result<(), String> {
    let mut p = crate::project::Project::preset(0);
    p.grid = 128;
    p.fluid.advanced = true;
    p.fluid.chemistry = 1.;
    p.fluid.diffusion = 0.55;
    p.fluid.soot = 0.62;
    let gpu = crate::gpu::Gpu::new(128)?;
    let ref0 = gpu.frame(&p, 10, 240)?;
    p.fluid.refinement = 1.;
    assert!(gpu.cached_frames(&p) > 0);
    let high = gpu.frame(&p, 10, 240)?;
    let cap = super::cache::budget::fine_cap(p.grid);
    let active = gpu.active_bricks.get();
    let changed = high.iter().zip(&ref0).filter(|(a, b)| a != b).count();
    println!("refined bricks={active}/{cap} changed={changed}");
    assert!(active > 0 && active <= cap && changed > 300);
    let mut q = p.clone();
    q.yaw += 90.;
    gpu.frame(&q, 10, 240)?;
    assert_eq!(gpu.frame(&p, 10, 240)?, high);
    p.fluid.chemistry = 0.;
    p.fluid.diffusion = 0.;
    p.fluid.soot = 0.;
    assert_eq!(gpu.cached_frames(&p), 0);
    assert!(gpu.frame(&p, 10, 240)? != high);
    Ok(())
}
