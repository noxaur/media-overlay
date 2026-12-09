#version 450
#extension GL_GOOGLE_include_directive : require
// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.
#include "prologue.glsl"
// ---- typeset: Under thick acrylic

vec3 fx(vec3 c, vec2 q) {
  vec3 v = VD; v.xy = rot(-uSpin) * v.xy; vec2 s = v.xy / max(-v.z, .3);
  float r = max(length(W), 1e-3); float g = sin(r * 480.) * clamp(1.5 - fwidth(r * 480.) * .5, 0., 1.); vec2 gn = rot(-uSpin) * (W / r) * g * .003;
  c = vec3(S(q + s * .05 + gn * 1.4).r, S(q + s * .055 + gn).g, S(q + s * .06 + gn * .6).b);
  vec3 n = normalize(vec3((W / r) * g * .04, 1.)); vec3 rf = reflect(VD, n);
  float box = (1. - smoothstep(.02, .05, abs(rf.x - .11 - .05 * sin(T * .25)))) * (1. - smoothstep(.12, .2, abs(rf.y - .02)));
  float fres = .04 + .96 * pow(1. - clamp(-VD.z, 0., 1.), 5.);
  c = c * .88 + box * (.22 + fres) * vec3(1., .98, .95);
  float edge = smoothstep(.93, .99, r); c = mix(c, c * .5 + vec3(.55, .62, .6) * (.3 + .7 * max(dot(W / r, L3.xy), 0.)), edge * .7);
  GROOVE = .7; return c;
}
vec2 warp(vec2 q) { return q; }
vec4 halo(vec2 p) { return vec4(0); }
#include "epilogue.glsl"
