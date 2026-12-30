// Culls the instances of each batch on the graphics card, in two passes.
//
// `early` keeps those that were visible in the last frame and are inside the view. The scene draws
// them for their depth, which becomes a pyramid of the farthest depth of each block. `late` tests
// every instance inside the view against that pyramid, keeps those that show, and remembers them
// for the next frame. The scene then draws again from a clear start, all that `late` kept in the
// order of the frame, so that of two at the same depth the first wins, whatever the last frame
// saw. An instance hidden in the last frame and visible now is drawn late, so culling never
// removes a visible one.
//
// One workgroup compacts one batch at a time, in the order of its instances, so that the same
// frame always draws the same instances in the same order.

struct Params {
    picture_from_world: mat4x4f,
    eye: vec3f,
    near: f32,
    // Of length one.
    forward: vec3f,
    // Where the bounds start in `input`.
    bounds_at: u32,
    batches: u32,
    // Where the draws start in `state`: first those of `early`, then those of `late`.
    args_at: u32,
    pad: vec2u,
}

@group(0) @binding(0) var<uniform> p: Params;
// The first instance and the count of each batch, then the sphere around each instance.
@group(0) @binding(1) var<storage, read> input: array<vec4u>;
// The instances of the frame, `WORDS` each.
@group(0) @binding(2) var<storage, read> instances: array<u32>;
// The instances that are drawn, at the same place as in `instances`, those of a batch first.
@group(0) @binding(3) var<storage, read_write> out: array<u32>;
// Whether each instance was visible in the last frame, then the indirect draws.
@group(0) @binding(4) var<storage, read_write> state: array<u32>;
// The farthest linear depth of each block, in metres. `early` doesn't read it.
@group(0) @binding(5) var hiz: texture_2d<f32>;

const WORDS: u32 = 15u;
// How far the depth buffer may be from a surface's true depth, in its own units: a few steps of an
// f32 just below one, for the rounding of the projection, of the rasterizer and of `linear_depth`.
const DEPTH_ERROR: f32 = 8.0 / 16777216.0;
const SIZE: u32 = 64u;

var<workgroup> sums: array<u32, SIZE>;
var<workgroup> count: u32;

fn corner(c: vec3f, r: f32, k: u32) -> vec4f {
    let s = vec3f(f32(k & 1u), f32((k >> 1u) & 1u), f32((k >> 2u) & 1u)) * 2.0 - 1.0;
    return p.picture_from_world * vec4f(c + s * r, 1.0);
}

// Whether any of the cube around the sphere may be inside the view. The cube is outside if all
// its corners are outside one plane: each plane is a linear test in clip space, also behind the eye.
fn inside(c: vec3f, r: f32) -> bool {
    var outside = array<bool, 6>(true, true, true, true, true, true);
    for (var k = 0u; k < 8u; k++) {
        let q = corner(c, r, k);
        outside[0] = outside[0] && q.x < -q.w;
        outside[1] = outside[1] && q.x > q.w;
        outside[2] = outside[2] && q.y < -q.w;
        outside[3] = outside[3] && q.y > q.w;
        outside[4] = outside[4] && q.z < 0.0;
        outside[5] = outside[5] && q.z > q.w;
    }
    return !(outside[0] || outside[1] || outside[2] || outside[3] || outside[4] || outside[5]);
}

