// The soft shadows of area lights. Comes after area.wgsl, which has `light_radius`, and needs
// `ShadowView`, `ATLAS` and the bindings of shadow.wgsl.

// The samples of a soft shadow that find what stands between, and those that filter. The
// first only need the mean depth of what they find.
const SEARCH_SAMPLES: u32 = 8u;
const SOFT_SAMPLES: u32 = 16u;
// The widest filter of a soft shadow, as a share of its tile's half width.
const SOFTEST: f32 = 0.25;

// A point of a disc of radius 1, the `k`th of `n` on a spiral (Vogel 1979): evenly spread, with
// no two on a line.
fn spiral(k: u32, n: u32) -> vec2f {
    let r = sqrt((f32(k) + 0.5) / f32(n));
    let a = f32(k) * 2.39996323;
    return vec2f(cos(a), sin(a)) * r;
}

// How much of the light of area light `l` reaches `start`, a point already lifted off its surface
// of `normal`, in face `v` of its cube, from 0 to 1, or -1 where the tile knows nothing. Soft as
// Fernando's percentage-closer soft shadows (2005): first the depth of what stands between, around
// the point, then a filter as wide as the half shadow that a light of its size casts past it.
// Each sample compares with the surface's own plane, not with the point's depth, so that a wide
// filter doesn't shade its own surface.
fn soft_at(v: ShadowView, l: Lamp, start: vec3f, normal: vec3f) -> f32 {
    let c = v.from_world * vec4f(start, 1.0);
    if c.w <= 0.0 {
        return -1.0;
    }
    let p = c.xyz / c.w;
    let core = 1.0 / v.widen;
    if any(abs(p.xy) > vec2f(core)) || p.z <= 0.0 || p.z >= 1.0 {
        return -1.0;
    }
    // The depth of the view, as `perspective` in shadow.rs makes it: from w to the map and back.
    let far = max(l.reach, 1e-3);
    let near = far / 200.0;
    let a = far / (far - near);
    // The ways through the view: a point at x and y of the picture lies along `rows[0] x /
    // |rows[0]|² + rows[1] y / |rows[1]|² + rows[3]`, w times that from the light.
    let rows = transpose(v.from_world);
    let across = rows[0].xyz / dot(rows[0].xyz, rows[0].xyz);
    let upward = rows[1].xyz / dot(rows[1].xyz, rows[1].xyz);
    let ahead = rows[3].xyz;
    let wide = 1.0 / length(rows[0].xyz);
    let reach = dot(start - l.at, normal);
    let radius = light_radius(l);
    let w = c.w;
    // The depth of the surface's plane at `at` of the picture, for the map.
    let tile = v.rect.zw * f32(ATLAS) * 0.5;
    let texel = 1.0 / tile.x;
    let edge = core - 1.5 * texel;
    // What stands between: a quarter of the way from the light or further.
    let search = min(3.0 * radius / (w * wide), SOFTEST * core);
    var blockers = 0.0;
    var depth = 0.0;
    for (var k = 0u; k < SEARCH_SAMPLES; k++) {
        let at = clamp(p.xy + spiral(k, SEARCH_SAMPLES) * search, vec2f(-edge), vec2f(edge));
        let uv = v.rect.xy + (vec2f(at.x, -at.y) * 0.5 + 0.5) * v.rect.zw;
        let texels = vec2i(uv * f32(ATLAS));
        let stored = textureLoad(atlas, texels, v.page, 0);
        if stored < plane_depth(across * at.x + upward * at.y + ahead, reach, normal, p.z, a, near) {
            blockers += 1.0;
            depth += a * near / (a - stored);
        }
    }
    if blockers == 0.0 {
        return 1.0;
    }
    let between = depth / blockers;
    let half_shadow = radius * max(w - between, 0.0) / (between * w * wide);
    let spread = clamp(half_shadow, 1.5 * texel, SOFTEST * core);
    // Deep in the shadow, where all that the search found stands between and the filter is no
    // wider, the filter would find it too.
    if blockers == f32(SEARCH_SAMPLES) && spread <= search {
        return 0.0;
    }
    var light = 0.0;
    for (var k = 0u; k < SOFT_SAMPLES; k++) {
        let at = clamp(p.xy + spiral(k, SOFT_SAMPLES) * spread, vec2f(-edge), vec2f(edge));
        let uv = v.rect.xy + (vec2f(at.x, -at.y) * 0.5 + 0.5) * v.rect.zw;
        let z = plane_depth(across * at.x + upward * at.y + ahead, reach, normal, p.z, a, near);
        light += textureSampleCompareLevel(atlas, shadow_sampler, uv, v.page, z);
    }
    return light / f32(SOFT_SAMPLES);
}

// The depth in the map of the plane `reach` from the light along `normal`, where the way `d` from
// the light meets it, or `fallback` where it doesn't meet it ahead.
fn plane_depth(d: vec3f, reach: f32, normal: vec3f, fallback: f32, a: f32, near: f32) -> f32 {
    let toward = dot(d, normal);
    let w = reach / toward;
    if toward >= 0.0 || w <= near {
        // `reach` is negative where the surface faces the light.
        return fallback;
    }
    return a - a * near / w;
}
