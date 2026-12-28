// SPDX-License-Identifier: GPL-3.0-only
// Real renderer -> raw APNG + saved profile -> editable match -> candidate
// gallery. All fixtures are generated inside a fresh temporary workspace.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import * as fs from "node:fs";
import * as path from "node:path";

const executable = path.resolve(process.argv[2] ?? "target/release/oreofx-mcp.exe");
const parent = path.resolve(process.argv[3] ?? "test-output");
fs.mkdirSync(parent, { recursive: true });
const root = fs.mkdtempSync(path.join(parent, "fit-"));
const file = name => path.join(root, name);
function run(...args) {
    const q = spawnSync(executable, [...args, "--root", root], {
        windowsHide: true, timeout: 240_000, maxBuffer: 16 << 20, encoding: "utf8",
    });
    if (q.error) throw q.error;
    return q;
}
function batch(name, steps) {
    fs.writeFileSync(file(name), JSON.stringify(steps));
    const q = run("--batch", file(name));
    assert.equal(q.status, 0, q.stderr);
    return JSON.parse(q.stdout);
}
const step = (name, args = {}, out) => ({ name, arguments: args, out });
const source = { path: "oracle.png" };
const restricted = { path: "reference.json", features: ["bounds", "timing"] };
const get = step("project_get");
const steps = [
    step("project_create", { preset: 1 }),
    step("simulation_set", { grid: 128, seed: 612 }),
    step("timeline_set", { frames: 12, size: 256, fps: 30, first: 0, last: 11 }),
    step("render_animation", source),
    step("reference_profile", { ...source, out: "reference.json", count: 1 }),
    get,
    step("reference_decompose", source),
    step("reference_decompose", restricted),
    step("effect_match", { ...restricted, dry_run: true, fit_iterations: 0 }),
    get,
    step("effect_match", { ...source, mode: "generate", family: "explosion", seed: 45,
        fit_iterations: 2, preview: true, width: 128, samples: 8 }, "samples.png"),
    step("project_save", { path: "match.json" }),
    get,
    step("undo"),
    get,
];
const [, , , , , before, raw, limited, trial, untouched, match, , changed, , restored] =
    batch("fit.json", steps);
assert.equal(raw.schema, "oreofx.decomposition/1");
assert.equal(raw.frame_count, 12);
assert.equal(raw.components.fire.detected, true);
assert.ok(Array.isArray(raw.uncertainty));
assert.equal(limited.input, "profile");
assert.ok(limited.bounds.max_size_px[0] > 0);
for (const key of ["components", "colors", "main_light", "motion", "events", "family"]) {
    assert.equal(limited[key], undefined, key);
}
assert.equal(trial.mode, "adapt");
assert.equal(trial.fit.status, "not_rendered");
assert.equal(trial.dry_run, true);
assert.ok(trial.diff);
assert.deepEqual(before.project, untouched.project);
assert.deepEqual(before.project, restored.project);
assert.notDeepEqual(before.project, changed.project);
assert.equal(match.fit.verified, true);
assert.ok(match.fit.best.weighted_error <= match.fit.initial.weighted_error);
assert.equal(match.next.name, "optimize_parameters");
assert.ok(match.project.curve_keys.fire > 0);
assert.equal(match.project.seed, 45);
assert.ok(fs.statSync(file("samples.png")).size > 100);
const next = structuredClone(match.next);
Object.assign(next.arguments, { path: "gallery", count: 2, rounds: 1, verify: 0, keep: 1 });
const [, reopened, gallery] = batch("optimize.json", [
    step("project_open", { path: "match.json" }), get, next,
]);
assert.deepEqual(changed.project, reopened.project);
assert.equal(gallery.state, "completed");
assert.ok(fs.statSync(file("gallery/sheet.png")).size > 100);
assert.equal(run("--call", "reference_decompose", JSON.stringify(restricted), "--read-only").status, 0);
assert.notEqual(run("--call", "effect_match", JSON.stringify(source), "--read-only").status, 0);
console.log(JSON.stringify({ root, family: raw.family, frames: raw.frame_count,
    layers: match.project.layers.length, initial: match.fit.initial.weighted_error,
    best: match.fit.best.weighted_error, optimization: gallery.state }, null, 2));
