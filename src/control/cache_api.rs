// SPDX-License-Identifier: GPL-3.0-only
//! Device-local rendering estimates and the shared, bounded solver cache.
use super::*;
use crate::gpu::cache::Config;

pub(super) const TOOLS: &[(&str, bool, &str, &str)] = &[
    (
        "cache_status",
        true,
        "Inspect simulation cache budgets, resident frames, checkpoint IDs, locks, hits, evictions and observed timings. Optional pagination: start, count (1..128), pinned=true for locks only.",
        "start:i count:i pinned:b",
    ),
    (
        "cache_manage",
        false,
        "Actions: configure (interval in frames, vram_mib total or 0=automatic, ram_mib host limit, auto_ram to archive every interval, disk_mib opt-in workspace cache). warm or pin a zero-based base solver frame, unpin by frame or id, or clear unlocked solver checkpoints (include_pinned=true to clear locks too). warm/pin wait by default. Use background=true to get a job, poll render_status or use render_cancel. No project edits.",
        "action:s! frame:i id:s background:b interval:i vram_mib:i ram_mib:i auto_ram:b disk_mib:i include_pinned:b",
    ),
    (
        "render_estimate",
        true,
        "Estimate peak VRAM, simulation and image count, time, and feasible grid for an inclusive range. Reports calibration and never changes project settings.",
        "first:i last:i grid:grid size:size faces:faces",
    ),
];

