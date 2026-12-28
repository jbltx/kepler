// Reads `source`. Half the size, with 13 taps that keep small bright spots from flickering. See
// Jimenez, "Next generation post processing in Call of Duty: Advanced Warfare", 2014.

fn tap(uv: vec2f, x: f32, y: f32) -> vec4f {
    return bilinear(source, uv + vec2f(x, y) * texel_of(source));
}

@fragment
fn downsample(in: Varying) -> @location(0) vec4f {
    let a = tap(in.uv, -2.0, -2.0);
    let b = tap(in.uv, 0.0, -2.0);
    let c = tap(in.uv, 2.0, -2.0);
    let d = tap(in.uv, -1.0, -1.0);
    let e = tap(in.uv, 1.0, -1.0);
    let f = tap(in.uv, -2.0, 0.0);
    let g = tap(in.uv, 0.0, 0.0);
    let h = tap(in.uv, 2.0, 0.0);
    let i = tap(in.uv, -1.0, 1.0);
    let j = tap(in.uv, 1.0, 1.0);
    let k = tap(in.uv, -2.0, 2.0);
    let l = tap(in.uv, 0.0, 2.0);
    let m = tap(in.uv, 2.0, 2.0);
    return (d + e + i + j) * 0.125 + (a + c + k + m) * 0.03125 + (b + f + h + l) * 0.0625
        + g * 0.125;
}
