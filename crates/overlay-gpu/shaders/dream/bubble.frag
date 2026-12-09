#version 450
#extension GL_GOOGLE_include_directive : require
// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.
#include "prologue.glsl"
// ---- bubble: Liquid glass

float bm(vec2 q) { return smoothstep(.5, .75, lum(S(q).rgb)); }
float bb(vec2 q) { float s = bm(q) * .4; for (int i = 0; i < 6; i++) { float a = float(i) * 1.047; s += bm(q + vec2(cos(a), sin(a)) * .011) * .1; } return s; }
vec3 fx(vec3 c, vec2 q) {
  float e = .01; float h = bb(q);
  vec2 g = vec2(bb(q + vec2(e, 0)) - bb(q - vec2(e, 0)), bb(q + vec2(0, e)) - bb(q - vec2(0, e)));
  g += H * .15 * vec2(sin(T * 4. + q.y * 30.), cos(T * 3.3 + q.x * 30.)) * h;
  vec3 n = normalize(vec3(-g * 2.2, 1.)); n.xy = rot(uSpin) * n.xy;
  vec3 glass = S(q - g * .05).rgb * 1.05 + .04 + spec(n, 70.) * 1.3 + pow(1. - n.z, 1.5) * .5 + .3 * pow(vn(q * 26. + T * .6), 5.) * h;
  return mix(c, glass, clamp(h * 1.4, 0., 1.));
}
vec2 warp(vec2 q) { return q; }
vec4 halo(vec2 p) { return vec4(0); }
#include "epilogue.glsl"
