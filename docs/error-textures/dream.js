// Dream pressings: the best record of every style, re-imagined as a live fragment shader.
// Each style's record is rasterised once into a texture; its shader then lights, warps and animates it on the GPU.
// The lighting is the same groove-spoke model as crates/overlay-gpu/shaders/vinyl.glsl, so these read as
// extra materials for that renderer. Every shader is plain GLSL: the page runs it as GLSL ES 3.00 in WebGL2,
// and build.mjs writes each as GLSL 450 into crates/overlay-gpu/shaders/dream/, where the app runs it.
//
// A style's shader may define any of three hooks; the rest fall back to defaults:
//   vec2 warp(vec2 q)        where to sample the record (q: record space, -1..1, y up, turns with the record)
//   vec3 fx(vec3 c, vec2 q)  the material: takes the sampled colour, returns the lit one
//   vec4 halo(vec2 p)        premultiplied light added over everything, inside and outside the disc
// Globals they can read: T time, W world point on the disc plane, M pointer on the plane, H hover 0..1,
// VD view ray (disc space), L3 light direction, LA light angle, ACC severity colour, SPV spin speed, PX pixel.
// They can set GLOSS, GROOVE and LABEL to tune the shared vinyl light.

export const GL_HEAD = `#version 300 es
precision highp float;
precision highp int;
uniform sampler2D uA;
uniform sampler2D uB;
uniform vec2 uOff, uSize, uTilt, uMouse;
uniform vec3 uAcc;
uniform float uT, uMix, uSpin, uSpinV, uHover, uKick, uSeed, uDim;
uniform int uTr;
out vec4 fragColor;
#define FRAGPX (gl_FragCoord.xy - uOff)
#define TEXA(uv) texture(uA, uv)
#define TEXB(uv) texture(uB, uv)
`;

// overlay-gpu runs each one as a pass of its own over a scratch target (see crates/overlay-gpu/src/canvas.rs,
// `dream`): the parameters come from the frame's words at pc.arg.x, and the record's raster is the one
// sampler, with the record being changed to beside it when a transition runs.
export const GPU_HEAD = `#include "../common.glsl"

layout(set = 1, binding = 0) uniform sampler2D tex;
layout(location = 0) out vec4 fragColor;
vec2 uCenter, uTilt, uMouse, uLight;
vec3 uAcc;
float uRadius, uT, uMix, uSpin, uSpinV, uHover, uKick, uSeed, uDim, uAtW, uAtB;
int uTr;
#define TEXA(uv) texture(tex, vec2(clamp((uv).x, 0., 1.) * uAtW, (uv).y))
#define TEXB(uv) texture(tex, vec2(uAtB + clamp((uv).x, 0., 1.) * uAtW, (uv).y))
`;

