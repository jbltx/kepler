struct Point {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
    @location(1) color: vec4f,
}

// The size of the window in points.
@group(0) @binding(0) var<uniform> size: vec4f;
@group(1) @binding(0) var picture: texture_2d<f32>;
@group(1) @binding(1) var smooth_sampler: sampler;

@vertex
fn vertex(@location(0) at: vec2f, @location(1) uv: vec2f, @location(2) color: vec4f) -> Point {
    let place = vec2f(2.0 * at.x / size.x - 1.0, 1.0 - 2.0 * at.y / size.y);
    return Point(vec4f(place, 0.0, 1.0), uv, color);
}

fn to_srgb(c: vec3f) -> vec3f {
    return select(1.055 * pow(c, vec3f(1.0 / 2.4)) - 0.055, c * 12.92, c < vec3f(0.0031308));
}

fn to_linear(c: vec3f) -> vec3f {
    return select(pow((c + 0.055) / 1.055, vec3f(2.4)), c / 12.92, c < vec3f(0.04045));
}

// egui multiplies colors in sRGB. The textures and the frame convert from and to linear light.
@fragment
fn fragment(in: Point) -> @location(0) vec4f {
    let texel = textureSample(picture, smooth_sampler, in.uv);
    return vec4f(to_linear(to_srgb(texel.rgb) * in.color.rgb), texel.a * in.color.a);
}
