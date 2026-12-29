// SPDX-License-Identifier: GPL-3.0-only
use super::*;

#[test]
fn adaptive_budget() {
    for grid in crate::project::GRIDS {
        for root in [false, true] {
            let min = budget::minimum_mib(grid, root);
            assert!(Plan::new(grid, root, min - 1).is_err());
            let max = Plan::new(grid, root, u64::MAX).unwrap();
            for cap in (min..=max.peak_mib).step_by(13) {
                let plan = Plan::new(grid, root, cap).unwrap();
                assert!(plan.frames >= 2 && plan.frames.is_multiple_of(2));
                assert!(plan.peak_mib <= cap);
            }
        }
    }
}
use crate::{animation::Track, reference::Temp};
use std::fs;

fn project() -> Project {
    let mut p = Project::preset(0);
    p.grid = 128;
    p.size = 256;
    p.resize(80);
    p
}
fn digest(p: &Project, n: usize) -> Vec<Key> {
    let mut c = Chain::default();
    c.through([0; 32], p, n, &mut || true).unwrap();
    c.steps
}
fn same(a: &[u8], b: &[u8]) {
    assert_eq!(a.len(), b.len());
    assert_eq!(
        a.iter().zip(b).filter(|(x, y)| x != y).count(),
        0,
        "cached pixels drifted"
    );
}

#[test]
#[ignore = "GPU"]
fn staging_pressure_only_evicts_checkpoints_and_never_advances_failed_frames() -> Result<(), String>
{
    let p = project();
    let g = Gpu::new(p.grid)?;
    let first = g.frame(&p, 16, 160)?;
    let next = g.frame(&p, 17, 160)?;
    g.clear_cache();
    g.frame(&p, 15, 160)?;
    assert_eq!(g.cache.gpu.borrow().len(), 1);
    let slots = g.resident_capacity();
    transfer::FAIL_UPLOADS.with(|n| n.set(1));
    same(&first, &g.frame(&p, 16, 160)?);
    assert_eq!(g.resident_capacity(), slots);
    assert!(g.cache.gpu.borrow().is_empty());
    assert_eq!(g.cache.gpu_slots.get(), 0);
    assert!(g.cache.store.lock().stats.last_error.is_some());
    transfer::FAIL_UPLOADS.with(|n| n.set(2));
    let err = g.frame(&p, 17, 160).unwrap_err();
    assert!(err.contains("显存不足"), "{err}");
    assert_eq!(g.cached_frames(&p), 17);
    same(&next, &g.frame(&p, 17, 160)?);
    Ok(())
}

