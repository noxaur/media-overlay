// More static styles: fifteen more pressings, same contract as STYLES in textures.js.
import { C, R, F, ACC, rad, n, pt, esc, fit, pick, playing, mix, circle, arcText, ringText, vinyl, wrap } from './textures.js';

const MORSE = { A: '.-', B: '-...', C: '-.-.', D: '-..', E: '.', F: '..-.', G: '--.', H: '....', I: '..', J: '.---', K: '-.-', L: '.-..', M: '--',
  N: '-.', O: '---', P: '.--.', Q: '--.-', R: '.-.', S: '...', T: '-', U: '..-', V: '...-', W: '.--', X: '-..-', Y: '-.--', Z: '--..',
  0: '-----', 1: '.----', 2: '..---', 3: '...--', 4: '....-', 5: '.....', 6: '-....', 7: '--...', 8: '---..', 9: '----.', '?': '..--..' };

/** An arc stroke from a0 to a1 (degrees, clockwise) at radius r. */
const arc = (r, a0, a1) => { const [x0, y0] = pt(r, a0), [x1, y1] = pt(r, a1); return `M${x0} ${y0}A${r} ${r} 0 ${a1 - a0 > 180 ? 1 : 0} 1 ${x1} ${y1}`; };
/** A wobbly closed loop round (cx, cy): radius r, bumped by a few sines. */
function blob(cx, cy, r, rng, amp = 0.08, k = 64, phases) {
  const ph = phases || [rng() * 6.3, rng() * 6.3, rng() * 6.3], f = [2, 3, 5];
  let d = '';
  for (let i = 0; i <= k; i++) {
    const a = i / k * Math.PI * 2;
    const rr = r * (1 + amp * (Math.sin(f[0] * a + ph[0]) * 0.6 + Math.sin(f[1] * a + ph[1]) * 0.3 + Math.sin(f[2] * a + ph[2]) * 0.15));
    d += (i ? 'L' : 'M') + n(cx + rr * Math.cos(a)) + ' ' + n(cy + rr * Math.sin(a));
  }
  return d + 'Z';
}
/** A hand-drawn circle: two loose passes that don't quite close. */
function rough(r, rng, w = 1.6, color = '#222') {
  let s = '';
  for (let pass = 0; pass < 2; pass++) {
    const a0 = rng() * 360, span = 350 + rng() * 30;
    let d = '';
    for (let i = 0; i <= 40; i++) {
      const a = a0 + span * i / 40, rr = r + (rng() - 0.5) * 2.4 + Math.sin(i / 6) * 1.2;
      const [x, y] = pt(rr, a);
      d += (i ? 'L' : 'M') + x + ' ' + y;
    }
    s += `<path d="${d}" fill="none" stroke="${color}" stroke-width="${w}" stroke-linecap="round" stroke-linejoin="round" opacity="${pass ? 0.75 : 1}"/>`;
  }
  return s;
}
const lines = (arr, x, y0, dy, attrs) => arr.map((l, i) => `<text x="${x}" y="${y0 + i * dy}" ${attrs}>${esc(l)}</text>`).join('');

