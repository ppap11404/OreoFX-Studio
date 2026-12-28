// SPDX-License-Identifier: GPL-3.0-only
//! Optimize only the two dimensions the author explicitly allows. Never trade
//! away directions or animation length to make an estimate look affordable.
use super::*;
pub(super) fn select(h: &Host, a: &Value, p: &mut Project) -> Res<Response> {
    let max_grid = field(a, "max_grid", p.grid)?;
    let min_grid = field(a, "min_grid", 128u32)?;
    let max_size = field(a, "max_size", p.size)?;
    let min_size = field(a, "min_size", 256u32)?;
    if min_grid > max_grid || min_size > max_size {
        return Err("Minimum exceeds maximum".into());
    }
    let seconds = field(a, "seconds", f64::MAX)?;
    let memory = field(a, "vram_mib", u64::MAX)?;
    let out = field(a, "output_mib", u64::MAX)?;
    if seconds <= 0. || memory == 0 || out == 0 {
        return Err("Budgets must be positive".into());
    }
    let solver = (p.stack.base_active() && p.solver())
        || p.stack
            .layers
            .iter()
            .any(|l| p.stack.active(&l.strip) && l.solver());
    let preference = a["preference"].as_str().unwrap_or("balanced");
    let weight = match preference {
        "simulation" => 0.8,
        "sprite" => 0.2,
        "balanced" => 0.5,
        _ => return Err("Expected simulation, sprite or balanced".into()),
    };
    let pool = &h.0.gpu;
    let slot = pool.try_lock().ok();
    let mut choices = vec![];
    let mut trials = vec![];
    for grid in project::GRIDS {
        if !(min_grid..=max_grid).contains(&grid) || p.exchange.is_some() && grid != p.grid {
            continue;
        }
        for size in project::SIZES {
            if !(min_size..=max_size).contains(&size) {
                continue;
            }
            let mut q = p.clone();
            q.grid = grid;
            q.size = size;
            if !q.valid() {
                continue;
            }
            let v = pool.render_estimate(
                slot.as_deref().and_then(Option::as_ref),
                &q,
                q.first,
                q.last,
            );
            let ram = v["total_planned_mib"].as_u64();
            let time = v["estimated_seconds"].as_f64().unwrap_or(f64::MAX);
            let bytes = v["rgba_output_mib"].as_u64().unwrap_or(u64::MAX);
            let mut why = vec![];
            if v["fits"] == false || ram.is_none_or(|r| r > memory) {
                why.push("vram")
            }
            if time > seconds {
                why.push("seconds")
            }
            if bytes > out {
                why.push("output")
            }
            let quality = if solver {
                weight * (grid as f64 / max_grid as f64).ln()
                    + (1. - weight) * (size as f64 / max_size as f64).ln()
            } else {
                (size as f64 / max_size as f64).ln()
            };
            trials.push(json!({"grid":grid,"size":size,"vram_mib":ram,"seconds":time,"output_mib":bytes,"reject":why}));
            if why.is_empty() {
                choices.push((quality, grid, size, v))
            }
        }
    }
    let mut best = None;
    let mut changed = false;
    if let Some((_, grid, size, v)) = choices
        .into_iter()
        .max_by(|a, b| a.0.total_cmp(&b.0).then_with(|| b.1.cmp(&a.1)))
    {
        let mut q = p.clone();
        q.grid = grid;
        q.size = size;
        protect(p, &q, a)?;
        changed = q.grid != p.grid || q.size != p.size;
        *p = q;
        best = Some(v)
    }
    reply(
        json!({"feasible":best.is_some(),"chosen":best,"trials":trials,"would_change":changed,"dry_run":a["dry_run"]==true,
 "pinned_grid":p.exchange.is_some(),"mode":preference,"solver":solver,"unchanged":["frames","faces","fps","seed","stage","light","liquid"]}),
    )
}
