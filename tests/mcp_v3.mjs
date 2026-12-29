// SPDX-License-Identifier: GPL-3.0-only
// Called by mcp.mjs against its fresh, writable stdio workspace.
import assert from 'node:assert/strict';
import * as fs from 'node:fs';
import path from 'node:path';

const readJSON = file => JSON.parse(fs.readFileSync(file, 'utf8'));

// Check the actual MCP image block. The shared call helper assumes a static PNG.
async function animation({client, invoked, root}, name, args, file, frames, width, height) {
    const result = await client.callTool({name, arguments: args});
    assert(!result.isError, name + ' ' + result.content[0]?.text);
    const images = result.content.filter(c => c.type === 'image');
    assert.equal(images.length, 1, name);
    const gif = args.format === 'gif';
    assert.equal(images[0].mimeType, gif ? 'image/gif' : 'image/png');
    const data = Buffer.from(images[0].data, 'base64');
    const info = result.structuredContent;
    assert.deepEqual(JSON.parse(result.content.find(c => c.type === 'text').text), info);
    if (info.bytes !== undefined) assert.equal(info.bytes, data.length);
    if (gif) {
        assert.match(data.toString('ascii', 0, 6), /^GIF8[79]a$/);
        assert.deepEqual([data.readUInt16LE(6), data.readUInt16LE(8)], [width, height]);
        assert.equal(data.at(-1), 0x3b);
    } else {
        assert.equal(data.toString('hex', 0, 8), '89504e470d0a1a0a');
        assert.deepEqual([data.readUInt32BE(16), data.readUInt32BE(20)], [width, height]);
        assert.equal(data[25], 6, 'RGBA');
        const ac = data.indexOf('acTL');
        assert(ac > 0, 'missing APNG animation control');
        assert.equal(data.readUInt32BE(ac + 4), frames);
        assert.equal(data.readUInt32BE(ac + 8), args.repeat === false ? 1 : 0);
        assert.equal(data.subarray(-8, -4).toString(), 'IEND');
    }
    fs.writeFileSync(path.join(root, file), data, {flag: 'wx'});
    invoked.add(name);
    return info;
}

async function transactions({call, root}) {
    const base = await call('project_get',{compact:true});
    const if_revision = base.revision;
    assert.match(if_revision, /^[0-9a-f]{64}$/);
    const snap = await call('project_snapshot', {label: '回归测试 · 初始', if_revision});
    assert.equal(snap.revision, if_revision);
    assert.equal(readJSON(path.join(root, snap.path)).seed, base.project.seed);
    assert.deepEqual((await call('project_history', {id: snap.id})).header, snap);
    const operations = [
        {name: 'layer_add', arguments: {kind: 'jet'}, as: 'nozzle'},
        {name: 'layer_update', arguments: {id: '$nozzle', strip: {name: '喷口'}}},
        {name: 'parameter_set', arguments: {values: {zoom: 0.625}}},
    ];
    const patch = {operations, label: '喷口与构图', if_revision};
    await call('project_patch', {operations: [...operations,
        {name: 'parameter_set', arguments: {values: {fire: -1}}}]}, true);
    await call('project_patch', {operations: [{name: 'project_save', arguments: {path: 'blocked.json'}}]}, true);
    assert(!fs.existsSync(path.join(root, 'blocked.json')));
    const plan = await call('project_patch', {...patch, dry_run: true});
    assert(plan.dry_run && plan.diff.total > 1);
    assert.deepEqual(await call('project_get',{compact:true}), base);
    const edit = await call('project_patch', patch);
    assert.deepEqual(edit.diff, plan.diff);
    assert.equal(edit.change_number, base.change_number + 1);
    assert.equal(edit.steps[0].id, edit.aliases.nozzle);
    assert.equal((await call('layer_get', {id: edit.aliases.nozzle})).strip.name, '喷口');
    await call('project_patch', patch, true);
    const history = await call('project_history', {count: 1});
    assert.equal(history.snapshots[0].id, snap.id);
    assert.deepEqual(history.transactions[0].steps, operations.map(op => op.name));
    assert.deepEqual(await call('project_diff', {from: snap.path}), edit.diff);
    const page = await call('project_diff', {from: snap.path, start: 1, count: 1});
    assert.deepEqual(page.changes, edit.diff.changes.slice(1, 2));
    const restore = await call('project_restore', {id: snap.id, group: 'camera', dry_run: true});
    assert.deepEqual(restore.diff.changes.map(c => c.path), ['/zoom']);
    assert.equal((await call('project_get',{compact:true})).revision, edit.revision);
    assert.equal((await call('undo')).revision, if_revision);
    assert.equal((await call('redo')).revision, edit.revision);
    assert.equal((await call('project_restore', {id: snap.id, if_revision: edit.revision})).revision, if_revision);
}

