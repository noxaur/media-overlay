#version 450
#extension GL_GOOGLE_include_directive : require
// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.
#include "prologue.glsl"
// ---- flexi: Backlit flex

float FB(vec2 w) { return sin(w.x * 2.3 + T * 1.1) * .5 + sin(w.y * 1.8 - T * .8) * .5; }
vec2 warp(vec2 q) { return q + vec2(.008, .007) * FB(q * 1.3); }
vec3 fx(vec3 c, vec2 q) {
  float e = .02; vec2 g = vec2(FB(W + vec2(e, 0)) - FB(W - vec2(e, 0)), FB(W + vec2(0, e)) - FB(W - vec2(0, e)));
  vec3 n = normalize(vec3(-g * .9, 1.)); float df = relief(n);
  GLOSS = 1.4; return c * (.75 + .3 * df) + spec(n, 110.) * .8 + ACC * .12 * max(1. - df, 0.);
}
vec4 halo(vec2 p) { return vec4(0); }
#include "epilogue.glsl"
