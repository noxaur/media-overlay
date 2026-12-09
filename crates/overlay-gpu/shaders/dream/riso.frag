#version 450
#extension GL_GOOGLE_include_directive : require
// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.
#include "prologue.glsl"
// ---- riso: Live misregistration

vec3 fx(vec3 c, vec2 q) {
  vec2 o = rot(-uSpin) * (vec2(sin(T * .8), cos(T * .63)) * .005 + (M - W) * H * .03);
  vec3 a = S(q + o).rgb, b = S(q - o).rgb;
  c = vec3(a.r, (a.g + b.g) * .5, b.b);
  float gr = h12(floor(PX * .6) + floor(T * 10.) * 13.);
  c = mix(c, vec3(.95, .92, .85), step(.93, gr) * .35 * (1. - lum(c)));
  c *= .96 + .06 * vn(q * 260.);
  GROOVE = .2; GLOSS = .4; return c;
}
vec2 warp(vec2 q) { return q; }
vec4 halo(vec2 p) { return vec4(0); }
#include "epilogue.glsl"
