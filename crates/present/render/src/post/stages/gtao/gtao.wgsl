// Values: radius in metres, slices, steps. Writes how much of the sky each point sees, from 0 to 1,
// without the bounces of light.

const LEVELS: i32 = 4;

// The point of the surface near `uv`, from a coarser level of the pyramid when the step is long:
// the middle of the block there, at its average depth. `pixels` are those of the target, which
// is half the size of level 0.
fn surface_at(uv: vec2f, pixels: f32) -> vec3f {
    let level = clamp(i32(log2(max(pixels, 1.0))) - 1, 1, LEVELS - 1);
    let size = vec2i(textureDimensions(hiz, level));
    let p = clamp(vec2i(uv * vec2f(size)), vec2i(0), size - 1);
    let middle = (vec2f(p) + 0.5) / vec2f(size);
    return view_position(middle, textureLoad(hiz, p, level).r);
}

// The part of the cosine-weighted arc from the normal at angle `n` to the horizon at `h`.
fn arc(h: f32, n: f32) -> f32 {
    return 0.25 * (-cos(2.0 * h - n) + cos(n) + 2.0 * h * sin(n));
}

@compute @workgroup_size(8, 8)
fn gtao(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= vec2u(frame.size)) {
        return;
    }
    let pixel = vec2i(id.xy);
    let uv = (vec2f(id.xy) + 0.5) * frame.texel;
    // Level 1 has the size of the target.
    let depth = textureLoad(hiz, pixel, 1).r;
    let world_normal = nearest(normals, uv, vec2i(0)).xyz;
    if depth > frame.far * 0.9 || dot(world_normal, world_normal) < 0.25 {
        textureStore(output, pixel, vec4f(1.0));
        return;
    }
    let p = view_position(uv, depth);
    let v = normalize(-p);
    let n = normalize(view_direction(world_normal));
    let radius = values[0];
    let slices = max(u32(values[1]), 1u);
    let steps = max(u32(values[2]), 1u);
    // The radius on the picture, in pixels.
    let reach = radius / (depth * frame.ray.y) * frame.size.y * 0.5;
    let turn = interleaved_noise(vec2f(id.xy), frame.index);
    let shift = interleaved_noise(vec2f(id.xy) + vec2f(17.0, 59.0), frame.index);
    var seen = 0.0;
    for (var s = 0u; s < slices; s++) {
        let phi = (f32(s) + turn) / f32(slices) * PI;
        // Right and down on the picture, right and up in the camera's space.
        let omega = vec2f(cos(phi), sin(phi));
        let direction = vec3f(omega.x, -omega.y, 0.0);
        let across = normalize(direction - dot(direction, v) * v);
        let axis = normalize(cross(direction, v));
        let projected = n - axis * dot(n, axis);
        let length_n = length(projected);
        let cos_n = clamp(dot(projected, v) / max(length_n, 1e-4), -1.0, 1.0);
        let angle_n = sign(dot(projected, across)) * acos(cos_n);
        // The cosines of the highest horizon on each side: away from omega, then along it.
        var horizons = vec2f(-1.0);
        for (var side = 0; side < 2; side++) {
            let way = select(-1.0, 1.0, side == 1);
            for (var j = 0u; j < steps; j++) {
                let t = (f32(j) + shift) / f32(steps);
                let pixels = max(t * t * reach, f32(j) + 1.0);
                let at = uv + omega * way * pixels * frame.texel;
                if any(at < vec2f(0.0)) || any(at > vec2f(1.0)) {
                    break;
                }
                let q = surface_at(at, pixels);
                let delta = q - p;
                let gap = length(delta);
                // What is farther than the radius hides nothing, with a short fade before it.
                let falloff = clamp((radius - gap) / (0.2 * radius), 0.0, 1.0);
                let cos_h = mix(-1.0, dot(delta / max(gap, 1e-4), v), falloff);
                horizons[side] = max(horizons[side], cos_h);
            }
        }
        let h0 = angle_n + max(-acos(horizons.x) - angle_n, -PI * 0.5);
        let h1 = angle_n + min(acos(horizons.y) - angle_n, PI * 0.5);
        seen += length_n * (arc(h0, angle_n) + arc(h1, angle_n));
    }
    textureStore(output, pixel, vec4f(vec3f(clamp(seen / f32(slices), 0.0, 1.0)), 1.0));
}
