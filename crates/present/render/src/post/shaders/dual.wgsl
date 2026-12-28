// Reads `source`. The dual filter: halve with `dual_down`, double with `dual_up`. See Bjørge,
// "Bandwidth-efficient rendering", SIGGRAPH 2015.

@fragment
fn dual_down(in: Varying) -> @location(0) vec4f {
    let t = texel_of(source);
    var sum = bilinear(source, in.uv) * 4.0;
    sum += bilinear(source, in.uv - t) + bilinear(source, in.uv + t);
    sum += bilinear(source, in.uv + vec2f(t.x, -t.y)) + bilinear(source, in.uv + vec2f(-t.x, t.y));
    return sum / 8.0;
}

@fragment
fn dual_up(in: Varying) -> @location(0) vec4f {
    let t = texel_of(source) * 0.5;
    var sum = bilinear(source, in.uv + vec2f(-t.x * 2.0, 0.0));
    sum += bilinear(source, in.uv + vec2f(t.x * 2.0, 0.0));
    sum += bilinear(source, in.uv + vec2f(0.0, -t.y * 2.0));
    sum += bilinear(source, in.uv + vec2f(0.0, t.y * 2.0));
    sum += bilinear(source, in.uv + vec2f(-t.x, t.y)) * 2.0;
    sum += bilinear(source, in.uv + vec2f(t.x, t.y)) * 2.0;
    sum += bilinear(source, in.uv + vec2f(t.x, -t.y)) * 2.0;
    sum += bilinear(source, in.uv + vec2f(-t.x, -t.y)) * 2.0;
    return sum / 12.0;
}