export const MORE_STYLES = [
  {
    id: 'flexi', name: 'Flexi disc', note: 'Thin tinted plastic over a printed card, the grooves on top.',
    draw(s, u, rng) {
      const tint = pick(s, { info: '#4aa8ff', warn: '#ff8a1f', fatal: '#ff3d5a', catch: '#9bff3d', ok: '#ff5fa2' });
      const fs = fit(s.word, 330, 80, 0.8);
      return `${circle(R, `fill="#f3efe6"`)}
        <g transform="rotate(-8 200 200)" font-family="${F.black}" text-anchor="middle" fill="${mix(tint, '#000000', 0.55)}">
          <text x="200" y="${n(150 + fs * 0.36)}" font-size="${fs}">${esc(s.word)}</text>
          <text x="200" y="${n(150 + fs * 0.36 + fs * 0.95)}" font-size="${fs}" opacity=".5">${esc(s.word)}</text>
          <text x="200" y="104" font-family="${F.mono}" font-size="10" letter-spacing="4">${playing(s) ? 'SIDE A' : `ERR ${esc(s.code)}`}</text></g>
        ${circle(R, `fill="${tint}" opacity=".62"`)}
        <defs><radialGradient id="${u}f" cx="200" cy="200" r="1.8" gradientUnits="userSpaceOnUse" spreadMethod="repeat"><stop offset="0" stop-color="#fff" stop-opacity="0"/><stop offset=".5" stop-color="#fff" stop-opacity=".22"/><stop offset="1" stop-color="#fff" stop-opacity="0"/></radialGradient></defs>
        ${circle(186, `fill="url(#${u}f)"`)}${circle(186, `fill="none" stroke="#fff" stroke-opacity=".5" stroke-width="1"`)}${circle(40, `fill="none" stroke="#fff" stroke-opacity=".5"`)}
        ${arcText(u + 'b', 172, `FLEXI · 33⅓ · ${s.title}`, { at: 'bottom', size: fit(s.title, 200, 9, 0.66), font: F.mono, fill: '#fff', ls: 2.5, weight: 700 })}`;
    },
  },
  {
    id: 'splatter', name: 'Splatter', note: 'Coloured vinyl with paint thrown in at the plant.',
    draw(s, u, rng) {
      const [base, a, b, c] = pick(s, { info: ['#e8f3ff', '#2b6fe0', '#0e1a2b', '#9fd3ff'], warn: ['#fff1d6', '#ff8a00', '#1a1208', '#ffcf5a'], fatal: ['#ffe3dc', '#e2302a', '#1b0806', '#ff9c8a'], catch: ['#f2ffd6', '#7ccf00', '#121a02', '#d6ff6e'], ok: ['#fff4e6', '#ff5fa2', '#22121c', '#ffd23d'] });
      let dots = '';
      for (let i = 0; i < 70; i++) {
        const r0 = Math.sqrt(rng()) * 186, ang = rng() * 360, [x, y] = pt(r0, ang), col = [a, b, c][Math.floor(rng() * 3)], sz = rng() ** 3 * 16 + 1;
        dots += `<circle cx="${x}" cy="${y}" r="${n(sz)}" fill="${col}"/>`;
        if (sz > 8) for (let k = 0; k < 4; k++) { const [x2, y2] = pt(r0 + (rng() - 0.5) * 40, ang + (rng() - 0.5) * 12); dots += `<circle cx="${x2}" cy="${y2}" r="${n(1 + rng() * 2.5)}" fill="${col}"/>`; }
      }
      const w = s.title.split(' ');
      return `<defs><clipPath id="${u}c">${circle(R)}</clipPath><radialGradient id="${u}g" cx="200" cy="200" r="2.2" gradientUnits="userSpaceOnUse" spreadMethod="repeat"><stop offset="0" stop-color="#000" stop-opacity="0"/><stop offset=".5" stop-color="#000" stop-opacity=".12"/><stop offset="1" stop-color="#000" stop-opacity="0"/></radialGradient></defs>
        ${circle(R, `fill="${base}"`)}<g clip-path="url(#${u}c)">${dots}</g>${circle(R, `fill="url(#${u}g)"`)}
        ${circle(52, `fill="#fbfaf6"`)}${lines(w, 200, w.length > 1 ? 194 : 202, 13, `text-anchor="middle" font-family="${F.archivo}" font-weight="800" font-size="${Math.min(...w.map(l => fit(l, 76, 12, 0.7)))}" fill="${b}"`)}
        <text x="200" y="226" text-anchor="middle" font-family="${F.mono}" font-size="6.5" fill="${b}" letter-spacing="2">${playing(s) ? '33⅓ RPM' : `ERR ${esc(s.code)}`}</text>`;
    },
  },
  {
    id: 'bauhaus', name: 'Bauhaus', note: 'Primary shapes on cream, set by a rule.',
    draw(s, u, rng) {
      const [r, b, y, k] = ['#d9381e', '#1f4fa8', '#f2b705', '#151515'];
      const hero = pick(s, { info: b, warn: y, fatal: r, catch: k, ok: r });
      const q = Math.floor(rng() * 4) * 90;
      return `<defs><clipPath id="${u}c">${circle(R)}</clipPath></defs>${circle(R, `fill="#ede5d3"`)}
        <g clip-path="url(#${u}c)" transform="rotate(${q} 200 200)">
          <path d="M60 200A140 140 0 0 1 340 200Z" fill="${hero}"/>
          <rect x="214" y="214" width="120" height="120" fill="${hero === b ? r : b}"/>
          <path d="M70 330L150 214L150 330Z" fill="${hero === y ? k : y}"/>
          <rect x="0" y="196" width="400" height="8" fill="${k}"/></g>
        ${circle(30, `fill="#ede5d3" stroke="${k}" stroke-width="4"`)}
        <text x="272" y="300" text-anchor="middle" font-family="${F.black}" font-size="54" fill="#ede5d3">${esc(s.code)}</text>
        ${arcText(u + 't', 182, s.title, { size: fit(s.title, 280, 12, 0.82), font: F.black, fill: k, ls: 4 })}`;
    },
  },
  {
    id: 'topo', name: 'Topographic', note: 'The failure surveyed as a hill, contour by contour.',
    draw(s, u, rng) {
      const ink = pick(s, { info: '#24507a', warn: '#7a4a12', fatal: '#8a1f14', catch: '#3d5a00', ok: '#6b2a5a' });
      const cx = 200 + (rng() - 0.5) * 70, cy = 200 + (rng() - 0.5) * 70;
      // One terrain for every contour, so they nest; the bumps grow a little toward the foot of the hill.
      const ph = [rng() * 6.3, rng() * 6.3, rng() * 6.3];
      let d = '';
      for (let i = 1; i <= 17; i++) {
        d += `<path d="${blob(cx, cy, i * 15, rng, 0.05 + i * 0.006, 96, ph.map((p, j) => p + i * 0.05 * (j + 1)))}" fill="none" stroke="${ink}" stroke-width="${i % 4 === 0 ? 1.3 : 0.55}"/>`;
      }
      return `<defs><clipPath id="${u}c">${circle(R)}</clipPath></defs>${circle(R, `fill="#ece6d5"`)}<g clip-path="url(#${u}c)">${d}</g>
        <path d="M${n(cx)} ${n(cy - 8)}l6 10h-12z" fill="${ink}"/>
        <text x="${n(cx + 10)}" y="${n(cy - 2)}" font-family="${F.mono}" font-size="7" fill="${ink}">${esc(s.code)}00 m</text>
        ${circle(40, `fill="#ece6d5" stroke="${ink}" stroke-width=".8"`)}
        <text x="200" y="196" text-anchor="middle" font-family="${F.mono}" font-size="6" fill="${ink}" letter-spacing="1.5">SUMMIT</text>
        <text x="200" y="214" text-anchor="middle" font-family="${F.archivo}" font-weight="800" font-size="${fit(s.word, 64, 11, 0.72)}" fill="${ink}">${esc(s.word)}</text>
        ${arcText(u + 'b', 182, `SURVEY SHEET ${s.code} — ${s.title}`, { at: 'bottom', size: 7.5, font: F.mono, fill: ink, ls: 2.4, weight: 700 })}`;
    },
  },
  {
    id: 'clock', name: 'Clock', note: 'Stopped at the hour it broke.',
    draw(s, u, rng) {
      const acc = pick(s, ACC);
      const h = s.code === '??' ? rng() * 12 : (+s.code || 12) % 12 || 12;
      const m = s.code === '??' ? rng() * 60 : 0;
      let ticks = '';
      for (let i = 0; i < 60; i++) { const [x0, y0] = pt(i % 5 ? 112 : 104, i * 6), [x1, y1] = pt(118, i * 6); ticks += `M${x0} ${y0}L${x1} ${y1}`; }
      const num = Array.from({ length: 12 }, (_, i) => { const [x, y] = pt(92, (i + 1) * 30 - 90); return `<text x="${x}" y="${n(y + 4)}" text-anchor="middle">${i + 1}</text>`; }).join('');
      const ha = h * 30 + m * 0.5 - 90, ma = m * 6 - 90;
      const [hx, hy] = pt(56, ha), [mx, my] = pt(84, ma);
      return `${vinyl(u, { base: '#111', rng })}${circle(124, `fill="#f2ede2"`)}
        <path d="${ticks}" stroke="#1a1a1a" stroke-width="1.2"/>
        <g font-family="${F.archivo}" font-weight="600" font-size="11" fill="#1a1a1a">${num}</g>
        <text x="200" y="158" text-anchor="middle" font-family="${F.mono}" font-size="7" fill="#555" letter-spacing="2">ERR ${esc(s.code)}</text>
        <text x="200" y="256" text-anchor="middle" font-family="${F.archivo}" font-weight="800" font-size="${fit(s.title, 110, 10, 0.7)}" fill="#1a1a1a" letter-spacing="1">${esc(s.title)}</text>
        <path d="M200 200L${hx} ${hy}" stroke="#1a1a1a" stroke-width="5" stroke-linecap="round"/><path d="M200 200L${mx} ${my}" stroke="#1a1a1a" stroke-width="2.5" stroke-linecap="round"/>
        ${circle(7, `fill="${acc}"`)}
        ${arcText(u + 't', 160, 'TIME STOPPED', { size: 12, font: F.black, fill: '#f2ede2', ls: 6 })}`;
    },
  },
  {
    id: 'morse', name: 'Morse', note: 'The word keyed in dots and dashes, three rings deep.',
    draw(s, u, rng) {
      const acc = pick(s, ACC);
      const code = [...s.word].map(ch => MORSE[ch.toUpperCase()] || '').filter(Boolean);
      const ring = (r, w, off, op) => {
        const unit = 360 / 1;
        let a = off, out = '';
        const step = 520 / r; // degrees per unit, so units stay the same length on every ring
        while (a < off + unit - step * 4) {
          for (const letter of code) {
            for (const sym of letter) {
              if (a > off + unit - step * 3) break;
              out += sym === '.' ? `<circle cx="${pt(r, a + step / 2)[0]}" cy="${pt(r, a + step / 2)[1]}" r="${w / 2}"/>` : `<path d="${arc(r, a, a + step * 3)}" stroke-width="${w}" stroke-linecap="round" fill="none"/>`;
              a += (sym === '.' ? 1 : 3) * step + step;
            }
            a += step * 2;
          }
          a += step * 4;
        }
        return `<g fill="${acc}" stroke="${acc}" opacity="${op}">${out}</g>`;
      };
      return `${vinyl(u, { base: '#0f0f0f', rng })}${ring(176, 5, -90, 1)}${ring(150, 4, -60, 0.7)}${ring(124, 3, -30, 0.45)}
        ${circle(60, `fill="${acc}"`)}
        <text x="200" y="${n(194 + fit(s.word, 92, 18, 0.8) * 0.36)}" text-anchor="middle" font-family="${F.black}" font-size="${fit(s.word, 92, 18, 0.8)}" fill="#111">${esc(s.word)}</text>
        <text x="200" y="226" text-anchor="middle" font-family="${F.mono}" font-size="7" fill="#111" letter-spacing="1.5">${esc(code.slice(0, 3).join(' '))}</text>`;
    },
  },
  {
    id: 'ticket', name: 'Ticket', note: 'Admit none: a stub torn across the record.',
    draw(s, u, rng) {
      const acc = pick(s, { info: '#2457c5', warn: '#d97a00', fatal: '#c8221a', catch: '#5a1fd1', ok: '#c2186b' });
      return `${vinyl(u, { base: '#121212', rng })}
        <g transform="rotate(-9 200 200)"><path d="M60 150H340V174A12 12 0 0 0 340 198V202A12 12 0 0 0 340 226V250H60V226A12 12 0 0 0 60 202V198A12 12 0 0 0 60 174Z" fill="#f1e9d6"/>
          <rect x="66" y="156" width="268" height="88" fill="none" stroke="${acc}" stroke-width="1"/>
          <path d="M276 152V248" stroke="#1a1a1a" stroke-dasharray="2 3" stroke-width="1"/>
          <text x="76" y="172" font-family="${F.mono}" font-size="7" letter-spacing="2" fill="${acc}">${playing(s) ? 'ADMIT ONE · TONIGHT ONLY' : 'ADMIT NONE · ONE NIGHT ONLY'}</text>
          <text x="76" y="${n(196 + 8)}" font-family="${F.anton}" font-size="${fit(s.title, 190, 34, 0.5)}" fill="#1a1a1a">${esc(s.title)}</text>
          <text x="76" y="236" font-family="${F.mono}" font-size="7" fill="#1a1a1a">${playing(s) ? 'ROW A · SEAT 1' : `ROW ERR · SEAT ${esc(s.code)}`} · ${esc(s.hint.toUpperCase().slice(0, 24))}</text>
          <text x="306" y="200" transform="rotate(-90 306 200)" text-anchor="middle" font-family="${F.mono}" font-weight="700" font-size="9" letter-spacing="2" fill="${acc}">No. ${playing(s) ? '0001' : '00' + esc(s.code.replace('??', '99'))}</text></g>`;
    },
  },
  {
    id: 'patch', name: 'Patch', note: 'Embroidered on twill, satin border, stitched letters.',
    draw(s, u, rng) {
      const [bg, thread] = pick(s, { info: ['#173a63', '#f2e9d2'], warn: ['#3b2a10', '#ffc23d'], fatal: ['#5a0f0f', '#ffd9c7'], catch: ['#1b2408', '#c8ff2e'], ok: ['#3a1030', '#ff8cc6'] });
      const fs = fit(s.word, 280, 58, 0.82);
      return `<defs><pattern id="${u}t" width="4" height="4" patternUnits="userSpaceOnUse" patternTransform="rotate(45)"><rect width="4" height="4" fill="${bg}"/><rect width="2" height="4" fill="${mix(bg, '#ffffff', 0.07)}"/></pattern></defs>
        ${circle(R, `fill="url(#${u}t)"`)}${circle(184, `fill="none" stroke="${thread}" stroke-width="14" stroke-dasharray="1.2 1.2"`)}${circle(174, `fill="none" stroke="${thread}" stroke-width="1" stroke-dasharray="3 3" opacity=".7"`)}
        <text x="200" y="${n(170 + fs * 0.36)}" text-anchor="middle" font-family="${F.black}" font-size="${fs}" fill="${thread}" stroke="${mix(thread, '#000000', 0.35)}" stroke-width="1.2" stroke-dasharray="2 1.4">${esc(s.word)}</text>
        ${circle(32, `fill="${thread}"`)}${circle(26, `fill="none" stroke="${bg}" stroke-dasharray="2 2"`)}
        ${arcText(u + 'b', 150, playing(s) ? `▶ · ${s.title}` : `ERR ${s.code} · ${s.title}`, { at: 'bottom', size: fit(s.title, 220, 11, 0.8), font: F.black, fill: thread, ls: 2 })}
        <path d="M200 92l4 9 10 1-8 6 3 10-9-6-9 6 3-10-8-6 10-1z" fill="${thread}"/>`;
    },
  },
  {
    id: 'diner', name: 'Diner', note: 'Checkerboard rim, neon script, blue plate special.',
    draw(s, u, rng) {
      const red = pick(s, { info: '#1f6fd1', warn: '#e86a00', fatal: '#d7261e', catch: '#4f9a00', ok: '#e0367a' });
      const word = s.word.charAt(0) + s.word.slice(1).toLowerCase();
      const fs = fit(word, 260, 52, 0.55);
      return `<defs><pattern id="${u}k" width="20" height="20" patternUnits="userSpaceOnUse"><rect width="20" height="20" fill="#fbf6ea"/><rect width="10" height="10" fill="#151515"/><rect x="10" y="10" width="10" height="10" fill="#151515"/></pattern></defs>
        ${circle(R, `fill="url(#${u}k)"`)}${circle(160, `fill="#fbf6ea" stroke="${red}" stroke-width="6"`)}${circle(150, `fill="none" stroke="${red}" stroke-width="1.5"`)}
        <text x="200" y="${n(176 + fs * 0.3)}" text-anchor="middle" font-family="${F.script}" font-size="${fs}" fill="${red}" stroke="#fbf6ea" stroke-width="5" paint-order="stroke" transform="rotate(-6 200 176)">${esc(word)}</text>
        <text x="200" y="238" text-anchor="middle" font-family="${F.black}" font-size="${fit(s.title, 190, 13, 0.82)}" fill="#151515" letter-spacing="2">${esc(s.title)}</text>
        <text x="200" y="258" text-anchor="middle" font-family="${F.serif}" font-style="italic" font-size="13" fill="${red}">est. err ${esc(s.code)}</text>
        <path d="M150 268h100" stroke="#151515" stroke-width="1"/>`;
    },
  },
  {
    id: 'opart', name: 'Op art', note: 'Eccentric rings that fall away from the label.',
    sheen: false,
    draw(s, u, rng) {
      const acc = pick(s, ACC);
      const dir = rng() * 360, [dx, dy] = [Math.cos(rad(dir)), Math.sin(rad(dir))];
      let out = '';
      for (let i = 0; i < 26; i++) {
        const r = R * (1 - i / 26), off = (i / 26) ** 1.4 * 60;
        out += `<circle cx="${n(200 + dx * off)}" cy="${n(200 + dy * off)}" r="${n(r)}" fill="${i === 17 ? acc : i % 2 ? '#f3efe6' : '#121212'}"/>`;
      }
      return `<defs><clipPath id="${u}c">${circle(R)}</clipPath></defs><g clip-path="url(#${u}c)">${out}</g>${circle(R, `fill="none" stroke="#121212" stroke-width="2"`)}
        ${circle(34, `fill="#121212"`)}<text x="200" y="196" text-anchor="middle" font-family="${F.mono}" font-size="7" fill="#f3efe6" letter-spacing="2">ERR ${esc(s.code)}</text>
        <text x="200" y="${n(216)}" text-anchor="middle" font-family="${F.black}" font-size="${fit(s.word, 56, 10, 0.82)}" fill="${acc}">${esc(s.word)}</text>`;
    },
  },
  {
    id: 'obi', name: 'Obi strip', note: 'A Japanese pressing, the warning on the obi.',
    draw(s, u, rng) {
      const acc = pick(s, { info: '#2a6fdb', warn: '#f29a00', fatal: '#d8262f', catch: '#7ac70c', ok: '#e04a8a' });
      return `<defs><clipPath id="${u}c">${circle(R)}</clipPath></defs>${vinyl(u, { base: '#111', rng })}
        ${circle(64, `fill="#f4efe4"`)}
        ${lines(wrap(s.title, 10), 200, 188, 14, `text-anchor="middle" font-family="${F.archivo}" font-weight="800" font-size="11" fill="#151515"`)}
        <text x="200" y="232" text-anchor="middle" font-family="${F.mono}" font-size="6" fill="#666" letter-spacing="2">${playing(s) ? 'SIDE A' : `ERR ${esc(s.code)}`} · 33⅓</text>
        <g clip-path="url(#${u}c)"><rect x="296" y="0" width="58" height="400" fill="${acc}"/><rect x="296" y="0" width="58" height="400" fill="none" stroke="#fff" stroke-opacity=".5" stroke-width="1" transform="translate(4 0) scale(.98 1)"/>
          <text x="325" y="70" writing-mode="tb" font-family="'Hiragino Kaku Gothic ProN', 'Yu Gothic', 'Noto Sans JP', sans-serif" font-weight="700" font-size="26" fill="#fff" letter-spacing="4">${playing(s) ? '再生中' : 'エラー'}</text>
          <text x="325" y="200" writing-mode="tb" font-family="${F.mono}" font-weight="700" font-size="9" fill="#fff" letter-spacing="3">${esc(s.word)}</text>
          <rect x="304" y="302" width="42" height="22" fill="#fff"/><text x="325" y="317" text-anchor="middle" font-family="${F.black}" font-size="12" fill="${acc}">${esc(s.code)}</text></g>`;
    },
  },
  {
    id: 'holo', name: 'Holographic', note: 'Foil that shifts through the spectrum, chrome label.',
    draw(s, u, rng) {
      let w = '';
      const off = rng() * 360;
      for (let i = 0; i < 90; i++) {
        const a0 = i * 4, [x0, y0] = pt(R, a0 - 90), [x1, y1] = pt(R, a0 - 86);
        const hue = (off + Math.sin(rad(a0 * 2)) * 120 + a0) % 360;
        w += `<path d="M200 200L${x0} ${y0}A${R} ${R} 0 0 1 ${x1} ${y1}Z" fill="hsl(${n(hue)} 85% 78%)" stroke="hsl(${n(hue)} 85% 78%)" stroke-width=".6"/>`;
      }
      return `<defs><linearGradient id="${u}m" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#f7f7f7"/><stop offset=".45" stop-color="#9a9da3"/><stop offset=".55" stop-color="#e8e9ec"/><stop offset="1" stop-color="#6d7076"/></linearGradient>
          <radialGradient id="${u}g" cx="200" cy="200" r="2" gradientUnits="userSpaceOnUse" spreadMethod="repeat"><stop offset="0" stop-color="#fff" stop-opacity=".0"/><stop offset=".5" stop-color="#000" stop-opacity=".1"/><stop offset="1" stop-color="#fff" stop-opacity="0"/></radialGradient></defs>
        ${w}${circle(R, `fill="url(#${u}g)"`)}${circle(70, `fill="url(#${u}m)"`)}
        <text x="200" y="${n(196 + fit(s.word, 110, 22, 0.85) * 0.36)}" text-anchor="middle" font-family="${F.unb}" font-weight="800" font-size="${fit(s.word, 110, 22, 0.85)}" fill="#111">${esc(s.word)}</text>
        <text x="200" y="230" text-anchor="middle" font-family="${F.mono}" font-size="7" fill="#222" letter-spacing="2">ERR ${esc(s.code)}</text>
        ${arcText(u + 't', 180, s.title, { size: 10, font: F.unb, fill: '#1a1a1a', ls: 5, weight: 800 })}`;
    },
  },
  {
    id: 'stickers', name: 'Sticker bomb', note: 'Covered in stickers someone found in a drawer.',
    draw(s, u, rng) {
      const acc = pick(s, ACC);
      const put = (r, a, rot, body) => { const [x, y] = pt(r, a); return `<g transform="translate(${x} ${y}) rotate(${n(rot)})"><g transform="translate(2 3)" opacity=".45" filter="url(#${u}b)">${body.replace(/fill="[^"]*"/g, 'fill="#000"').replace(/stroke="[^"]*"/g, 'stroke="#000"')}</g>${body}</g>`; };
      const r0 = rng() * 360;
      const st = [
        put(130, r0, -12, `<circle r="34" fill="${acc}" stroke="#fff" stroke-width="4"/><text y="10" text-anchor="middle" font-family="${F.black}" font-size="28" fill="#111">${esc(s.code)}</text>`),
        put(120, r0 + 95, 8, `<rect x="-62" y="-18" width="124" height="36" rx="18" fill="#fff" stroke="#fff" stroke-width="4"/><text y="6" text-anchor="middle" font-family="${F.black}" font-size="${fit(s.word, 104, 16, 0.82)}" fill="#111">${esc(s.word)}</text>`),
        put(132, r0 + 190, 16, `<path d="${Array.from({ length: 24 }, (_, i) => { const rr = i % 2 ? 22 : 36, a = i * 15; return (i ? 'L' : 'M') + n(rr * Math.cos(rad(a))) + ' ' + n(rr * Math.sin(rad(a))); }).join('')}Z" fill="#ff4fa3" stroke="#fff" stroke-width="3"/><text y="9" text-anchor="middle" font-family="${F.black}" font-size="26" fill="#fff">${playing(s) ? '♪' : '!'}</text>`),
        put(122, r0 + 275, -6, `<rect x="-50" y="-22" width="100" height="44" rx="4" fill="#ffe14d" stroke="#fff" stroke-width="3"/>${wrap(s.hint, 15).slice(0, 2).map((l, i, a) => `<text y="${a.length > 1 ? -4 + i * 15 : 4}" text-anchor="middle" font-family="${F.marker}" font-size="${fit(l, 86, 10, 0.6)}" fill="#111">${esc(l)}</text>`).join('')}`),
      ].join('');
      return `<defs><filter id="${u}b"><feGaussianBlur stdDeviation="1.5"/></filter></defs>${vinyl(u, { base: '#141414', rng })}${circle(46, `fill="#f4efe4"`)}
        <text x="200" y="${n(196)}" text-anchor="middle" font-family="${F.archivo}" font-weight="800" font-size="${fit(s.title.split(' ')[0], 70, 10, 0.72)}" fill="#151515">${esc(s.title.split(' ')[0])}</text>
        <text x="200" y="${n(214)}" text-anchor="middle" font-family="${F.archivo}" font-weight="800" font-size="${fit(s.title.split(' ').slice(1).join(' ') || ' ', 70, 10, 0.72)}" fill="#151515">${esc(s.title.split(' ').slice(1).join(' '))}</text>${st}`;
    },
  },
  {
    id: 'sketch', name: 'Sketch', note: 'Drawn by hand in Excalifont, like the scribble round the record.',
    sheen: false,
    draw(s, u, rng) {
      const acc = pick(s, { info: '#1e6fd9', warn: '#e07b00', fatal: '#e03131', catch: '#5c940d', ok: '#d6336c' });
      let hatch = '';
      for (let i = -70; i < 70; i += 7) hatch += `M${200 + i - 40} ${240}L${200 + i + 40} ${160}`;
      const [ax, ay] = pt(150, -35);
      return `<defs><clipPath id="${u}h">${circle(52)}</clipPath></defs>${circle(R, `fill="#fdfcf8"`)}
        ${rough(190, rng, 2.2, '#1e1e1e')}${rough(140, rng, 0.9, '#1e1e1e')}${rough(104, rng, 0.9, '#1e1e1e')}${rough(54, rng, 1.8, acc)}
        <path d="${hatch}" clip-path="url(#${u}h)" stroke="${acc}" stroke-width="1.2" opacity=".55" stroke-linecap="round"/>
        <text x="200" y="116" text-anchor="middle" font-family="${F.sketch}" font-size="${fit(s.title, 220, 24, 0.56)}" fill="#1e1e1e">${esc(s.title.toLowerCase())}</text>
        <text x="200" y="300" text-anchor="middle" font-family="${F.sketch}" font-size="${fit(s.line, 230, 13, 0.5)}" fill="#1e1e1e">${esc(s.line.toLowerCase())}</text>
        <path d="M${ax} ${ay}Q ${ax + 10} ${ay - 30} ${ax - 40} ${ay - 40}" fill="none" stroke="${acc}" stroke-width="1.8" stroke-linecap="round"/><path d="M${ax - 2} ${ay - 9}L${ax} ${ay}L${ax + 8} ${ay - 6}" fill="none" stroke="${acc}" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>
        <text x="${ax - 46}" y="${ay - 44}" text-anchor="middle" font-family="${F.sketch}" font-size="15" fill="${acc}">${playing(s) ? 'spinning!' : `err ${esc(s.code)}`}</text>`;
    },
  },
  {
    id: 'radar', name: 'Radar', note: 'A storm cell over the record, the sweep just past it.',
    sheen: false,
    draw(s, u, rng) {
      const ink = '#5dff8a';
      const cells = { info: 3, warn: 6, fatal: 9, catch: 7, ok: 2 }[s.sev] ?? 4;
      let blobs = '';
      for (let i = 0; i < cells; i++) {
        const [x, y] = pt(60 + rng() * 110, rng() * 360);
        blobs += `<path d="${blob(x, y, 14 + rng() * 22, rng, 0.25, 32)}" fill="#3ddc6b" opacity=".55"/><path d="${blob(x, y, 7 + rng() * 10, rng, 0.3, 24)}" fill="#ffd23d" opacity=".8"/>`;
        if (s.sev === 'fatal' || rng() < 0.3) blobs += `<path d="${blob(x, y, 3 + rng() * 5, rng, 0.3, 16)}" fill="#ff3d3d"/>`;
      }
      const sw = rng() * 360, [x0, y0] = pt(R, sw - 40), [x1, y1] = pt(R, sw);
      return `<defs><filter id="${u}b" x="-10%" y="-10%" width="120%" height="120%"><feGaussianBlur stdDeviation="2.4"/></filter>
          <linearGradient id="${u}s" gradientUnits="userSpaceOnUse" x1="${x0}" y1="${y0}" x2="${x1}" y2="${y1}"><stop offset="0" stop-color="${ink}" stop-opacity="0"/><stop offset="1" stop-color="${ink}" stop-opacity=".35"/></linearGradient><clipPath id="${u}c">${circle(R)}</clipPath></defs>
        ${circle(R, `fill="#04140a"`)}<g clip-path="url(#${u}c)" filter="url(#${u}b)">${blobs}</g>
        <g fill="none" stroke="${ink}" stroke-opacity=".35" stroke-width=".7">${circle(50)}${circle(100)}${circle(150)}${circle(192)}<path d="M4 200H396M200 4V396"/></g>
        <path d="M200 200L${x0} ${y0}A${R} ${R} 0 0 1 ${x1} ${y1}Z" fill="url(#${u}s)"/><path d="M200 200L${x1} ${y1}" stroke="${ink}" stroke-width="1.2"/>
        <g font-family="${F.mono}" fill="${ink}"><text x="200" y="88" text-anchor="middle" font-size="8" letter-spacing="3">SIGNAL ${s.sev === 'info' || s.sev === 'ok' ? 'WEAK' : 'LOST'}</text>
          <text x="200" y="324" text-anchor="middle" font-size="${fit(s.title, 170, 9, 0.62)}" letter-spacing="2">${esc(s.title)}</text>
          <text x="200" y="338" text-anchor="middle" font-size="6.5" opacity=".7">CELL ${esc(s.code)} · BEARING ${Math.round(sw)}°</text></g>`;
    },
  },
];
