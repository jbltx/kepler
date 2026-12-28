// Reads `source` and `depth`, which is linear. A blur that doesn't cross edges of depth. Values:
// the radius, sigma in pixels, how sharp an edge of depth is, and 0 across or 1 down.

@fragment
fn bilateral(in: Varying) -> @location(0) vec4f {
    let radius = i32(values[0]);
    let sigma = values[1];
    let sharpness = values[2];
    let step = select(vec2i(1, 0), vec2i(0, 1), values[3] > 0.5);
    let middle = nearest(depth, in.uv, vec2i(0)).r;
    var sum = vec4f(0.0);
    var weights = 0.0;
    for (var i = -radius; i <= radius; i++) {
        let d = nearest(depth, in.uv, step * i).r;
        let far = abs(d - middle) / max(middle, 1e-4);
        let w = exp(-f32(i * i) / (2.0 * sigma * sigma) - far * sharpness);
        sum += w * nearest(source, in.uv, step * i);
        weights += w;
    }
    return sum / weights;
}