#[test]
fn fingerprints_are_local_to_the_solver() {
    let p = project();
    let mut q = p.clone();
    q.yaw += 90.;
    q.flame = [120, 30, 255];
    q.shading.shadow = 1.2;
    q.fluid.micro = 0.;
    q.fluid.bounce = 2.;
    q.fluid.penumbra = 0.;
    q.curves[0] = Track::shape(&[(4, 20), (20, 170)]);
    let a = digest(&p, 40);
    assert_eq!(a, digest(&q, 40));
    q.curves[19] = Track::shape(&[(15, 100), (26, 210)]);
    let b = digest(&q, 40);
    assert_eq!(&a[..16], &b[..16]);
    assert_ne!(a[16], b[16]);
    assert_ne!(a[39], b[39]);
    let mut r = p.clone();
    let id = r.add_layer("jet", 0).unwrap();
    r.stack.get_mut(id).unwrap().start = 14;
    let b = digest(&r, 25);
    assert_eq!(&a[..14], &b[..14]);
    assert_ne!(a[14], b[14]);
}
#[test]
fn refuse_foreign_cache_directory_and_files() -> Result<(), String> {
    let temp = Temp::new();
    let foreign = temp.path(disk::DIR);
    fs::create_dir(&foreign).unwrap();
    let file = foreign.join("owner.ofx");
    fs::write(&file, b"unrelated user data").unwrap();
    assert!(Disk::open(&temp.0).is_err());
    assert_eq!(fs::read(file).unwrap(), b"unrelated user data");
    let private = Temp::new();
    let mut disk = Disk::open(&private.0)?;
    let extra = private.path(disk::DIR).join("unrelated.ofc");
    fs::write(&extra, b"keep").unwrap();
    assert!(
        Disk::open(&private.0).is_err(),
        "must not start a second writer"
    );
    disk.clear(true)?;
    assert_eq!(fs::read(extra).unwrap(), b"keep");
    Ok(())
}
#[test]
#[ignore = "GPU"]
fn precise_rewind_relight_and_partial_curve_rebuild() -> Result<(), String> {
    let dir = Temp::new();
    let pool = Pool::default();
    let mut guard = pool.acquire();
    pool.configure(
        &mut guard,
        &dir.0,
        Config {
            interval: 8,
            vram_mib: 1600,
            ..Config::default()
        },
    )?;
    *guard = Some(pool.create(128)?);
    let g = guard.as_ref().unwrap();
    let p = project();
    let start = Instant::now();
    let before = g.frame(&p, 31, 256)?;
    let cold = start.elapsed();
    let mut q = p.clone();
    q.curves[19] = Track::shape(&[(23, 100), (30, 240)]);
    let start = Instant::now();
    g.prepare(&q, 31);
    assert_eq!(g.cached_frames(&q), 24);
    assert_eq!(g.cache.floor.get(), 23);
    let after = g.frame(&q, 31, 256)?;
    let partial = start.elapsed();
    assert!(after != before);
    assert_eq!(pool.store.lock().stats.solved, 40);
    let start = Instant::now();
    q.shading.sun += 130.;
    q.yaw += 45.;
    let relit = g.frame(&q, 31, 256)?;
    let shade = start.elapsed();
    assert!(relit != after);
    assert_eq!(pool.store.lock().stats.solved, 40);
    assert!(pool.store.lock().stats.playback_hits >= 1);
    let mut reads = 0;
    assert!(
        g.frame_checked(&q, 15, 256, || {
            reads += 1;
            false
        })
        .is_err()
    );
    assert_eq!(reads, 1);
    let frame15 = g.frame(&q, 15, 256)?;
    assert_eq!(g.cache.floor.get(), 15);
    let frame14 = g.frame(&q, 14, 256)?;
    assert!(frame14 != frame15);
    assert!(pool.store.lock().stats.gpu_restores >= 2);
    g.clear_cache();
    same(&frame14, &g.frame(&q, 14, 256)?);
    same(&frame15, &g.frame(&q, 15, 256)?);
    let start = Instant::now();
    let straight = g.frame(&q, 31, 256)?;
    same(&straight, &relit);
    println!(
        "continuation grid128 cold32={cold:?} edited8={partial:?} relight={shade:?} straight16={:?} bytes changed=0",
        start.elapsed()
    );
    Ok(())
}
#[test]
#[ignore = "GPU"]
fn pooled_pin_across_grids_and_limits() -> Result<(), String> {
    let dir = Temp::new();
    let pool = Pool::default();
    let config = Config {
        ram_mib: 48,
        interval: 9,
        vram_mib: 1024,
        ..Config::default()
    };
    let mut slot = pool.acquire();
    pool.configure(&mut slot, &dir.0, config)?;
    let p = project();
    *slot = Some(pool.create(p.grid)?);
    let g = slot.as_ref().unwrap();
    let key = g.warm(&p, 12, true, || true)?;
    let exact = g.frame(&p, 12, 192)?;
    let final_frame = g.frame(&p, 19, 192)?;
    assert!(g.warm(&p, 19, true, || true).is_err(), "do not evict a pin");
    let packed = pool.store.lock().ram_locked();
    assert!(packed > 0 && packed < 48 * MIB);
    assert!(
        pool.configure(
            &mut slot,
            &dir.0,
            Config {
                ram_mib: 0,
                ..config
            }
        )
        .is_err()
    );
    drop(slot.take());
    *slot = Some(pool.create(192)?);
    let mut other = p.clone();
    other.grid = 192;
    slot.as_ref().unwrap().frame(&other, 3, 192)?;
    drop(slot.take());
    *slot = Some(pool.create(128)?);
    let g = slot.as_ref().unwrap();
    same(&exact, &g.frame(&p, 12, 192)?);
    same(&final_frame, &g.frame(&p, 19, 192)?);
    assert!(pool.store.lock().stats.ram_restores >= 1);
    pool.clear_checkpoints(Some(g), false)?;
    assert_eq!(pool.store.lock().ram_used(), packed);
    pool.unpin(&key)?;
    pool.clear_checkpoints(Some(g), false)?;
    assert_eq!(pool.store.lock().ram_used(), 0);
    Ok(())
}
#[test]
#[ignore = "GPU"]
fn durable_checkpoint_is_streamed_and_verified() -> Result<(), String> {
    use std::io::{Seek, SeekFrom, Write};
    let temp = Temp::new();
    let config = Config {
        ram_mib: 0,
        disk_mib: 64,
        interval: 120,
        ..Config::default()
    };
    let p = project();
    let (name, exact, expected) = {
        let pool = Pool::default();
        let mut slot = pool.acquire();
        pool.configure(&mut slot, &temp.0, config)?;
        *slot = Some(pool.create(128)?);
        let g = slot.as_ref().unwrap();
        let name = g.warm(&p, 15, true, || true)?;
        (name, g.frame(&p, 15, 160)?, g.frame(&p, 23, 160)?)
    };
    let work = temp.path(disk::DIR);
    let path = work.join(format!("{name}.ofc"));
    let user = work.join("user.ofc");
    fs::write(&user, b"keep").unwrap();
    let pool = Pool::default();
    let mut slot = pool.acquire();
    pool.configure(&mut slot, &temp.0, config)?;
    *slot = Some(pool.create(128)?);
    let g = slot.as_ref().unwrap();
    pool.clear_checkpoints(Some(g), false)?;
    assert!(path.is_file());
    let mut calls = 0;
    let cancelled = g.frame_checked(&p, 15, 160, || {
        calls += 1;
        calls < 4
    });
    assert!(cancelled.is_err());
    assert_eq!(g.cached_frames(&p), 0);
    same(&exact, &g.frame(&p, 15, 160)?);
    same(&expected, &g.frame(&p, 23, 160)?);
    assert_eq!(pool.store.lock().stats.disk_restores, 1);
    assert_eq!(pool.store.lock().stats.solved, 8);
    // An unrelated workspace file can never be deleted. A flipped byte in
    // the owned payload, however, must invalidate it before the next draw.
    pool.clear_checkpoints(Some(g), false)?;
    let mut file = fs::OpenOptions::new().write(true).open(&path).unwrap();
    file.seek(SeekFrom::Start(2048)).unwrap();
    file.write_all(&[0xde, 0xad, 0xbe, 0xef]).unwrap();
    drop(file);
    same(&expected, &g.frame(&p, 23, 160)?);
    assert_eq!(pool.store.lock().stats.disk_restores, 1);
    assert_eq!(pool.store.lock().stats.solved, 32);
    assert_eq!(
        pool.cache_status(Some(g), &p, 0, 1, true)["checkpoints"][0]["disk_corrupt"],
        true
    );
    assert_eq!(pool.store.lock().tags().count(), 0);
    assert!(
        pool.store
            .lock()
            .stats
            .last_error
            .as_ref()
            .is_some_and(|s| s.contains("校验"))
    );
    pool.clear_checkpoints(Some(g), true)?;
    assert!(!path.exists());
    assert_eq!(fs::read(&user).unwrap(), b"keep");
    Ok(())
}
#[test]
#[ignore = "GPU"]
fn simultaneous_layers_share_the_limit_without_changing_grid() -> Result<(), String> {
    let tmp = Temp::new();
    let pool = Pool::default();
    let mut slot = pool.acquire();
    let low = Config {
        vram_mib: 1180,
        interval: 4,
        ..Config::default()
    };
    pool.configure(&mut slot, &tmp.0, low)?;
    let mut p = project();
    *slot = Some(pool.create_for(&p)?);
    assert!(slot.as_ref().unwrap().suitable(&p));
    p.add_layer("smoke", 2)?;
    p.add_layer("volume", 1)?;
    assert!(!slot.as_ref().unwrap().suitable(&p));
    drop(slot.take());
    *slot = Some(pool.create_for(&p)?);
    let g = slot.as_ref().unwrap();
    assert!(g.suitable(&p));
    let a = g.frame(&p, 10, 160)?;
    let status = pool.cache_status(Some(g), &p, 0, 10, false);
    assert_eq!(status["gpu"]["children"], 2);
    assert!(status["usage"]["vram_planned_mib"].as_u64().unwrap() <= low.vram_mib);
    let estimate = pool.render_estimate(Some(g), &p, 0, 12);
    assert_eq!(estimate["fits"], true);
    assert_eq!(
        estimate["vram_mib"]["planned"],
        status["usage"]["vram_planned_mib"]
    );
    let mut delayed = p.clone();
    for layer in &mut delayed.stack.layers {
        layer.strip.start = 20;
    }
    let early = pool.render_estimate(Some(g), &delayed, 0, 12);
    assert_eq!(early["active_independent_solvers"], 0);
    assert_eq!(early["peak_independent_solvers"], 2);
    assert_eq!(early["vram_mib"], estimate["vram_mib"]);
    assert!(early["solver_steps_cold"].as_u64() < estimate["solver_steps_cold"].as_u64());
    pool.configure(&mut slot, &tmp.0, Config::default())?;
    assert!(slot.is_none());
    *slot = Some(pool.create_for(&p)?);
    let b = slot.as_ref().unwrap().frame(&p, 10, 160)?;
    same(&a, &b);
    Ok(())
}
#[test]
#[ignore = "GPU"]
fn changed_prefix_can_be_played_before_its_continuation() -> Result<(), String> {
    let tmp = Temp::new();
    let pool = Pool::default();
    let mut slot = pool.acquire();
    pool.configure(
        &mut slot,
        &tmp.0,
        Config {
            interval: 6,
            ..Config::default()
        },
    )?;
    *slot = Some(pool.create(128)?);
    let g = slot.as_ref().unwrap();
    let p = project();
    let early = g.frame(&p, 3, 160)?;
    let base = g.frame(&p, 24, 160)?;
    let mut q = p.clone();
    q.curves[75] = Track::shape(&[(11, 100), (16, 0)]);
    q.curves[77] = Track::shape(&[(11, 100), (16, 220)]);
    g.prepare(&q, 0);
    assert_eq!(g.cached_frames(&q), 12);
    assert!(!g.cache.live.get());
    same(&early, &g.frame(&q, 3, 160)?);
    let result = g.frame(&q, 24, 160)?;
    assert!(base != result);
    assert_eq!(pool.store.lock().stats.solved, 25 + 13);
    g.clear_cache();
    same(&result, &g.frame(&q, 24, 160)?);
    Ok(())
}
#[test]
#[ignore = "GPU"]
fn retimed_layers_reuse_automatic_host_archive_after_device_swap() -> Result<(), String> {
    let tmp = Temp::new();
    let pool = Pool::default();
    let mut slot = pool.acquire();
    pool.configure(
        &mut slot,
        &tmp.0,
        Config {
            interval: 8,
            auto_ram: true,
            ram_mib: 96,
            ..Config::default()
        },
    )?;
    let mut p = project();
    p.add_layer("wave", 0)?;
    p.stack.base.start = 4;
    p.stack.base.speed = 1.25;
    let target = 32;
    let local = p.stack.base.source_time(target, p.frames);
    *slot = Some(pool.create_for(&p)?);
    let original = slot.as_ref().unwrap().frame(&p, target, 160)?;
    let solved = pool.store.lock().stats.solved;
    assert_eq!(solved, local as u64 + 1);
    assert!((1..96 * MIB).contains(&pool.store.lock().ram_used()));
    drop(slot.take());
    *slot = Some(pool.create_for(&p)?);
    let g = slot.as_ref().unwrap();
    g.prepare(&p, target);
    let prefix = (local + 1) / 8 * 8;
    assert_eq!(g.cached_frames(&p), prefix);
    for i in 0..target {
        g.frame(&p, i, 0)?;
    }
    same(&original, &g.frame(&p, target, 160)?);
    assert_eq!(pool.store.lock().stats.ram_restores, 1);
    assert_eq!(
        pool.store.lock().stats.solved,
        solved + (local + 1 - prefix) as u64
    );
    // A deliberate manual reset must bypass even valid persistent copies.
    let before = pool.store.lock().stats.solved;
    g.clear_cache();
    g.prepare(&p, target);
    same(&original, &g.frame(&p, target, 160)?);
    assert_eq!(pool.store.lock().stats.solved - before, solved);
    Ok(())
}

