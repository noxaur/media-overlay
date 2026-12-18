#version 450
#extension GL_GOOGLE_include_directive : require
#ifdef VINYL
#include "common.glsl"
#include "vinyl.glsl"
#endif
layout(set = 1, binding = 0) uniform sampler2D layer;
layout(location = 0) in vec2 v_uv;
layout(location = 1) flat in float v_opacity;
layout(location = 0) out vec4 o;

void main() {
#ifdef INK
    o = texture(layer, v_uv).rrrg * v_opacity;
#elif defined(VINYL)
    vec4 detail = texture(layer, v_uv);
    if (detail.a <= 0.0) discard;
    // Point coordinates follow the common quad's 22 words. Undo coverage
    // before computing the coat alpha, then apply it to the finished colour.
    uint b = pc.arg.x + 22u;
    vec2 q = v_uv * vec2(wf(b), wf(b + 1u)) - vec2(wf(b + 2u), wf(b + 3u));
    o = vinyl_light(b + 4u, q, detail.rgb / detail.a) * (detail.a * v_opacity);
#else
    o = texture(layer, v_uv) * v_opacity;
#endif
}
