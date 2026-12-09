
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