async function recipes({call}) {
    const base = await call('project_get',{compact:true});
    const info = await call('creative_info');
    assert.equal(info.version, 1);
    assert(info.semantic.profiles.he && info.semantic.controls.power);
    const tune = {profile: 'he', values: {smoke_weight: 0.45}, if_revision: base.revision};
    await call('semantic_set', {values: {power: 1.01}}, true);
    const plan = await call('semantic_set', {...tune, dry_run: true});
    assert(plan.changed > 0);
    assert.equal(plan.changed, Object.keys(plan.changes).length);
    const edit = await call('semantic_set', tune);
    assert.deepEqual(edit.changes, plan.changes);
    assert.equal((await call('undo')).revision, base.revision);
    const script = {version: 1, inputs: {arms: 3}, ops: [
        {op: 'repeat', as: 'i', count: '=arms', do: [
            {op: 'emit', angle: '=360*i/arms', pitch: '=rand(15,35)', duration: 4},
        ]},
        {op: 'curve', parameter: 'smoke', from: 0, to: 4, step: 2, percent: '=100*(1-t)'},
    ]};
    const args = {script, seed: 42, inputs: {arms: 2}};
    await call('procedural_apply', {...args, inputs: {typo: 2}}, true);
    const check = await call('procedural_check', args);
    assert(check.dry_run && check.changed);
    assert.equal(check.created.length, 2);
    assert.equal(check.stats.keys, 3);
    assert.deepEqual(await call('procedural_apply', {...args, dry_run: true}), check);
    const applied = await call('procedural_apply', {...args, if_revision: base.revision});
    assert.deepEqual(applied.created, check.created);
    assert.deepEqual((await call('layer_get',{id:0})).effect.curves.smoke.map(k => k.percent), [100, 50, 0]);
    assert.equal((await call('undo')).revision, base.revision);
}

async function library({call, root}) {
    const base = await call('project_get',{compact:true});
    const found = await call('module_search', {tags: ['wave'], mode: 'append'});
    const wave = found.modules.find(m => m.id === 'vapor7');
    assert(wave.builtin && wave.frames === 7);
    const detail = await call('module_get', {id: wave.id});
    assert.deepEqual(detail.card, wave);
    assert(detail.controls.includes('tint'));
    await call('module_insert', {id: wave.id, duration: 0}, true);
    const args = {id: wave.id, start: 2, scale: 0.8, tint: [184, 226, 255], if_revision: base.revision};
    const plan = await call('module_insert', {...args, dry_run: true});
    assert.deepEqual(await call('project_get',{compact:true}), base);
    const inserted = await call('module_insert', args);
    assert.deepEqual(inserted.ids, plan.ids);
    assert.equal(inserted.last, 8);
    const saved = await call('module_save', {layer: inserted.id, title: '试验波环', tags: ['Wave', 'wave']});
    assert.deepEqual(saved.card.tags, ['wave']);
    assert(fs.statSync(path.join(root, saved.path)).size > 100);
    const list = await call('module_search', {query: '试验波环', user_only: true});
    assert.deepEqual(list.modules, [saved.card]);
    const ids = [wave.id, saved.id];
    const sheet = await call('module_preview', {ids, width: 80, columns: 2}, false, 'v3-modules');
    assert.deepEqual(sheet.cards.map(c => c.id), ids);
    const copy = await call('module_insert', {id: saved.id, start: 9, duration: 5});
    assert.notEqual(copy.id, inserted.id);
    assert.equal(copy.remap[inserted.id], copy.id);
    assert.equal((await call('undo')).revision, inserted.revision);
    assert.equal((await call('undo')).revision, base.revision);

    const entry = await call('experience_write', {kind: 'case', scope: 'test-wave', title: '场景测试',
        note: '仅用于当前回归测试', module: saved.id, settings: {frames: 7}});
    assert.equal((await call('experience_search', {scope: 'test-fire', id: entry.id})).total, 0);
    assert.deepEqual((await call('experience_search', {scope: 'test-wave', id: entry.id})).entries, [entry]);
    const update = {id: entry.id, action: 'update', revision: entry.revision, note: '第二次测试'};
    const changed = await call('experience_write', update);
    await call('experience_write', update, true);
    assert((await call('experience_write', {action: 'delete', id: entry.id, revision: changed.revision})).deleted);
    assert.equal((await call('experience_search', {id: entry.id})).total, 0);
}

