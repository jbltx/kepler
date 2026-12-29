// Values: threshold, knee. Half the size, from four pixels, each weighted by 1 / (1 + luma) so
// that one very bright pixel doesn't flicker. See Karis, "Real shading in Unreal Engine 4", 2013.

// The most light a level of the glow holds. Upsampling adds the five levels in 16 bits before
// `add.wgsl` divides them by five, so five times this must stay below 65504, or the sum becomes
// infinity. The scene gives up to 2^15, see `BRIGHTEST` in shader.wgsl.
const BRIGHTEST = 8192.0;

fn kept(c: vec3f) -> vec3f {
    let threshold = values[0];
    let knee = max(values[1], 1e-4);
    let brightness = max(c.r, max(c.g, c.b));
    // A soft step from threshold - knee / 2 to threshold + knee / 2, then straight.
    let soft = clamp(brightness - threshold + knee * 0.5, 0.0, knee);
    let above = max(soft * soft / (2.0 * knee), brightness - threshold);
    return c * above / max(brightness, 1e-4);
}

@fragment
fn bright(in: Varying) -> @location(0) vec4f {
    let t = texel_of(source) * 0.5;
    var sum = vec3f(0.0);
    var weights = 0.0;
    for (var i = 0; i < 4; i++) {
        let corner = vec2f(f32(i & 1) * 2.0 - 1.0, f32(i >> 1u) * 2.0 - 1.0);
        let c = kept(bilinear(source, in.uv + corner * t).rgb);
        let w = 1.0 / (1.0 + luma(c));
        sum += c * w;
        weights += w;
    }
    return vec4f(min(sum / weights, vec3f(BRIGHTEST)), 1.0);
}
