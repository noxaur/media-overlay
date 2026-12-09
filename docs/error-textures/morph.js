// Seamless transitions.
//
// MORPH_STYLES draw a record from a flat set of parameters (numbers, colours, arrays, strings) and keep
// their geometry the same for every state. Moving between two states is then just tweening those
// parameters: numbers glide, colours blend, text flips like a split-flap board, scrambles, or retypes.
//
// TRANSITIONS work between any two records at all, any style to any style: masks, flips and cuts that
// play on a stage holding both. They only need the DOM, so they run in the browser.
import { C, R, F, ACC, rad, n, pt, esc, fit, pick, mix, circle, arcText, ringText, vinyl, rngFor, STATES, PLAYING } from './textures.js';

const clamp = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x));
export const ease = {
  inOut: t => t < 0.5 ? 4 * t * t * t : 1 - (-2 * t + 2) ** 3 / 2,
  out: t => 1 - (1 - t) ** 3,
  in: t => t * t * t,
  back: t => { const c = 1.6; return 1 + (c + 1) * (t - 1) ** 3 + c * (t - 1) ** 2; },
};

// ───────────── Text between two strings ─────────────

const FLAP = " ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789?'-.▶";
const GLYPHS = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789#%&*+=?/<>';
const padC = (s, L) => { const p = L - s.length; return p > 0 ? ' '.repeat(Math.floor(p / 2)) + s + ' '.repeat(Math.ceil(p / 2)) : s; };

export const TEXT = {
  /** A split-flap board: every cell runs forward through the alphabet to its new letter, left to right. */
  flap(a, b, p) {
    const L = Math.max(a.length, b.length);
    a = a.padEnd(L); b = b.padEnd(L);
    let o = '';
    for (let i = 0; i < L; i++) {
      const ia = FLAP.indexOf(a[i].toUpperCase()), ib = FLAP.indexOf(b[i].toUpperCase());
      if (ia < 0 || ib < 0) { o += p < 0.5 ? a[i] : b[i]; continue; }
      const dist = (ib - ia + FLAP.length) % FLAP.length;
      const local = clamp((p - (i / L) * 0.3) / 0.7);
      o += FLAP[(ia + Math.round(dist * local)) % FLAP.length];
    }
    return o;
  },
  /** Letters settle left to right, noise in between. */
  scramble(a, b, p) {
    const L = Math.max(a.length, b.length);
    a = a.padEnd(L); b = b.padEnd(L);
    if (p <= 0) return a.trimEnd();
    if (p >= 1) return b.trimEnd();
    let o = '';
    for (let i = 0; i < L; i++) {
      const t0 = (i / L) * 0.55;
      o += p < t0 ? a[i] : p > t0 + 0.35 ? b[i] : (a[i] === ' ' && b[i] === ' ' ? ' ' : GLYPHS[Math.floor(Math.random() * GLYPHS.length)]);
    }
    return o;
  },
  /** Backspace the old line, type the new one. */
  type(a, b, p) {
    if (p <= 0) return a;
    if (p >= 1) return b;
    return p < 0.5 ? a.slice(0, Math.round(a.length * (1 - p * 2))) + '▌' : b.slice(0, Math.round(b.length * (p * 2 - 1))) + '▌';
  },
};

const isHex = v => typeof v === 'string' && /^#([0-9a-f]{3}){1,2}$/i.test(v);
/** Parameters part way from A to B. Text keys use the style's text mode. */
export function tween(A, B, p, mode = 'scramble') {
  const o = {};
  for (const k of Object.keys(B)) {
    const a = A[k], b = B[k];
    if (typeof b === 'number') o[k] = a + (b - a) * p;
    else if (isHex(b)) o[k] = mix(a, b, clamp(p));
    else if (Array.isArray(b)) o[k] = b.map((v, i) => typeof v === 'number' ? a[i] + (v - a[i]) * p : isHex(v) ? mix(a[i], v, clamp(p)) : v);
    else if (typeof b === 'string') o[k] = TEXT[mode](a, b, clamp(p));
    else o[k] = p < 0.5 ? a : b;
  }
  return o;
}

const ORDER = [PLAYING, ...STATES];
const idx = s => Math.max(0, ORDER.findIndex(x => x.id === s.id));
/** Severity colours, with a fifth for music that plays. */
const SEVC = { ok: '#ffd23d', info: '#9fd3ff', warn: '#ffb21e', fatal: '#ff4b2b', catch: '#c8ff2e' };
const sevc = s => SEVC[s.sev] ?? SEVC.info;

