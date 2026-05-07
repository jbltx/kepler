#version 450

// Fullscreen quad without vertex input. Three vertices form a triangle that
// covers the entire NDC square; the fragment shader is rasterised over the
// visible portion only. uv goes 0..1 across the framebuffer.
layout(location = 0) out vec2 v_uv;

void main() {
    v_uv = vec2((gl_VertexIndex << 1) & 2, gl_VertexIndex & 2);
    gl_Position = vec4(v_uv * 2.0 - 1.0, 0.0, 1.0);
}