async function checkpoints({call, emit, client}) {
    const base = await call('project_get',{compact:true});
    const {config} = await call('cache_status');
    await call('cache_status', {count: 0}, true);
    await call('cache_manage', {action: 'configure', interval: 0}, true);
    await call('render_estimate', {first: 7, last: 3}, true);
    const cfg = await call('cache_manage', {action: 'configure', interval: 4, ram_mib: 96});
    assert.equal(cfg.config.interval, 4);
    const tool = (await client.listTools()).tools.find(t => t.name === 'cache_manage');
    assert.equal(tool.inputSchema.properties.background.type, 'boolean');
    const warm = {action: 'warm', frame: 1, background: true};
    await call('cache_manage', {...warm, if_revision: 'stale'}, true);
    const job = await emit('cache_manage', {...warm, if_revision: base.revision});
    assert.equal(job.frame, 1);
    assert.match(job.id, /^[0-9a-f]{64}$/);
    const pin = await call('cache_manage', {action: 'pin', frame: 3});
    assert.match(pin.id, /^[0-9a-f]{64}$/);
    const locked = await call('cache_status', {pinned: true});
    assert.equal(locked.total, 1);
    assert.equal(locked.checkpoints[0].id, pin.id);
    assert.equal(locked.checkpoints[0].frame, 3);
    const estimate = await call('render_estimate', {first: 3, last: 7, faces: 8});
    assert.equal(estimate.output_images, 40);
    assert.equal(estimate.solver_steps_cold, 8);
    assert(estimate.reused_steps >= 4);
    assert.equal(estimate.solver_steps + estimate.reused_steps, estimate.solver_steps_cold);
    await call('cache_manage', {action: 'clear'});
    assert.equal((await call('cache_status', {pinned: true})).total, 1);
    await call('cache_manage', {action: 'unpin', id: pin.id});
    assert.equal((await call('cache_manage', {action: 'clear'})).total, 0);
    await call('cache_manage', {action: 'configure', ...config});
    assert.deepEqual(await call('project_get',{compact:true}), base);
}

