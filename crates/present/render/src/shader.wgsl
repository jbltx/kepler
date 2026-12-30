// Comes after brdf.wgsl, which has `Surface`, `seen` and `reflected_seen`, ibl.wgsl, which has the light
// around, cluster.wgsl, which has `Lamp`, `Grid` and `cluster_of`, `area::shader`, which has
// `AREA_LIGHTS` and `area_light`, and shadow.wgsl, which has `ShadowView`, `cascaded` and
// `lamp_through`. `PROBES` and `LEVELS` come before them, see `ibl.rs`.

// A reflection probe: its box, how far inside it fades, and where it was captured. Probe `i` is
// cube `i + 1` of the environment, which starts with the sky's.
struct ProbeBox {
    low: vec3f,
    fade: f32,
    high: vec3f,
    at: vec3f,
}

struct Globals {
    picture_from_world: mat4x4f,
    eye: vec3f,
    // How far one can see before all fades into the sky.
    sight: f32,
    to_sun: vec3f,
    // The first of the sun's cascades in `shadow_views`, or `NO_VIEW`.
    sun_shadow: u32,
    sky: vec3f,
    probe_count: u32,
    // The light of the sun over π.
    sun: vec3f,
    pad: u32,
    grid: Grid,
    probes: array<ProbeBox, PROBES>,
}

@group(0) @binding(0) var<uniform> globals: Globals;
// Only for the passes that draw shadows: from the world to the view of the tile they draw.
@group(0) @binding(1) var<uniform> caster: mat4x4f;
// The pages of the shadow atlas, see shadow.rs.
@group(1) @binding(0) var atlas: texture_depth_2d_array;
@group(1) @binding(1) var shadow_sampler: sampler_comparison;
// The parallel lights, then the lamps, nearest first. See `Grid`.
@group(1) @binding(2) var<storage, read> lights: array<Lamp>;
// How many lamps each cluster has, then the lamps of each, `CLUSTER_LIGHTS` apart.
@group(1) @binding(3) var<storage, read> clusters: array<u32>;
// The views of the shadows of this frame: those of the sun, then those of the lights.
@group(1) @binding(4) var<storage, read> shadow_views: array<ShadowView>;
// The pictures that spots shine through, see `Renderer::set_cookies`.
@group(1) @binding(5) var cookies: texture_2d_array<f32>;
@group(1) @binding(6) var cookie_sampler: sampler;
// The pictures of a figure, each with its sampler. Things get white and a normal straight out.
@group(2) @binding(0) var base_color: texture_2d<f32>;
@group(2) @binding(1) var normal_map: texture_2d<f32>;
@group(2) @binding(2) var picture_sampler: sampler;
// Roughness in green and metalness in blue, as glTF has them. White for things.
@group(2) @binding(3) var surface_map: texture_2d<f32>;
// In red, how much light from all around reaches the surface.
@group(2) @binding(4) var occlusion_map: texture_2d<f32>;
// The colors of its own light, which `look.emissive` multiplies.
@group(2) @binding(5) var emissive_map: texture_2d<f32>;
@group(2) @binding(6) var<uniform> look: Look;
@group(2) @binding(7) var normal_sampler: sampler;
@group(2) @binding(8) var surface_sampler: sampler;
@group(2) @binding(9) var occlusion_sampler: sampler;
@group(2) @binding(10) var emissive_sampler: sampler;

// How a picture is read: `uv` is `a, b, c, set` and `more` is `d, e, f, strength`, so that the
// point of the picture is `(a u + b v + c, d u + e v + f)` of UV set `set`.
struct MapLook {
    uv: vec4f,
    more: vec4f,
}

// The rest of the material of a figure: see `texture::Look`. The maps are base color, normal,
// surface, occlusion and emissive.
struct Look {
    maps: array<MapLook, 5>,
    emissive: vec3f,
    opacity: f32,
    // Below this alpha there is nothing.
    cutoff: f32,
    // 1 where alpha blends.
    blend: f32,
    pad: vec2f,
}
// The light around, prefiltered: a level for each roughness, from the mirror to 1. The sky first,
// then the probes.
@group(3) @binding(0) var environment: texture_cube_array<f32>;
// What a white matt surface gives back of each.
@group(3) @binding(1) var irradiance: texture_cube_array<f32>;
@group(3) @binding(2) var environment_sampler: sampler;
// `brdf_tables` is binding 3 of this group, see `brdf::wgsl`.

