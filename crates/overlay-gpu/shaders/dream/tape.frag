#version 450
#extension GL_GOOGLE_include_directive : require
// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.
#include "prologue.glsl"
// ---- tape: In the wind

float TW(vec2 q) { return sin(dot(q, vec2(.8, .6)) * 13. - T * 5.) * .5 + sin(dot(q, vec2(-.3, .95)) * 8. - T * 3.1) * .5; }
float TY(vec2 q) { vec3 c = S(q).rgb; return step(.5, c.r) * step(.42, c.g) * step(c.b, .45); }
float TM2(vec2 q) { float s = 0.; for (int i = 0; i < 5; i++) { float a = float(i) * 1.2566; s += TY(q + vec2(cos(a), sin(a)) * .03); } return clamp(s / 5. * 2.5, 0., 1.); }
float TMASK = 0.;
vec2 warp(vec2 q) { TMASK = TM2(q); return q + vec2(.004, .014) * TW(q) * TMASK; }
vec3 fx(vec3 c, vec2 q) {
  float e = .01; vec2 g = vec2(TW(q + vec2(e, 0)) - TW(q - vec2(e, 0)), TW(q + vec2(0, e)) - TW(q - vec2(0, e)));
  vec3 n = normalize(vec3(-g * .5, 1.)); n.xy = rot(uSpin) * n.xy;
  c = mix(c, c * relief(n) + spec(n, 60.) * .5, TMASK);
  c *= 1. - .35 * TM2(q + rot(-uSpin) * vec2(.02, -.025)) * (1. - TMASK);
  return c;
}
vec4 halo(vec2 p) { return vec4(0); }
#include "epilogue.glsl"