async function diagnostics(ctx) {
    const {call, root, emit} = ctx;
    const before = await call('project_get',{compact:true});
    const range = {first: 1, last: 7, step: 3, width: 96, fps: 25};
    await call('preview_animation', {...range, count: 3}, true);
    await call('preview_animation', {...range, format: 'apng', background: [0, 0, 0]}, true);
    for (const format of ['gif', 'apng']) {
        const file = 'v3-inline.' + format;
        const info = await animation(ctx, 'preview_animation', {...range, format, repeat: false},
            file, 3, 96, 96);
        assert.equal(info.format, format);
        assert.deepEqual(info.frames, [1, 4, 7]);
        assert.equal(info.duration_ms, 280);
        // Decode the exact bytes sent over MCP, including the short final hold.
        const decoded = await call('reference_profile', {path: file, features: ['timing']});
        assert.deepEqual(decoded.frames.map(f => Math.round(f.duration_ms)), [120, 120, 40]);
    }

    await call('analyze_quality', {frames: [1, 2], first: 1}, true);
    const report = await call('analyze_quality', {frames: [1, 4, 7], width: 96, count: 1, out: 'v3-quality.json'});
    assert.equal(report.next_start, 1);
    assert.equal(report.frames.length, 1);
    assert(report.score >= 0 && report.score <= 100);
    assert.deepEqual(readJSON(path.join(root, report.saved)).frames.map(f => f.frame), [1, 4, 7]);

    const queue = {path: 'v3-queue'};
    const project = await call('project_save', {path: 'v3-test.json'});
    const batch = await emit('render_queue', {...queue, projects: [project.saved], checkpoint: true});
    const receipt = batch.results[0];
    const file = queue.path + '/' + receipt.path;
    assert.equal(receipt.frames, 12);
    assert(fs.statSync(path.join(root, file)).size > 100);
    const status = await call('queue_status', {...queue, verify: true});
    assert.equal(status.completed, 1);
    assert.equal(status.items[0].state, 'verified');
    assert.deepEqual(status.items[0].result, receipt);
    const resumed = await emit('render_resume', queue);
    assert.equal(resumed.skipped, 1);
    assert.deepEqual(resumed.results, batch.results);
    await call('render_resume', {path: '../v3-queue'}, true);

    const profile = await call('reference_profile', {path: file, out: 'v3-reference.json', count: 2});
    assert.equal(profile.frame_count, 12);
    assert.equal(profile.next_start, 2);
    const page = await call('reference_profile', {path: profile.saved, features: ['bounds'], start: 2, count: 1});
    assert.equal(page.frames[0].frame, 2);
    assert(!('brightness' in page.frames[0]));
    const expected = {frames: 12, width: 256, height: 256, fps: 25, format: 'APNG'};
    const validation = await call('export_validate', {path: file, expected, compare_project: true,
        preview: true, out: 'v3-validated.json'}, false, 'v3-validation');
    assert.equal(validation.valid, true, JSON.stringify(validation.issues));
    assert.deepEqual(validation.mismatches, []);
    assert.equal(validation.comparison.changed_pixels, 0);
    assert.equal(readJSON(path.join(root, validation.saved)).frame_count, 12);
    const mismatch = await call('export_validate', {path: file, expected: {frames: 11}});
    assert.equal(mismatch.valid, false);
    assert.equal(mismatch.mismatches[0].property, 'frames');

    const scenes = await call('scene_preview', {path: file, frames: [2, 4, 6], backgrounds: ['grass', 'night'],
        width: 192, height: 160, grid: true, unit: 'tank', mount: 'muzzle', columns: 2, out: 'v3-scene.apng'},
        false, 'v3-scene');
    assert.deepEqual(scenes.scenes.map(s => s.background), ['grass', 'night']);
    assert(scenes.animated && scenes.scenes.every(s => s.visible_frames > 0));
    const readback = await call('reference_profile', {path: scenes.saved});
    assert.deepEqual(readback.size, [384, 160]);
    assert.equal(readback.frame_count, 3);
    assert.deepEqual(await call('project_get',{compact:true}), before);
}