pub(super) fn dispatch(h: &Host, n: &str, a: &Value, p: &Project, f: usize) -> Res<Response> {
    let pool = &h.0.gpu;
    if n == "render_estimate" {
        let (first, last) = (int(a, "first", p.first), int(a, "last", p.last));
        if first > last || last >= p.frames {
            return Err("Invalid inclusive frame range".into());
        }
        let mut trial = p.clone();
        trial.grid = field(a, "grid", p.grid)?;
        trial.size = field(a, "size", p.size)?;
        trial.scene.faces = field(a, "faces", p.scene.faces)?;
        trial.scene.view = 0;
        let slot = pool.try_lock().ok();
        return reply(pool.render_estimate(
            slot.as_deref().and_then(Option::as_ref),
            &trial,
            first,
            last,
        ));
    }
    if n == "cache_status" {
        let count = int(a, "count", 32);
        if !(1..=128).contains(&count) {
            return Err("count must be in 1..128".into());
        }
        let slot = pool.try_lock().ok();
        let mut out = pool.cache_status(
            slot.as_deref().and_then(Option::as_ref),
            p,
            int(a, "start", 0),
            count,
            a["pinned"] == true,
        );
        out["busy"] = json!(slot.is_none());
        return reply(out);
    }
    if n != "cache_manage" || h.0.ro {
        return Err("Write-enabled cache_manage required".into());
    }
    let action = a["action"].as_str().ok_or("Missing cache action")?;
    let allowed: &[&str] = match action {
        "configure" => &["interval", "vram_mib", "ram_mib", "auto_ram", "disk_mib"],
        "warm" | "pin" => &["frame", "background"],
        "unpin" => &["frame", "id"],
        "clear" => &["include_pinned"],
        _ => return Err("Use configure, warm, pin, unpin or clear".into()),
    };
    for k in a.as_object().ok_or("Expected object")?.keys() {
        if !matches!(k.as_str(), "action" | "if_revision") && !allowed.contains(&k.as_str()) {
            return Err(format!("Unexpected {k} for {action}"));
        }
    }
    if h.0.job.lock().unwrap()["state"] == "running" {
        return Err("GPU busy, poll render_status first".into());
    }
    if matches!(action, "warm" | "pin") {
        if !p.solver() {
            return Err(
                "Select a smoke/fire base solver. Analytic layers need no pre-roll.".into(),
            );
        }
        let pin = action == "pin";
        let p = p.clone();
        let info = json!({"frame":f,"grid":p.grid,"action":action});
        let task = queue::launch(h, n, &Value::Null, info, move |h| {
            let pool = &h.0.gpu;
            if !queue::active(h) {
                return Err("已取消模拟".into());
            }
            let mut slot = pool.request()?;
            if !queue::active(h) {
                return Err("已取消模拟".into());
            }
            let g = graphics::gpu(pool, &mut slot, &p)?;
            let id = g.warm(&p, f, pin, || {
                queue::update(h, |j| {
                    j["progress"] = json!(g.cached_frames(&p).min(f) as f64 / (f + 1) as f64)
                });
                queue::active(h)
            })?;
            let mut out = pool.cache_status(Some(g), &p, 0, 32, false);
            out["id"] = json!(id);
            Ok(out)
        })?;
        if a["background"] == true {
            return Ok(task);
        }
        // The command gate prevents another job replacing this result while
        // render_cancel and render_status can still run on other connections.
        loop {
            let job = h.0.job.lock().unwrap().clone();
            match job["state"].as_str() {
                Some("running") => std::thread::sleep(Duration::from_millis(16)),
                Some("completed") => return reply(job),
                _ => {
                    return Err(job["error"]
                        .as_str()
                        .unwrap_or("Cache job interrupted")
                        .to_owned());
                }
            }
        }
    }
    let mut slot = h.preview_gpu()?;
    let mut id = None;
    match action {
        "configure" => {
            let old = pool.config();
            let config = Config {
                interval: field(a, "interval", old.interval)?,
                vram_mib: field(a, "vram_mib", old.vram_mib)?,
                ram_mib: field(a, "ram_mib", old.ram_mib)?,
                disk_mib: field(a, "disk_mib", old.disk_mib)?,
                auto_ram: field(a, "auto_ram", old.auto_ram)?,
            };
            pool.configure(&mut slot, &h.0.root, config)?;
        }
        "clear" => pool.clear_checkpoints(slot.as_ref(), a["include_pinned"] == true)?,
        "unpin" => {
            if let Some(name) = a["id"].as_str() {
                if a.get("frame").is_some() {
                    return Err("Use either frame or id for unpin".into());
                }
                pool.unpin(name)?;
                id = Some(name.to_owned());
            } else {
                id = Some(graphics::gpu(pool, &mut slot, p)?.unpin(p, f)?);
            }
        }
        _ => unreachable!(),
    }
    let mut out = pool.cache_status(slot.as_ref(), p, 0, 32, false);
    out["action"] = json!(action);
    if let Some(id) = id {
        out["id"] = json!(id);
    }
    reply(out)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validate_controls_and_protect_readonly() -> Res<()> {
        let tmp = crate::reference::Temp::new();
        let h = Host::new(&tmp.0, false, None)?;
        let invalid = json!({"action":"configure","interval":0,"disk_mib":512});
        assert!(h.call("cache_manage", &invalid).is_err());
        assert!(!tmp.path(".oreofx-cache-v6").exists());
        assert!(
            h.call("cache_manage", &json!({"action":"clear","ram_mib":0}))
                .is_err()
        );
        assert!(
            h.call("cache_manage", &json!({"action":"opendir","path":"../bad"}))
                .is_err()
        );
        assert!(h.call("cache_status", &json!({"count":0})).is_err());
        assert!(
            h.call("render_estimate", &json!({"first":5,"last":1}))
                .is_err()
        );
        let safe = Host::new(&tmp.0, true, None)?;
        assert!(
            safe.call("cache_manage", &json!({"action":"clear"}))
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn background_pin_can_be_cancelled_while_waiting_for_the_device() -> Res<()> {
        let tmp = crate::reference::Temp::new();
        let h = Host::new(&tmp.0, false, None)?;
        h.call("project_create", &json!({"preset":0}))?;
        let guard = h.0.gpu.acquire();
        let job = h
            .call(
                "cache_manage",
                &json!({"action":"pin","frame":30,"background":true}),
            )?
            .0;
        assert_eq!(job["state"], "running");
        h.call("render_cancel", &json!({"job":job["job"]}))?;
        drop(guard);
        for _ in 0..300 {
            let status = h.call("render_status", &json!({"job":job["job"]}))?.0;
            if status["state"] != "running" {
                assert_eq!(status["state"], "cancelled");
                assert!(h.0.gpu.acquire().is_none());
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Err("Cancelled job did not finish".into())
    }

    #[test]
    #[ignore = "GPU"]
    fn live_tool_sequence() -> Res<()> {
        let tmp = crate::reference::Temp::new();
        let h = Host::new(&tmp.0, false, None)?;
        let call = |name: &str, args: Value| h.call(name, &args).map(|r| r.0);
        call("project_create", json!({"preset":0}))?;
        call("simulation_set", json!({"grid":128}))?;
        let cfg = call(
            "cache_manage",
            json!({"action":"configure","vram_mib":900,"interval":4,"ram_mib":48}),
        )?;
        assert_eq!(cfg["config"]["interval"], 4);
        let pin = call("cache_manage", json!({"action":"pin","frame":11}))?;
        assert!(pin["id"].as_str().is_some_and(|x| x.len() == 64));
        assert_eq!(pin["stats"]["solved"], 12);
        let stat = call("cache_status", json!({"pinned":true}))?;
        assert_eq!(stat["total"], 1);
        let estimate = call("render_estimate", json!({"faces":8,"first":11,"last":17}))?;
        assert_eq!(estimate["output_images"], 56);
        assert_eq!(estimate["solver_steps"], 6);
        assert_eq!(estimate["solver_steps_cold"], 18);
        call("cache_manage", json!({"action":"unpin","id":pin["id"]}))?;
        let result = call("cache_manage", json!({"action":"clear"}))?;
        assert_eq!(result["total"], 0);
        Ok(())
    }
}