// Whether the sphere is behind the depth of every pixel that it may cover. Each doubt says no.
fn hidden(c: vec3f, r: f32) -> bool {
    let nearest = dot(c - p.eye, p.forward) - r;
    if nearest <= p.near {
        return false;
    }
    var low = vec2f(3.4e38);
    var high = vec2f(-3.4e38);
    for (var k = 0u; k < 8u; k++) {
        let q = corner(c, r, k);
        if q.w <= 0.0 {
            return false;
        }
        let ndc = q.xy / q.w;
        low = min(low, ndc);
        high = max(high, ndc);
    }
    let size = vec2f(textureDimensions(hiz, 0));
    // In pixels, down, one more on each side for the rounding of the rasterizer.
    let a = max((vec2f(low.x, -high.y) * 0.5 + 0.5) * size - 1.0, vec2f(0.0));
    let b = min((vec2f(high.x, -low.y) * 0.5 + 0.5) * size + 1.0, size - 1.0);
    if any(b < a) {
        return false;
    }
    // The level where the rectangle is at most two texels wide.
    let extent = max(b.x - a.x, b.y - a.y);
    var level = 0u;
    if extent > 2.0 {
        level = min(u32(ceil(log2(extent * 0.5))), textureNumLevels(hiz) - 1u);
    }
    // As the pyramid's passes size each level. Some drivers give the size of level 0 for any.
    let dims = max(vec2i(textureDimensions(hiz, 0)) >> vec2u(level), vec2i(1));
    let ratio = vec2f(dims) / size;
    // Each level halves with integer division, so a pixel lands up to two texels before where the
    // ratio puts it, or one after. See `a_pixel_lands_near_where_the_ratio_puts_it` in `cull.rs`.
    let low_texel = max(vec2i(floor(a * ratio)) - 2, vec2i(0));
    let high_texel = min(vec2i(floor(b * ratio)) + 1, dims - 1);
    var farthest = 0.0;
    for (var y = low_texel.y; y <= high_texel.y; y++) {
        for (var x = low_texel.x; x <= high_texel.x; x++) {
            farthest = max(farthest, textureLoad(hiz, vec2i(x, y), i32(level)).r);
        }
    }
    // A step `e` of the depth buffer is `e * z * z * (far - near) / (near * far)` metres at depth
    // `z`, so far away a surface may read back half a metre nearer than it is. As a fraction of
    // `z`, that is less than `e * z / near`.
    return nearest > farthest * (1.0001 + DEPTH_ERROR * farthest / p.near);
}

fn cull(late: bool, group: u32, groups: u32, lane: u32) {
    for (var b = group; b < p.batches; b += groups) {
        if lane == 0u {
            count = input[b].y;
        }
        let n = workgroupUniformLoad(&count);
        let first = input[b].x;
        var written = 0u;
        for (var start = 0u; start < n; start += SIZE) {
            let k = start + lane;
            var keep = false;
            if k < n {
                let i = first + k;
                let sphere = bitcast<vec4f>(input[p.bounds_at + i]);
                let seen = inside(sphere.xyz, sphere.w);
                if late {
                    keep = seen && !hidden(sphere.xyz, sphere.w);
                    state[i] = select(0u, 1u, keep);
                } else {
                    keep = state[i] != 0u && seen;
                }
            }
            sums[lane] = select(0u, 1u, keep);
            workgroupBarrier();
            for (var step = 1u; step < SIZE; step <<= 1u) {
                var add = 0u;
                if lane >= step {
                    add = sums[lane - step];
                }
                workgroupBarrier();
                sums[lane] += add;
                workgroupBarrier();
            }
            if keep {
                let source = (first + k) * WORDS;
                let place = (first + written + sums[lane] - 1u) * WORDS;
                for (var w = 0u; w < WORDS; w++) {
                    out[place + w] = instances[source + w];
                }
            }
            written += sums[SIZE - 1u];
            workgroupBarrier();
        }
        if lane == 0u {
            let slot = select(b, p.batches + b, late);
            state[p.args_at + slot * 5u + 1u] = written;
        }
        workgroupBarrier();
    }
}

@compute @workgroup_size(64)
fn early(
    @builtin(workgroup_id) group: vec3u,
    @builtin(num_workgroups) groups: vec3u,
    @builtin(local_invocation_index) lane: u32,
) {
    cull(false, group.x, groups.x, lane);
}

@compute @workgroup_size(64)
fn late(
    @builtin(workgroup_id) group: vec3u,
    @builtin(num_workgroups) groups: vec3u,
    @builtin(local_invocation_index) lane: u32,
) {
    cull(true, group.x, groups.x, lane);
}
