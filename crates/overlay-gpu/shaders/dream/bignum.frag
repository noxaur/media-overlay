#version 450
#extension GL_GOOGLE_include_directive : require
#include "../common.glsl"
// Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.

layout(set = 1, binding = 0) uniform sampler2D tex;
layout(location = 0) out vec4 fragColor;
vec2 uCenter, uTilt, uMouse, uLight;
vec3 uAcc;
float uRadius, uT, uMix, uSpin, uSpinV, uHover, uKick, uSeed, uDim, uAtW, uAtB;
int uTr;
#define TEXA(uv) texture(tex, vec2(clamp((uv).x, 0., 1.) * uAtW, (uv).y))
#define TEXB(uv) texture(tex, vec2(uAtB + clamp((uv).x, 0., 1.) * uAtW, (uv).y))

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
