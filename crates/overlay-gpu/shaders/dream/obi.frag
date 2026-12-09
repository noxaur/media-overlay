#version 450
#extension GL_GOOGLE_include_directive : require
// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.
#include "prologue.glsl"
// ---- obi: Hot foil

float FM(vec2 q) { return smoothstep(.62, .8, lum(S(q).rgb)); }
vec3 fx(vec3 c, vec2 q) {
  vec2 fq = rot(.4) * q; c -= (smoothstep(.6, 1., vn(fq * vec2(6., 140.))) * .12 + vn(q * 600.) * .04) * .5;
  float foil = FM(q); float e = .005;
  vec2 g = vec2(FM(q + vec2(e, 0)) - FM(q - vec2(e, 0)), FM(q + vec2(0, e)) - FM(q - vec2(0, e)));
  vec3 n = normalize(vec3(rot(uSpin) * (g * .9 + (vec2(vn(q * 40.), vn(q * 40. + 3.)) - .5) * .25), 1.));
  vec3 gold = vec3(1., .78, .35) * (.35 + .7 * relief(n)) + spec(n, 30.) * vec3(1., .9, .6) * 1.2;
  return mix(c, gold, foil);
}
vec2 warp(vec2 q) { return q; }
vec4 halo(vec2 p) { return vec4(0); }
#include "epilogue.glsl"
