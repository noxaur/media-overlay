#version 450
#extension GL_GOOGLE_include_directive : require
// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.
#include "prologue.glsl"
// ---- testpress: Wet ink

vec3 fx(vec3 c, vec2 q) {
  vec2 w = q + .004 * vec2(fbm(q * 3. + T * .04), fbm(q * 3. + 7. - T * .03));
  c = S(w).rgb;
  float avg = 0.; for (int i = 0; i < 6; i++) { float a = float(i) * 1.047; avg += lum(S(w + vec2(cos(a), sin(a)) * .025).rgb); }
  float ink = clamp((avg / 6. - lum(c)) * 3., 0., 1.);
  float wet = 1. - smoothstep(0., .8, fract(T * .08));
  c += ink * wet * spec(bumpW(w, .004, 4.), 90.) * 1.1;
  c *= .97 + .05 * vn(rot(.7) * q * vec2(500., 40.));
  GROOVE = .6; return c;
}
vec2 warp(vec2 q) { return q; }
vec4 halo(vec2 p) { return vec4(0); }
#include "epilogue.glsl"
