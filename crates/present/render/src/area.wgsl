// Area lights: rectangles, discs and tubes, with linearly transformed cosines. Comes after
// brdf.wgsl and the `Lamp` of cluster.wgsl. `area.rs` writes the constants before this, and has
// the same in Rust. The table is `ltc` of `brdf_tables`, see `brdf::wgsl`: `LTC_SIDE` × `LTC_SIDE`
// vec4f, row after row, `[m00, m02, m20, m22]` of the inverse of each matrix.

// The inverse of the matrix for `roughness` seen at `nv`, between the places of the table.
fn ltc_at(roughness: f32, nv: f32) -> vec4f {
    let last = f32(LTC_SIDE - 1u);
    let at = clamp(vec2f(roughness, sqrt(1.0 - clamp(nv, 0.0, 1.0))), vec2f(0.0), vec2f(1.0)) * last;
    let low = min(floor(at), vec2f(last - 1.0));
    let t = at - low;
    let row = u32(low.x) * LTC_SIDE;
    let column = u32(low.y);
    let top = mix(brdf_tables.ltc[row + column], brdf_tables.ltc[row + column + 1u], t.y);
    let below = row + LTC_SIDE;
    let bottom = mix(brdf_tables.ltc[below + column], brdf_tables.ltc[below + column + 1u], t.y);
    return mix(top, bottom, t.x);
}

// The polygon of an area light seen from a point: its middle from the point, and its corners
// around it, `across * x + up * y` for (x, y) from `first`, each turned by `turn` from the last.
// No arrays: a graphics card keeps an array it indexes in a loop in slow memory, and its
// registers would cost every pixel. Corners and edges come apart, so that a small polygon far
// away keeps its precision.
struct Polygon {
    middle: vec3f,
    across: vec3f,
    up: vec3f,
    first: vec2f,
    // cos and sin of the turn from a corner to the next.
    turn: vec2f,
    count: u32,
}

// The polygon of area light `l` seen from `world`. No corners where it gives nothing: behind a
// flat one, or on the axis of a tube.
fn polygon_of(l: Lamp, world: vec3f) -> Polygon {
    var p: Polygon;
    p.count = 0u;
    p.middle = l.at - world;
    p.across = l.across;
    p.up = l.up;
    if l.shape != TUBE && dot(p.middle, l.toward) >= 0.0 {
        return p;
    }
    if l.shape == TUBE {
        let along = normalize(l.across);
        let facing = -p.middle + along * dot(p.middle, along);
        let wide = cross(along, facing);
        let w2 = dot(wide, wide);
        if w2 <= 0.0 {
            return p;
        }
        p.up = wide * (l.radius * inverseSqrt(w2));
    }
    if l.shape == DISC {
        // A regular octagon: a turn of an eighth.
        p.first = vec2f(OCTAGON, 0.0);
        p.turn = vec2f(sqrt(0.5));
        p.count = 8u;
    } else {
        // -across - up, across - up, across + up, up - across: a quarter turn, exact.
        p.first = vec2f(-1.0);
        p.turn = vec2f(0.0, 1.0);
        p.count = 4u;
    }
    return p;
}

// What edge `e` from corner `a` adds to the vector form factor: θ (a × b) / |a × b| / 2π, with
// a × b as a × e.
fn edge_factor(a: vec3f, e: vec3f) -> vec3f {
    let b = a + e;
    let lengths = sqrt(dot(a, a) * dot(b, b));
    if lengths <= 0.0 {
        return vec3f(0.0);
    }
    return cross(a, e) * (angle_over_sine(dot(a, b) / lengths) / lengths);
}

// The vector form factors of `p` as it is and once each point goes through `m`, each turned
// toward the polygon.
struct Factors {
    plain: vec3f,
    bent: vec3f,
}

fn form_factors(p: Polygon, m: mat3x3f) -> Factors {
    var plain = vec3f(0.0);
    var bent = vec3f(0.0);
    var sum = vec3f(0.0);
    var xy = p.first;
    for (var k = 0u; k < p.count; k++) {
        var next = vec2f(xy.x * p.turn.x - xy.y * p.turn.y, xy.x * p.turn.y + xy.y * p.turn.x);
        // The last edge closes the polygon where it started.
        next = select(next, p.first, k + 1u == p.count);
        let offset = p.across * xy.x + p.up * xy.y;
        let a = p.middle + offset;
        let e = p.across * (next.x - xy.x) + p.up * (next.y - xy.y);
        plain += edge_factor(a, e);
        bent += edge_factor(m * a, m * e);
        sum += a;
        xy = next;
    }
    let toward = m * sum;
    return Factors(
        select(plain, -plain, dot(plain, sum) < 0.0),
        select(bent, -bent, dot(bent, toward) < 0.0),
    );
}

