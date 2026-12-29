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

// The corners of a polygon seen from a point, from it, and the edge from each to the next: given
// apart, so that a small polygon far away keeps its precision.
struct Polygon {
    corners: array<vec3f, 8>,
    edges: array<vec3f, 8>,
    count: u32,
    middle: vec3f,
}

// The polygon of area light `l` seen from `world`. No corners where it gives nothing: behind a
// flat one, or on the axis of a tube.
fn polygon_of(l: Lamp, world: vec3f) -> Polygon {
    var p: Polygon;
    p.count = 0u;
    let middle = l.at - world;
    var across = l.across;
    var up = l.up;
    if l.shape != TUBE && dot(middle, l.toward) >= 0.0 {
        return p;
    }
    if l.shape == TUBE {
        let along = normalize(l.across);
        let facing = -middle + along * dot(middle, along);
        let wide = cross(along, facing);
        let w2 = dot(wide, wide);
        if w2 <= 0.0 {
            return p;
        }
        up = wide * (l.radius * inverseSqrt(w2));
    }
    var offsets: array<vec3f, 8>;
    if l.shape == DISC {
        for (var k = 0u; k < 8u; k++) {
            let a = f32(k) * PI / 4.0;
            offsets[k] = (across * cos(a) + up * sin(a)) * OCTAGON;
        }
        p.count = 8u;
    } else {
        offsets[0] = -across - up;
        offsets[1] = across - up;
        offsets[2] = across + up;
        offsets[3] = up - across;
        p.count = 4u;
    }
    var sum = vec3f(0.0);
    for (var k = 0u; k < p.count; k++) {
        p.corners[k] = middle + offsets[k];
        p.edges[k] = offsets[(k + 1u) % p.count] - offsets[k];
        sum += p.corners[k];
    }
    p.middle = sum;
    return p;
}

// The vector form factor of `p` once each point goes through `m`: Σ θ (a × b) / |a × b| / 2π,
// with a × b as a × the edge. Turned toward the polygon.
fn vector_form_factor(p: Polygon, m: mat3x3f) -> vec3f {
    var sum = vec3f(0.0);
    for (var k = 0u; k < p.count; k++) {
        let a = m * p.corners[k];
        let e = m * p.edges[k];
        let b = a + e;
        let lengths = sqrt(dot(a, a) * dot(b, b));
        if lengths > 0.0 {
            sum += cross(a, e) * (angle_over_sine(dot(a, b) / lengths) / lengths);
        }
    }
    return select(sum, -sum, dot(sum, m * p.middle) < 0.0);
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
    let p = polygon_of(l, world);
    if p.count == 0u {
        return vec3f(0.0);
    }
    let n = s.normal;
    let identity = mat3x3f(vec3f(1.0, 0.0, 0.0), vec3f(0.0, 1.0, 0.0), vec3f(0.0, 0.0, 1.0));
    let diffuse = vector_form_factor(p, identity);
    let diffuse_share = clipped(diffuse, n);
    let d = length(diffuse);
    let nl = select(0.0, clamp(dot(diffuse, n) / d, 0.0, 1.0), d > 0.0);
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
    let shine = clipped(vector_form_factor(p, bend), vec3f(0.0, 0.0, 1.0));
    let ab = split_sum(s.roughness, eye.nv);
    let entered = eye.left * (1.0 - dielectric_shine(s.roughness, nl)) * (1.0 - s.metalness);
    let light = (reflectance(s) * ab.x + ab.y) * shine + entered * diffuse_share * s.color;
    return l.color * area_fade(l, world) * light;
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
