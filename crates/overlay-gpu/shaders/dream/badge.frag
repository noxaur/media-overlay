#version 450
#extension GL_GOOGLE_include_directive : require
// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.
#include "prologue.glsl"
// ---- badge: Letterpress

vec3 fx(vec3 c, vec2 q) {
  vec3 n = bumpW(q, .0035, 6.);
  float fib = fbm(q * 70.) * .08 + vn(q * 420.) * .05;
  c *= relief(n) * .9 + .1; c -= fib * .35; c += spec(n, 36.) * .22;
  GROOVE = .55; GLOSS = .7; return c;
}
vec2 warp(vec2 q) { return q; }
vec4 halo(vec2 p) { return vec4(0); }
#include "epilogue.glsl"