struct Input {
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(2) end: f32,
    @location(8) uv: vec2f,
    @location(11) uv1: vec2f,
    // Linear, times `color`.
    @location(12) vertex_color: vec4f,
    // One per thing.
    @location(3) center: vec3f,
    @location(4) half: f32,
    @location(5) rotation: vec4f,
    @location(6) size: vec3f,
    // The last part says how to paint: above 0.75 with squares, above 0.25 as a sign.
    @location(7) color: vec4f,
    // Light of its own, times the colour. Only for post effects.
    @location(9) glow: f32,
    // Roughness and metalness, which the surface map multiplies.
    @location(10) material: vec2f,
}

struct Point {
    @builtin(position) position: vec4f,
    @location(0) world: vec3f,
    @location(1) normal: vec3f,
    @location(2) local: vec3f,
    @location(3) @interpolate(flat) color: vec4f,
    @location(4) uv: vec2f,
    @location(5) @interpolate(flat) glow: f32,
    @location(6) @interpolate(flat) material: vec2f,
    @location(7) uv1: vec2f,
    @location(8) vertex_color: vec4f,
}

fn rotate(q: vec4f, v: vec3f) -> vec3f {
    let t = 2.0 * cross(q.xyz, v);
    return v + q.w * t + cross(q.xyz, t);
}

fn local_position(in: Input) -> vec3f {
    return in.position * in.size + vec3f(0.0, in.end * in.half, 0.0);
}

@vertex
fn shadow(in: Input) -> @builtin(position) vec4f {
    let world = in.center + rotate(in.rotation, local_position(in));
    return caster * vec4f(world, 1.0);
}

// All of a point but its position on the picture.
fn point(in: Input) -> Point {
    var out: Point;
    out.local = local_position(in);
    out.world = in.center + rotate(in.rotation, out.local);
    // Boxes have normals along an axis and round things the same size on each, so no size here.
    out.normal = rotate(in.rotation, in.normal);
    out.color = vec4f(pow(in.color.rgb, vec3f(2.2)), in.color.a);
    out.uv = in.uv;
    out.uv1 = in.uv1;
    out.vertex_color = in.vertex_color;
    out.glow = in.glow;
    out.material = in.material;
    return out;
}

@vertex
fn vertex(in: Input) -> Point {
    var out = point(in);
    out.position = globals.picture_from_world * vec4f(out.world, 1.0);
    return out;
}

// For the shadow of a figure whose mask cuts holes, with `cutout`, so that a hole casts none.
@vertex
fn shadow_cutout(in: Input) -> Point {
    var out = point(in);
    out.position = caster * vec4f(out.world, 1.0);
    return out;
}

// The normal of the normal map, in a frame made from how the position and the picture change
// between pixels, so that a mesh needs no tangents.
// See http://www.thetenthplanet.de/archives/1180
fn mapped(normal: vec3f, world: vec3f, uv: vec2f, strength: f32) -> vec3f {
    let read = textureSample(normal_map, normal_sampler, uv).xyz * 2.0 - 1.0;
    let map = vec3f(read.xy * strength, read.z);
    let dp1 = dpdx(world);
    let dp2 = dpdy(world);
    let duv1 = dpdx(uv);
    let duv2 = dpdy(uv);
    let dp2_across = cross(dp2, normal);
    let dp1_across = cross(normal, dp1);
    // The article leaves out a division by this, which only changes the length, but its sign
    // depends on which way the rows of pixels go.
    let side = select(-1.0, 1.0, dot(cross(dp1, dp2), normal) >= 0.0);
    let along_u = (dp2_across * duv1.x + dp1_across * duv2.x) * side;
    let along_v = (dp2_across * duv1.y + dp1_across * duv2.y) * side;
    let most = max(dot(along_u, along_u), dot(along_v, along_v));
    let scale = inverseSqrt(max(most, 1e-30));
    // V goes down the picture, and Y of a glTF normal map up.
    let bent = normalize(along_u * scale * map.x - along_v * scale * map.y + normal * map.z);
    // A thing has the same point of the picture everywhere, so no frame.
    return select(normal, bent, most > 1e-20);
}

// 1 or -1 for the squares, and the average of what a pixel covers where they are smaller than that.
// See https://iquilezles.org/articles/checkerfiltering
fn squares(p: vec3f) -> f32 {
    let w = fwidth(p) + 0.001;
    let i = 2.0 * (abs(fract((p - 0.5 * w) * 0.5) - 0.5) - abs(fract((p + 0.5 * w) * 0.5) - 0.5)) / w;
    return i.x * i.y * i.z;
}

struct Shaded {
    color: vec4f,
    normal: vec3f,
    // Roughness and metalness, and 1 where there is a surface.
    surface: vec4f,
}

// The light that a lamp gives a point that faces it, and the way to it.
struct Lit {
    light: vec3f,
    to_light: vec3f,
}

