// Reads `source`. Each pixel is the average, the least, the most or the top left of the pixels of
// `source` that it covers. Values: 0 for the average, 1 for the least, 2 for the most, 3 for the top
// left.

@fragment
fn reduce(in: Varying) -> @location(0) vec4f {
    let wide = vec2u(textureDimensions(source));
    let to = vec2u(frame.size);
    let p = vec2u(in.position.xy);
    let start = p * wide / to;
    let mode = u32(values[0]);
    // The top left needs one load, not the whole block.
    if mode == 3u {
        return textureLoad(source, vec2i(start), 0);
    }
    let end = max(start + 1u, ((p + 1u) * wide) / to);
    var sum = vec4f(0.0);
    var low = vec4f(3.4e38);
    var high = vec4f(-3.4e38);
    for (var y = start.y; y < end.y; y++) {
        for (var x = start.x; x < end.x; x++) {
            let c = textureLoad(source, vec2i(vec2u(x, y)), 0);
            sum += c;
            low = min(low, c);
            high = max(high, c);
        }
    }
    let count = f32((end.x - start.x) * (end.y - start.y));
    switch mode {
        case 1u: { return low; }
        case 2u: { return high; }
        default: { return sum / count; }
    }
}
