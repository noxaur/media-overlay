#version 450
#extension GL_GOOGLE_include_directive : require
// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.
#include "prologue.glsl"
// ---- glitch: Datamosh

vec2 warp(vec2 q) {
  float t = floor(T * 9.); float row = floor((q.y + 1.) * 28.); vec2 o = vec2(0);
  if (h12(vec2(row, t)) > .88) o.x += (h11(row + t * 1.3) - .5) * .3;
  vec2 b = floor((q + 1.) * vec2(5., 9.)); if (h12(b + t * .37) > .9) o += (h22(b + t) - .5) * .18;
  return q + o;
}
vec3 fx(vec3 c, vec2 q) {
  vec2 w = warp(q); float k = .01 + .035 * step(.85, h11(floor(T * 7.)));
  c = vec3(S(w + vec2(k, 0)).r, c.g, S(w - vec2(k, 0)).b);
  vec2 b = floor((q + 1.) * 7.); if (h12(b + floor(T * 5.)) > .86) c = floor(c * 3.) / 3.;
  return c * (.9 + .1 * sin(PX.y * 1.7));
}
vec4 halo(vec2 p) { return vec4(0); }
#include "epilogue.glsl"
