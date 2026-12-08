#version 450
#extension GL_GOOGLE_include_directive : require
#include "common.glsl"

// One direction of a Gaussian blur between two targets with the same top-left corner (their sizes may
// differ: arg.z and arg.w are the source's width and height, as float bits). Taps come in pairs
// sampled between texels (the bilinear filter does half the work): words[arg.x] is the count, then
// offset and weight for each. arg.y is the direction (0 across, 1 down). Outside counts as empty.

layout(set = 1, binding = 0) uniform sampler2D src;
layout(location = 0) out vec4 o;

void main() {
    vec2 dir = pc.arg.y == 0u ? vec2(1.0, 0.0) : vec2(0.0, 1.0);
    vec2 at = gl_FragCoord.xy;
    vec2 src_size = vec2(uintBitsToFloat(pc.arg.z), uintBitsToFloat(pc.arg.w));
    uint n = words[pc.arg.x];
    vec4 acc = vec4(0.0);
    for (uint i = 0u; i < n; i++) {
        float off = wf(pc.arg.x + 1u + i * 2u);
        float w = wf(pc.arg.x + 2u + i * 2u);
        acc += w * texture(src, (at + dir * off) / src_size);
    }
    o = acc;
}
