// Between the scene and the post passes, and from them to the frame.

@vertex
fn full_screen(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let corner = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(corner * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0);
}

@group(0) @binding(0) var color: texture_2d<f32>;

// The frame holds 0 to 1. Light beyond is cut here, unless a stage mapped its tones before.
@fragment
fn present(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let c = textureLoad(color, vec2i(at.xy), 0).rgb;
    return vec4f(clamp(c, vec3f(0.0), vec3f(1.0)), 1.0);
}
