// Clustered lights: the view is cut into a grid of tiles across the picture and slices in depth,
// and a compute pass lists for each cluster the lamps that may reach into it. A pixel reads the
// list of its own cluster. `cluster.rs` has the same in Rust, and writes the constants before this:
// `TILES_X`, `TILES_Y`, `SLICES`, `CLUSTERS`, `CLUSTER_LIGHTS`, `CLUSTER_NEAR`, `SLICE_SCALE` and
// `MARGIN`.

// A lamp. See `Lamp` in light.rs.
struct Lamp {
    at: vec3f,
    reach: f32,
    // Linear, times its strength and π.
    color: vec3f,
    scale: f32,
    toward: vec3f,
    offset: f32,
    cos_outer: f32,
    sin_outer: f32,
    // The first of its views in the atlas, with `CUBE` for six, or `NO_VIEW`. See shadow.wgsl.
    shadow: u32,
    // The layer of its cookie, or `NO_VIEW`.
    cookie: u32,
    // Of an area light, see area.wgsl: half of it along its width, or along its axis for a tube.
    across: vec3f,
    // 0 for a point, else `RECTANGLE`, `DISC` or `TUBE`.
    shape: u32,
    // Of a rectangle or a disc: half of it along its height.
    up: vec3f,
    radius: f32,
}

// How a view is cut. See `Grid` in cluster.rs.
struct Grid {
    eye_from_world: mat4x4f,
    // Half the width and height of the picture at a depth of one metre.
    half: vec2f,
    // The parallel lights come first, then the lamps up to `count`.
    first: u32,
    count: u32,
    // 0 when every pixel reads every lamp, such as for the faces of a cube.
    culled: u32,
    pad: u32,
    // How far the outer clusters reach past the sides of the picture, at a depth of one metre.
    edge: vec2f,
}

// The cluster that holds a point of the world. Points outside the view go to the nearest.
fn cluster_of(g: Grid, world: vec3f) -> u32 {
    let p = (g.eye_from_world * vec4f(world, 1.0)).xyz;
    let depth = max(-p.z, CLUSTER_NEAR);
    let across = p.xy / (depth * g.half) * 0.5 + 0.5;
    let tiles = vec2f(f32(TILES_X), f32(TILES_Y));
    let tile = clamp(floor(across * tiles), vec2f(0.0), tiles - 1.0);
    let slice = clamp(floor(log(depth / CLUSTER_NEAR) * SLICE_SCALE), 0.0, f32(SLICES - 1u));
    return u32(tile.x) + TILES_X * (u32(tile.y) + TILES_Y * u32(slice));
}

struct Bounds {
    low: vec3f,
    high: vec3f,
}

// The box in the eye's space around cluster `c`, a bit larger, so that a point that rounding puts
// into a neighbour still finds its lamps.
fn cluster_bounds(g: Grid, c: u32) -> Bounds {
    let x = c % TILES_X;
    let y = (c / TILES_X) % TILES_Y;
    let z = c / (TILES_X * TILES_Y);
    let near = CLUSTER_NEAR * exp(f32(z) / SLICE_SCALE);
    let far = CLUSTER_NEAR * exp(f32(z + 1u) / SLICE_SCALE);
    let tiles = vec2f(f32(TILES_X), f32(TILES_Y));
    let low = (vec2f(f32(x), f32(y)) / tiles * 2.0 - 1.0) * g.half;
    let high = (vec2f(f32(x + 1u), f32(y + 1u)) / tiles * 2.0 - 1.0) * g.half;
    // Across, the frustum is widest at its far end, on the side away from the middle.
    // A jittered pixel at a side can show a point outside the picture, which `cluster_of` puts
    // into the outer cluster.
    let outer = g.edge * far;
    let lo = min(low * near, low * far) - select(vec2f(0.0), outer, vec2u(x, y) == vec2u(0u));
    let last = vec2u(TILES_X - 1u, TILES_Y - 1u);
    let hi = max(high * near, high * far) + select(vec2f(0.0), outer, vec2u(x, y) == last);
    let margin = MARGIN * far;
    return Bounds(vec3f(lo, -far) - margin, vec3f(hi, -near) + margin);
}

// Whether lamp `l` may light anything in `b`: its sphere meets the box, and for a cone narrower
// than a half space, the sphere around the box meets the cone (Wronski, "Cull that cone", 2016).
fn touches(g: Grid, l: Lamp, b: Bounds) -> bool {
    let at = (g.eye_from_world * vec4f(l.at, 1.0)).xyz;
    let outside = max(b.low - at, vec3f(0.0)) + max(at - b.high, vec3f(0.0));
    if dot(outside, outside) > l.reach * l.reach {
        return false;
    }
    if l.cos_outer <= 0.0 {
        return true;
    }
    let axis = (g.eye_from_world * vec4f(l.toward, 0.0)).xyz;
    let middle = (b.low + b.high) * 0.5;
    let radius = length(b.high - b.low) * 0.5;
    let v = middle - at;
    let along = dot(v, axis);
    let across = sqrt(max(dot(v, v) - along * along, 0.0));
    let beyond = l.cos_outer * across - l.sin_outer * along;
    return beyond <= radius && along >= -radius;
}