// θ / sin θ / 2π from cos θ, as Hill and Heitz fit it (2017): no atan2, whose error on a graphics
// card would not cancel between the edges of a small polygon.
fn angle_over_sine(cos: f32) -> f32 {
    let y = abs(cos);
    let a = 0.8543985 + (0.4965155 + 0.0145206 * y) * y;
    let b = 3.4175940 + (4.1616724 + y) * y;
    let v = a / b;
    return select(0.5 * inverseSqrt(max(1.0 - cos * cos, 1e-7)) - v, v, cos > 0.0);
}

// `∫ cos θ / π` over a cap of `sin2` = sin² σ that lies `cos` from the normal, cut at the
// horizon (Snyder 1996).
fn sphere_share(cos_in: f32, sin2_in: f32) -> f32 {
    let sin2 = min(sin2_in, 0.9999);
    let cos = clamp(cos_in, -1.0, 1.0);
    if cos * cos > sin2 {
        return sin2 * max(cos, 0.0);
    }
    let sin = sqrt(1.0 - cos * cos);
    let x = sqrt(1.0 / sin2 - 1.0);
    let y = clamp(-x * cos / sin, -1.0, 1.0);
    let s = sin * sqrt(1.0 - y * y);
    return max(((cos * acos(y) - x * s) * sin2 + atan(s / x)) / PI, 0.0);
}

// What a polygon of vector form factor `f` gives a surface of `normal`, as a sphere would.
fn clipped(f: vec3f, normal: vec3f) -> f32 {
    let length = length(f);
    if length <= 0.0 {
        return 0.0;
    }
    return sphere_share(dot(f, normal) / length, length);
}

// What area light `l` gives a surface `s` at `world` seen as `eye` has it, before its shadows.
fn area_light(l: Lamp, s: Surface, eye: Seen, world: vec3f) -> vec3f {
    // A cluster is a box around a part of the light's sphere: some of its pixels lie beyond.
    let fade = area_fade(l, world);
    let p = polygon_of(l, world);
    if fade <= 0.0 || p.count == 0u {
        return vec3f(0.0);
    }
    let n = s.normal;
    // The frame of the normal and the eye, then the inverse of the matrix, by columns.
    var side = eye.to_eye - n * dot(n, eye.to_eye);
    if dot(side, side) < 1e-12 {
        side = select(vec3f(1.0, 0.0, 0.0), vec3f(0.0, 0.0, 1.0), abs(n.x) > 0.9);
        side = side - n * dot(n, side);
    }
    side = normalize(side);
    let across = cross(n, side);
    let frame = transpose(mat3x3f(side, across, n));
    let t = ltc_at(max(s.roughness, SMOOTHEST), eye.nv);
    let bend = mat3x3f(vec3f(t.x, 0.0, t.z), vec3f(0.0, 1.0, 0.0), vec3f(t.y, 0.0, t.w)) * frame;
    let f = form_factors(p, bend);
    let diffuse_share = clipped(f.plain, n);
    let d = length(f.plain);
    let nl = select(0.0, clamp(dot(f.plain, n) / d, 0.0, 1.0), d > 0.0);
    let shine = clipped(f.bent, vec3f(0.0, 0.0, 1.0));
    let ab = split_sum(s.roughness, eye.nv);
    let entered = eye.left * (1.0 - dielectric_shine(s.roughness, nl)) * (1.0 - s.metalness);
    let light = (reflectance(s) * ab.x + ab.y) * shine + entered * diffuse_share * s.color;
    return l.color * fade * light;
}

// The smooth window of a lamp, from the middle of the light to its reach.
fn area_fade(l: Lamp, world: vec3f) -> f32 {
    let way = l.at - world;
    let near = dot(way, way) / max(l.reach * l.reach, 1e-8);
    let fade = clamp(1.0 - near * near, 0.0, 1.0);
    return fade * fade;
}

// The radius of area light `l` for its shadows: that of the disc of the same area, or for a tube,
// which is long and thin, half way between its half length and its radius.
fn light_radius(l: Lamp) -> f32 {
    if l.shape == TUBE {
        return 0.5 * (length(l.across) + l.radius);
    }
    if l.shape == DISC {
        return l.radius;
    }
    return sqrt(4.0 * length(l.across) * length(l.up) / PI);
}