// ───────────── Morph styles ─────────────

export const MORPH_STYLES = [
  {
    id: 'flapboard', name: 'Split-flap', note: 'A departures board: every cell flips forward to the next state.', text: 'flap',
    params: s => ({ acc: sevc(s), code: padC(s.code, 2), title: padC(s.title, 17), word: padC(s.word, 11) }),
    render(P, s, u, rng) {
      const tile = (ch, x, y, w, h, fs, col) => `<rect x="${n(x)}" y="${n(y)}" width="${w}" height="${h}" rx="1.6" fill="#202020"/><path d="M${n(x)} ${n(y + h / 2)}h${w}" stroke="#0a0a0a" stroke-width=".9"/>
        <text x="${n(x + w / 2)}" y="${n(y + h / 2 + fs * 0.36)}" text-anchor="middle" font-family="${F.mono}" font-weight="700" font-size="${fs}" fill="${col}">${esc(ch === ' ' ? '' : ch)}</text>`;
      const row = (str, y, w, h, fs, gap, col) => { const L = str.length, x0 = 200 - (L * w + (L - 1) * gap) / 2; return [...str].map((ch, i) => tile(ch, x0 + i * (w + gap), y, w, h, fs, col)).join(''); };
      return `${vinyl(u, { base: '#0e0e0e', rng })}<rect x="34" y="80" width="332" height="226" rx="10" fill="#111" stroke="#2a2a2a"/>
        ${row(P.code, 94, 38, 54, 40, 4, P.acc)}${row(P.title, 160, 17, 26, 15, 1.6, '#f1ece0')}${row(P.word, 214, 24, 34, 20, 2, P.acc)}
        <text x="200" y="284" text-anchor="middle" font-family="${F.mono}" font-size="7.5" fill="#8a8a8a" letter-spacing="3">MEDIA OVERLAY · STATUS</text>`;
    },
  },
  {
    id: 'odometer', name: 'Odometer', note: 'The error code on rolling drums.', text: 'scramble',
    params: s => { const d = c => c === '?' ? 10 : c === '▶' ? 11 : +c; return { d0: d(s.code[0]), d1: d(s.code[1] ?? s.code[0]), acc: sevc(s), title: padC(s.title, 17) }; },
    render(P, s, u, rng) {
      const SYM = '0123456789?▶';
      const drum = (x, d, id) => {
        let col = '';
        for (let i = -1; i <= 12; i++) col += `<text x="${x + 40}" y="${n(156 + (i - d) * 120)}" text-anchor="middle" font-family="${F.anton}" font-size="118" fill="#f1ece0">${SYM[(i + 12) % 12]}</text>`;
        return `<clipPath id="${u}${id}"><rect x="${x}" y="50" width="80" height="124" rx="6"/></clipPath><rect x="${x}" y="50" width="80" height="124" rx="6" fill="#181818"/><g clip-path="url(#${u}${id})">${col}
          <rect x="${x}" y="50" width="80" height="124" fill="url(#${u}sh)"/></g><rect x="${x}" y="50" width="80" height="124" rx="6" fill="none" stroke="${P.acc}" stroke-width="1.5"/>`;
      };
      return `<defs><linearGradient id="${u}sh" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#000" stop-opacity=".8"/><stop offset=".25" stop-color="#000" stop-opacity="0"/><stop offset=".75" stop-color="#000" stop-opacity="0"/><stop offset="1" stop-color="#000" stop-opacity=".8"/></linearGradient></defs>
        ${vinyl(u, { base: '#0f0f0f', rng })}${drum(114, P.d0, 'a')}${drum(206, P.d1, 'b')}
        ${circle(20, `fill="${P.acc}"`)}
        <text x="200" y="256" text-anchor="middle" font-family="${F.black}" font-size="17" fill="#f1ece0" letter-spacing="1" xml:space="preserve" style="white-space:pre">${esc(P.title)}</text>
        ${arcText(u + 'b', 176, 'ERROR COUNTER', { at: 'bottom', size: 8, font: F.mono, fill: P.acc, ls: 4, weight: 700 })}`;
    },
  },
  {
    id: 'gauge', name: 'Gauge', note: 'A needle that swings to how bad it is.', text: 'scramble',
    params: s => ({ needle: { ok: -112, info: -62, warn: -8, fatal: 52, catch: 108 }[s.sev] + (idx(s) % 4) * 5 - 7, acc: sevc(s), title: padC(s.title, 17), code: padC(s.code, 2) }),
    render(P, s, u, rng) {
      const zones = [['#ffd23d', -135, -90], ['#9fd3ff', -90, -36], ['#ffb21e', -36, 24], ['#ff4b2b', 24, 84], ['#c8ff2e', 84, 135]];
      const band = zones.map(([c, a0, a1]) => { const [x0, y0] = pt(104, a0 - 90), [x1, y1] = pt(104, a1 - 90); return `<path d="M${x0} ${y0}A104 104 0 0 1 ${x1} ${y1}" stroke="${c}" stroke-width="10" fill="none"/>`; }).join('');
      let ticks = '';
      for (let a = -135; a <= 135; a += 9) { const [x0, y0] = pt(a % 45 === 0 ? 84 : 90, a - 90), [x1, y1] = pt(96, a - 90); ticks += `M${x0} ${y0}L${x1} ${y1}`; }
      const [nx, ny] = pt(92, P.needle - 90), [tx, ty] = pt(-18, P.needle - 90);
      return `${vinyl(u, { base: '#101010', rng })}${circle(118, `fill="#efe8da"`)}${band}<path d="${ticks}" stroke="#1a1a1a" stroke-width="1.2"/>
        <text x="200" y="254" text-anchor="middle" font-family="${F.archivo}" font-weight="800" font-size="11" fill="#1a1a1a" letter-spacing="1" xml:space="preserve" style="white-space:pre">${esc(P.title)}</text>
        <text x="200" y="282" text-anchor="middle" font-family="${F.mono}" font-weight="700" font-size="14" fill="#1a1a1a" xml:space="preserve" style="white-space:pre">${esc(P.code)}</text>
        <path d="M${tx} ${ty}L${nx} ${ny}" stroke="#d0261f" stroke-width="2.6" stroke-linecap="round"/>${circle(9, `fill="#1a1a1a"`)}${circle(3, `fill="${P.acc}"`)}
        ${arcText(u + 't', 160, 'TROUBLE METER', { size: 11, font: F.black, fill: '#efe8da', ls: 6 })}`;
    },
  },
  {
    id: 'spectrum', name: 'Spectrum', note: 'Radial bars that regrow into each state’s own shape.', text: 'scramble',
    params: s => { const r = rngFor('spec' + s.id); return { h: Array.from({ length: 56 }, (_, i) => 0.15 + 0.85 * (0.5 + 0.5 * Math.sin(i * (0.3 + r() * 0.5) + r() * 6)) * (0.4 + r() * 0.6)), acc: sevc(s), deep: mix(sevc(s), '#000000', 0.55), word: padC(s.word, 11) }; },
    render(P, s, u, rng) {
      let bars = '';
      P.h.forEach((h, i) => {
        const a = i * (360 / 56) - 90, r0 = 66, r1 = 66 + h * 118;
        const [x0, y0] = pt(r0, a), [x1, y1] = pt(r1, a);
        bars += `<path d="M${x0} ${y0}L${x1} ${y1}" stroke="${mix(P.deep, P.acc, clamp(h))}" stroke-width="7" stroke-linecap="round"/>`;
      });
      return `${vinyl(u, { base: '#0d0d0d', rng })}${bars}${circle(56, `fill="${P.acc}"`)}
        <text x="200" y="${n(196 + 4)}" text-anchor="middle" font-family="${F.black}" font-size="15" fill="#111" xml:space="preserve" style="white-space:pre">${esc(P.word)}</text>`;
    },
  },
  {
    id: 'moon', name: 'Moon phase', note: 'Each state a phase; moving between them waxes or wanes.', text: 'scramble',
    params: s => ({ phase: 0.5 + (idx(s) / ORDER.length) * 0.92, sky: mix('#0b1230', sevc(s), 0.16), acc: sevc(s), title: padC(s.title, 17), code: padC(s.code, 2) }),
    render(P, s, u, rng) {
      const k = ((P.phase % 1) + 1) % 1, r = 74, cosv = Math.cos(k * 2 * Math.PI), rx = n(Math.abs(cosv) * r);
      const waxing = k < 0.5;
      const outer = waxing ? 0 : 1;
      const inner = waxing ? (cosv > 0 ? 0 : 1) : (cosv > 0 ? 1 : 0);
      const shadow = `M200 ${200 - r}A${r} ${r} 0 0 ${outer} 200 ${200 + r}A${rx} ${r} 0 0 ${inner} 200 ${200 - r}Z`;
      let stars = '';
      const sr = rngFor('stars');
      for (let i = 0; i < 70; i++) { const [x, y] = pt(90 + sr() * 100, sr() * 360); stars += `<circle cx="${x}" cy="${y}" r="${n(0.4 + sr() * 1.1)}" fill="#fff" opacity="${n(0.3 + sr() * 0.6)}"/>`; }
      return `${circle(R, `fill="${P.sky}"`)}${vinyl(u, { base: P.sky, hi: mix(P.sky, '#ffffff', 0.05), bands: false, rng })}${stars}
        ${circle(r + 10, `fill="${P.acc}" opacity=".12"`)}${circle(r, `fill="#f3ecd8"`)}<path d="${shadow}" fill="#121521" opacity=".94"/>
        ${arcText(u + 't', 160, P.title, { size: 15, font: F.mono, fill: '#f3ecd8', ls: 3, weight: 700, extra: 'xml:space="preserve" style="white-space:pre"' })}
        ${arcText(u + 'b', 160, `PHASE ${P.code}`, { at: 'bottom', size: 10, font: F.mono, fill: P.acc, ls: 5, weight: 700, extra: 'xml:space="preserve" style="white-space:pre"' })}`;
    },
  },
  {
    id: 'ringmorph', name: 'Colour band', note: 'The band record, recoloured and relettered in place.', text: 'scramble',
    params: s => ({ acc: pick(s, { ok: '#ff5fa2', info: '#8fcaff', warn: '#ff6a1f', fatal: '#ff2e3f', catch: '#d4ff3a' }), word: padC(s.word, 11) }),
    render(P, s, u, rng) {
      const unit = `— ${P.word.trim().padEnd(11, ' ')}`.replace(/ /g, ' ');
      return `${circle(R, `fill="${P.acc}"`)}${vinyl(u, { r: 136, base: '#111', rng })}
        ${ringText(u + 'r', 166, unit, { size: 30, fill: '#141414', k: 0.8 })}${circle(46, `fill="${P.acc}"`)}`;
    },
  },
  {
    id: 'typewriter', name: 'Typewriter', note: 'An index card that deletes and retypes itself.', text: 'type',
    params: s => ({ l1: `ERR ${s.code}`, l2: s.title, l3: s.line.toLowerCase(), l4: `→ ${s.hint}`, acc: pick(s, { ok: '#c2186b', info: '#2457c5', warn: '#c26a00', fatal: '#c8221a', catch: '#4a7d00' }) }),
    render(P, s, u, rng) {
      const body = [];
      let cur = '';
      for (const w of P.l3.split(' ')) { if ((cur + ' ' + w).trim().length > 30) { body.push(cur.trim()); cur = w; } else cur += ' ' + w; }
      if (cur.trim()) body.push(cur.trim());
      let rules = '';
      for (let y = 140; y <= 300; y += 20) rules += `M40 ${y}H360`;
      return `<defs><clipPath id="${u}c">${circle(R)}</clipPath></defs>${circle(R, `fill="#f6f1e4"`)}<path d="${rules}" stroke="#9cc0e8" stroke-width=".6" clip-path="url(#${u}c)"/>
        <path d="M86 40V360" stroke="#ef8b8b" stroke-width=".8" clip-path="url(#${u}c)"/>
        <g font-family="${F.mono}" fill="#1e1e1e" xml:space="preserve" style="white-space:pre"><text x="96" y="114" font-size="12" fill="${P.acc}" font-weight="700">${esc(P.l1)}</text>
          <text x="96" y="136" font-size="${fit(P.l2, 230, 18, 0.6)}" font-weight="700">${esc(P.l2)}</text>
          ${body.map((l, i) => `<text x="96" y="${236 + i * 20}" font-size="11">${esc(l)}</text>`).join('')}
          <text x="96" y="${236 + body.length * 20 + 20}" font-size="10" fill="${P.acc}">${esc(P.l4)}</text></g>`;
    },
  },
  {
    id: 'orbits', name: 'Orbits', note: 'Planets that glide to new positions for every state.', text: 'scramble',
    params: s => { const r = rngFor('orb' + s.id); return { a: Array.from({ length: 8 }, () => r() * 360), sz: Array.from({ length: 8 }, () => 2.5 + r() * 6), acc: sevc(s), word: padC(s.word, 11) }; },
    render(P, s, u, rng) {
      let o = '';
      P.a.forEach((a, i) => {
        const r = 64 + i * 16;
        o += circle(r, `fill="none" stroke="#fff" stroke-opacity=".12" stroke-width=".7"`);
        const [x, y] = pt(r, a);
        o += `<circle cx="${x}" cy="${y}" r="${n(P.sz[i])}" fill="${i % 3 === 0 ? P.acc : '#f1ece0'}"/>`;
      });
      return `${vinyl(u, { base: '#0b0b10', bands: false, rng })}${o}${circle(46, `fill="${P.acc}"`)}
        <text x="200" y="${n(196 + 4)}" text-anchor="middle" font-family="${F.black}" font-size="12" fill="#111" xml:space="preserve" style="white-space:pre">${esc(P.word)}</text>`;
    },
  },
  {
    id: 'arcs', name: 'Arc spinner', note: 'Seven loading arcs that rearrange themselves.', text: 'scramble',
    params: s => { const r = rngFor('arc' + s.id); return { a0: Array.from({ length: 7 }, () => r() * 360), len: Array.from({ length: 7 }, () => 40 + r() * 230), acc: sevc(s), code: padC(s.code, 2), title: padC(s.title, 17) }; },
    render(P, s, u, rng) {
      let o = '';
      P.a0.forEach((a0, i) => {
        const r = 70 + i * 17, a1 = a0 + Math.max(8, P.len[i]);
        const [x0, y0] = pt(r, a0), [x1, y1] = pt(r, a1);
        o += `<path d="M${x0} ${y0}A${r} ${r} 0 ${a1 - a0 > 180 ? 1 : 0} 1 ${x1} ${y1}" fill="none" stroke="${i % 2 ? '#f1ece0' : P.acc}" stroke-width="9" stroke-linecap="round" opacity="${n(1 - i * 0.07)}"/>`;
      });
      return `${vinyl(u, { base: '#0e0e0e', rng })}${o}${circle(54, `fill="#f1ece0"`)}
        <text x="200" y="196" text-anchor="middle" font-family="${F.anton}" font-size="34" fill="#111" xml:space="preserve" style="white-space:pre">${esc(P.code)}</text>
        <text x="200" y="222" text-anchor="middle" font-family="${F.mono}" font-size="6.5" fill="#111" xml:space="preserve" style="white-space:pre">${esc(P.title)}</text>`;
    },
  },
  {
    id: 'quadrant', name: 'Severity wheel', note: 'Five slices; the one that applies grows out to the rim.', text: 'scramble',
    params: s => { const k = ['ok', 'info', 'warn', 'fatal', 'catch'].indexOf(s.sev); return { r: [0, 1, 2, 3, 4].map(i => i === k ? 186 : 96), title: padC(s.title, 17), code: padC(s.code, 2) }; },
    render(P, s, u, rng) {
      const cols = ['#ffd23d', '#9fd3ff', '#ffb21e', '#ff4b2b', '#c8ff2e'];
      let w = '';
      P.r.forEach((r, i) => {
        const a0 = i * 72 - 90 + 1, a1 = a0 + 70, [x0, y0] = pt(r, a0), [x1, y1] = pt(r, a1);
        w += `<path d="M200 200L${x0} ${y0}A${n(r)} ${n(r)} 0 0 1 ${x1} ${y1}Z" fill="${cols[i]}"/>`;
      });
      return `${vinyl(u, { base: '#111', rng })}${w}${circle(52, `fill="#111"`)}
        <text x="200" y="198" text-anchor="middle" font-family="${F.anton}" font-size="30" fill="#f1ece0" xml:space="preserve" style="white-space:pre">${esc(P.code)}</text>
        <text x="200" y="220" text-anchor="middle" font-family="${F.mono}" font-size="6" fill="#f1ece0" xml:space="preserve" style="white-space:pre">${esc(P.title)}</text>`;
    },
  },
];

