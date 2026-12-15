#version 450
#extension GL_GOOGLE_include_directive : require
#include "common.glsl"
layout(set = 1, binding = 0) uniform sampler2D plate;
layout(location = 0) in vec2 uv;
layout(location = 1) in vec3 local;
layout(location = 2) in vec3 view;
layout(location = 3) flat in int material;
layout(location = 0) out vec4 o;

// Only runs without acrylic can write depth before the discard below.
#ifdef SOLID
layout(early_fragment_tests) in;
#endif

void main() {
    vec3 n = normalize(cross(dFdx(view), dFdy(view)));
    vec3 face = normalize(cross(dFdx(local), dFdy(local)));
    vec3 light = normalize(vec3(-0.55, -0.72, 0.65));
    float diffuse = max(dot(n, light), 0.0);
    float gloss = pow(max(dot(n, normalize(light + vec3(0,0,1))), 0.0), 24.0);
    vec3 metal = vec3(0.72, 0.74, 0.77);
    vec3 side = material == 1 ? vec3(0.43, 0.245, 0.135) : material == 2 ? metal : vec3(0.15, 0.15, 0.16);
    side *= 0.43 + 0.66 * diffuse;
    side += gloss * (material == 2 ? 0.45 : 0.08);
    // The bake supplies grain and small details on upward faces. Newly
    // exposed vertical faces have no projected texel area, so shade them here.
    vec4 top = texture(plate, uv);
    float weight = smoothstep(0.1, 0.75, face.z) * smoothstep(0.05, 0.75, top.a);
    vec3 color = mix(side, top.rgb / max(top.a, 0.05), weight);
    if (material == 3) color = vec3(0.065 + 0.055 * diffuse);
    if (material == 4) color = metal * (0.8 + 0.35 * diffuse);
    if (material == 5) color = metal * (0.36 + 0.61 * diffuse) + gloss * 0.4;
    // The transparent motor bracket is a thin sheet. Composite its top
    // projection once so the desktop remains visible through the acrylic.
    if (material == 6) {
        if (face.z < 0.5 || top.a < 0.01) discard;
        o = top;
    } else {
        o = vec4(color, 1.0);
    }
    o *= wf(pc.arg.x + 20u); // Layer opacity, premultiplied.
}
