// Reads `source`. Values: the side n, odd, then n * n weights, row by row from the top.

@fragment
fn convolve(in: Varying) -> @location(0) vec4f {
    let n = i32(values[0]);
    let half = n / 2;
    var sum = vec4f(0.0);
    for (var y = 0; y < n; y++) {
        for (var x = 0; x < n; x++) {
            let weight = values[u32(y * n + x) + 1u];
            sum += weight * nearest(source, in.uv, vec2i(x - half, y - half));
        }
    }
    return sum;
}
