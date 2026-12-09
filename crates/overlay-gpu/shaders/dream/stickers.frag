#version 450
#extension GL_GOOGLE_include_directive : require
// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.
#include "prologue.glsl"
// ---- stickers: Lifted stickers

float SM(vec2 q) { vec3 c = S(q).rgb; return smoothstep(.16, .26, max(lum(c), sat(c))); }
float STB(vec2 q) { float s = SM(q) * .4; for (int i = 0; i < 6; i++) { float a = float(i) * 1.047; s += SM(q + vec2(cos(a), sin(a)) * .01) * .1; } return s; }
vec3 fx(vec3 c, vec2 q) {
  float m = SM(q);
  float shd = STB(q + rot(-uSpin) * vec2(.02, -.03)) * (1. - m);
  float e = .008; vec2 g = vec2(STB(q + vec2(e, 0)) - STB(q - vec2(e, 0)), STB(q + vec2(0, e)) - STB(q - vec2(0, e)));
  vec3 n = normalize(vec3(rot(uSpin) * -g * 1.5, 1.));
  vec3 st = c * (.85 + .25 * relief(n)) + spec(n, 60.) * .45;
  vec3 v = vor(q * 60. + SEED); vec3 fn = normalize(vec3((h22(vec2(v.z * 91., 3.)) - .5) * 1.1, 1.)); fn.xy = rot(uSpin) * fn.xy;
  vec3 vin = c * (1. - shd * .7) + pow(max(dot(fn, normalize(L3 + vec3(0, 0, 1))), 0.), 180.) * 1.4 * mix(vec3(1.), hsv(v.z, .6, 1.), .6) * (1. - shd);
  return mix(vin, st, m);
}
vec2 warp(vec2 q) { return q; }
vec4 halo(vec2 p) { return vec4(0); }
#include "epilogue.glsl"
