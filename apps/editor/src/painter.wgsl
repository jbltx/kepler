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

// egui multiplies and mixes colors in sRGB, so neither the textures nor the frame convert them.
@fragment
fn fragment(in: Point) -> @location(0) vec4f {
    return textureSample(picture, smooth_sampler, in.uv) * in.color;
}
