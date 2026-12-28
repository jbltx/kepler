// Reads `current`, `history` and `motion`. Mixes this frame into the previous ones, where each pixel
// was then. Values: how much of this frame, and 1 to keep the history inside the colors around
// the pixel now, which hides what was uncovered.

@fragment
fn accumulate(in: Varying) -> @location(0) vec4f {
    let now = nearest(current, in.uv, vec2i(0));
    let then_uv = in.uv - nearest(motion, in.uv, vec2i(0)).xy;
    let outside = any(then_uv < vec2f(0.0)) || any(then_uv > vec2f(1.0));
    if frame.history < 0.5 || outside {
        return now;
    }
    var then = bilinear(history, then_uv);
    if values[1] > 0.5 {
        var low = now;
        var high = now;
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                let c = nearest(current, in.uv, vec2i(x, y));
                low = min(low, c);
                high = max(high, c);
            }
        }
        then = clamp(then, low, high);
    }
    return mix(then, now, values[0]);
}
