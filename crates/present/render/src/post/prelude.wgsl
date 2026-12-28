// Comes before every pass. The chain writes `frame` for each pass and each view.

struct Frame {
    // Of the target that the pass writes, in pixels, and one pixel of it in UV.
    size: vec2f,
    texel: vec2f,
    // Where this view's camera is moved inside a pixel this frame, in pixels. Zero without jitter.
    jitter: vec2f,
    // Half the width and half the height of the picture at a depth of one metre.
    ray: vec2f,
    near: f32,
    far: f32,
    // Frames since the history was cleared. History is only there from 1.
    index: u32,
    // 1 when the history targets hold the previous frame of this view, else 0.
    history: f32,
    picture_from_world: mat4x4f,
    previous_picture_from_world: mat4x4f,
    eye: vec3f,
    // Which view of the frame, from 0.
    view: u32,
    // The camera's axes in the world, of length one.
    right: vec3f,
    up: vec3f,
    forward: vec3f,
}

@group(0) @binding(0) var<uniform> frame: Frame;
// The numbers of the pass: its parameters, weights, whatever it was given.
@group(0) @binding(1) var<storage, read> values: array<f32>;
@group(0) @binding(2) var linear_sampler: sampler;
@group(0) @binding(3) var nearest_sampler: sampler;

struct Varying {
    @builtin(position) position: vec4f,
    // From the top left, 0 to 1.
    @location(0) uv: vec2f,
}

// One triangle that covers the target.
@vertex
fn full_screen(@builtin(vertex_index) i: u32) -> Varying {
    let corner = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    var out: Varying;
    out.position = vec4f(corner * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0);
    out.uv = corner;
    return out;
}
