#version 450
#extension GL_GOOGLE_include_directive : require
#include "common.glsl"

layout(location = 0) in ivec4 vertex;
layout(location = 0) out vec2 uv;
layout(location = 1) out vec3 local;
layout(location = 2) out vec3 view;
layout(location = 3) flat out int material;

void main() {
    // The same placement and texture rectangle as composite.vert, followed by
    // the spindle in scene points and the model's points per drawing unit.
    uint b = pc.arg.x;
    local = vec3(vertex.xyz) * (0.01 * wf(b + 24u));
    material = vertex.w;
    vec3 p = local + vec3(wf(b + 22u), wf(b + 23u), 0.0);
    vec4 rect = vec4(wf(b + 16u), wf(b + 17u), wf(b + 18u), wf(b + 19u));
    uv = (p.xy - rect.xy) / (rect.zw - rect.xy);
    vec4 h;
    for (uint j = 0u; j < 4u; j++) {
        h[j] = p.x * wf(b+j) + p.y * wf(b+4u+j) + p.z * wf(b+8u+j) + wf(b+12u+j);
    }
    view = h.xyz;
    vec2 k = 2.0 * wf(b + 21u) / pc.size;
    // Positive scene z points toward the viewer. Leave room for a fully tilted deck.
    gl_Position = vec4(h.xy * k - h.ww, 0.5 * h.w - h.z / 512.0, h.w);
}