// ───────────── Transitions between any two records ─────────────
// A stage is one SVG holding record A and record B (nested <svg>s). Each transition sets up its own
// masks once, then `frame(p)` moves them. Both records spin together, driven by the stage.

const NS = 'http://www.w3.org/2000/svg';
const el = (tag, attrs = {}, parent) => { const e = document.createElementNS(NS, tag); for (const k in attrs) e.setAttribute(k, attrs[k]); parent?.append(e); return e; };
const wedge = (r, a0, a1) => {
  if (a1 - a0 >= 359.99) return `M${200 - r} 200a${r} ${r} 0 1 0 ${2 * r} 0a${r} ${r} 0 1 0 ${-2 * r} 0Z`;
  if (a1 - a0 <= 0) return 'M200 200Z';
  const [x0, y0] = pt(r, a0), [x1, y1] = pt(r, a1);
  return `M200 200L${x0} ${y0}A${r} ${r} 0 ${a1 - a0 > 180 ? 1 : 0} 1 ${x1} ${y1}Z`;
};
function maskOn(st, target, id) {
  const m = el('mask', { id, maskUnits: 'userSpaceOnUse', x: -40, y: -40, width: 480, height: 480 }, st.defs);
  target.setAttribute('mask', `url(#${id})`);
  return m;
}
const spiralPath = (r0, r1, gap) => {
  let d = '';
  const tMax = ((r0 - r1) / gap) * 2 * Math.PI;
  for (let t = 0; t <= tMax; t += 0.05) { const r = r0 - gap * t / (2 * Math.PI); d += (d ? 'L' : 'M') + n(200 + r * Math.cos(t - Math.PI / 2)) + ' ' + n(200 + r * Math.sin(t - Math.PI / 2)); }
  return d;
};

