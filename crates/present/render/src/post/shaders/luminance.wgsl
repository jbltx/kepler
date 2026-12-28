// Reads `source`. Luma, and its base-two logarithm.

@fragment
fn luminance(in: Varying) -> @location(0) vec4f {
    let l = luma(nearest(source, in.uv, vec2i(0)).rgb);
    return vec4f(l, log2(max(l, 1e-5)), 0.0, 1.0);
}
