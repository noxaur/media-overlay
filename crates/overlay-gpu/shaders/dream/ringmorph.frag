#version 450
#extension GL_GOOGLE_include_directive : require
// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.
#include "prologue.glsl"
// ---- ringmorph: Molten band

vec2 warp(vec2 q) { float a = atan(q.y, q.x); return q * (1. + .012 * sin(a * 5. + T * 2.) * smoothstep(.6, .9, length(q))); }
vec3 fx(vec3 c, vec2 q) { float a = atan(q.y, q.x); float b = smoothstep(.6, .9, length(q));
  vec3 n = normalize(vec3(normalize(W + 1e-4) * cos(a * 5. + T * 2.) * .3 * b, 1.)); return c + spec(n, 50.) * .5 * b; }
vec4 halo(vec2 p) { return vec4(0); }
#include "epilogue.glsl"
