// SPDX-License-Identifier: GPL-3.0-only
// GPU swept-sphere broad phase. Workgroups never spin on another group.
// A token is a 1-based index into the immutable input, revealing the exact
// cell in a single CAS. Aliased buckets probe onward, never merging cells.
struct Bucket {
    token: atomic<u32>,
    head: atomic<u32>,
    size: atomic<u32>,
}
struct Compact {
    count: atomic<u32>,
    status: atomic<u32>,
    _pad: vec2<u32>,
    words: array<u32>, // (offset,length) per particle, then packed keys
}
@group(0) @binding(0) var<uniform> cfg: vec4<u32>; // n, mask, scale bits, pair cap
@group(0) @binding(1) var<storage, read> sums: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read_write> table: array<Bucket>;
@group(0) @binding(3) var<storage, read_write> links: array<u32>;
@group(0) @binding(4) var<storage, read_write> result: Compact;

fn cell(i: u32) -> vec3<i32> {
    let p = floor(sums[i].xyz * bitcast<f32>(cfg.z));
    return vec3<i32>(clamp(p, vec3<f32>(-1e8), vec3<f32>(1e8)));
}
fn hash3(p: vec3<i32>) -> u32 {
    let v = bitcast<vec3<u32>>(p) * vec3<u32>(0x9e3779b9u, 0x7f4a7c15u, 0x85ebca6bu);
    var h = v.x ^ v.y ^ v.z;
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    return (h ^ (h >> 16u)) & cfg.y;
}
@compute @workgroup_size(128)
fn build(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= cfg.x) { return; }
    let p = cell(i);
    var h = hash3(p);
    for (var probe = 0u; probe < 128u; probe++) {
        let r = atomicCompareExchangeWeak(&table[h].token, 0u, i + 1u);
        if (!r.exchanged && r.old_value == 0u) { continue; }
        if (r.exchanged || all(cell(r.old_value - 1u) == p)) {
            links[i] = atomicExchange(&table[h].head, i + 1u);
            // C(2829,2) > 4 million. Detect a dense burst before traversing.
            if (atomicAdd(&table[h].size, 1u) >= 2828u) {
                atomicOr(&result.status, 1u);
            }
            return;
        }
        h = (h + 1u) & cfg.y;
    }
    atomicOr(&result.status, 2u);
}
fn find_head(p: vec3<i32>) -> u32 {
    var h = hash3(p);
    for (var probe = 0u; probe < 128u; probe++) {
        let token = atomicLoad(&table[h].token);
        if (token == 0u) { return 0u; }
        if (all(cell(token - 1u) == p)) {
            return atomicLoad(&table[h].head);
        }
        h = (h + 1u) & cfg.y;
    }
    // All successful insertions were within this probe range.
    return 0u;
}
@compute @workgroup_size(128)
fn gather(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if (i >= cfg.x || atomicLoad(&result.status) != 0u) { return; }
    let p = cell(i);
    let keys = 2u * cfg.x;
    var small: array<u32, 8>;
    var base = 0u;
    // Sparse rows are ready in one traversal. Large rows reserve their exact
    // ranges before a second traversal, avoiding fixed neighbor truncation.
    for (var pass_index = 0u; pass_index < 2u; pass_index++) {
        var found = 0u;
        for (var k = 0u; k < 27u; k++) {
            let d = vec3<i32>(i32(k/9u), i32(k/3u%3u), i32(k%3u)) - vec3<i32>(1);
            var t = find_head(p + d);
            for (var steps = 0u; t != 0u && steps < 2828u; steps++) {
                let j = t - 1u;
                t = links[j];
                if (j < i) {
                    let key = (k << 18u) | j;
                    if (pass_index != 0u) {
                        result.words[keys + base + found] = key;
                    } else if (found < 8u) {
                        small[found] = key;
                    }
                    found++;
                    // Evenly spreading 16000 neighbors over 27 cells
                    // already gives >4M pairs. This also bounds the atomic
                    // reservation counter below 2^32 for 262144 particles.
                    if (found >= 16000u) {
                        atomicOr(&result.status, 1u);
                        return;
                    }
                }
            }
        }
        if (pass_index != 0u) { return; }
        if (found != 0u) {
            base = atomicAdd(&result.count, found);
            if (base + found > cfg.w) {
                atomicOr(&result.status, 1u);
                return;
            }
        }
        result.words[2u*i] = base;
        result.words[2u*i+1u] = found;
        if (found <= 8u) {
            for (var j = 0u; j < found; j++) {
                result.words[keys + base + j] = small[j];
            }
            return;
        }
    }
}
