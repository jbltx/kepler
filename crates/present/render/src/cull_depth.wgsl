// The farthest of the samples of each pixel, as the depth buffer holds it: a block of the pyramid
// is hidden only if every sample of it is.
@group(0) @binding(0) var depth: texture_depth_multisampled_2d;

@vertex
fn full_screen(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(corner * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0);
}

@fragment
fn farthest(@builtin(position) at: vec4f) -> @location(0) vec4f {
    var most = 0.0;
    for (var s = 0; s < i32(textureNumSamples(depth)); s++) {
        most = max(most, textureLoad(depth, vec2i(at.xy), s));
    }
    return vec4f(most);
}
