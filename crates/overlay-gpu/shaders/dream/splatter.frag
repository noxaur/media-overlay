#version 450
#extension GL_GOOGLE_include_directive : require
// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.
#include "prologue.glsl"
// ---- splatter: Impasto

float PM(vec2 q) { vec3 c = S(q).rgb; return smoothstep(.25, .5, max(sat(c) * 1.5, 1. - lum(c))); }
float PH(vec2 q) { float s = 0.; for (int i = 0; i < 5; i++) { float a = float(i) * 1.2566; s += PM(q + vec2(cos(a), sin(a)) * .01); } return s / 5. * (.8 + .4 * fbm(q * 18.)); }
vec2 warp(vec2 q) { return q + (vec2(fbm(q * 2. + T * .05), fbm(q * 2. + 5.2 - T * .04)) - .5) * .04; }
vec3 fx(vec3 c, vec2 q) {
  float e = .008; vec2 g = vec2(PH(q + vec2(e, 0)) - PH(q - vec2(e, 0)), PH(q + vec2(0, e)) - PH(q - vec2(0, e))) / e;
  vec3 n = normalize(vec3(-g * .05, 1.)); n.xy = rot(uSpin) * n.xy;
  float h = PH(q);
  return c * (.8 + .35 * relief(n)) + spec(n, 70.) * .7 * h;
}
vec4 halo(vec2 p) { return vec4(0); }
#include "epilogue.glsl"
