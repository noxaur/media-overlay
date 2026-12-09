#version 450
#extension GL_GOOGLE_include_directive : require
// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.
#include "prologue.glsl"
// ---- ticket: Security foil

vec3 fx(vec3 c, vec2 q) {
  float band = 1. - smoothstep(.09, .1, abs(q.x * .35 + q.y - .3));
  vec2 bq = q - vec2(.3, 0.); float gr = sin(length(bq) * 160.) * .5 + .5;
  vec3 n = normalize(vec3(normalize(bq) * (gr - .5) * .4, 1.)); n.xy = rot(uSpin) * n.xy;
  vec3 foil = film(dot(VD.xy, vec2(.7)) * 4. + dot(n.xy, vec2(1.5, .8)) + q.x * 1.5) * .85 + .15;
  c = c * (.9 + .15 * relief(bumpW(q, .004, 4.)));
  c = mix(c, foil * (.6 + .5 * spec(n, 8.)), band * .9);
  float uv = (1. - smoothstep(.22, .38, length(W - M))) * H;
  vec2 gq = q - vec2(.1, .05); float guil = 1. - smoothstep(0., .18, abs(sin(length(gq) * 70. + sin(atan(gq.y, gq.x) * 9.) * 2.5)));
  return mix(c, c * vec3(.3, .22, .55) + vec3(.45, .25, 1.) * guil * 1.1, uv);
}
vec2 warp(vec2 q) { return q; }
vec4 halo(vec2 p) { return vec4(0); }
#include "epilogue.glsl"
