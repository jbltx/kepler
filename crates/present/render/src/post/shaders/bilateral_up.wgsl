// Reads `small`, `small_depth` and `depth`, both linear. Doubles `small` and prefers the pixels at
// the depth of each new one, so that an edge stays sharp. Values: how sharp an edge of depth is.

@fragment
fn bilateral_up(in: Varying) -> @location(0) vec4f {
    let size = vec2f(textureDimensions(small));
    let at = in.uv * size - 0.5;
    let base = vec2i(floor(at));
    let f = fract(at);
    let middle = nearest(depth, in.uv, vec2i(0)).r;
    let last = vec2i(size) - 1;
    var sum = vec4f(0.0);
    var weights = 0.0;
    for (var y = 0; y < 2; y++) {
        for (var x = 0; x < 2; x++) {
            let p = clamp(base + vec2i(x, y), vec2i(0), last);
            let near = mix(1.0 - f, f, vec2f(f32(x), f32(y)));
            let d = textureLoad(small_depth, p, 0).r;
            let w = near.x * near.y * exp(-abs(d - middle) / max(middle, 1e-4) * values[0]) + 1e-5;
            sum += w * textureLoad(small, p, 0);
            weights += w;
        }
    }
    return sum / weights;
}