async function candidates(ctx) {
    const {call, emit, root} = ctx;
    // A short analytic effect keeps the search small, with separate draft and final grids.
    await call('project_create', {preset: 6});
    await call('simulation_set', {grid: 192});
    await call('timeline_set', {first: 4, last: 12, fps: 25, size: 256});
    await call('parameter_set', {values: {zoom: 0.62}});
    const base = await call('project_get',{compact:true});
    const search = {count: 2, rounds: 1, samples: 3, width: 96, seed: 73, draft: true};
    const variation = {path: 'v3-variants'};
    const bounds = {zoom: [0.4, 1.2], 'orb.power': [0.6, 1.8]};
    await call('generate_variants', {...variation, count: 1}, true);
    await call('optimize_parameters', {...variation, bounds, locks: ['zoom'], targets: {width_px: 160}}, true);
    assert(!fs.existsSync(path.join(root, variation.path)));
    const generated = await emit('generate_variants', {...variation, ...search, bounds, locks: ['seed']});
    assert.equal(generated.completed, 2);
    assert.equal(readJSON(path.join(root, variation.path, generated.gallery)).run, generated.run);
    const review = await call('review_get', variation, false, 'v3-candidates');
    assert.equal(review.state, 'completed');
    assert.deepEqual(review.background, [33, 39, 49]);
    const background = [7, 22, 97];
    const m = await call('preview_sheet', {width: 80, frames: [4, 6]});
    const flat = await call('preview_sheet', {width: 80, frames: [4, 6], background}, false, 'flat-sheet');
    assert.deepEqual(flat.frames, m.frames);
    assert.deepEqual(flat.background, background);
    const opaque = await call('reference_profile', {path: 'flat-sheet.png', features: ['timing']});
    assert.equal(opaque.frames[0].opaque_fraction, 1);
    await call('preview_frame', {background: [0, 256, 0]}, true);
    assert.equal(review.origin_revision, base.revision);
    assert.deepEqual(review.frames, [4, 8, 12]);
    assert.deepEqual(review.items.map(c => c.id), review.ranking);
    const original = review.items.find(c => c.revision === base.revision);
    const choice = review.items.find(c => c.revision !== base.revision);
    assert(original && choice);
    for (const file of [choice.project, choice.report, choice.animation, generated.sheet]) {
        assert(fs.statSync(path.join(root, variation.path, file)).size > 100, file);
    }
    const id = choice.id;
    const ids = [original.id, id];
    await call('review_compare', {...variation, ids: [id, id]}, true);
    const compare = await animation(ctx, 'review_compare',
        {...variation, ids, animation: true, difference: true, format: 'gif'}, 'v3-difference.gif', 3, 288, 96);
    assert(compare.premultiplied_mae > 0);
    assert.deepEqual(compare.frames, review.frames);
    assert.equal((await call('reference_profile', {path: 'v3-difference.gif'})).frame_count, 3);
    const detail = await animation(ctx, 'review_get',
        {...variation, id, animation: true, detail: true, format: 'apng'}, 'v3-candidate.apng', 3, 96, 96);
    assert.equal(detail.playing, id);
    assert.equal(detail.metrics.frame_count, 3);
    const vote = {...variation, id, action: 'select', against: original.id, tags: ['smaller'], note: '缩小范围'};
    await call('review_submit', {...vote, against: id}, true);
    const {feedback} = await call('review_submit', vote);
    const selected = await call('review_get', {...variation, image: false});
    assert.equal(selected.choice, id);
    assert.deepEqual(selected.feedback[0], feedback);
    assert.deepEqual(await call('project_get',{compact:true}), base);

    await call('parameter_set', {values: {zoom: 1.35}});
    await call('candidate_apply', variation, true);
    await call('candidate_apply', {...variation, allow_changed: true, if_revision: base.revision}, true);
    assert((await call('candidate_apply', {...variation, dry_run: true})).stale);
    assert.equal((await call('undo')).revision, base.revision);
    const applied = await call('candidate_apply', {...variation, if_revision: base.revision});
    assert.equal(applied.id, id);
    assert.equal(applied.revision, choice.revision);
    assert.equal(applied.diff.from, base.revision);
    const current = await call('project_get',{compact:true});
    assert.equal(current.project.seed, base.project.seed);
    const refined = await emit('refine_candidate', {from: variation.path, path: 'v3-refine', ...search, style: 'energy'});
    const fine = await call('review_get', {path: refined.path, image: false});
    assert.equal(fine.brief.origin.id, id);
    assert.deepEqual(fine.brief.origin.tags, vote.tags);
    const initial = fine.items.find(c => !c.parent);
    assert(readJSON(path.join(root, refined.path, initial.project)).zoom < (await call('parameter_list',{names:['zoom']})).zoom.value);
    assert.deepEqual(await call('project_get',{compact:true}), current);
    assert.equal((await call('undo')).revision, base.revision);

    const fit = await emit('optimize_parameters', {...search, path: 'v3-fit', rounds: 2, verify: 1,
        bounds: {zoom: [0.4, 1.4]}, constraints: {allow_clip: false, max_width_px: 256},
        reference: 'v3-candidate.apng', features: ['timing'],
        targets: {width_px: 150, samples: [{frame: 8, brightness: {value: 0.4, tolerance: 0.2, weight: 0.5}}]}});
    assert.equal(fit.trend.length, 2);
    assert(fit.trend[1] >= fit.trend[0]);
    const ranked = await call('review_get', {path: fit.path, image: false});
    assert.equal(ranked.brief.objective.reference.frame_count, 3);
    const verified = ranked.items.find(c => c.verified);
    assert.equal(verified.grid, 192);
    assert(ranked.items.some(c => c.id === verified.parent && c.grid === 128 && c.revision === verified.revision));
    const full = await call('review_get', {path: fit.path, id: verified.id, detail: true, image: false});
    const errors = full.metrics.target_errors;
    assert(errors.some(t => t.source === 'reference'));
    assert(errors.some(t => t.source === 'target' && t.frame === 8 && t.metric === 'brightness'));
    assert.equal((await call('project_get',{compact:true})).revision, base.revision);
}

export async function runV3({call, emit, root, client, invoked}) {
    const ctx = {call, emit, root, client, invoked};
    await call('project_create', {preset: 1});
    await call('simulation_set', {grid: 128, seed: 734});
    await call('timeline_set', {frames: 12, first: 0, last: 11, fps: 25, size: 256});
    await transactions(ctx);
    await recipes(ctx);
    await library(ctx);
    await checkpoints(ctx);
    await diagnostics(ctx);
    await candidates(ctx);
}
