#version 450
#extension GL_GOOGLE_include_directive : require
#include "common.glsl"

// The finished picture to 8 bits. Rounded with triangular noise (arg.x != 0) so dark ramps (the vinyl,
// soft shadows) don't band; the same noise for every channel keeps colour at or under alpha, as
// premultiplied pixels must be.

layout(set = 1, binding = 0) uniform sampler2D src;
layout(location = 0) out vec4 o;

float hash(vec2 p) {
    vec3 q = fract(vec3(p.xyx) * 0.1031);
    q += dot(q, q.yzx + 33.33);
    return fract((q.x + q.y) * q.z);
}

void main() {
    vec4 c = texelFetch(src, ivec2(gl_FragCoord.xy) + pc.origin, 0);
    c = clamp(c, 0.0, 1.0);
    c.rgb = min(c.rgb, vec3(c.a));
    // Nothing is added where nothing was drawn: the window stays truly transparent there.
    if (pc.arg.x != 0u && c.a > 0.0) {
        vec2 pixel = gl_FragCoord.xy + vec2(pc.origin);
        float n = hash(pixel) + hash(pixel.yx + 17.0) - 1.0;
        c = c + n / 255.0;
        c = clamp(c, 0.0, 1.0);
        c.rgb = min(c.rgb, vec3(c.a));
    }
    o = c;
}
