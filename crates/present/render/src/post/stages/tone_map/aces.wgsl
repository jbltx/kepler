// Values: exposure. Stephen Hill's fit of ACES: the reference rendering and output transforms
// for an sRGB screen, from and to linear Rec. 709. See
// https://github.com/TheRealMJP/BakingLab/blob/master/BakingLab/ACES.hlsl

const ACES_INPUT = mat3x3f(
    vec3f(0.59719, 0.07600, 0.02840),
    vec3f(0.35458, 0.90834, 0.13383),
    vec3f(0.04823, 0.01566, 0.83777),
);

const ACES_OUTPUT = mat3x3f(
    vec3f(1.60475, -0.10208, -0.00327),
    vec3f(-0.53108, 1.10813, -0.07276),
    vec3f(-0.07367, -0.00605, 1.07602),
);

fn rrt_and_odt(v: vec3f) -> vec3f {
    let a = v * (v + 0.0245786) - 0.000090537;
    let b = v * (0.983729 * v + 0.4329510) + 0.238081;
    return a / b;
}

@fragment
fn aces(in: Varying) -> @location(0) vec4f {
    let c = max(nearest(source, in.uv, vec2i(0)).rgb * values[0], vec3f(0.0));
    let mapped = ACES_OUTPUT * rrt_and_odt(ACES_INPUT * c);
    return vec4f(clamp(mapped, vec3f(0.0), vec3f(1.0)), 1.0);
}
