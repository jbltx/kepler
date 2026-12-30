// Between the scene and the post passes, and from them to the frame.

@vertex
fn full_screen(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(corner * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0);
}

@group(0) @binding(0) var depth: texture_depth_multisampled_2d;

// The first sample of each pixel, so that a depth is that of one surface, never between two. With
// 1 sample, `depth_source` makes it a plain depth, and the 0 its level.
@fragment
fn copy_depth(@builtin(position) at: vec4f) -> @location(0) vec4f {
    return vec4f(textureLoad(depth, vec2i(at.xy), 0));
}