export const PRELUDE = `
#define PI 3.14159265
#define TAU 6.28318531
float T, H, KICK, SEED, SPV, TE, TSH, LA;
vec2 P, W, M, PX;
vec3 ACC, L3, VD;
float GLOSS = 1.0;
float GROOVE = 1.0;
float LABEL = 0.34;

mat2 rot(float a) { float c = cos(a), s = sin(a); return mat2(c, s, -s, c); }
float h11(float p) { p = fract(p * .1031); p *= p + 33.33; p *= p + p; return fract(p); }
float h12(vec2 p) { vec3 p3 = fract(vec3(p.xyx) * .1031); p3 += dot(p3, p3.yzx + 33.33); return fract((p3.x + p3.y) * p3.z); }
vec2 h22(vec2 p) { vec3 p3 = fract(vec3(p.xyx) * vec3(.1031, .1030, .0973)); p3 += dot(p3, p3.yzx + 33.33); return fract((p3.xx + p3.yz) * p3.zy); }
float vn(vec2 p) { vec2 i = floor(p), f = fract(p); f = f * f * (3. - 2. * f);
  return mix(mix(h12(i), h12(i + vec2(1, 0)), f.x), mix(h12(i + vec2(0, 1)), h12(i + 1.), f.x), f.y); }
float fbm(vec2 p) { float s = 0., a = .5; for (int i = 0; i < 5; i++) { s += a * vn(p); p = rot(.5) * p * 2.03 + 3.1; a *= .5; } return s; }
vec3 hsv(float h, float s, float v) { vec3 k = clamp(abs(mod(h * 6. + vec3(0, 4, 2), 6.) - 3.) - 1., 0., 1.); return v * mix(vec3(1), k, s); }
float lum(vec3 c) { return dot(c, vec3(.2126, .7152, .0722)); }
float sat(vec3 c) { return max(c.r, max(c.g, c.b)) - min(c.r, min(c.g, c.b)); }
// Thin-film interference, roughly: optical thickness in, the colour it reflects out.
vec3 film(float t) { return .5 + .5 * cos(TAU * (t * vec3(1., 1.2, 1.42))); }
float sdSeg(vec2 p, vec2 a, vec2 b) { vec2 pa = p - a, ba = b - a; float h = clamp(dot(pa, ba) / dot(ba, ba), 0., 1.); return length(pa - ba * h); }
// Voronoi: distance to the nearest point, the gap to the second nearest (0 on an edge), and the cell's id.
vec3 vor(vec2 p) { vec2 i = floor(p), f = fract(p); float d1 = 8., d2 = 8.; vec2 id = vec2(0);
  for (int y = -1; y <= 1; y++) for (int x = -1; x <= 1; x++) { vec2 g = vec2(x, y); vec2 r = g + h22(i + g) - f; float d = dot(r, r);
    if (d < d1) { d2 = d1; d1 = d; id = i + g; } else if (d < d2) { d2 = d; } }
  return vec3(sqrt(d1), sqrt(d2) - sqrt(d1), h12(id)); }

// The record's raster. Disc radius 1 is 196 of the texture's 400 units.
vec2 tuv(vec2 q) { return .5 + vec2(q.x, -q.y) * .49; }
vec4 SA(vec2 q) { return TEXA(tuv(q)); }
vec4 SB(vec2 q) { return TEXB(tuv(q)); }

// The record, mid-transition when uMix is between 0 and 1. Sets TE (an edge to light) and TSH (shade).
vec4 S(vec2 q) {
  if (uMix <= 0.) return SA(q);
  if (uMix >= 1.) return SB(q);
  float m = uMix, k = 0., r = length(q);
  vec2 qa = q, qb = q;
  if (uTr == 0) {        // burn: B eats through A along a noise front with a glowing edge
    float n = fbm(q * 2.5 + 3.7); k = smoothstep(n - .03, n + .03, m * 1.25 - .12);
    TE = max(TE, k * (1. - k) * 4.);
  } else if (uTr == 1) { // groove: B is played in along the spiral, rim to label
    float a = atan(q.y, q.x) / TAU + .5; float s = clamp(((1. - r) * 12. + a) / 13., 0., 1.);
    k = smoothstep(s - .012, s + .012, m * 1.04 - .02); TE = max(TE, k * (1. - k) * 4.);
  } else if (uTr == 2) { // ripple: a wave runs out from the label and leaves B behind it
    float d = r - (m * 1.5 - .25); qa = q * (1. + .06 * exp(-d * d * 50.) * sin(d * 50.)); qb = qa;
    k = 1. - smoothstep(-.03, .03, d); TE = max(TE, exp(-d * d * 900.) * .7);
  } else if (uTr == 3) { // flaps: a 7 by 7 board, each cell folds over in turn
    vec2 g = vec2(7.); vec2 c = floor((q * .5 + .5) * g); float st = (c.x + (g.y - 1. - c.y) * g.x) / (g.x * g.y);
    float lm = clamp(m * 1.7 - st * .7, 0., 1.); float sy = abs(cos(lm * PI)); vec2 cc = (c + .5) / g * 2. - 1.;
    float dy = (q.y - cc.y) / max(sy, .02);
    if (abs(dy) > 1. / g.y) return vec4(.02, .02, .02, 1.);
    qa = vec2(q.x, cc.y + dy); qb = qa; k = step(.5, lm); TSH = min(TSH, .45 + .55 * sy);
  } else if (uTr == 5) { // shatter: A breaks into cells that drift off one by one
    vec3 v = vor(q * 4. + 1.3); float lm = clamp((m - v.z * .6) / .4, 0., 1.);
    qa = q + (h22(vec2(v.z * 77., 1.)) - .5) * lm * lm * .4 + vec2(0., lm * lm * .3);
    k = smoothstep(.2, 1., lm); TE = max(TE, (1. - smoothstep(0., .05, v.y)) * sin(m * PI));
  } else if (uTr == 6) { // sweep: a clock hand drags B round
    float a = fract(atan(q.x, q.y) / TAU + 1.); k = smoothstep(a - .008, a + .008, m * 1.02 - .01);
    TE = max(TE, exp(-pow((a - m) * 80., 2.)));
  } else if (uTr == 7) { // mosaic: down to big pixels and back up
    float px = mix(.004, .09, sin(m * PI)); qa = (floor(q / px) + .5) * px; qb = qa; k = smoothstep(.45, .55, m);
  } else if (uTr == 8) { // swallow: A is pulled into the spindle hole and B comes back out of it
    float z = 1. - abs(m * 2. - 1.); qa = rot(z * z * 5. * (1. - r)) * q * (1. + z * 2.5); qb = qa;
    k = step(.5, m); TSH = min(TSH, 1. - z * .6 * (1. - min(r, 1.)));
  } else if (uTr == 11) { // print pass: each ink of B is laid down by its own sweep, a beat apart
    float x = dot(q, vec2(.8, .6)); vec3 kv = vec3(step(x, m * 3.4 - 1.3), step(x, m * 3.4 - 1.7), step(x, m * 3.4 - 2.1));
    return vec4(mix(SA(q).rgb, SB(q).rgb, kv), 1.);
  } else if (uTr == 12) { // redraw: B is drawn in over A in boiling, stepped strokes
    float t = floor(m * 10.); float n = vn(q * 6. + t * 3.1) * .6 + vn(q * 23. + t) * .4; k = step(n, m * 1.25 - .1);
  } else if (uTr == 14) { // glitch cut: rows tear across to B in random order
    float row = floor((q.y + 1.) * 22.); float t = floor(m * 12.);
    qa = q + vec2((h11(row + t) - .5) * .25 * sin(m * PI), 0.); qb = qa; k = step(h11(row * 1.7 + 3.), m * 1.1 - .05);
  } else {               // type: B is typed in row by row
    float row = floor((1. - (q.y * .5 + .5)) * 8.); float x = q.x * .5 + .5; float lm = m * 9. - row;
    k = step(x, lm); TE = max(TE, exp(-pow((x - lm) * 60., 2.)) * step(0., lm) * step(lm, 1.));
  }
  return mix(SA(qa), SB(qb), k);
}

float relief(vec3 n) { return clamp(1. + (dot(n, L3) - L3.z) * 2.5, 0., 2.); }
float spec(vec3 n, float p) { return pow(max(dot(n, normalize(L3 + vec3(0, 0, 1))), 0.), p); }
// The record's brightness as a height field; the normal comes back in world space.
vec3 bumpW(vec2 q, float e, float k) {
  float hx = lum(S(q + vec2(e, 0)).rgb) - lum(S(q - vec2(e, 0)).rgb);
  float hy = lum(S(q + vec2(0, e)).rgb) - lum(S(q - vec2(0, e)).rgb);
  vec3 n = normalize(vec3(-hx * k, -hy * k, 1.)); n.xy = rot(uSpin) * n.xy; return n;
}
// What is brighter than thr, gathered over a disc of radius rad (golden-angle taps).
vec3 bloom(vec2 q, float rad, float thr) {
  vec3 b = vec3(0);
  for (int i = 0; i < 20; i++) { float a = float(i) * 2.39996; float rr = sqrt((float(i) + .5) / 20.) * rad;
    b += max(S(q + vec2(cos(a), sin(a)) * rr).rgb - thr, 0.); }
  return b / 20.;
}
`;

