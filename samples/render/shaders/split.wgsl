// Values: where the line is, from 0 at the left to 1. Left of it the picture before the stage that
// is compared, right of it the picture after. A thin line between.

@fragment
fn split(in: Varying) -> @location(0) vec4f {
    let x = in.uv.x * frame.size.x;
    let line = values[0] * frame.size.x;
    if abs(x - line) < 1.0 {
        return vec4f(1.0, 1.0, 1.0, 1.0);
    }
    if x < line {
        return nearest(before, in.uv, vec2i(0));
    }
    return nearest(source, in.uv, vec2i(0));
}
