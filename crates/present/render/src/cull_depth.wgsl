// The pyramid of the farthest linear depth, in metres, in one compute pass of two dispatches.
//
// `top` reads the scene's depth once, all samples of each pixel, and writes levels 0 to 3. `rest`
// reads level 3 and writes levels 4 to 7. Each workgroup halves its tile in workgroup memory, so
// no level waits for a pass of its own. Level 0 is as large as the picture, rounded up to a
// multiple of 128 pixels: so each level is exactly half the one before, and texel `t` of level `l`
// covers the pixels `t << l` up to `(t + 1) << l`. Pixels beyond the picture count as 0 metres,
// which never hides anything.

struct Params {
    near: f32,
    far: f32,
    // The picture, in pixels.
    frame: vec2u,
}

@group(0) @binding(0) var<uniform> p: Params;
// As the scene's first pass left it, with its samples: `depth_source` makes it a plain depth for
// 1 sample. Only `top` reads it.
@group(0) @binding(1) var depth: texture_depth_multisampled_2d;
// Level 3. Only `rest` reads it.
@group(0) @binding(2) var source: texture_2d<f32>;
// Four levels: 0 to 3 for `top`, 4 to 7 for `rest`.
@group(0) @binding(3) var out0: texture_storage_2d<r32float, write>;
@group(0) @binding(4) var out1: texture_storage_2d<r32float, write>;
@group(0) @binding(5) var out2: texture_storage_2d<r32float, write>;
@group(0) @binding(6) var out3: texture_storage_2d<r32float, write>;

const SIDE: u32 = 8u;

var<workgroup> tile: array<f32, 64>;

// The farthest of the samples of a pixel, in metres: a block is hidden only if every sample of it
// is.
fn farthest(at: vec2u) -> f32 {
    if any(at >= p.frame) {
        return 0.0;
    }
    var most = 0.0;
    for (var s = 0; s < i32(textureNumSamples(depth)); s++) {
        most = max(most, textureLoad(depth, at, s));
    }
    return p.near * p.far / (p.far - most * (p.far - p.near));
}

fn most4(a: f32, b: f32, c: f32, d: f32) -> f32 {
    return max(max(a, b), max(c, d));
}

// Each lane of the `n` by `n` square holds `v`. Gives each lane of the square half as wide the
// farthest of its 2 by 2 block, and the others 0.
fn halve(lane: vec2u, v: f32, n: u32) -> f32 {
    // Until every lane has read the tile of the step before.
    workgroupBarrier();
    if all(lane < vec2u(n)) {
        tile[lane.y * SIDE + lane.x] = v;
    }
    workgroupBarrier();
    var most = 0.0;
    if all(lane < vec2u(n / 2u)) {
        let i = lane.y * 2u * SIDE + lane.x * 2u;
        most = most4(tile[i], tile[i + 1u], tile[i + SIDE], tile[i + SIDE + 1u]);
    }
    return most;
}

// Each lane reads a block of 2 by 2 pixels: a workgroup covers 16 by 16 of level 0.
@compute @workgroup_size(8, 8)
fn top(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_id) id: vec3u) {
    let lane = id.xy;
    let at = (group.xy * SIDE + lane) * 2u;
    let a = farthest(at);
    let b = farthest(at + vec2u(1u, 0u));
    let c = farthest(at + vec2u(0u, 1u));
    let d = farthest(at + vec2u(1u, 1u));
    textureStore(out0, at, vec4f(a));
    textureStore(out0, at + vec2u(1u, 0u), vec4f(b));
    textureStore(out0, at + vec2u(0u, 1u), vec4f(c));
    textureStore(out0, at + vec2u(1u, 1u), vec4f(d));
    let one = most4(a, b, c, d);
    textureStore(out1, group.xy * SIDE + lane, vec4f(one));
    let two = halve(lane, one, 8u);
    if all(lane < vec2u(4u)) {
        textureStore(out2, group.xy * 4u + lane, vec4f(two));
    }
    let three = halve(lane, two, 4u);
    if all(lane < vec2u(2u)) {
        textureStore(out3, group.xy * 2u + lane, vec4f(three));
    }
}

// As `top`, from level 3: a workgroup covers 16 by 16 of it.
@compute @workgroup_size(8, 8)
fn rest(@builtin(workgroup_id) group: vec3u, @builtin(local_invocation_id) id: vec3u) {
    let lane = id.xy;
    let at = (group.xy * SIDE + lane) * 2u;
    let four = most4(
        textureLoad(source, at, 0).r,
        textureLoad(source, at + vec2u(1u, 0u), 0).r,
        textureLoad(source, at + vec2u(0u, 1u), 0).r,
        textureLoad(source, at + vec2u(1u, 1u), 0).r,
    );
    textureStore(out0, group.xy * SIDE + lane, vec4f(four));
    let five = halve(lane, four, 8u);
    if all(lane < vec2u(4u)) {
        textureStore(out1, group.xy * 4u + lane, vec4f(five));
    }
    let six = halve(lane, five, 4u);
    if all(lane < vec2u(2u)) {
        textureStore(out2, group.xy * 2u + lane, vec4f(six));
    }
    let seven = halve(lane, six, 2u);
    if all(lane < vec2u(1u)) {
        textureStore(out3, group.xy + lane, vec4f(seven));
    }
}
