#version 450
#extension GL_GOOGLE_include_directive : require
// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.
#include "prologue.glsl"
// ---- patch: Embroidered

float FID(vec2 q) { return floor(lum(S(q).rgb) * 5.); }
vec3 fx(vec3 c, vec2 q) {
  float id = FID(q); float dir = id * 1.2 + .5 + SEED * 6.; vec2 d = vec2(cos(dir), sin(dir)), pd = vec2(-d.y, d.x);
  float u = dot(q, d) * 70.; float row = floor(u);
  float s = fract(u); float th = sin(s * PI);
  float brk = fract(dot(q, pd) * 9. + h11(row) * 7.); float gap = smoothstep(0., .04, brk) * smoothstep(1., .96, brk);
  vec3 tw = vec3(rot(uSpin) * pd, 0.); float td = dot(tw, normalize(L3 + vec3(0, 0, 1)));
  float an = pow(sqrt(max(1. - td * td, 0.)), 20.);
  vec3 n = normalize(vec3(rot(uSpin) * d * cos(s * PI) * .8, 1.));
  c = c * (.45 + .55 * th * gap) * (.75 + .35 * relief(n)) + an * th * gap * (c * .6 + .05);
  float e = .006; float edge = step(.5, abs(FID(q + vec2(e, 0)) - id) + abs(FID(q + vec2(0, e)) - id) + abs(FID(q - vec2(e, 0)) - id) + abs(FID(q - vec2(0, e)) - id));
  c *= 1. - .55 * edge;
  GROOVE = 0.; GLOSS = .15; return c * (.94 + .1 * vn(q * 520.));
}
vec2 warp(vec2 q) { return q; }
vec4 halo(vec2 p) { return vec4(0); }
#include "epilogue.glsl"
