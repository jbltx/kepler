// Reads `small` and `large`. Values: the radius of the tent in pixels of `small`, and how much of
// it to add to `large`.

@fragment
fn upsample(in: Varying) -> @location(0) vec4f {
    let t = texel_of(small) * values[0];
    var sum = bilinear(small, in.uv) * 4.0;
    sum += (bilinear(small, in.uv + vec2f(-t.x, 0.0)) + bilinear(small, in.uv + vec2f(t.x, 0.0))
        + bilinear(small, in.uv + vec2f(0.0, -t.y)) + bilinear(small, in.uv + vec2f(0.0, t.y))) * 2.0;
    sum += bilinear(small, in.uv - t) + bilinear(small, in.uv + t)
        + bilinear(small, in.uv + vec2f(t.x, -t.y)) + bilinear(small, in.uv + vec2f(-t.x, t.y));
    return nearest(large, in.uv, vec2i(0)) + values[1] * sum / 16.0;
}
