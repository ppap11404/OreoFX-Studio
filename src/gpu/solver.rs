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
    #[ignore = "GPU"]
    fn high_order_crown_has_its_own_gas_history_and_phase() -> Result<(), String> {
        let gpu = Gpu::new(128)?;
        let mut p: Project =
            serde_json::from_str(include_str!("../../examples/Crown61.json")).unwrap();
        p.grid = 128;
        assert!(!p.solver());
        let original = gpu.frame(&p, 13, 192)?;
        let mut q = p.clone();
        q.fluid.profile("cinematic")?;
        assert!(q.solver());
        let result = gpu.frame(&q, 13, 192)?;
        assert!(original.iter().zip(&result).filter(|(a, b)| a != b).count() > 250);
        let probe = |scene: &Project| {
            gpu.sample_gas(
                scene,
                13,
                &[
                    glam::Vec3::new(0., -0.15, 0.),
                    glam::Vec3::new(0.27, 0.10, 0.),
                ],
                &mut || true,
            )
        };
        let data = probe(&q)?;
        assert!(data.iter().any(|a| a[4] > 0.05));
        let mut different = q.clone();
        different.shading.mushroom = false;
        assert!(!q.same_simulation(&different));
        assert_ne!(probe(&different)?, data);
        different = q.clone();
        different.resize(81);
        assert!(!q.same_simulation(&different));
        assert_ne!(probe(&different)?, data);
        different = q.clone();
        different.shading.mist_tail = 12;
        assert!(!q.same_simulation(&different));
        assert_ne!(probe(&different)?, data);
        assert!(gpu.frame(&p, 13, 192)? == original);
        assert!(gpu.frame(&q, 13, 192)? == result);
        Ok(())
    }
    #[test]
    #[ignore = "GPU"]
    fn v10_adaptive_front_seek_and_relight() -> Result<(), String> {
        use glam::Vec3;
        let gpu = Gpu::new(128)?;
        let mut p = plume();
        p.fluid.profile("burst")?;
        let ref0 = gpu.frame(&p, 17, 192)?;
        let (at, bricks) = gpu.active_front.get().ok_or("No combustion counters")?;
        assert_eq!(at, 17);
        assert!(bricks > 0 && bricks < (p.grid / 4).pow(3));
        println!(
            "F17 combustion {bricks} / {} active bricks",
            (p.grid / 4).pow(3)
        );
        let points = [Vec3::new(0., -0.36, 0.), Vec3::new(0.1, -0.21, 0.04)];
        let first = gpu.sample_gas(&p, 11, &points, &mut || true)?;
        assert!(first.iter().any(|row| row[4] > 0.));
        assert!(first.iter().flatten().all(|x| x.is_finite()));
        assert_eq!(gpu.frame(&p, 17, 192)?, ref0);
        assert_eq!(gpu.sample_gas(&p, 11, &points, &mut || true)?, first);
        let mut q = p.clone();
        q.fluid.phase = -0.4;
        q.fluid.scatter_passes = 4;
        q.fluid.grain = 1.6;
        q.fluid.volume_blur = 1.25;
        assert!(p.same_simulation(&q));
        assert_ne!(gpu.frame(&q, 17, 192)?, ref0);
        assert_eq!(gpu.frame(&p, 17, 192)?, ref0);
        let gas = gpu.snapshot(&p, 13, || true)?;
        for changed in 0..4 {
            let mut q = p.clone();
            match changed {
                0 => q.fluid.adaptive_steps = 1,
                1 => q.fluid.front = 0.,
                2 => q.fluid.micro_roll = 0.,
                _ => q.fluid.material = crate::fluid::Fuel::Oil,
            }
            assert!(!p.same_simulation(&q));
            assert!(
                gas.packed != gpu.snapshot(&q, 13, || true)?.packed,
                "Unresponsive gas setting {changed}"
            );
        }
        assert!(gpu.sample_gas(&p, 9, &points, &mut || false).is_err());
        Ok(())
    }
    #[test]
    #[ignore = "GPU"]
    fn v10_exchange_sparse_overflow_and_determinism() -> Result<(), String> {
        use crate::field::{Channels, GridChannel, GridKey, Injection};
        use glam::Vec3;
        use std::collections::BTreeMap;
        let gpu = Gpu::new(128)?;
        let mut p = plume();
        p.fluid.profile("cinematic")?;
        p.fluid.jets_only = true;
        let sample = |p: &Project| {
            gpu.sample_gas(p, 0, &[Vec3::ZERO], &mut || true)
                .map(|v| v[0])
        };
        assert_eq!(sample(&p)?[4], 0.);
        let mut fields = BTreeMap::new();
        for (name, target, gain) in [
            ("density", Injection::Density, 0.14),
            ("temperature", Injection::Temperature, 0.42),
            ("fuel", Injection::Fuel, 0.17),
        ] {
            fields.insert(
                name.into(),
                GridChannel {
                    grid: 8,
                    components: 1,
                    source: "test".into(),
                    stamp: None,
                    injection: target,
                    gain,
                    hold: true,
                    keys: vec![GridKey::new(0, &vec![1.; 8 * 8 * 8])?],
                },
            );
        }
        p.channels = Some(std::sync::Arc::new(Channels::new(fields)?));
        let live = sample(&p)?;
        assert!((live[4] - 0.14).abs() < 0.001 && (live[5] - 0.42).abs() < 0.001);
        let first = gpu.frame(&p, 0, 128)?;
        let active = gpu.active_bricks.get();
        let refined = gpu.selected_bricks.get();
        let cap = super::super::cache::budget::fine_cap(128);
        assert!(active > cap && (cap / 2..=cap).contains(&refined));
        println!("Dense test selected {refined} / {active}, atlas capacity {cap}");
        gpu.clear_cache();
        assert_eq!(first, gpu.frame(&p, 0, 128)?);
        assert_eq!(gpu.selected_bricks.get(), refined);
        Ok(())
    }
    #[test]
    #[ignore = "GPU"]
    fn v10_water_exchange_tracks_source_changes() -> Result<(), String> {
        use crate::liquid::{self, coupling::Exchange};
        let gpu = Gpu::new(128)?;
        let mut p = liquid::project("splash", 5501)?;
        p.resize(18);
        p.stack.base.enabled = true;
        p.shading.show_smoke = true;
        p.shading.show_fire = true;
        p.fluid.profile("burst")?;
        for grid in [20, 40] {
            let options = Exchange {
                auto: true,
                grid,
                ..Default::default()
            };
            let info = gpu.exchange(&mut p, options, &mut || true)?;
            assert_eq!(info["grid"], grid);
            assert_eq!(info["stale"], false);
            assert!(info["hot_cells"].as_u64().unwrap() > 0);
            assert!(info["evaporated_volume"].as_f64().unwrap() > 0.);
            assert!(gpu.current_exchange(&p, &mut || true)?.is_none());
            assert!(gpu.current_exchange(&p, &mut || true)?.is_none());
            let camera = p.clone();
            let mut wider = p.clone();
            wider.spread += 0.1;
            assert!(p.exchange.as_ref().unwrap().stale(&wider));
            p.stack.base.enabled = false;
            assert_eq!(p.exchange.as_ref().unwrap().info(&p)["suspended"], true);
            let muted = gpu.current_exchange(&p, &mut || true)?.unwrap();
            assert!(muted.exchange.is_none());
            p.stack.base.enabled = true;
            p.yaw += 90.;
            assert!(!p.exchange.as_ref().unwrap().stale(&p));
            p.fluid.heat *= 0.9;
            assert!(p.exchange.as_ref().unwrap().stale(&p));
            let refreshed = gpu.current_exchange(&p, &mut || true)?.unwrap();
            let link = refreshed.exchange.as_ref().unwrap();
            assert!(!link.stale(&refreshed));
            assert_ne!(link.driver, camera.exchange.as_ref().unwrap().driver);
            let second = gpu.current_exchange(&p, &mut || true)?.unwrap();
            assert!(std::sync::Arc::ptr_eq(
                link,
                second.exchange.as_ref().unwrap()
            ));
        }
        Ok(())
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
