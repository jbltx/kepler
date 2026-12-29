// Values: radius in metres, slices, steps. Writes how much of the sky each point sees, about 0 to 1,
// without the bounces of light.

// The point of the surface at the pixel of the full picture under `uv`. Not from a coarser level of
// a pyramid: a block there that covers an edge has the average depth of both sides, a surface
// that floats between them, and its blocks are a grid, so long steps would draw stripes.
fn surface_at(uv: vec2f) -> vec3f {
    let size = vec2i(textureDimensions(metres));
    let p = clamp(vec2i(uv * vec2f(size)), vec2i(0), size - 1);
    return view_position((vec2f(p) + 0.5) / vec2f(size), textureLoad(metres, p, 0).r);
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
    // A pixel of the full picture inside this one, not the average of the four: on a floor seen
    // from the side, the average depth lies under the floor, and the floor around hides it.
    let full = pixel * 2;
    let uv = (vec2f(full) + 0.5) / vec2f(textureDimensions(metres));
    let depth = textureLoad(metres, full, 0).r;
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
                let q = surface_at(at);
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
    // Not clamped to 1: one slice of a surface seen from the side can give more than 1 and the
    // next one less, and only their average over frames is right. `apply` clamps it.
    textureStore(output, pixel, vec4f(vec3f(max(seen / f32(slices), 0.0)), 1.0));
}
