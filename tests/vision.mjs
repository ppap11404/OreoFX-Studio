// SPDX-License-Identifier: GPL-3.0-only
// End-to-end readback. Use a fresh workspace, no editor connection or dialog.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import * as fs from "node:fs";
import * as path from "node:path";

const executable = path.resolve(process.argv[2] ?? "target/release/oreofx-mcp.exe");
const parent = path.resolve(process.argv[3] ?? "test-output");
fs.mkdirSync(parent, { recursive: true });
const root = fs.mkdtempSync(path.join(parent, "vision-"));
const steps = [];
function add(name, args = {}, out) {
    steps.push({ name, arguments: args, out });
    return steps.length - 1;
}

add("project_create", { preset: 1 });
add("simulation_set", { grid: 128, seed: 612 });
add("timeline_set", { frames: 12, size: 256, fps: 30, first: 0, last: 11 });
const before = add("project_get");
const quality = add("analyze_quality", { width: 256, out: "analysis.json" });
add("render_animation", { path: "rgba.png" });
add("render_shp", { path: "sprite", half: true, diffusion: 30 });
add("render_directions", { path: "views", directions: 8 });
const ref = add("reference_profile", { path: "rgba.png", out: "motion.json", count: 2 });
const bounds = add("reference_profile", { path: "motion.json", features: ["timing", "bounds"], start: 3, count: 1 });
const pixel = add("export_validate", {
    path: "rgba.png", compare_project: true, expected: { frames: 12, format: "APNG", width: 256, height: 256, fps: 30 },
});
const sprite = add("export_validate", {
    path: "sprite", source: "rgba.png", preview: true,
    expected: { format: "SHP", width: 128, height: 128, frames: 12, max_palette_rgb_mae: 0.10 },
    out: "loss.json"
}, "dither.png");
const directions = add("export_validate", {
    path: "views", expected: { frames: 12, directions: 8, format: "APNG", fps: 30 },
});
const film = add("scene_preview", {
    path: "sprite/FX.shp", width: 180, height: 160, grid: true,
    backgrounds: ["grass", "city", "sand", "night", "snow", "water"], columns: 3,
    out: "terrain.apng", fps: 30
}, "terrain.png");
const mount = add("scene_preview", {
    path: "views", directions: 8, index: 5, unit: "tank", mount: "muzzle",
    width: 196, height: 192, columns: 4
}, "mount.png");
const actual = add("reference_profile", { path: "terrain.apng", count: 1 });
const after = add("project_get");

fs.writeFileSync(path.join(root, "steps.json"), JSON.stringify(steps));
function run(...args) {
    const proc = spawnSync(executable, [...args, "--root", root], {
        encoding: "utf8", windowsHide: true, maxBuffer: 8 << 20, timeout: 180000,
    });
    if (proc.error) throw proc.error;
    return proc;
}
const batch = run("--batch", path.join(root, "steps.json"));
assert.equal(batch.status, 0, batch.stderr);
const result = JSON.parse(batch.stdout);
assert.deepEqual(result[before].project, result[after].project);
assert.equal(result[quality].frame_count, 12);
assert.equal(result[ref].next_start, 2);
assert.equal(result[bounds].frames[0].frame, 3);
assert.equal(result[bounds].frames[0].brightness, undefined);
assert.equal(result[bounds].events, undefined);
assert.equal(result[pixel].comparison.changed_pixels, 0);
assert.equal(result[sprite].palette.transparent_index, 0);
assert.equal(result[sprite].transparency.partial, 0);
assert.ok(result[sprite].comparison.block_coverage_mae <= result[sprite].comparison.alpha_mae);
assert.equal(result[directions].views.length, 8);
for (const i of [pixel, sprite, directions]) {
    assert.deepEqual(result[i].mismatches, []);
    assert.equal(result[i].valid, true, JSON.stringify(result[i].issues));
}
assert.equal(result[film].scenes.length, 6);
assert.equal(result[actual].frame_count, 12);
assert.deepEqual(result[actual].size, [540, 320]);
assert.equal(result[mount].scenes.length, 8);
for (const file of ["dither.png", "terrain.png", "terrain.apng", "mount.png", "analysis.json", "motion.json", "loss.json"]) {
    assert.ok(fs.statSync(path.join(root, file)).size > 100, file);
}
const ro = run("--call", "scene_preview", JSON.stringify({ path: "rgba.png", out: "blocked.png" }), "--read-only");
assert.notEqual(ro.status, 0);
assert.ok(!fs.existsSync(path.join(root, "blocked.png")));
console.log(JSON.stringify({ root, score: result[quality].score, readback: result[pixel].comparison.changed_pixels,
    palette_rgb_mae: result[sprite].comparison.palette_rgb_mae, alpha_mae: result[sprite].comparison.alpha_mae,
    block_coverage_mae: result[sprite].comparison.block_coverage_mae, scenes: result[film].scenes.length,
    directions: result[directions].views.length }, null, 2));
