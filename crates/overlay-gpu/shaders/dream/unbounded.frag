#version 450
#extension GL_GOOGLE_include_directive : require
// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.
#include "prologue.glsl"
// ---- unbounded: Droste

vec2 warp(vec2 q) {
  float r = max(length(q), 1e-5); float a = atan(q.y, q.x); float k = log(1. / .36);
  float lr = log(r) - T * .1; float lvl = floor(lr / k); float m = mod(lr, k) - k;
  a -= lvl * .35; return exp(m) * vec2(cos(a), sin(a));
}
vec3 fx(vec3 c, vec2 q) { return c * (.55 + .45 * smoothstep(0., .5, length(q))); }
vec4 halo(vec2 p) { return vec4(0); }
#include "epilogue.glsl"
