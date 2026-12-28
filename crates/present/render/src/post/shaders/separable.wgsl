// Reads `source`. Values: the radius, then 2 * radius + 1 weights.

fn line(uv: vec2f, step: vec2i) -> vec4f {
    let radius = i32(values[0]);
    let base = pixel_of(source, uv);
    let last = vec2i(textureDimensions(source)) - 1;
    var sum = vec4f(0.0);
    for (var i = -radius; i <= radius; i++) {
        let at = clamp(base + step * i, vec2i(0), last);
        sum += values[u32(i + radius) + 1u] * textureLoad(source, at, 0);
    }
    return sum;
}

@fragment
fn across(in: Varying) -> @location(0) vec4f {
    return line(in.uv, vec2i(1, 0));
}

@fragment
fn down(in: Varying) -> @location(0) vec4f {
    return line(in.uv, vec2i(0, 1));
}
