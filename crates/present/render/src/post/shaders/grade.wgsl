// Reads `source` and `lut`, a volume. Looks each color up in the table, in sRGB from 0 to 1.

@fragment
fn grade(in: Varying) -> @location(0) vec4f {
    let c = nearest(source, in.uv, vec2i(0));
    let n = f32(textureDimensions(lut).x);
    let at = clamp(srgb_from_linear(c.rgb), vec3f(0.0), vec3f(1.0)) * (n - 1.0) / n + 0.5 / n;
    return vec4f(textureSampleLevel(lut, linear_sampler, at, 0.0).rgb, c.a);
}
