// Values: strength, and how many levels the glow adds together.

@fragment
fn add(in: Varying) -> @location(0) vec4f {
    let c = nearest(source, in.uv, vec2i(0));
    let glow = bilinear(glow, in.uv).rgb / values[1];
    return vec4f(c.rgb + values[0] * glow, c.a);
}
