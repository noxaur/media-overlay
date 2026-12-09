#version 450
#extension GL_GOOGLE_include_directive : require
// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.
#include "prologue.glsl"
// ---- terminal: ASCII tube

int GL(int i) {
  if (i == 0) return 0; if (i == 1) return 4; if (i == 2) return 4194432; if (i == 3) return 458752; if (i == 4) return 14694400;
  if (i == 5) return 4657152; if (i == 6) return 22500352; if (i == 7) return 368409920; if (i == 8) return 866266720; return 488364559;
}
vec4 scene() {
  float cw = 2.28 / 36., ch = cw * 1.5;
  vec2 pp = P + 1.14; vec2 cell = floor(pp / vec2(cw, ch)); vec2 f = fract(pp / vec2(cw, ch));
  vec2 pc = (cell + .5) * vec2(cw, ch) - 1.14;
  if (length(pc) > 1.) return vec4(0);
  vec2 q = rot(-uSpin) * pc;
  vec3 c = (S(q).rgb + S(q + vec2(cw, 0.) * .3).rgb + S(q - vec2(0., ch) * .3).rgb) / 3.;
  float l = smoothstep(.02, .55, lum(c) + sat(c) * .4);
  int gi = int(min(1. + l * 9., 9.));
  int x = int(f.x * 7.) - 1, y = 6 - int(f.y * 8.);
  float on = 0.;
  if (x >= 0 && x < 5 && y >= 0 && y < 6) on = float((GL(gi) >> (29 - (y * 5 + x))) & 1);
  vec3 g = mix(vec3(.4, 1., .55), c * 1.2 + .15, .2);
  return vec4(mix(vec3(.01, .035, .02), g * (.7 + .5 * l), on), 1.);
}
vec2 warp(vec2 q) { return q; }
vec3 fx(vec3 c, vec2 q) { return c; }
vec4 halo(vec2 p) { return vec4(0); }
#define SCENE

#include "epilogue.glsl"
