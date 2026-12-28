// Values: threshold, span. Lottes's FXAA in its small form: blurs along the edge's direction,
// unless that goes beyond the colours around. See
// https://developer.download.nvidia.com/assets/gamedev/files/sdk/11/FXAA_WhitePaper.pdf

fn perceived(c: vec3f) -> f32 {
    return sqrt(luma(c));
}

@fragment
fn fxaa(in: Varying) -> @location(0) vec4f {
    let middle = nearest(source, in.uv, vec2i(0));
    if nearest(edges, in.uv, vec2i(0)).r < values[0] {
        return middle;
    }
    let t = texel_of(source);
    let nw = perceived(nearest(source, in.uv, vec2i(-1, -1)).rgb);
    let ne = perceived(nearest(source, in.uv, vec2i(1, -1)).rgb);
    let sw = perceived(nearest(source, in.uv, vec2i(-1, 1)).rgb);
    let se = perceived(nearest(source, in.uv, vec2i(1, 1)).rgb);
    let m = perceived(middle.rgb);
    let low = min(m, min(min(nw, ne), min(sw, se)));
    let high = max(m, max(max(nw, ne), max(sw, se)));
    var direction = vec2f(-((nw + ne) - (sw + se)), (nw + sw) - (ne + se));
    let reduce = max((nw + ne + sw + se) * 0.25 * (1.0 / 8.0), 1.0 / 128.0);
    let scale = 1.0 / (min(abs(direction.x), abs(direction.y)) + reduce);
    direction = clamp(direction * scale, vec2f(-values[1]), vec2f(values[1])) * t;
    let a = 0.5 * (bilinear(source, in.uv + direction * (1.0 / 3.0 - 0.5)).rgb
        + bilinear(source, in.uv + direction * (2.0 / 3.0 - 0.5)).rgb);
    let b = a * 0.5 + 0.25 * (bilinear(source, in.uv - direction * 0.5).rgb
        + bilinear(source, in.uv + direction * 0.5).rgb);
    let lb = perceived(b);
    if lb < low || lb > high {
        return vec4f(a, middle.a);
    }
    return vec4f(b, middle.a);
}
