// Reads `source`. One step of the Kawase blur. Values: its offset in pixels, usually 0, 1, 2, 2, 3.

@fragment
fn kawase(in: Varying) -> @location(0) vec4f {
    let t = texel_of(source) * (values[0] + 0.5);
    let sum = bilinear(source, in.uv - t) + bilinear(source, in.uv + t)
        + bilinear(source, in.uv + vec2f(t.x, -t.y)) + bilinear(source, in.uv + vec2f(-t.x, t.y));
    return sum * 0.25;
}
