// Reads `depth`, as the depth buffer holds it.

// In metres.
@fragment
fn linear(in: Varying) -> @location(0) vec4f {
    return vec4f(linear_depth(nearest(depth, in.uv, vec2i(0)).r));
}

// How far each pixel moved since the previous frame, in UV. Only the camera's movement: things
// that move on their own aren't known here. Zero for the sky.
@fragment
fn motion(in: Varying) -> @location(0) vec4f {
    let raw = nearest(depth, in.uv, vec2i(0)).r;
    if raw >= 1.0 {
        return vec4f(0.0);
    }
    let world = world_position(in.uv, linear_depth(raw));
    return vec4f(in.uv - previous_uv(world), 0.0, 0.0);
}
