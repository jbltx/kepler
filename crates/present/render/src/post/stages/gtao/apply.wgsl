// Values: strength, albedo. Darkens the light by the occlusion, with the bounces of light that the
// paper fits to a cubic of the albedo.

fn bounced(visibility: f32, albedo: f32) -> f32 {
    let a = 2.0404 * albedo - 0.3324;
    let b = -4.7951 * albedo + 0.6417;
    let c = 2.7552 * albedo + 0.6903;
    let x = visibility;
    return max(x, ((x * a + b) * x + c) * x);
}

@fragment
fn apply(in: Varying) -> @location(0) vec4f {
    let c = nearest(source, in.uv, vec2i(0));
    let visibility = bounced(min(bilinear(occlusion, in.uv).r, 1.0), values[1]);
    return vec4f(c.rgb * mix(1.0, visibility, values[0]), c.a);
}
