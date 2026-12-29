// Shadows from the atlas, and cookies. Comes after area.wgsl, which has `light_radius`.
// `shadow.rs` writes the constants before this: `ATLAS`, `CASCADES`, `NO_VIEW` and `CUBE`.
// `shader.wgsl` has the bindings: `atlas`, `shadow_sampler`, `shadow_views`, `cookies` and
// `cookie_sampler`.

// A view of the shadows. See `ShadowView` in shadow.rs.
struct ShadowView {
    from_world: mat4x4f,
    // Where its tile lies in its page: the corner, then the size, from 0 to 1.
    rect: vec4f,
    // -1 without a tile: the view only places a cookie.
    page: i32,
    // The size of a texel in metres, at one metre from the light for a perspective view.
    texel: f32,
    // Of a cascade: how far from the eye it reaches, in depth.
    far: f32,
    // How much larger the tile is than what the view must show.
    widen: f32,
}

// How much of the light of view `v` reaches `world`, from 0 to 1, or -1 where its tile knows
// nothing. `normal` is that of the surface and `to_light` the way to the light.
fn shadow_in(v: ShadowView, world: vec3f, normal: vec3f, to_light: vec3f) -> f32 {
    // A texel of a perspective view grows with the distance, which is w.
    let w = (v.from_world * vec4f(world, 1.0)).w;
    return shadow_at(v, lifted(world, normal, to_light, v.texel * max(w, 0.0)));
}

// `world` a bit above its surface, where `texel` is the size of a texel of the map in metres. A
// surface would shade itself where the map is coarser than the picture. So look above it, by a
// texel where it faces the light and three where the light comes in flat.
fn lifted(world: vec3f, normal: vec3f, to_light: vec3f, texel: f32) -> vec3f {
    let slope = 1.0 - max(dot(normal, to_light), 0.0);
    return world + normal * (texel * (1.0 + 2.0 * slope));
}

// How much of the light of view `v` reaches `start`, a point already lifted off its surface, from
// 0 to 1, or -1 where its tile knows nothing.
fn shadow_at(v: ShadowView, start: vec3f) -> f32 {
    let c = v.from_world * vec4f(start, 1.0);
    if c.w <= 0.0 {
        return -1.0;
    }
    let p = c.xyz / c.w;
    // The samples around a point stay inside the tile.
    let core = 1.0 / v.widen;
    if any(abs(p.xy) > vec2f(core)) || p.z <= 0.0 || p.z >= 1.0 {
        return -1.0;
    }
    let at = v.rect.xy + (vec2f(p.x, -p.y) * 0.5 + 0.5) * v.rect.zw;
    let texel = 1.0 / f32(ATLAS);
    var light = 0.0;
    for (var x = -1; x <= 1; x++) {
        for (var y = -1; y <= 1; y++) {
            let corner = at + vec2f(f32(x), f32(y)) * texel;
            light += textureSampleCompareLevel(atlas, shadow_sampler, corner, v.page, p.z);
        }
    }
    return light / 9.0;
}

// The cascades from `first` of a light from `to_light`: the first that reaches past the point and
// knows it. Beyond the last, light.
fn cascaded(first: u32, world: vec3f, normal: vec3f, to_light: vec3f) -> f32 {
    if first == NO_VIEW {
        return 1.0;
    }
    let depth = -(globals.grid.eye_from_world * vec4f(world, 1.0)).z;
    for (var c = 0u; c < CASCADES; c++) {
        let v = shadow_views[first + c];
        if depth <= v.far {
            let light = shadow_in(v, world, normal, to_light);
            if light >= 0.0 {
                return light;
            }
        }
    }
    return 1.0;
}

// The face of a cube that looks toward `way`, in the order of `FACES` in view.rs: +X, -X, +Y, -Y,
// +Z, -Z.
fn face_toward(way: vec3f) -> u32 {
    let a = abs(way);
    if a.x >= a.y && a.x >= a.z {
        return select(1u, 0u, way.x >= 0.0);
    }
    if a.y >= a.z {
        return select(3u, 2u, way.y >= 0.0);
    }
    return select(5u, 4u, way.z >= 0.0);
}

// What reaches `world` of the light of lamp `l`: its shadows times its cookie, each colour.
fn lamp_through(l: Lamp, world: vec3f, normal: vec3f, to_light: vec3f) -> vec3f {
    if l.shadow == NO_VIEW {
        return vec3f(1.0);
    }
    let first = l.shadow & ~CUBE;
    if (l.shadow & CUBE) != 0u {
        // Lifted once, then looked up in the face that holds that point. Lifted again by the
        // texel of that face, it could leave the face near its edge, and the tile knows nothing
        // there. Every face has the same texel, and w on the face that holds a point is its
        // largest coordinate.
        let away = world - l.at;
        let w = max(max(abs(away.x), abs(away.y)), abs(away.z));
        let start = lifted(world, normal, to_light, shadow_views[first].texel * w);
        let v = shadow_views[first + face_toward(start - l.at)];
        var light = 0.0;
        if l.shape != 0u {
            light = soft_at(v, l, start, normal);
        } else {
            light = shadow_at(v, start);
        }
        return vec3f(select(1.0, light, light >= 0.0));
    }
    let v = shadow_views[first];
    var through = vec3f(1.0);
    if v.page >= 0 {
        let light = shadow_in(v, world, normal, to_light);
        through = vec3f(select(1.0, light, light >= 0.0));
    }
    if l.cookie != NO_VIEW {
        through *= cookie_of(v, world, l.cookie);
    }
    return through;
}

// The colour of `layer` of the cookies where view `v` sees `world`. The cookie fills the square
// around the spot's cone.
fn cookie_of(v: ShadowView, world: vec3f, layer: u32) -> vec3f {
    let c = v.from_world * vec4f(world, 1.0);
    if c.w <= 0.0 {
        return vec3f(0.0);
    }
    let p = c.xy / c.w * v.widen;
    let at = vec2f(p.x, -p.y) * 0.5 + 0.5;
    return textureSampleLevel(cookies, cookie_sampler, at, layer, 0.0).rgb;
}

// The most samples of a soft shadow: as many to find what stands between, as many to filter.
const SOFT_SAMPLES: u32 = 16u;
// The widest filter of a soft shadow, as a share of its tile's half width.
const SOFTEST: f32 = 0.25;

// A point of a disc of radius 1, the `k`th of `SOFT_SAMPLES` on a spiral (Vogel 1979): evenly
// spread, with no two on a line.
fn spiral(k: u32) -> vec2f {
    let r = sqrt((f32(k) + 0.5) / f32(SOFT_SAMPLES));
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
    for (var k = 0u; k < SOFT_SAMPLES; k++) {
        let at = clamp(p.xy + spiral(k) * search, vec2f(-edge), vec2f(edge));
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
    var light = 0.0;
    for (var k = 0u; k < SOFT_SAMPLES; k++) {
        let at = clamp(p.xy + spiral(k) * spread, vec2f(-edge), vec2f(edge));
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