// The shared vinyl light and the frame around the hooks.
export const LIGHT = `
vec3 studio(vec3 c) {
  float rho = max(length(W), 1e-3); vec2 rd = W / rho; vec2 tg = vec2(-rd.y, rd.x); vec2 h = vec2(cos(LA), sin(LA));
  float a = dot(h, tg); float glow = exp(-a * a * 30.); float core = pow(glow, 14.);
  float side = .62 + .38 * max(dot(rd, h), 0.);
  float gm = GROOVE * smoothstep(LABEL - .02, LABEL + .02, rho) * (1. - smoothstep(.975, .99, rho) * .6);
  // Grooves finer than a pixel fade to their average instead of shimmering.
  float gr = .5 + .5 * sin(rho * 620. + vn(W * 6.) * 3.) * clamp(1.5 - fwidth(rho * 620.) * .5, 0., 1.);
  float spoke = (.9 * core + .26 * glow) * side * (.35 + .65 * gr) * gm * .5 * GLOSS;
  float fr = .06 * glow * (1. - core) * sign(a) * gm;
  vec2 g = W - vec2(-.42, .46) + uTilt * 1.5; float blob = exp(-dot(g, g) * 2.2) * .07 * GLOSS;
  c *= 1. - .07 * gm * (1. - gr);
  c += spoke * vec3(1., .97, .92) + blob + vec3(fr, fr * .2, -fr);
  c += smoothstep(.965, .995, rho) * .08 * GLOSS * (.5 + .5 * dot(rd, h));
  return c;
}

mat3 tiltM() {
  float cx = cos(uTilt.y), sx = sin(uTilt.y), cy = cos(uTilt.x), sy = sin(uTilt.x);
  return mat3(cy, 0, -sy, 0, 1, 0, sy, 0, cy) * mat3(1, 0, 0, 0, cx, sx, 0, -sx, cx);
}
// A ray from the eye through p, onto the tilted disc plane. Returns the hit in disc space.
vec2 onDisc(vec2 p, mat3 R, out vec3 vd) {
  vec3 ro = vec3(0, 0, 4); vec3 rd = normalize(vec3(p, 0) - ro); vec3 n = R * vec3(0, 0, 1);
  float t = -dot(ro, n) / dot(rd, n); mat3 Ri = transpose(R); vd = Ri * rd; return (Ri * (ro + rd * t)).xy;
}
`;