fn lamp(l: Lamp, world: vec3f) -> Lit {
    let way = l.at - world;
    let d2 = dot(way, way);
    // A point at the lamp has no way to it, so the lamp gives it nothing.
    if d2 < 1e-12 {
        return Lit(vec3f(0.0), vec3f(0.0, 1.0, 0.0));
    }
    // The real distance, also near the lamp: a shorter way would put the axis of a narrow cone
    // outside of it.
    let to_light = way * inverseSqrt(d2);
    // Less with the square of the distance, and smoothly to nothing at its reach. Within 1 cm no
    // more, so that light stays finite.
    let near = d2 / max(l.reach * l.reach, 1e-8);
    let fade = clamp(1.0 - near * near, 0.0, 1.0);
    // The squared chord from the axis, not a cosine: near the axis a cosine is 1 in f32, and a
    // narrow cone along a diagonal would give its axis no light.
    let off = l.toward + to_light;
    let cone = clamp(l.offset - dot(off, off) * l.scale, 0.0, 1.0);
    return Lit(l.color * (fade * fade * cone * cone / max(d2, 1e-4)), to_light);
}

// What lamp `l` gives a surface `s` at `world` seen from `eye`, through its shadows and cookie.
fn lamp_light(s: Surface, eye: Seen, l: Lamp, world: vec3f, normal: vec3f) -> vec3f {
    // Without area lights in the frame, the shader has none of their code, see `area::shader`.
    if AREA_LIGHTS && l.shape != 0u {
        let light = area_light(l, s, eye, world);
        if all(light == vec3f(0.0)) {
            return vec3f(0.0);
        }
        let way = l.at - world;
        let to_light = select(normal, normalize(way), dot(way, way) > 1e-12);
        return light * lamp_through(l, world, normal, to_light);
    }
    let lit = lamp(l, world);
    // Shadows cost a few samples, so only where the lamp gives light.
    if all(lit.light == vec3f(0.0)) {
        return vec3f(0.0);
    }
    let through = lamp_through(l, world, normal, lit.to_light);
    return lit.light * through * reflected_seen(s, eye, lit.to_light);
}

// The light around a point: from the probes whose boxes hold it, and from the sky for what they
// leave. Blurred for `roughness` around `mirror`, and what a white matt surface that faces
// `normal` gives back.
struct Around {
    specular: vec3f,
    irradiance: vec3f,
}

fn light_around(world: vec3f, normal: vec3f, mirror: vec3f, roughness: f32) -> Around {
    let level = clamp(roughness, 0.0, 1.0) * f32(LEVELS - 1u);
    var specular = vec3f(0.0);
    var diffuse = vec3f(0.0);
    var total = 0.0;
    for (var i = 0u; i < min(globals.probe_count, PROBES); i++) {
        let p = globals.probes[i];
        let w = probe_weight(world, p.low, p.high, p.fade);
        if w > 0.0 {
            let d = box_projected(world, mirror, p.low, p.high, p.at);
            specular += w * textureSampleLevel(environment, environment_sampler, d, i + 1u, level).rgb;
            diffuse += w * textureSampleLevel(irradiance, environment_sampler, normal, i + 1u, 0.0).rgb;
            total += w;
        }
    }
    // Where boxes overlap, the probes share.
    let share = 1.0 / max(total, 1.0);
    specular *= share;
    diffuse *= share;
    let sky = 1.0 - total;
    if sky > 0.0 {
        specular += sky * textureSampleLevel(environment, environment_sampler, mirror, 0u, level).rgb;
        diffuse += sky * textureSampleLevel(irradiance, environment_sampler, normal, 0u, 0.0).rgb;
    }
    return Around(specular, diffuse);
}

// The UVs of picture `i` of the look at this point.
fn map_uv(i: u32, in: Point) -> vec2f {
    let m = look.maps[i];
    let uv = vec3f(select(in.uv, in.uv1, m.uv.w > 0.5), 1.0);
    return vec2f(dot(m.uv.xyz, uv), dot(m.more.xyz, uv));
}

