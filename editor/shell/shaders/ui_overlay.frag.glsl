#version 450

layout(location = 0) in vec2 v_uv;
layout(location = 0) out vec4 o_color;

// CEF hands us BGRA premultiplied-alpha pixels. We sample as RGBA8 (the
// swizzle is handled at image-view creation time with a B↔R component
// remap), and emit premultiplied alpha for blending against the scene.
layout(set = 0, binding = 0) uniform sampler2D u_ui;

void main() {
    o_color = texture(u_ui, v_uv);
}
