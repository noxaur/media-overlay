#version 450
#extension GL_GOOGLE_include_directive : require
// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.
#include "prologue.glsl"
// ---- sketch: Line boil

vec2 warp(vec2 q) { float t = floor(T * 8.); return q + (vec2(vn(q * 8. + t * 1.7), vn(q * 8. + t * 2.3 + 4.)) - .5) * .014; }
vec3 fx(vec3 c, vec2 q) { float g = vn(PX * .9) * .5 + vn(PX * .33) * .5; c -= (1. - lum(c)) * (g - .5) * .3;
  GROOVE = .15; return c * (.97 + .05 * vn(q * 220.)); }
vec4 halo(vec2 p) { return vec4(0); }
#include "epilogue.glsl"
