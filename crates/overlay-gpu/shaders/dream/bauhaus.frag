#version 450
#extension GL_GOOGLE_include_directive : require
// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.
#include "prologue.glsl"
// ---- bauhaus: Light-space modulator

float BM(vec2 q) { vec3 c = S(q).rgb; return smoothstep(.2, .35, max(sat(c), .75 - lum(c))); }
float lsh(vec2 q, vec2 o) { float s = 0.; for (int i = 1; i <= 6; i++) s = max(s, BM(q + o * float(i) / 6.)); return s; }
vec3 fx(vec3 c, vec2 q) {
  float a = T * .3, m = BM(q);
  vec2 o1 = rot(-uSpin) * vec2(cos(a), sin(a)) * .07, o2 = rot(-uSpin) * vec2(cos(a + 2.094), sin(a + 2.094)) * .07, o3 = rot(-uSpin) * vec2(cos(a + 4.189), sin(a + 4.189)) * .07;
  vec3 s = vec3(lsh(q, o1), lsh(q, o2), lsh(q, o3)) * (1. - m);
  c *= vec3(1.) - s * .5;
  float e = .006; vec2 g = vec2(BM(q + vec2(e, 0)) - BM(q - vec2(e, 0)), BM(q + vec2(0, e)) - BM(q - vec2(0, e)));
  vec3 n = normalize(vec3(rot(uSpin) * -g * .7, 1.));
  GROOVE = .25; return c * mix(1., .85 + .3 * relief(n), m);
}
vec2 warp(vec2 q) { return q; }
vec4 halo(vec2 p) { return vec4(0); }
#include "epilogue.glsl"
