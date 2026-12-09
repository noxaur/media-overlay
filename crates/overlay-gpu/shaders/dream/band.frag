#version 450
#extension GL_GOOGLE_include_directive : require
// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.
#include "prologue.glsl"
// ---- band: Motion blur

vec3 fx(vec3 c, vec2 q) {
  float v = clamp(abs(SPV) * .07, 0., .6) * smoothstep(.55, .8, length(q));
  vec3 s = vec3(0);
  for (int i = 0; i < 18; i++) { float t = (float(i) / 17. - .5) * v; s += S(rot(t) * q).rgb; }
  GLOSS = 1.3; return s / 18.;
}
vec2 warp(vec2 q) { return q; }
vec4 halo(vec2 p) { return vec4(0); }
#include "epilogue.glsl"
