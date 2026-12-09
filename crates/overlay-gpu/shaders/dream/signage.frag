#version 450
#extension GL_GOOGLE_include_directive : require
// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.
#include "prologue.glsl"
// ---- signage: Retroreflective

vec2 HP() { return mix(vec2(sin(T * .55) * 1.7, -.15 + .2 * cos(T * .3)), M, H); }
vec3 fx(vec3 c, vec2 q) {
  float d = length(W - HP()); float beam = exp(-d * d * 2.2);
  float spark = step(.82, h12(floor(q * 170.) + SEED)) * beam * beam;
  GROOVE = .12; GLOSS = .5; return c * (.5 + beam * 1.1) + spark * c * .8 + spark * .15;
}
vec2 warp(vec2 q) { return q; }
vec4 halo(vec2 p) { return vec4(0); }
#include "epilogue.glsl"