// A surface without a normal, such as a line or a point, isn't lit. The back of a triangle that
// shows both sides faces the other way.
fn lighting(in: Point, front: bool) -> Shaded {
    let length2 = dot(in.normal, in.normal);
    let lit_at_all = length2 > 1e-12;
    let facing = in.normal * inverseSqrt(max(length2, 1e-24)) * select(-1.0, 1.0, front);
    // Outside of the conditions, because these compare neighbouring pixels.
    let normal = mapped(facing, in.world, map_uv(1u, in), look.maps[1].more.w);
    let picture = textureSample(base_color, picture_sampler, map_uv(0u, in));
    let map = textureSample(surface_map, surface_sampler, map_uv(2u, in));
    let occlusion = textureSample(occlusion_map, occlusion_sampler, map_uv(3u, in)).r;
    let own = look.emissive * textureSample(emissive_map, emissive_sampler, map_uv(4u, in)).rgb;
    let shade = 1.0 + 0.16 * squares(in.local);
    let to_eye = normalize(globals.eye - in.world);
    let color = in.color.rgb * picture.rgb * in.vertex_color.rgb
        * select(1.0, shade, in.color.a > 0.75);
    if in.color.a > 0.25 && in.color.a < 0.75 {
        return Shaded(vec4f(in.color.rgb, 1.0), normal, vec4f(1.0, 0.0, 0.0, 1.0));
    }
    let alpha = look.opacity * picture.a * in.vertex_color.a;
    if alpha < look.cutoff {
        discard;
    }
    let shown = select(1.0, alpha, look.blend > 0.5);
    let away = distance(globals.eye, in.world) / globals.sight;
    let clear = exp(-3.0 * away * away * away);
    if !lit_at_all {
        let flat = mix(globals.sky, color + own, clear);
        return Shaded(vec4f(flat, shown), normal, vec4f(1.0, 0.0, 0.0, 1.0));
    }
    let material = clamp(in.material * map.gb, vec2f(0.0), vec2f(1.0));
    let s = Surface(normal, color, material.x, material.y);

    let eye = seen(s, to_eye);
    let to_sun = globals.to_sun;
    let sunlight = cascaded(globals.sun_shadow, in.world, normal, to_sun);
    var lit = globals.sun * PI * reflected_seen(s, eye, to_sun) * sunlight;
    let grid = globals.grid;
    for (var i = 0u; i < grid.first; i++) {
        let l = lights[i];
        let through = cascaded(l.shadow, in.world, normal, -l.toward);
        lit += l.color * reflected_seen(s, eye, -l.toward) * through;
    }
    if grid.culled != 0u {
        let c = cluster_of(grid, in.world);
        let list = CLUSTERS + c * CLUSTER_LIGHTS;
        for (var k = 0u; k < min(clusters[c], CLUSTER_LIGHTS); k++) {
            lit += lamp_light(s, eye, lights[clusters[list + k]], in.world, normal);
        }
    } else {
        for (var i = grid.first; i < grid.count; i++) {
            lit += lamp_light(s, eye, lights[i], in.world, normal);
        }
    }
    // The light around, from the probes and the sky, less where the surface hides it.
    let nv = eye.nv;
    let around = light_around(in.world, normal, reflect(-to_eye, normal), s.roughness);
    let reaches = 1.0 + look.maps[3].more.w * (occlusion - 1.0);
    lit += around_light(s, nv, around.specular, around.irradiance) * reaches;
    lit += own;

    let hazy = mix(globals.sky, lit, clear);
    return Shaded(vec4f(hazy, shown), normal, vec4f(s.roughness, s.metalness, 0.0, 1.0));
}

// The depth of a figure whose mask cuts holes, for the first pass of culling and for shadows: it
// drops what `lighting` drops, and shades nothing.
@fragment
fn cutout(in: Point) {
    let picture = textureSample(base_color, picture_sampler, map_uv(0u, in));
    let sign = in.color.a > 0.25 && in.color.a < 0.75;
    if !sign && look.opacity * picture.a * in.vertex_color.a < look.cutoff {
        discard;
    }
}

@fragment
fn fragment(in: Point, @builtin(front_facing) front: bool) -> @location(0) vec4f {
    return lighting(in, front).color;
}

// For post effects: light that isn't limited to 1, the normal of each surface, and its roughness
// and metalness.
struct Layers {
    @location(0) color: vec4f,
    @location(1) normal: vec4f,
    @location(2) surface: vec4f,
}

// The most light that post effects get. The shine of a smooth metal can pass the largest 16-bit
// number, 65504, which would be written as infinity, and tone mapping makes NaN of that. Half of it
// leaves room for a pass that adds as much again. Bloom adds five levels, so it caps them itself.
const BRIGHTEST = 32768.0;

@fragment
fn fragment_layers(in: Point, @builtin(front_facing) front: bool) -> Layers {
    let shaded = lighting(in, front);
    let glow = in.color.rgb * in.glow;
    let color = min(shaded.color.rgb + glow, vec3f(BRIGHTEST));
    return Layers(vec4f(color, shaded.color.a), vec4f(shaded.normal, 1.0), shaded.surface);
}