#[test]
fn automatic_large_grid_leaves_headroom_for_other_renderers() {
    let store = Store::default();
    let mut mem = Memory {
        budget_mib: 31_419,
        dedicated_mib: 32_187,
        used_mib: 0,
    };
    store.lock().memory = Some(mem);
    let plan = store.plan(512, true, 0).unwrap();
    assert_eq!((plan.frames, plan.checkpoints), (2, 0));
    assert_eq!(plan.peak_mib, budget::minimum_mib(512, true));
    let smaller = store.plan(384, true, 0).unwrap();
    assert_eq!(smaller.checkpoints, 2);
    store.lock().config.vram_mib = 24_576;
    let manual = store.plan(512, true, 0).unwrap();
    assert_eq!((manual.frames, manual.checkpoints), (2, 2));
    store.lock().config.vram_mib = 0;
    mem.budget_mib = 48000;
    mem.dedicated_mib = 49152;
    store.lock().memory = Some(mem);
    assert_eq!(store.plan(512, true, 0).unwrap().checkpoints, 2);
    mem.used_mib = 40000;
    store.lock().memory = Some(mem);
    assert!(store.plan(512, true, 0).is_err());
}

#[test]
#[ignore = "GPU"]
fn readback_retries_the_copy_only_and_retires_a_persistently_failed_device() -> Result<(), String> {
    let p = project();
    let pool = Pool::default();
    let gpu = pool.create(p.grid)?;
    let expected = gpu.frame(&p, 17, 160)?;
    gpu.clear_cache();
    gpu.frame(&p, 15, 160)?;
    assert_eq!(gpu.cache.gpu.borrow().len(), 1);
    transfer::FAIL_READBACKS.with(|r| r.set(1));
    gpu.frame(&p, 16, 160)?;
    assert_eq!(gpu.cached_frames(&p), 17);
    assert!(gpu.cache.gpu.borrow().is_empty());
    same(&expected, &gpu.frame(&p, 17, 160)?);
    // Compact checkpoint downloads also use read_map while holding the
    // archive lock; recovery must not re-enter it.
    {
        let _guard = gpu.cache.store.lock();
        transfer::FAIL_READBACKS.with(|r| r.set(1));
        assert_eq!(gpu.read_map(&gpu.staging, 16)?.len(), 16);
    }
    transfer::FAIL_READBACKS.with(|r| r.set(2));
    assert!(gpu.frame(&p, 18, 160).unwrap_err().contains("回读两次失败"));
    assert!(!gpu.suitable(&p));
    assert_eq!(gpu.cached_frames(&p), 18);
    *pool.acquire() = Some(gpu);
    assert!(pool.acquire().is_none());
    let fresh = pool.create(p.grid)?;
    same(&expected, &fresh.frame(&p, 17, 160)?);
    Ok(())
}
