struct Globals {
    picture_from_world: mat4x4f,
    sun_from_world: mat4x4f,
    eye: vec3f,
    // How far one can see before all fades into the sky.
    sight: f32,
    to_sun: vec3f,
    // The size of a pixel of the shadow map, in metres.
    shadow_pixel: f32,
    sky: vec3f,
}

@group(0) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(0) var shadow_map: texture_depth_2d;
@group(1) @binding(1) var shadow_sampler: sampler_comparison;
// The pictures of a figure. Things get white and a normal straight out.
@group(2) @binding(0) var base_color: texture_2d<f32>;
@group(2) @binding(1) var normal_map: texture_2d<f32>;
@group(2) @binding(2) var picture_sampler: sampler;

struct Input {
    @location(0) position: vec3f,
    @location(1) normal: vec3f,
    @location(2) end: f32,
    @location(8) uv: vec2f,
    // One per thing.
    @location(3) center: vec3f,
    @location(4) half: f32,
    @location(5) rotation: vec4f,
    @location(6) size: vec3f,
    // The last part says how to paint: above 0.75 with squares, above 0.25 as a sign.
    @location(7) color: vec4f,
    // Light of its own, times the colour. Only for post effects.
    @location(9) glow: f32,
}

struct Point {
    @builtin(position) position: vec4f,
    @location(0) world: vec3f,
    @location(1) normal: vec3f,
    @location(2) local: vec3f,
    @location(3) @interpolate(flat) color: vec4f,
    @location(4) uv: vec2f,
    @location(5) @interpolate(flat) glow: f32,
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
    return globals.sun_from_world * vec4f(world, 1.0);
}

@vertex
fn vertex(in: Input) -> Point {
    var out: Point;
    out.local = local_position(in);
    out.world = in.center + rotate(in.rotation, out.local);
    // Boxes have normals along an axis and round things the same size on each, so no size here.
    out.normal = rotate(in.rotation, in.normal);
    out.position = globals.picture_from_world * vec4f(out.world, 1.0);
    out.color = vec4f(pow(in.color.rgb, vec3f(2.2)), in.color.a);
    out.uv = in.uv;
    out.glow = in.glow;
    return out;
}

// The normal of the normal map, in a frame made from how the position and the picture change
// between pixels, so that a mesh needs no tangents.
// See http://www.thetenthplanet.de/archives/1180
fn mapped(normal: vec3f, world: vec3f, uv: vec2f) -> vec3f {
    let map = textureSample(normal_map, picture_sampler, uv).xyz * 2.0 - 1.0;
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

// How much of the sun gets there: 0 to 1.
fn sunlight(world: vec3f, normal: vec3f) -> f32 {
    // A surface would shade itself where the map is coarser than the picture. So look a bit above
    // it, and further where the light comes in flat.
    let slope = 1.0 - max(dot(normal, globals.to_sun), 0.0);
    let start = world + normal * globals.shadow_pixel * (1.0 + 2.0 * slope);
    let p = (globals.sun_from_world * vec4f(start, 1.0)).xyz;
    let at = vec2f(p.x, -p.y) * 0.5 + 0.5;
    let pixel = 1.0 / vec2f(textureDimensions(shadow_map));
    var light = 0.0;
    for (var x = -1; x <= 1; x++) {
        for (var y = -1; y <= 1; y++) {
            let corner = at + vec2f(f32(x), f32(y)) * pixel;
            light += textureSampleCompareLevel(shadow_map, shadow_sampler, corner, p.z);
        }
    }
    // Nothing is known outside of the map.
    let inside = all(abs(p.xy) < vec2f(1.0)) && p.z > 0.0 && p.z < 1.0;
    return select(1.0, light / 9.0, inside);
}

struct Shaded {
    color: vec4f,
    normal: vec3f,
}

fn lighting(in: Point) -> Shaded {
    // Outside of the conditions, because these compare neighbouring pixels.
    let normal = mapped(normalize(in.normal), in.world, in.uv);
    let surface = textureSample(base_color, picture_sampler, in.uv).rgb;
    let shade = 1.0 + 0.16 * squares(in.local);
    let to_eye = normalize(globals.eye - in.world);
    let color = in.color.rgb * surface * select(1.0, shade, in.color.a > 0.75);
    if in.color.a > 0.25 && in.color.a < 0.75 {
        return Shaded(vec4f(in.color.rgb, 1.0), normal);
    }

    let facing = max(dot(normal, globals.to_sun), 0.0);
    let sun = facing * sunlight(in.world, normal);
    let half_way = normalize(globals.to_sun + to_eye);
    let shine = pow(max(dot(normal, half_way), 0.0), 60.0) * 0.25 * sun;
    // The sky lights what looks up, the ground reflects a bit from below.
    let around = mix(vec3f(0.13, 0.12, 0.11), vec3f(0.24, 0.29, 0.36), normal.y * 0.5 + 0.5);
    let lit = color * (around + vec3f(1.15, 1.08, 0.96) * sun) + shine;

    let away = distance(globals.eye, in.world) / globals.sight;
    return Shaded(vec4f(mix(globals.sky, lit, exp(-3.0 * away * away * away)), 1.0), normal);
}

@fragment
fn fragment(in: Point) -> @location(0) vec4f {
    return lighting(in).color;
}

// For post effects: light that isn't limited to 1, and the normal of each surface.
struct Layers {
    @location(0) color: vec4f,
    @location(1) normal: vec4f,
}

@fragment
fn fragment_layers(in: Point) -> Layers {
    let shaded = lighting(in);
    let glow = in.color.rgb * in.glow;
    return Layers(shaded.color + vec4f(glow, 0.0), vec4f(shaded.normal, 1.0));
}
