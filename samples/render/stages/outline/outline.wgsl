// Values: depth, normal, strength. See stage.toml.

@fragment
fn outline(in: Varying) -> @location(0) vec4f {
    let c = nearest(source, in.uv, vec2i(0));
    let d = nearest(depth_edges, in.uv, vec2i(0)).r;
    let n = nearest(normal_edges, in.uv, vec2i(0)).r;
    let line = max(smoothstep(values[0], values[0] * 2.0, d), smoothstep(values[1], values[1] * 2.0, n));
    return vec4f(c.rgb * (1.0 - values[2] * line), c.a);
}
