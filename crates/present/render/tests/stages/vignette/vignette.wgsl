// Values: strength, then start. See stage.toml.

@fragment
fn vignette(in: Varying) -> @location(0) vec4f {
    let c = nearest(source, in.uv, vec2i(0));
    let away = distance(in.uv, vec2f(0.5)) / 0.70710678;
    let dark = 1.0 - values[0] * smoothstep(values[1], 1.0, away);
    return vec4f(c.rgb * dark, c.a);
}