// The page: the record fills its square, tilts in the shader, and sits on its own shadow.
export const MAIN = LIGHT + `
#ifdef SCENE
// A style that draws its whole frame itself (pixel art, text) skips the disc, the tilt and the vinyl light.
void main() {
  PX = FRAGPX; P = (PX / uSize * 2. - 1.) * 1.14;
  T = uT; H = uHover; SEED = uSeed; SPV = uSpinV; ACC = uAcc; TE = 0.; TSH = 1.; M = uMouse * 1.14; LA = 2.3; L3 = normalize(vec3(-.4, .45, .85));
  fragColor = clamp(scene(), 0., 1.) * uDim;
}
#else
void main() {
  PX = FRAGPX; P = (PX / uSize * 2. - 1.) * 1.14;
  T = uT; H = uHover; KICK = uKick; SEED = uSeed; SPV = uSpinV; ACC = uAcc; TE = 0.; TSH = 1.;
  mat3 R = tiltM(); vec3 vd; W = onDisc(P, R, vd); VD = vd;
  vec3 vm; M = onDisc(uMouse * 1.14, R, vm);
  float ia = 2.3 + .4 * sin(T * .21);
  vec2 lh = mix(vec2(cos(ia), sin(ia)), normalize(M + 1e-4), H); LA = atan(lh.y, lh.x);
  L3 = normalize(vec3(cos(LA) * .55, sin(LA) * .55, .85));
  float r = length(W); float aa = fwidth(r) * 1.3 + 1e-4;
  vec2 q = rot(-uSpin) * W;
  vec3 c = S(warp(q)).rgb;
  c = fx(c, q);
  c = studio(c) * TSH;
  float disc = 1. - smoothstep(1. - aa, 1., r);
  vec4 o = vec4(c * disc, disc);
  float sh = .55 * (1. - smoothstep(.7, 1.2, length(P - vec2(.04, -.09) - uTilt * .3)));
  o += vec4(0, 0, 0, sh) * (1. - o.a);
  // Light outside the disc fades out before the edge of the target, so it never shows a square.
  vec4 hl = halo(P) * (1. - smoothstep(.86, 1.12, max(abs(P.x), abs(P.y)))); o.rgb += hl.rgb; o.a = max(o.a, hl.a);
  fragColor = clamp(o, 0., 1.) * uDim;
}
#endif
`;

// overlay-gpu: the record fills the shape it was drawn with; the app tilts, shadows and turns the layer itself,
// so here the tilt only aims the view ray, and the light comes from the scene.
export const GPU_MAIN = LIGHT + `
void load() {
  uint b = pc.arg.x;
  uCenter = vec2(wf(b), wf(b + 1u)); uRadius = wf(b + 2u); uT = wf(b + 3u); uMix = wf(b + 4u);
  uSpin = wf(b + 5u); uSpinV = wf(b + 6u); uHover = wf(b + 7u); uSeed = wf(b + 8u);
  uTilt = vec2(wf(b + 9u), wf(b + 10u)); uMouse = vec2(wf(b + 11u), wf(b + 12u));
  uAcc = vec3(wf(b + 13u), wf(b + 14u), wf(b + 15u)); uTr = int(words[b + 16u]);
  uLight = vec2(wf(b + 17u), wf(b + 18u));
  bool atlas = words[b + 19u] != 0u; uAtW = atlas ? .5 : 1.; uAtB = atlas ? .5 : 0.;
  uKick = 0.; uDim = 1.;
}
void begin() {
  load();
  PX = gl_FragCoord.xy; P = (gl_FragCoord.xy + vec2(pc.origin) - uCenter) / uRadius * vec2(1., -1.);
  T = uT; H = uHover; KICK = 0.; SEED = uSeed; SPV = uSpinV; ACC = uAcc; TE = 0.; TSH = 1.; M = uMouse;
  vec2 lh = mix(uLight, normalize(M + 1e-4), H); LA = atan(lh.y, lh.x);
  L3 = normalize(vec3(cos(LA) * .55, sin(LA) * .55, .85));
}
#ifdef SCENE
void main() { begin(); fragColor = clamp(scene(), 0., 1.); }
#else
void main() {
  begin();
  W = P; VD = transpose(tiltM()) * normalize(vec3(P * .25, -1.));
  float r = length(W); float aa = fwidth(r) * 1.3 + 1e-4;
  vec2 q = rot(-uSpin) * W;
  vec3 c = S(warp(q)).rgb;
  c = fx(c, q);
  c = studio(c) * TSH;
  float disc = 1. - smoothstep(1. - aa, 1., r);
  fragColor = clamp(vec4(c * disc, disc), 0., 1.);
}
#endif
`;

