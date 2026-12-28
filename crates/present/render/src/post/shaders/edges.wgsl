// Reads `source`. Sobel: the strength of the edge, then the gradient across and down. Values: what
// to compare, 0 for luma, 1 for red, 2 for red relative to the middle (depth at any distance) and 3
// for the direction in RGB (normals).

fn value(uv: vec2f, x: i32, y: i32, middle: vec4f) -> vec3f {
    let c = nearest(source, uv, vec2i(x, y));
    switch u32(values[0]) {
        case 0u: { return vec3f(luma(c.rgb), 0.0, 0.0); }
        case 1u: { return vec3f(c.r, 0.0, 0.0); }
        case 2u: { return vec3f(c.r / max(abs(middle.r), 1e-6), 0.0, 0.0); }
        default: { return c.rgb; }
    }
}

@fragment
fn sobel(in: Varying) -> @location(0) vec4f {
    let m = nearest(source, in.uv, vec2i(0));
    let a = value(in.uv, -1, -1, m);
    let b = value(in.uv, 0, -1, m);
    let c = value(in.uv, 1, -1, m);
    let d = value(in.uv, -1, 0, m);
    let f = value(in.uv, 1, 0, m);
    let g = value(in.uv, -1, 1, m);
    let h = value(in.uv, 0, 1, m);
    let i = value(in.uv, 1, 1, m);
    let across = (c + 2.0 * f + i) - (a + 2.0 * d + g);
    let down = (g + 2.0 * h + i) - (a + 2.0 * b + c);
    let x = length(across);
    let y = length(down);
    return vec4f(sqrt(x * x + y * y), across.x, down.x, 1.0);
}
