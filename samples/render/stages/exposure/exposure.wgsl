// Values: stops. See stage.toml.

@fragment
fn exposure(in: Varying) -> @location(0) vec4f {
    let c = nearest(source, in.uv, vec2i(0));
    return vec4f(c.rgb * exp2(values[0]), c.a);
}