const DEFAULTS = {
  warp: 'vec2 warp(vec2 q) { return q; }',
  fx: 'vec3 fx(vec3 c, vec2 q) { return c; }',
  halo: 'vec4 halo(vec2 p) { return vec4(0); }',
};

/** The fragment shader for one dream: GLSL ES 3.00 for the page ('gl'), or GLSL 450 for overlay-gpu ('gpu'). */
export function shaderFor(dream, target = 'gl') {
  const code = dream.glsl || '';
  const fill = Object.entries(DEFAULTS).filter(([k]) => !new RegExp(`\\b(vec2|vec3|vec4) ${k}\\(`).test(code)).map(([, v]) => v).join('\n');
  const scene = /\bvec4 scene\(/.test(code) ? '\n#define SCENE\n' : '';
  if (target === 'gpu') {
    // Only the style's own code is its own: the rest is dream/prologue.glsl and epilogue.glsl (see build.mjs).
    return `#version 450\n#extension GL_GOOGLE_include_directive : require\n// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.\n#include "prologue.glsl"\n`
      + `// ---- ${dream.id}: ${dream.dream}\n${code}\n${fill}${scene}\n#include "epilogue.glsl"\n`;
  }
  return GL_HEAD + PRELUDE + `\n// ---- ${dream.id}: ${dream.dream}\n` + code + '\n' + fill + scene + MAIN;
}

// tr: the transition used when this record changes state (see S() above).
// spin: turns per second in radians, negative is clockwise. Readable boards stand still.
// Only the 21 records kept after two rounds of review on 2026-12-09 are here.
// No glow round the records, no pulsing: each one commits to its material instead.
export const DREAMS = [
  // ---------- Keep ----------
  { id: 'badge', state: 'restart', dream: 'Letterpress', tr: 1, spin: -.3, pick: 'keep',
    pitch: 'The ring is pressed into heavy cotton stock. Move the light and the letters throw real shadows out of the paper.',
    tech: ['height from luminance', 'normal-mapped relief', 'paper fibre fbm'],
    glsl: `
vec3 fx(vec3 c, vec2 q) {
  vec3 n = bumpW(q, .0035, 6.);
  float fib = fbm(q * 70.) * .08 + vn(q * 420.) * .05;
  c *= relief(n) * .9 + .1; c -= fib * .35; c += spec(n, 36.) * .22;
  GROOVE = .55; GLOSS = .7; return c;
}` },
  { id: 'band', state: 'nooutput', dream: 'Motion blur', tr: 1, spin: -2.4, pick: 'keep',
    pitch: 'It spins at speed and the band smears like a photo of a real platter. Grab it and scratch: the blur follows your hand.',
    tech: ['angular motion blur, 18 taps', 'velocity from drag', 'label stays sharp'],
    glsl: `
vec3 fx(vec3 c, vec2 q) {
  float v = clamp(abs(SPV) * .07, 0., .6) * smoothstep(.55, .8, length(q));
  vec3 s = vec3(0);
  for (int i = 0; i < 18; i++) { float t = (float(i) / 17. - .5) * v; s += S(rot(t) * q).rgb; }
  GLOSS = 1.3; return s / 18.;
}` },
  { id: 'bubble', state: 'idle', dream: 'Liquid glass', tr: 2, spin: -.3, pick: 'keep',
    pitch: 'The letters are blown glass: they refract the record behind them, catch caustics, and wobble when you touch them.',
    tech: ['screen-space refraction', 'dome normals from a blurred mask', 'caustics'],
    glsl: `
float bm(vec2 q) { return smoothstep(.5, .75, lum(S(q).rgb)); }
float bb(vec2 q) { float s = bm(q) * .4; for (int i = 0; i < 6; i++) { float a = float(i) * 1.047; s += bm(q + vec2(cos(a), sin(a)) * .011) * .1; } return s; }
vec3 fx(vec3 c, vec2 q) {
  float e = .01; float h = bb(q);
  vec2 g = vec2(bb(q + vec2(e, 0)) - bb(q - vec2(e, 0)), bb(q + vec2(0, e)) - bb(q - vec2(0, e)));
  g += H * .15 * vec2(sin(T * 4. + q.y * 30.), cos(T * 3.3 + q.x * 30.)) * h;
  vec3 n = normalize(vec3(-g * 2.2, 1.)); n.xy = rot(uSpin) * n.xy;
  vec3 glass = S(q - g * .05).rgb * 1.05 + .04 + spec(n, 70.) * 1.3 + pow(1. - n.z, 1.5) * .5 + .3 * pow(vn(q * 26. + T * .6), 5.) * h;
  return mix(c, glass, clamp(h * 1.4, 0., 1.));
}` },
  { id: 'testpress', state: 'bridge', dream: 'Wet ink', tr: 9, spin: -.2, pick: 'keep',
    pitch: 'The handwriting is still wet: it shines under the light and slowly dries, on a label that cockles like real paper.',
    tech: ['ink mask from local contrast', 'drying specular', 'paper cockle warp'],
    glsl: `
vec3 fx(vec3 c, vec2 q) {
  vec2 w = q + .004 * vec2(fbm(q * 3. + T * .04), fbm(q * 3. + 7. - T * .03));
  c = S(w).rgb;
  float avg = 0.; for (int i = 0; i < 6; i++) { float a = float(i) * 1.047; avg += lum(S(w + vec2(cos(a), sin(a)) * .025).rgb); }
  float ink = clamp((avg / 6. - lum(c)) * 3., 0., 1.);
  float wet = 1. - smoothstep(0., .8, fract(T * .08));
  c += ink * wet * spec(bumpW(w, .004, 4.), 90.) * 1.1;
  c *= .97 + .05 * vn(rot(.7) * q * vec2(500., 40.));
  GROOVE = .6; return c;
}` },
  { id: 'tape', state: 'platform', dream: 'In the wind', tr: 0, spin: -.15, pick: 'keep',
    pitch: 'The caution tape is real plastic film. It flutters in a breeze, catches the light, and throws a shadow on the record.',
    tech: ['cloth wave normals', 'masked displacement', 'cast shadow'],
    glsl: `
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
}` },
  { id: 'glitch', state: 'unknown', dream: 'Datamosh', tr: 14, spin: -.3, pick: 'keep',
    pitch: 'A codec falling apart in real time: macroblocks slide, rows tear, channels split and the palette crushes.',
    tech: ['block motion vectors', 'RGB split', 'posterise blocks'],
    glsl: `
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
}` },
  { id: 'riso', state: 'gone', dream: 'Live misregistration', tr: 11, spin: -.25, pick: 'keep',
    pitch: 'The two inks drift out of register and spring back. Move your pointer and they pull towards it. Fresh grain on every pass.',
    tech: ['per-ink offset', 'spring to pointer', 'print-pass transition'],
    glsl: `
vec3 fx(vec3 c, vec2 q) {
  vec2 o = rot(-uSpin) * (vec2(sin(T * .8), cos(T * .63)) * .005 + (M - W) * H * .03);
  vec3 a = S(q + o).rgb, b = S(q - o).rgb;
  c = vec3(a.r, (a.g + b.g) * .5, b.b);
  float gr = h12(floor(PX * .6) + floor(T * 10.) * 13.);
  c = mix(c, vec3(.95, .92, .85), step(.93, gr) * .35 * (1. - lum(c)));
  c *= .96 + .06 * vn(q * 260.);
  GROOVE = .2; GLOSS = .4; return c;
}` },
  { id: 'signage', state: 'bridge', dream: 'Retroreflective', tr: 6, spin: -.12, pick: 'keep',
    pitch: 'Real road-sign sheeting: glass beads that blaze back at you when a headlight passes. Your pointer is the headlight.',
    tech: ['retroreflection', 'glass-bead sparkle', 'headlight sweep'],
    glsl: `
vec2 HP() { return mix(vec2(sin(T * .55) * 1.7, -.15 + .2 * cos(T * .3)), M, H); }
vec3 fx(vec3 c, vec2 q) {
  float d = length(W - HP()); float beam = exp(-d * d * 2.2);
  float spark = step(.82, h12(floor(q * 170.) + SEED)) * beam * beam;
  GROOVE = .12; GLOSS = .5; return c * (.5 + beam * 1.1) + spark * c * .8 + spark * .15;
}` },
  { id: 'unbounded', state: 'platform', dream: 'Droste', tr: 8, spin: -.2, pick: 'keep',
    pitch: 'ELSEWHERE, forever: the label holds the whole record, which holds the whole record, zooming in without end.',
    tech: ['log-polar recursion', 'seamless zoom', 'per-level twist'],
    glsl: `
vec2 warp(vec2 q) {
  float r = max(length(q), 1e-5); float a = atan(q.y, q.x); float k = log(1. / .36);
  float lr = log(r) - T * .1; float lvl = floor(lr / k); float m = mod(lr, k) - k;
  a -= lvl * .35; return exp(m) * vec2(cos(a), sin(a));
}
vec3 fx(vec3 c, vec2 q) { return c * (.55 + .45 * smoothstep(0., .5, length(q))); }` },
  { id: 'flexi', state: 'nocover', dream: 'Backlit flex', tr: 2, spin: -.25, pick: 'keep',
    pitch: 'Thin plastic that bends as it turns. Light comes through it where it curves away, tinted by the print.',
    tech: ['bending normals', 'transmission tint', 'high gloss'],
    glsl: `
float FB(vec2 w) { return sin(w.x * 2.3 + T * 1.1) * .5 + sin(w.y * 1.8 - T * .8) * .5; }
vec2 warp(vec2 q) { return q + vec2(.008, .007) * FB(q * 1.3); }
vec3 fx(vec3 c, vec2 q) {
  float e = .02; vec2 g = vec2(FB(W + vec2(e, 0)) - FB(W - vec2(e, 0)), FB(W + vec2(0, e)) - FB(W - vec2(0, e)));
  vec3 n = normalize(vec3(-g * .9, 1.)); float df = relief(n);
  GLOSS = 1.4; return c * (.75 + .3 * df) + spec(n, 110.) * .8 + ACC * .12 * max(1. - df, 0.);
}` },
  { id: 'sketch', state: 'tap', dream: 'Line boil', tr: 12, spin: -.1, pick: 'keep',
    pitch: 'Hand-drawn animation: the lines boil at eight drawings a second, in graphite on toothy paper. New states are redrawn.',
    tech: ['stepped noise boil', 'graphite grain', 'redraw transition'],
    glsl: `
vec2 warp(vec2 q) { float t = floor(T * 8.); return q + (vec2(vn(q * 8. + t * 1.7), vn(q * 8. + t * 2.3 + 4.)) - .5) * .014; }
vec3 fx(vec3 c, vec2 q) { float g = vn(PX * .9) * .5 + vn(PX * .33) * .5; c -= (1. - lum(c)) * (g - .5) * .3;
  GROOVE = .15; return c * (.97 + .05 * vn(q * 220.)); }` },
  { id: 'ringmorph', state: 'deaf', dream: 'Molten band', tr: 2, spin: -.3, pick: 'keep',
    pitch: 'The colour band is liquid metal: a slow wave runs round it and catches the light on every crest.',
    tech: ['travelling wave', 'liquid-metal specular', 'ripple transition'],
    glsl: `
vec2 warp(vec2 q) { float a = atan(q.y, q.x); return q * (1. + .012 * sin(a * 5. + T * 2.) * smoothstep(.6, .9, length(q))); }
vec3 fx(vec3 c, vec2 q) { float a = atan(q.y, q.x); float b = smoothstep(.6, .9, length(q));
  vec3 n = normalize(vec3(normalize(W + 1e-4) * cos(a * 5. + T * 2.) * .3 * b, 1.)); return c + spec(n, 50.) * .5 * b; }` },

  // Promoted from Maybe in round two, after being pushed further into their own material.
  { id: 'terminal', state: 'bridge', dream: 'ASCII tube', tr: 9, spin: -.3, pick: 'keep',
    pitch: 'The record drawn in characters. A fixed grid of text sits over the turning record, so the glyphs change as it spins, from space to @.',
    tech: ['5×6 glyph ramp', 'brightness to characters', 'typed-in transition'],
    glsl: `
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
}` },
  { id: 'bignum', state: 'restart', dream: 'Deep cut', tr: 6, spin: -.25, pick: 'keep',
    pitch: 'The digits are solid blocks standing proud of the vinyl. Tilt it and you see lit side walls, bevelled top edges and long shadows on the floor.',
    tech: ['parallax occlusion, 28 steps', 'lit side walls', 'long contact shadows'],
    glsl: `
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
}` },
  { id: 'typeset', state: 'gone', dream: 'Under thick acrylic', tr: 1, spin: -.3, pick: 'keep',
    pitch: 'The print sits under a centimetre of clear acrylic. It shifts with your viewpoint, splits into colour at the grooves, and the slab’s edge shows round the rim.',
    tech: ['depth parallax', 'chromatic dispersion', 'Fresnel and slab edge'],
    glsl: `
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
}` },
  { id: 'splatter', state: 'unknown', dream: 'Impasto', tr: 0, spin: -.15, pick: 'keep',
    pitch: 'The paint is thick. Every splat stands up off the record in ridged, glossy blobs that catch the light, and creeps very slowly.',
    tech: ['paint height from the splats', 'ridged fbm', 'wet specular'],
    glsl: `
float PM(vec2 q) { vec3 c = S(q).rgb; return smoothstep(.25, .5, max(sat(c) * 1.5, 1. - lum(c))); }
float PH(vec2 q) { float s = 0.; for (int i = 0; i < 5; i++) { float a = float(i) * 1.2566; s += PM(q + vec2(cos(a), sin(a)) * .01); } return s / 5. * (.8 + .4 * fbm(q * 18.)); }
vec2 warp(vec2 q) { return q + (vec2(fbm(q * 2. + T * .05), fbm(q * 2. + 5.2 - T * .04)) - .5) * .04; }
vec3 fx(vec3 c, vec2 q) {
  float e = .008; vec2 g = vec2(PH(q + vec2(e, 0)) - PH(q - vec2(e, 0)), PH(q + vec2(0, e)) - PH(q - vec2(0, e))) / e;
  vec3 n = normalize(vec3(-g * .05, 1.)); n.xy = rot(uSpin) * n.xy;
  float h = PH(q);
  return c * (.8 + .35 * relief(n)) + spec(n, 70.) * .7 * h;
}` },
  { id: 'bauhaus', state: 'nooutput', dream: 'Light-space modulator', tr: 6, spin: -.1, pick: 'keep',
    pitch: 'The shapes are cut from board and stand off the record. Three coloured lights circle it, so each shape throws long cyan, magenta and yellow shadows.',
    tech: ['extruded shapes', 'three long coloured shadows', 'bevelled edges'],
    glsl: `
float BM(vec2 q) { vec3 c = S(q).rgb; return smoothstep(.2, .35, max(sat(c), .75 - lum(c))); }
float lsh(vec2 q, vec2 o) { float s = 0.; for (int i = 1; i <= 6; i++) s = max(s, BM(q + o * float(i) / 6.)); return s; }
vec3 fx(vec3 c, vec2 q) {
  float a = T * .3, m = BM(q);
  vec2 o1 = rot(-uSpin) * vec2(cos(a), sin(a)) * .07, o2 = rot(-uSpin) * vec2(cos(a + 2.094), sin(a + 2.094)) * .07, o3 = rot(-uSpin) * vec2(cos(a + 4.189), sin(a + 4.189)) * .07;
  vec3 s = vec3(lsh(q, o1), lsh(q, o2), lsh(q, o3)) * (1. - m);
  c *= vec3(1.) - s * .5;
  float e = .006; vec2 g = vec2(BM(q + vec2(e, 0)) - BM(q - vec2(e, 0)), BM(q + vec2(0, e)) - BM(q - vec2(0, e)));
  vec3 n = normalize(vec3(rot(uSpin) * -g * .7, 1.));
  GROOVE = .25; return c * mix(1., .85 + .3 * relief(n), m);
}` },
  { id: 'ticket', state: 'platform', dream: 'Security foil', tr: 6, spin: -.15, pick: 'keep',
    pitch: 'A wide holographic foil strip with a diffraction pattern pressed into it, on embossed card. Hover and a UV lamp shows the guilloché printed underneath.',
    tech: ['diffraction foil', 'embossed card', 'UV reveal under pointer'],
    glsl: `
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
}` },
  { id: 'patch', state: 'deaf', dream: 'Embroidered', tr: 0, spin: -.1, pick: 'keep',
    pitch: 'Real embroidery at a scale you can see: every colour is a field of satin stitches with its own direction, raised off the twill with a ditch where fields meet.',
    tech: ['visible stitches with breaks', 'anisotropic thread sheen', 'raised fields + ditches'],
    glsl: `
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
}` },
  { id: 'obi', state: 'bridge', dream: 'Hot foil', tr: 9, spin: -.15, pick: 'keep',
    pitch: 'A Japanese pressing: long washi fibres in the paper and gold foil type pressed in deep, so its edges sink and catch the light.',
    tech: ['metallic foil BRDF', 'debossed foil edges', 'washi fibres'],
    glsl: `
float FM(vec2 q) { return smoothstep(.62, .8, lum(S(q).rgb)); }
vec3 fx(vec3 c, vec2 q) {
  vec2 fq = rot(.4) * q; c -= (smoothstep(.6, 1., vn(fq * vec2(6., 140.))) * .12 + vn(q * 600.) * .04) * .5;
  float foil = FM(q); float e = .005;
  vec2 g = vec2(FM(q + vec2(e, 0)) - FM(q - vec2(e, 0)), FM(q + vec2(0, e)) - FM(q - vec2(0, e)));
  vec3 n = normalize(vec3(rot(uSpin) * (g * .9 + (vec2(vn(q * 40.), vn(q * 40. + 3.)) - .5) * .25), 1.));
  vec3 gold = vec3(1., .78, .35) * (.35 + .7 * relief(n)) + spec(n, 30.) * vec3(1., .9, .6) * 1.2;
  return mix(c, gold, foil);
}` },
  { id: 'stickers', state: 'gone', dream: 'Lifted stickers', tr: 0, spin: -.15, pick: 'keep',
    pitch: 'The stickers sit on top: real thickness, a shadow under each one, gloss on their laminate and curled edges. The vinyl between them is glitter.',
    tech: ['sticker mask + drop shadow', 'curled edge normals', 'glitter vinyl'],
    glsl: `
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
}` },
];

/** The plain studio shader: the record under the shared vinyl light, no material of its own. */
export const STUDIO = { id: 'studio', dream: 'Studio', glsl: '' };
