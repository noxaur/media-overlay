#version 450
#extension GL_GOOGLE_include_directive : require
// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.
#include "prologue.glsl"
// ---- bignum: Deep cut

float WALL = 0.; vec2 WP;
float dig(vec2 q) { return step(.3, sat(S(q).rgb)); }
vec2 warp(vec2 q) {
  vec3 v = VD; v.xy = rot(-uSpin) * v.xy; vec2 s = v.xy / max(-v.z, .3);
  if (dig(q) > .5) return q;
  for (int i = 1; i <= 28; i++) { float d = float(i) / 28. * .14; vec2 p = q + s * d;
    if (dig(p) > .5) { WALL = 1. - float(i) / 28.; WP = p; return p; } }
  return q + s * .14;
}
vec3 fx(vec3 c, vec2 q) {
  float e = .007;
  if (WALL > 0.) {
    vec2 g = vec2(dig(WP + vec2(e, 0)) - dig(WP - vec2(e, 0)), dig(WP + vec2(0, e)) - dig(WP - vec2(0, e)));
    vec2 n2 = dot(g, g) > 0. ? -normalize(g) : vec2(0); vec3 n = normalize(vec3(rot(uSpin) * n2, .15));
    return c * (.2 + .8 * max(dot(n, L3), 0.)) * (.55 + .45 * WALL);
  }
  if (dig(q) > .5) {
    vec2 g = vec2(dig(q + vec2(e, 0)) - dig(q - vec2(e, 0)), dig(q + vec2(0, e)) - dig(q - vec2(0, e)));
    vec3 n = normalize(vec3(rot(uSpin) * -g * .6, 1.)); return c * (.85 + .3 * relief(n)) + spec(n, 30.) * .25;
  }
  vec2 ld = rot(-uSpin) * normalize(L3.xy); float sh = 0.;
  for (int i = 1; i <= 10; i++) sh = max(sh, dig(q + ld * float(i) * .016) * (1. - float(i) / 12.));
  return c * (1. - sh * .6);
}
vec4 halo(vec2 p) { return vec4(0); }
#include "epilogue.glsl"
