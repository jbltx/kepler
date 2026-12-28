// Values: the middle of what to zoom into, x and y from 0 to 1, how much larger, and how large the
// inset is, as a share of the height. The inset sits in the top right corner, each pixel of the
// picture a square of pixels, so that steps and their smoothing can be seen.

@fragment
fn inset(in: Varying) -> @location(0) vec4f {
    let middle = vec2f(values[0], values[1]);
    let zoom = values[2];
    let side = values[3] * frame.size.y;
    let px = in.uv * frame.size;
    let corner = vec2f(frame.size.x - side - 12.0, 12.0);
    let inside = (px - corner) / side;
    if any(inside < vec2f(0.0)) || any(inside > vec2f(1.0)) {
        return nearest(source, in.uv, vec2i(0));
    }
    if any(inside < vec2f(0.01)) || any(inside > vec2f(0.99)) {
        return vec4f(1.0, 1.0, 1.0, 1.0);
    }
    // Whole pixels, so that each stays a sharp square.
    let picked = floor(middle * frame.size + (inside - 0.5) * side / zoom) + 0.5;
    return nearest(source, picked / frame.size, vec2i(0));
}