export const TRANSITIONS = [
  { id: 'crossfade', name: 'Crossfade', note: 'The plain one, for reference.', dur: 700,
    setup(st) {}, frame(st, p) { st.B.style.opacity = ease.inOut(p); } },
  { id: 'tonearm', name: 'Tonearm sweep', note: 'A clock wipe led by a thin arm.', dur: 1100,
    setup(st) {
      const m = maskOn(st, st.B, st.id + 'm'); st.w = el('path', { fill: '#fff' }, m);
      st.arm = el('line', { x1: 200, y1: 200, stroke: '#fff', 'stroke-width': 2, 'stroke-linecap': 'round', opacity: 0.9 }, st.fx);
    },
    frame(st, p) {
      const e = ease.inOut(p), a = -90 + 360 * e; st.w.setAttribute('d', wedge(230, -90, a));
      const [x, y] = pt(198, a); st.arm.setAttribute('x2', x); st.arm.setAttribute('y2', y); st.arm.style.opacity = p > 0 && p < 1 ? 0.9 : 0;
    } },
  { id: 'groove', name: 'Follow the groove', note: 'B is played in along the spiral, rim to label, like the stylus.', dur: 1500,
    setup(st) {
      const m = maskOn(st, st.B, st.id + 'm');
      el('circle', { cx: 200, cy: 200, r: 30, fill: '#fff', id: st.id + 'core', opacity: 0 }, m);
      st.core = m.lastChild;
      st.sp = el('path', { d: spiralPath(206, 20, 14), fill: 'none', stroke: '#fff', 'stroke-width': 15.5, 'stroke-linecap': 'butt' }, m);
      st.len = st.sp.getTotalLength(); st.sp.setAttribute('stroke-dasharray', st.len);
    },
    frame(st, p) { const e = ease.inOut(p); st.sp.setAttribute('stroke-dashoffset', st.len * (1 - e)); st.core.setAttribute('opacity', e > 0.97 ? 1 : 0); } },
  { id: 'needle', name: 'Needle in', note: 'B arrives from the rim inward, a ring closing on the label.', dur: 900,
    setup(st) { const m = maskOn(st, st.B, st.id + 'm'); el('rect', { x: -40, y: -40, width: 480, height: 480, fill: '#fff' }, m); st.c = el('circle', { cx: 200, cy: 200, fill: '#000' }, m);
      st.glow = el('circle', { cx: 200, cy: 200, fill: 'none', stroke: '#fff', 'stroke-width': 1.5 }, st.fx); },
    frame(st, p) { const r = 200 * (1 - ease.inOut(p)); st.c.setAttribute('r', r); st.glow.setAttribute('r', r); st.glow.style.opacity = p > 0 && p < 1 ? 0.6 : 0; } },
  { id: 'iris', name: 'Label out', note: 'B grows out of the label to the rim.', dur: 900,
    setup(st) { const m = maskOn(st, st.B, st.id + 'm'); st.c = el('circle', { cx: 200, cy: 200, fill: '#fff' }, m); },
    frame(st, p) { st.c.setAttribute('r', 205 * ease.inOut(p)); } },
  { id: 'rings', name: 'Groove rings', note: 'Thirty rings fill in, outer ones first.', dur: 1200,
    setup(st) { const m = maskOn(st, st.B, st.id + 'm'); st.rs = []; for (let i = 0; i < 30; i++) st.rs.push(el('circle', { cx: 200, cy: 200, r: 3.3 + i * 6.8, fill: 'none', stroke: '#fff' }, m)); },
    frame(st, p) { st.rs.forEach((c, i) => { const t = clamp((p - (29 - i) / 29 * 0.5) / 0.5); c.setAttribute('stroke-width', 7 * ease.inOut(t)); }); } },
  { id: 'halftone', name: 'Halftone', note: 'Dots swell until B is solid.', dur: 1000,
    setup(st) {
      const pat = el('pattern', { id: st.id + 'p', width: 12, height: 12, patternUnits: 'userSpaceOnUse', patternTransform: 'rotate(30)' }, st.defs);
      st.dot = el('circle', { cx: 6, cy: 6, fill: '#fff' }, pat);
      const m = maskOn(st, st.B, st.id + 'm'); el('rect', { x: -40, y: -40, width: 480, height: 480, fill: `url(#${st.id}p)` }, m);
    },
    frame(st, p) { st.dot.setAttribute('r', 9 * ease.inOut(p)); } },
  { id: 'venetian', name: 'Venetian', note: 'Diagonal slats turn over.', dur: 900,
    setup(st) {
      const pat = el('pattern', { id: st.id + 'p', width: 22, height: 22, patternUnits: 'userSpaceOnUse', patternTransform: 'rotate(45)' }, st.defs);
      st.bar = el('rect', { x: 0, y: 0, height: 22, fill: '#fff' }, pat);
      const m = maskOn(st, st.B, st.id + 'm'); el('rect', { x: -40, y: -40, width: 480, height: 480, fill: `url(#${st.id}p)` }, m);
    },
    frame(st, p) { st.bar.setAttribute('width', 22.5 * ease.inOut(p)); } },
  { id: 'flip', name: 'Coin flip', note: 'Turned over like a coin: A on the front, B on the back.', dur: 800,
    setup(st) {}, frame(st, p) {
      const e = ease.inOut(p), c = Math.cos(e * Math.PI);
      const s = `translate(200px,200px) scale(${Math.max(0.001, Math.abs(c))},1) translate(-200px,-200px)`;
      st.A.style.transform = s; st.B.style.transform = s;
      st.A.style.opacity = c >= 0 ? 1 : 0; st.B.style.opacity = c < 0 ? 1 : 0;
    } },
  { id: 'spinup', name: 'Spin-up swap', note: 'A spins up to a blur, B spins down out of it.', dur: 1300,
    setup(st) { const f = el('filter', { id: st.id + 'b', x: -0.2, y: -0.2, width: 1.4, height: 1.4 }, st.defs); st.blur = el('feGaussianBlur', { stdDeviation: 0 }, f); st.root.setAttribute('filter', `url(#${st.id}b)`); },
    frame(st, p) { const k = Math.sin(Math.PI * p); st.extraSpin = 1440 * ease.inOut(p); st.blur.setAttribute('stdDeviation', 5 * k * k); st.B.style.opacity = clamp((p - 0.4) / 0.2); } },
  { id: 'shatter', name: 'Shatter', note: 'A breaks and falls away; B was underneath.', dur: 1300,
    setup(st) {
      st.A.style.opacity = 0;
      const rng = rngFor('shatter'), K = 9, base = rng() * 360;
      const angs = Array.from({ length: K }, (_, i) => base + i * 360 / K + (rng() - 0.5) * 20);
      const cracks = angs.map(a => [[200, 200], ...[50, 110, 170, 260].map(r => pt(r, a + (rng() - 0.5) * 16))]);
      st.shards = angs.map((a0, i) => {
        const a1 = angs[(i + 1) % K] + (i === K - 1 ? 360 : 0), arcp = []; for (let t = 1; t < 6; t++) arcp.push(pt(270, a0 + (a1 - a0) * t / 6));
        const cp = el('clipPath', { id: `${st.id}k${i}` }, st.defs);
        el('polygon', { points: [...cracks[i], ...arcp, ...cracks[(i + 1) % K].slice().reverse()].map(q => q.join(',')).join(' ') }, cp);
        const g = el('g', {}, st.over); const use = el('use', { href: `#${st.id}A`, 'clip-path': `url(#${st.id}k${i})` }, g);
        return { g, m: rad((a0 + a1) / 2), spin: (rng() - 0.5) * 70, d: 0.6 + rng() * 0.6, delay: rng() * 0.25 };
      });
    },
    frame(st, p) {
      st.shards.forEach(s => {
        const t = ease.in(clamp((p - s.delay) / 0.75)), dx = Math.cos(s.m) * 150 * t * s.d, dy = Math.sin(s.m) * 90 * t * s.d + 420 * t * t;
        s.g.setAttribute('transform', `translate(${n(dx)} ${n(dy)}) rotate(${n(s.spin * t)} 200 200)`); s.g.style.opacity = 1 - clamp((t - 0.6) / 0.4);
      });
    } },
  { id: 'ink', name: 'Ink bleed', note: 'B soaks through A like ink in paper.', dur: 1400,
    setup(st) {
      const f = el('filter', { id: st.id + 'f', x: 0, y: 0, width: 1, height: 1, filterUnits: 'userSpaceOnUse' }, st.defs);
      f.setAttribute('x', -40); f.setAttribute('y', -40); f.setAttribute('width', 480); f.setAttribute('height', 480);
      el('feTurbulence', { type: 'fractalNoise', baseFrequency: 0.022, numOctaves: 4, seed: 7, result: 'n' }, f);
      st.cm = el('feColorMatrix', { in: 'n', type: 'matrix', values: '' }, f);
      const m = maskOn(st, st.B, st.id + 'm'); el('rect', { x: -40, y: -40, width: 480, height: 480, fill: '#fff', filter: `url(#${st.id}f)` }, m);
    },
    frame(st, p) {
      const off = -12 + 24 * ease.inOut(p), k = 22; // luminance = k·noise + offset, clamped: a soft front that sweeps through the noise
      st.cm.setAttribute('values', `0 0 0 0 1  0 0 0 0 1  0 0 0 0 1  ${k} 0 0 0 ${n(off - k * 0.5)}`);
    } },
  { id: 'glitch', name: 'Glitch cut', note: 'Torn scanlines, half A and half B, then B.', dur: 800,
    setup(st) {
      const rng = rngFor('glitch');
      st.sl = Array.from({ length: 14 }, (_, i) => {
        const y = i * 30 - 10 + rng() * 10, h = 12 + rng() * 26;
        const cp = el('clipPath', { id: `${st.id}s${i}` }, st.defs); el('rect', { x: -40, y, width: 480, height: h }, cp);
        const u = el('use', { 'clip-path': `url(#${st.id}s${i})` }, st.over);
        return { u, r: rng(), dx: (rng() - 0.5) * 60 };
      });
    },
    frame(st, p) {
      const live = p > 0.08 && p < 0.92;
      st.A.style.opacity = p < 0.5 ? 1 : 0; st.B.style.opacity = p >= 0.5 ? 1 : 0;
      st.sl.forEach(s => {
        if (!live) { s.u.style.display = 'none'; return; }
        s.u.style.display = '';
        const showB = s.r < (p - 0.08) / 0.84;
        s.u.setAttribute('href', `#${st.id}${showB ? 'B' : 'A'}`);
        const j = Math.sin(p * 40 + s.r * 9) * s.dx * Math.sin(Math.PI * p);
        s.u.setAttribute('transform', `translate(${n(j)} 0)`);
      });
    } },
  { id: 'scratch', name: 'Scratch', note: 'Dragged back and forth like a DJ; B cuts in on the last pull.', dur: 1100,
    setup(st) {}, frame(st, p) {
      st.extraSpin = Math.sin(p * Math.PI * 3) * 70 * (1 - p) + 0;
      st.B.style.opacity = p > 0.62 ? 1 : (p > 0.32 && p < 0.42 ? 1 : 0);
    } },
  { id: 'morph', name: 'Morph', note: 'Same morph style on both sides: the parameters themselves tween. Falls back to a crossfade otherwise.', dur: 1200,
    setup(st) {}, frame(st, p) { /* handled by the stage, which re-renders with tweened parameters */ } },
];
