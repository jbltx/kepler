// Flat quads over the picture: the screens of the game, such as its HUD.

struct Globals {
    // The frame, in pixels.
    size: vec2f,
    padding: vec2f,
}

@group(0) @binding(0) var<uniform> globals: Globals;
// How much of each pixel the glyphs cover.
@group(0) @binding(1) var atlas: texture_2d<f32>;
@group(0) @binding(2) var atlas_sampler: sampler;

struct Input {
    @builtin(vertex_index) corner: u32,
    // Left, top, right and bottom, in pixels.
    @location(0) rect: vec4f,
    // The same corners in the atlas. Below 0 for a quad of one color.
    @location(1) uv: vec4f,
    @location(2) color: vec4f,
}

struct Point {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) @interpolate(flat) color: vec4f,
    @location(2) @interpolate(flat) solid: f32,
}

// The colors come in sRGB and the frame wants them linear. The exact curve, so that a dark color
// comes back as it went in.
fn linear(c: vec3f) -> vec3f {
    return select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c <= vec3f(0.04045));
}

@vertex
fn vertex(in: Input) -> Point {
    // A strip of four: top left, top right, bottom left, bottom right.
    let corner = vec2f(f32(in.corner & 1u), f32(in.corner >> 1u));
    let p = mix(in.rect.xy, in.rect.zw, corner);
    var out: Point;
    out.position = vec4f(p.x / globals.size.x * 2.0 - 1.0, 1.0 - p.y / globals.size.y * 2.0, 0.0, 1.0);
    out.uv = mix(in.uv.xy, in.uv.zw, corner);
    out.color = vec4f(linear(in.color.rgb), in.color.a);
    out.solid = select(0.0, 1.0, in.uv.x < 0.0);
    return out;
}

@fragment
fn fragment(in: Point) -> @location(0) vec4f {
    let covered = textureSampleLevel(atlas, atlas_sampler, in.uv, 0.0).r;
    let alpha = in.color.a * select(covered, 1.0, in.solid > 0.5);
    // Premultiplied.
    return vec4f(in.color.rgb * alpha, alpha);
}
