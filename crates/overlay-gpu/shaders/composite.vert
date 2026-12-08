#version 450
#extension GL_GOOGLE_include_directive : require
#include "common.glsl"

// A scene layer's quad placed by its 4×4 transform (row vectors, as CATransform3D), with true perspective.
// words[arg.x]: the transform's 16 floats row by row, the quad in scene points (x0, y0, x1, y1), the
// opacity, and the scene's pixels per point.

layout(location = 0) out vec2 v_uv;
layout(location = 1) flat out float v_opacity;

void main() {
    uint b = pc.arg.x;
    uint v = uint(gl_VertexIndex);
    vec2 corner = vec2((v == 1u || v == 2u || v == 4u) ? 1.0 : 0.0, (v == 2u || v == 4u || v == 5u) ? 1.0 : 0.0);
    vec4 r = vec4(wf(b + 16u), wf(b + 17u), wf(b + 18u), wf(b + 19u));
    vec2 p = mix(r.xy, r.zw, corner);
    vec4 h;
    for (uint j = 0u; j < 4u; j++) {
        h[j] = p.x * wf(b + j) + p.y * wf(b + 4u + j) + wf(b + 12u + j);
    }
    float scale = wf(b + 21u);
    vec2 k = 2.0 * scale / pc.size;
    gl_Position = vec4(h.x * k.x - h.w, h.y * k.y - h.w, 0.0, h.w);
    v_uv = corner;
    v_opacity = wf(b + 20u);
}
