// What every pass can call. It comes after the prelude and before the pass's own code.

const PI: f32 = 3.14159265358979;

// Colour.

// Of linear Rec. 709 light, as most screens show it.
fn luma(c: vec3f) -> f32 {
    return dot(c, vec3f(0.2126, 0.7152, 0.0722));
}

fn srgb_from_linear(c: vec3f) -> vec3f {
    let low = c * 12.92;
    let high = 1.055 * pow(max(c, vec3f(0.0)), vec3f(1.0 / 2.4)) - 0.055;
    return select(high, low, c <= vec3f(0.0031308));
}

fn linear_from_srgb(c: vec3f) -> vec3f {
    let low = c / 12.92;
    let high = pow(max((c + 0.055) / 1.055, vec3f(0.0)), vec3f(2.4));
    return select(high, low, c <= vec3f(0.04045));
}

// Sampling. These work in fragment and compute passes alike.

fn texel_of(t: texture_2d<f32>) -> vec2f {
    return 1.0 / vec2f(textureDimensions(t));
}

// The pixel of `t` under `uv`, kept inside.
fn pixel_of(t: texture_2d<f32>, uv: vec2f) -> vec2i {
    let size = vec2i(textureDimensions(t));
    return clamp(vec2i(floor(uv * vec2f(size))), vec2i(0), size - 1);
}

// The nearest pixel, with an offset in pixels. Also for precise targets, which can't be filtered.
fn nearest(t: texture_2d<f32>, uv: vec2f, offset: vec2i) -> vec4f {
    let last = vec2i(textureDimensions(t)) - 1;
    return textureLoad(t, clamp(pixel_of(t, uv) + offset, vec2i(0), last), 0);
}

fn bilinear(t: texture_2d<f32>, uv: vec2f) -> vec4f {
    return textureSampleLevel(t, linear_sampler, uv, 0.0);
}

// Depth and position. `raw` is what the depth buffer holds: 0 at `near`, 1 at `far`.

// How far in front of the camera, in metres.
fn linear_depth(raw: f32) -> f32 {
    return frame.near * frame.far / (frame.far - raw * (frame.far - frame.near));
}

// -1 to 1, right and up.
fn ndc_of(uv: vec2f) -> vec2f {
    return vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
}

fn uv_of(ndc: vec2f) -> vec2f {
    return vec2f(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
}

// In the camera's space: X right, Y up, and the camera looks along -Z.
fn view_position(uv: vec2f, depth: f32) -> vec3f {
    return vec3f(ndc_of(uv) * frame.ray * depth, -depth);
}

fn world_position(uv: vec2f, depth: f32) -> vec3f {
    let p = view_position(uv, depth);
    return frame.eye + frame.right * p.x + frame.up * p.y - frame.forward * p.z;
}

fn view_direction(world: vec3f) -> vec3f {
    return vec3f(dot(world, frame.right), dot(world, frame.up), -dot(world, frame.forward));
}

// Where a point of the camera's space is on the picture.
fn uv_of_view(p: vec3f) -> vec2f {
    return uv_of(p.xy / (-p.z * frame.ray));
}

// Where a point of the world was on the picture of the previous frame.
fn previous_uv(world: vec3f) -> vec2f {
    let clip = frame.previous_picture_from_world * vec4f(world, 1.0);
    return uv_of(clip.xy / clip.w);
}

// Noise and sequences.

// A well spread number from 0 to 1 for each pixel and frame. See Jimenez, "Next generation post
// processing in Call of Duty: Advanced Warfare", 2014.
fn interleaved_noise(pixel: vec2f, index: u32) -> f32 {
    let p = pixel + 5.588238 * f32(index % 64u);
    return fract(52.9829189 * fract(dot(p, vec2f(0.06711056, 0.00583715))));
}

// PCG, see https://www.jcgt.org/published/0009/03/02/
fn hash(v: u32) -> u32 {
    let state = v * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

// White noise from 0 to 1 for each pixel and frame.
fn random(pixel: vec2u, index: u32) -> f32 {
    return f32(hash(pixel.x ^ hash(pixel.y ^ hash(index))) >> 8u) / 16777216.0;
}

// The index-th number, from 1, of the Halton sequence in `base`.
fn halton(index: u32, base: u32) -> f32 {
    var f = 1.0;
    var r = 0.0;
    var i = index;
    loop {
        if i == 0u {
            break;
        }
        f /= f32(base);
        r += f * f32(i % base);
        i /= base;
    }
    return r;
}

// Points that fill a square evenly, one after the other. See
// https://extremelearning.com.au/unreasonable-effectiveness-of-quasirandom-sequences/
fn r2(index: u32) -> vec2f {
    return fract(0.5 + f32(index) * vec2f(0.7548776662, 0.5698402910));
}
