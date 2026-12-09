// Skipped Tracks: a record texture for every way Media Overlay can fail, in many styles.
// Each style is a function (state, uid, rng) → SVG markup for a 400×400 record centred on (200, 200).
// Pure string building, so it runs in a browser or in Node (see export.mjs).

export const FONTS_URL = 'https://fonts.googleapis.com/css2?family=Anton&family=Archivo+Black&family=Archivo:wght@400;600;800&family=Big+Shoulders+Display:wght@900&family=Fredoka:wght@700&family=Instrument+Serif:ital@0;1&family=Monoton&family=Permanent+Marker&family=Saira+Stencil+One&family=Silkscreen:wght@400;700&family=Space+Mono:wght@400;700&family=Unbounded:wght@800&family=Pacifico&display=swap';

/** Not a failure: the record while music plays, so transitions can run into and out of an error. */
export const PLAYING = { id: 'playing', code: '▶', sev: 'ok', title: 'NOW PLAYING', word: 'PLAYING', line: 'The music is on and the needle is down', hint: 'turn it up',
  where: 'OverlayCore/Model.swift', trigger: 'Music is playing and everything works.' };

// The app's real failure paths, each traced to where it happens in the code.
export const STATES = [
  { id: 'idle', code: '00', sev: 'info', title: 'NOTHING PLAYING', word: 'SILENCE', line: 'Nothing is playing right now', hint: 'press play anywhere',
    where: 'PlatformInterface/Media.swift', trigger: 'No app reports Now Playing, or the player cleared its title, so the record shows TrackInfo.nothing.' },
  { id: 'nocover', code: '01', sev: 'info', title: 'NO COVER', word: 'BLANK', line: 'This track came without a sleeve', hint: 'artwork is nil',
    where: 'OverlayUI/DiscScene.swift', trigger: 'The player sent a title but no artwork, so CoverArt falls back to the default print.' },
  { id: 'bridge', code: '02', sev: 'fatal', title: 'NO BRIDGE', word: 'UNPLUGGED', line: 'MediaRemoteBridge.dylib is missing', hint: 'run scripts/bundle.sh',
    where: 'MacAdapter/MediaRemoteMedia.swift', trigger: 'launch() cannot find the bridge library in the app bundle, so Now Playing never starts.' },
  { id: 'restart', code: '03', sev: 'warn', title: 'RECONNECTING', word: 'REWIND', line: 'The Now Playing bridge stopped', hint: 'back in two seconds',
    where: 'MacAdapter/MediaRemoteMedia.swift', trigger: 'The bridge process exited; its terminationHandler relaunches it after two seconds.' },
  { id: 'deaf', code: '04', sev: 'warn', title: "CAN'T HEAR", word: 'DEAF', line: 'System Audio Recording is off', hint: 'Privacy & Security, Audio',
    where: 'MacAdapter/ProcessTapAudio.swift', trigger: 'Permission is not granted yet, so the tap delivers silence and the scribble sits still.' },
  { id: 'tap', code: '05', sev: 'warn', title: 'TAP FAILED', word: 'NO TAP', line: 'The system audio tap is unavailable', hint: 'the scribble sits still',
    where: 'MacAdapter/ProcessTapAudio.swift', trigger: 'AudioHardwareCreateProcessTap returns an error, logged as “system audio tap unavailable”.' },
  { id: 'nooutput', code: '06', sev: 'warn', title: 'NO OUTPUT', word: 'NOWHERE', line: 'No output device to listen to', hint: 'plug something in',
    where: 'MacAdapter/ProcessTapAudio.swift', trigger: 'defaultOutputUID() finds no default output, so there is nothing to build the tap around.' },
  { id: 'novolume', code: '07', sev: 'info', title: 'NO VOLUME', word: 'FIXED', line: 'This output has no volume to turn', hint: 'the knob rests at half',
    where: 'PlatformInterface/Audio.swift', trigger: 'OutputVolume.level is nil for this device, so the turntable knob has nothing to follow.' },
  { id: 'gone', code: '08', sev: 'warn', title: 'PLAYER GONE', word: 'GONE', line: 'The player quit in the middle of a song', hint: 'waiting for the next one',
    where: 'LinuxAdapter/MPRISMedia.swift', trigger: 'The player vanished from playerctl --all-players, so the info resets to nothing.' },
  { id: 'playerctl', code: '09', sev: 'fatal', title: 'NO PLAYERCTL', word: 'NO MPRIS', line: 'playerctl is not installed', hint: 'install playerctl',
    where: 'LinuxAdapter/Subprocess.swift', trigger: 'The MPRIS adapter shells out to playerctl; without it no player is ever seen.' },
  { id: 'platform', code: '10', sev: 'fatal', title: 'NO ADAPTER', word: 'ELSEWHERE', line: 'There is no adapter for this platform', hint: 'macOS and Linux only',
    where: 'MediaOverlay/main.swift', trigger: 'The composition root only knows macOS and Linux; anything else stops at #error.' },
  { id: 'unknown', code: '??', sev: 'catch', title: 'SOMETHING SKIPPED', word: 'SKIPPED', line: 'Something went wrong and the needle jumped', hint: 'lift the arm, try again',
    where: 'anywhere', trigger: 'The catch-all, for any failure that has no record of its own yet.' },
];

export const F = {
  anton: "'Anton', Impact, sans-serif", black: "'Archivo Black', 'Arial Black', sans-serif", archivo: "'Archivo', Helvetica, sans-serif",
  shoulders: "'Big Shoulders Display', Impact, sans-serif", fredoka: "'Fredoka', 'Arial Rounded MT Bold', sans-serif",
  serif: "'Instrument Serif', Georgia, serif", monoton: "'Monoton', cursive", marker: "'Permanent Marker', cursive",
  stencil: "'Saira Stencil One', Impact, sans-serif", pixel: "'Silkscreen', monospace", mono: "'Space Mono', ui-monospace, monospace",
  unb: "'Unbounded', 'Arial Black', sans-serif", script: "'Pacifico', cursive", sketch: "'Excalifont', 'Permanent Marker', cursive",
};

export const C = 200, R = 196;
export const rad = d => d * Math.PI / 180;
export const n = x => +x.toFixed(2);
export const pt = (r, deg) => [n(C + r * Math.cos(rad(deg))), n(C + r * Math.sin(rad(deg)))];
export const esc = s => String(s).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
export const fit = (txt, avail, max, k) => n(Math.min(max, avail / (Math.max(1, txt.length) * k)));
export const pick = (s, m) => m[s.sev] ?? m.info;
/** The playing record: no error codes or error words on it, only what a real record would print. */
export const playing = s => s.sev === 'ok';

export function mix(a, b, t) {
  // Accepts #rgb as well as #rrggbb.
  const p = h => { if (h.length === 4) h = '#' + [...h.slice(1)].map(c => c + c).join(''); return [1, 3, 5].map(i => parseInt(h.slice(i, i + 2), 16)); };
  const [x, y] = [p(a), p(b)];
  return '#' + x.map((v, i) => Math.round(v + (y[i] - v) * t).toString(16).padStart(2, '0')).join('');
}

export function rngFor(str) {
  let h = 1779033703;
  for (const ch of str) h = Math.imul(h ^ ch.charCodeAt(0), 3432918353), h = (h << 13) | (h >>> 19);
  return () => {
    h = Math.imul(h ^ (h >>> 16), 2246822507); h = Math.imul(h ^ (h >>> 13), 3266489909);
    return ((h ^= h >>> 16) >>> 0) / 4294967296;
  };
}

export const circle = (r, attrs = '') => `<circle cx="200" cy="200" r="${n(r)}" ${attrs}/>`;

export function ringPath(id, r, start, cw = true) {
  const [x1, y1] = pt(r, start), [x2, y2] = pt(r, start + 180), s = cw ? 1 : 0;
  return `<path id="${id}" d="M${x1} ${y1}A${n(r)} ${n(r)} 0 1 ${s} ${x2} ${y2}A${n(r)} ${n(r)} 0 1 ${s} ${x1} ${y1}" fill="none"/>`;
}

/** Text set along a circle. Top reads clockwise with glyphs outward; bottom reads counter-clockwise with glyphs inward.
 *  `mid` is the radius the glyphs are centred on; cap height is taken as 0.72 em. */
export function arcText(id, mid, text, { at = 'top', size = 14, font = F.black, fill = '#fff', ls = 0, weight = '', extra = '' } = {}) {
  const cap = size * 0.72;
  const top = at === 'top';
  const r = top ? mid - cap / 2 : mid + cap / 2;
  return `${ringPath(id, r, top ? 90 : -90, top)}<text font-family="${font}" font-size="${size}" fill="${fill}" letter-spacing="${ls}" ${weight ? `font-weight="${weight}"` : ''} ${extra}><textPath href="#${id}" startOffset="50%" text-anchor="middle">${esc(text)}</textPath></text>`;
}

/** Text repeated round a whole ring, spread to meet itself. */
export function ringText(id, mid, unit, { size = 30, font = F.black, fill = '#fff', k = 0.8, start = -90, extra = '', weight = '' } = {}) {
  const r = mid - size * 0.36;
  const circ = 2 * Math.PI * r;
  const reps = Math.max(1, Math.round(circ / (unit.length * size * k)));
  return `${ringPath(id, r, start, true)}<text font-family="${font}" font-size="${size}" fill="${fill}" ${weight ? `font-weight="${weight}"` : ''} ${extra}><textPath href="#${id}" textLength="${n(circ - 1)}" lengthAdjust="spacing">${esc(unit.repeat(reps))}</textPath></text>`;
}

/** Pressed vinyl: a base colour, fine grooves, a few wider band gaps and the lead-in at the rim. */
export function vinyl(u, { r = R, base = '#111', hi, step = 2.2, bands = true, rng = Math.random, lead = true } = {}) {
  hi = hi || mix(base, '#ffffff', 0.07);
  let g = `<radialGradient id="${u}g" cx="200" cy="200" r="${step}" gradientUnits="userSpaceOnUse" spreadMethod="repeat"><stop offset="0" stop-color="${base}"/><stop offset=".5" stop-color="${hi}"/><stop offset="1" stop-color="${base}"/></radialGradient>`;
  let s = `<defs>${g}</defs>${circle(r, `fill="${base}"`)}${circle(r, `fill="url(#${u}g)" opacity=".55"`)}`;
  if (bands) {
    let rr = r * 0.95;
    while (rr > r * 0.42) {
      s += circle(rr, `fill="none" stroke="#000" stroke-opacity=".35" stroke-width=".7"`);
      rr -= r * (0.08 + rng() * 0.12);
    }
  }
  if (lead) s += circle(r * 0.985, `fill="none" stroke="#fff" stroke-opacity=".06" stroke-width="2"`);
  return s;
}

export const wrap = (str, max) => str.split(' ').reduce((ls, w) => {
  const last = ls[ls.length - 1];
  if (last && (last + ' ' + w).length <= max) ls[ls.length - 1] = last + ' ' + w; else ls.push(w);
  return ls;
}, []);

export const ACC = { info: '#9fd3ff', warn: '#ffb21e', fatal: '#ff4b2b', catch: '#c8ff2e', ok: '#ffd23d' };

// ───────────────────────────── Styles ─────────────────────────────

export const STYLES = [
  {
    id: 'badge', name: 'Badge', note: 'A cream ring round a pressed centre, the name set along the top.',
    draw(s, u, rng) {
      const [ink, paper, lab] = pick(s, { info: ['#13302a', '#f3e7d3', '#e24a2e'], warn: ['#1d2a4a', '#f3e7d3', '#f2a516'], fatal: ['#1a1a1a', '#efe3cc', '#e23b22'], catch: ['#2a1740', '#f1e6d6', '#b7f03a'] });
      const bot = s.hint.toUpperCase();
      const fsT = fit(s.title, 440, 30, 0.98), fsB = fit(bot, 330, 15, 0.82);
      return `${circle(R, `fill="${paper}"`)}${circle(R - 3, `fill="none" stroke="${ink}" stroke-width="6"`)}
        ${vinyl(u, { r: 128, base: ink, rng })}${circle(46, `fill="${lab}"`)}
        ${arcText(u + 't', 160, s.title, { size: fsT, fill: ink, ls: 6 })}
        ${arcText(u + 'b', 162, bot, { at: 'bottom', size: fsB, fill: ink, ls: 2 })}
        ${circle(5, `fill="${lab}" transform="translate(-162 0)"`)}${circle(5, `fill="${lab}" transform="translate(162 0)"`)}`;
    },
  },
  {
    id: 'bignum', name: 'Big number', note: 'The error code, huge, cut from grooved colour.',
    draw(s, u, rng) {
      const ink = pick(s, { info: '#e8e1cf', warn: '#ffad1f', fatal: '#ec3b2c', catch: '#c6ff3d' });
      return `${vinyl(u, { base: '#0d0d0d', rng })}
        <defs><radialGradient id="${u}n" cx="200" cy="200" r="3" gradientUnits="userSpaceOnUse" spreadMethod="repeat"><stop offset="0" stop-color="${ink}"/><stop offset=".5" stop-color="${mix(ink, '#000000', 0.22)}"/><stop offset="1" stop-color="${ink}"/></radialGradient></defs>
        <text x="200" y="291" text-anchor="middle" font-family="${F.anton}" font-size="250" fill="url(#${u}n)" textLength="300" lengthAdjust="spacingAndGlyphs">${esc(s.code)}</text>
        ${arcText(u + 't', 174, playing(s) ? '33⅓ RPM · STEREO' : `ERROR ${s.code} OF 12`, { size: 11, font: F.mono, fill: '#d8d2c4', ls: 3.5, weight: 700 })}
        ${arcText(u + 'b', 174, s.title, { at: 'bottom', size: fit(s.title, 260, 11, 0.75), font: F.mono, fill: '#d8d2c4', ls: 3.5, weight: 700 })}`;
    },
  },
  {
    id: 'typeset', name: 'Picture disc', note: 'Stacked grotesk across a cream picture disc.',
    draw(s, u, rng) {
      const acc = pick(s, { info: '#2f6fd6', warn: '#e68a00', fatal: '#e2432b', catch: '#7a3cff' });
      const ink = '#1b1a17';
      const w = s.title.split(' ');
      let lines = w.length === 1 ? ['ERR', w[0], s.word] : [w[0], w.slice(1).join(' '), s.word];
      if (lines.slice(0, 2).includes(lines[2])) lines[2] = playing(s) ? 'STEREO' : 'ERR ' + s.code;
      const ys = [139, 217, 295], max = [290, 340, 300];
      const t = lines.map((l, i) => {
        const nat = l.length * 84 * 0.5;
        const len = nat > max[i] ? `textLength="${max[i]}" lengthAdjust="spacingAndGlyphs"` : '';
        return `<text x="200" y="${ys[i]}" text-anchor="middle" font-family="${F.anton}" font-size="84" fill="${i === 1 ? acc : ink}" ${len}>${esc(l)}</text>`;
      }).join('');
      const sub = s.line.toUpperCase();
      return `${vinyl(u, { base: '#ebe4d4', hi: '#dcd4c2', bands: false, rng })}${t}
        <text x="200" y="324" text-anchor="middle" font-family="${F.archivo}" font-weight="800" font-size="${fit(sub, 230, 13, 0.7)}" fill="${ink}" letter-spacing="1.5">${esc(sub)}</text>
        <text x="200" y="348" text-anchor="middle" font-family="${F.mono}" font-weight="700" font-size="9" fill="${acc}" letter-spacing="3">${playing(s) ? 'SIDE A — 33⅓ RPM' : `SIDE B — ERR ${esc(s.code)}`}</text>`;
    },
  },
  {
    id: 'echo', name: 'Echo', note: 'Outlined letters in two rings, the inner one fainter.',
    draw(s, u, rng) {
      const ink = pick(s, ACC);
      const word = s.word + '\u00a0\u00a0\u00a0';
      return `${vinyl(u, { base: '#121212', rng })}
        ${ringText(u + 'o', 160, word, { size: 44, fill: 'none', k: 0.95, extra: `stroke="${ink}" stroke-width="1.6"` })}
        ${ringText(u + 'i', 104, word, { size: 21, fill: 'none', k: 0.95, start: -30, extra: `stroke="${ink}" stroke-width="1" opacity=".55"` })}
        ${circle(44, `fill="${ink}"`)}`;
    },
  },
  {
    id: 'band', name: 'Band', note: 'One word marching round a coloured outer band.',
    draw(s, u, rng) {
      const acc = pick(s, { info: '#8fcaff', warn: '#ff6a1f', fatal: '#ff2e3f', catch: '#d4ff3a' });
      return `${circle(R, `fill="${acc}"`)}${vinyl(u, { r: 136, base: '#111', rng })}
        ${ringText(u + 'r', 166, `— ${s.word} `, { size: 38, fill: '#141414', k: 0.82 })}
        ${circle(46, `fill="${acc}"`)}`;
    },
  },
  {
    id: 'spokes', name: 'Spokes', note: 'The word shouted six ways from the label.',
    draw(s, u, rng) {
      const [a, b] = pick(s, { info: ['#6fc3ff', '#f2ecdf'], warn: ['#ffab1f', '#f2ecdf'], fatal: ['#ff4b2b', '#f2ecdf'], catch: ['#c8ff2e', '#f2ecdf'] });
      const fs = 34, L = Math.min(122, s.word.length * fs * 0.52);
      let t = '';
      for (let k = 0; k < 6; k++) {
        const mid = 62 + L / 2 + 200;
        const flip = k % 2 ? `rotate(180 ${n(mid)} 200)` : '';
        t += `<g transform="rotate(${k * 60 - 90} 200 200)"><text x="${n(mid)}" y="200" transform="${flip}" text-anchor="middle" dominant-baseline="central" font-family="${F.anton}" font-size="${fs}" fill="${k % 2 ? a : b}" textLength="${n(L)}" lengthAdjust="spacingAndGlyphs">${esc(s.word)}</text></g>`;
      }
      return `${vinyl(u, { base: '#121212', rng })}${t}${circle(46, `fill="#f2ecdf"`)}`;
    },
  },
  {
    id: 'bubble', name: 'Bubble', note: 'Round, friendly letters for an unfriendly moment.',
    draw(s, u, rng) {
      const [txt, lab] = pick(s, { info: ['#ffd83d', '#ff7ac0'], warn: ['#ffb347', '#6ad1ff'], fatal: ['#ff5a5a', '#ffe14d'], catch: ['#c8ff2e', '#ff7ac0'] });
      return `${vinyl(u, { base: '#151515', rng })}
        ${ringText(u + 'r', 164, `${s.title} • `, { size: 38, font: F.fredoka, fill: txt, k: 0.64, weight: 700 })}
        ${circle(56, `fill="${lab}"`)}
        <text x="204" y="190" transform="rotate(-14 200 200)" text-anchor="middle" font-family="${F.marker}" font-size="15" fill="#2a1630">${playing(s) ? '▶ play' : `err ${esc(s.code)}`}</text>
        <text x="200" y="226" transform="rotate(-14 200 200)" text-anchor="middle" font-family="${F.marker}" font-size="9" fill="#2a1630" opacity=".8">side ${playing(s) ? 'A' : 'B'}</text>`;
    },
  },
  {
    id: 'testpress', name: 'Test pressing', note: 'A white label, filled in by hand and sent back.',
    draw(s, u, rng) {
      const pen = '#1f3cb5', red = '#d8262f';
      const fsT = fit(s.title, 104, 14, 0.6);
      return `${vinyl(u, { base: '#0f0f0f', rng })}${circle(80, `fill="#f4f1ea"`)}
        ${arcText(u + 't', 70, 'TEST PRESSING · NOT FOR SALE', { size: 6.5, font: F.mono, fill: '#2b2b2b', ls: 1.2, weight: 700 })}
        <g font-family="${F.mono}" font-size="5.5" fill="#555"><text x="142" y="178">STATE</text><text x="142" y="236">${playing(s) ? 'PLAY' : 'ERR'}</text><text x="226" y="236">OK?</text></g>
        <path d="M164 179H260M158 237H214M244 237H262" stroke="#999" stroke-width=".6"/>
        <text x="212" y="175" transform="rotate(-3 212 175)" text-anchor="middle" font-family="${F.marker}" font-size="${fsT}" fill="${pen}">${esc(s.title.toLowerCase())}</text>
        <text x="186" y="234" text-anchor="middle" font-family="${F.marker}" font-size="24" fill="${red}">${esc(s.code)}</text>
        <ellipse cx="186" cy="226" rx="22" ry="15" fill="none" stroke="${red}" stroke-width="1.4" transform="rotate(-8 186 226)"/>
        ${playing(s) ? `<path d="M245 229l5 6 10-13" fill="none" stroke="${red}" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"/>` : `<path d="M246 226l12 9M258 225l-11 11" stroke="${red}" stroke-width="2" stroke-linecap="round"/>`}
        ${arcText(u + 'm', 88, `MO-${playing(s) ? 'PLAY' : 'ERR-' + s.code}-A1   ${s.hint}`, { at: 'bottom', size: 6, font: F.mono, fill: '#8a8a8a', ls: 1 })}`;
    },
  },
  {
    id: 'tape', name: 'Caution tape', note: 'The record taped off like a scene.',
    draw(s, u, rng) {
      const [tape, ink] = pick(s, { info: ['#ece6d6', '#151515'], warn: ['#ffd400', '#111'], fatal: ['#e8262b', '#fff6ea'], catch: ['#c8ff2e', '#111'] });
      const unit = `${s.title}\u00a0\u00a0✕\u00a0\u00a0`;
      const reps = Math.max(2, Math.round(500 / (unit.length * 15 * 0.82)));
      return `<defs><clipPath id="${u}c">${circle(R)}</clipPath>
          <pattern id="${u}p" width="22" height="22" patternUnits="userSpaceOnUse" patternTransform="rotate(45)"><rect width="22" height="22" fill="${tape}"/><rect width="11" height="22" fill="#111"/></pattern></defs>
        ${vinyl(u, { base: '#101010', rng })}${circle(46, `fill="${tape}"`)}
        <g clip-path="url(#${u}c)">
          <g transform="rotate(-18 200 200)"><rect x="-60" y="146" width="520" height="40" fill="${tape}"/><path d="M-60 149H460M-60 183H460" stroke="${ink}" stroke-opacity=".5" stroke-width="1"/>
            <text x="200" y="172.5" text-anchor="middle" font-family="${F.black}" font-size="15" fill="${ink}" textLength="500" lengthAdjust="spacing">${esc(unit.repeat(reps))}</text></g>
          <g transform="rotate(24 200 200)"><rect x="-60" y="232" width="520" height="26" fill="url(#${u}p)"/></g>
        </g>`;
    },
  },
  {
    id: 'glitch', name: 'Glitch', note: 'Torn signal: split channels and slipped scanlines.',
    draw(s, u, rng) {
      const lab = pick(s, ACC);
      const fs = fit(s.word, 330, 74, 0.84);
      const y = n(200 + fs * 0.36);
      const art = `<g id="${u}a">${vinyl(u, { base: '#0b0b0b', rng })}${circle(46, `fill="${lab}"`)}
        <g font-family="${F.black}" font-size="${fs}" text-anchor="middle" style="mix-blend-mode:screen">
          <text x="196" y="${y}" fill="#00f0ff">${esc(s.word)}</text><text x="204" y="${n(y + 2)}" fill="#ff2bd6">${esc(s.word)}</text><text x="200" y="${y}" fill="#f4f4f4">${esc(s.word)}</text></g>
        <text x="70" y="96" font-family="${F.mono}" font-size="9" fill="#f4f4f4" opacity=".8">${playing(s) ? 'SIGNAL OK' : 'NO SIGNAL'}</text>
        <text x="70" y="108" font-family="${F.mono}" font-size="9" fill="${lab}">${playing(s) ? 'PLAY_▶' : `ERR_${esc(s.code)}`}</text>
        ${arcText(u + 'b', 172, s.line.toUpperCase(), { at: 'bottom', size: fit(s.line, 300, 9, 0.66), font: F.mono, fill: '#cfcfcf', ls: 1.2 })}</g>`;
      let slices = '';
      for (let i = 0; i < 7; i++) {
        const sy = n(30 + rng() * 330), h = n(4 + rng() * 20), dx = n((rng() - 0.5) * 34);
        slices += `<clipPath id="${u}s${i}"><rect x="0" y="${sy}" width="400" height="${h}"/></clipPath><use href="#${u}a" clip-path="url(#${u}s${i})" transform="translate(${dx} 0)"/>`;
      }
      return `<defs><pattern id="${u}l" width="4" height="4" patternUnits="userSpaceOnUse"><rect width="4" height="1.4" fill="#000" opacity=".35"/></pattern><clipPath id="${u}d">${circle(R)}</clipPath></defs>
        ${art}${slices}${circle(R, `fill="url(#${u}l)"`)}`;
    },
  },
  {
    id: 'cracked', name: 'Cracked', note: 'The record dropped and broken into shards.',
    draw(s, u, rng) {
      const lab = pick(s, { info: '#efe6d2', warn: '#ffcf5a', fatal: '#f2e8d8', catch: '#e5ffb0' });
      const red = pick(s, { info: '#2457c5', warn: '#1b1b1b', fatal: '#e2302a', catch: '#5a1fd1' });
      const w = s.title.split(' ');
      const lines = w.length > 1 ? [w[0], w.slice(1).join(' ')] : [w[0]];
      const fs = Math.min(...lines.map(l => fit(l, 88, 20, 0.95)));
      const art = `<g id="${u}a">${vinyl(u, { base: '#121212', rng })}${circle(62, `fill="${lab}"`)}
        ${lines.map((l, i) => `<text x="200" y="${n(200 - (lines.length - 1) * fs * 0.55 + i * fs * 1.05 + fs * 0.36 - 6)}" text-anchor="middle" font-family="${F.black}" font-size="${fs}" fill="${red}">${esc(l)}</text>`).join('')}
        <text x="200" y="244" text-anchor="middle" font-family="${F.mono}" font-size="7" fill="${red}" letter-spacing="2">ERR ${esc(s.code)}</text></g>`;
      const K = 5;
      const base = rng() * 360;
      const angs = Array.from({ length: K }, (_, i) => base + i * (360 / K) + (rng() - 0.5) * 34);
      const cracks = angs.map(a => [[C, C], ...[40, 80, 125, 170, 240].map(r => pt(r, a + (rng() - 0.5) * 14))]);
      let out = `<defs>${art}`;
      let uses = '';
      for (let i = 0; i < K; i++) {
        const a0 = angs[i], a1 = angs[(i + 1) % K] + (i === K - 1 ? 360 : 0);
        const arc = [];
        for (let t = 1; t < 8; t++) arc.push(pt(250, a0 + (a1 - a0) * t / 8));
        const poly = [...cracks[i], ...arc, ...cracks[(i + 1) % K].slice().reverse()].map(p => p.join(',')).join(' ');
        const m = rad((a0 + a1) / 2), g = 5 + rng() * 5;
        out += `<clipPath id="${u}k${i}"><polygon points="${poly}"/></clipPath>`;
        uses += `<use href="#${u}a" clip-path="url(#${u}k${i})" transform="translate(${n(Math.cos(m) * g)} ${n(Math.sin(m) * g)}) rotate(${n((rng() - 0.5) * 3)} 200 200)"/>`;
      }
      return out + '</defs>' + uses;
    },
  },
  {
    id: 'blueprint', name: 'Blueprint', note: 'Drawn to scale, with the failure dimensioned.',
    sheen: false,
    draw(s, u) {
      const acc = pick(s, { info: '#ffffff', warn: '#ffd166', fatal: '#ff7b6b', catch: '#c8ff2e' });
      const L = wrap(s.line.toUpperCase(), 22);
      return `<defs><pattern id="${u}p" width="10" height="10" patternUnits="userSpaceOnUse"><path d="M10 0H0V10" fill="none" stroke="#fff" stroke-opacity=".09"/></pattern></defs>
        ${circle(R, `fill="#1c4aa6"`)}${circle(R, `fill="url(#${u}p)"`)}
        <g fill="none" stroke="#fff" stroke-width=".8" opacity=".9">${circle(188)}${circle(150, 'stroke-dasharray="4 3"')}${circle(110, 'opacity=".5"')}${circle(46)}${circle(4)}</g>
        <path d="M18 200H382M200 18V382" stroke="#fff" stroke-opacity=".45" stroke-dasharray="10 3 2 3" stroke-width=".6"/>
        <g stroke="${acc}" stroke-width=".8" fill="${acc}"><path d="M154 140H246M154 134V146M246 134V146"/><path d="M154 140l6-2.5v5zM246 140l-6-2.5v5z"/></g>
        <text x="200" y="132" text-anchor="middle" font-family="${F.mono}" font-size="8" fill="${acc}">Ø 92 LABEL</text>
        <path d="M${pt(150, -40).join(' ')}L262 82H352" fill="none" stroke="${acc}" stroke-width=".8"/>${circle(2.5, `fill="${acc}" transform="translate(${n(pt(150, -40)[0] - 200)} ${n(pt(150, -40)[1] - 200)})"`)}
        ${L.map((l, i) => `<text x="266" y="${78 - (L.length - 1) * 9 + i * 9}" font-family="${F.mono}" font-size="6.5" fill="#fff">${esc(l)}</text>`).join('')}
        ${arcText(u + 't', 172, `FIG. ${s.code} — ${s.title}`, { size: 10, font: F.mono, fill: '#fff', ls: 2.5, weight: 700 })}
        <g font-family="${F.mono}" font-size="6.5" fill="#fff"><rect x="128" y="262" width="144" height="52" fill="#1c4aa6" stroke="#fff" stroke-width=".8"/><path d="M128 279H272M128 296H272M180 262V314" stroke="#fff" stroke-width=".5"/>
          <text x="134" y="274">PART</text><text x="186" y="274" fill="${acc}">ERR-${esc(s.code)}</text>
          <text x="134" y="291">STATE</text><text x="186" y="291">${esc(s.id.toUpperCase())}</text>
          <text x="134" y="308">FILE</text><text x="186" y="308" font-size="${fit(s.where, 82, 6.5, 0.6)}">${esc(s.where)}</text></g>`;
    },
  },
  {
    id: 'riso', name: 'Riso', note: 'Two inks, a little off register, printed in dots.',
    draw(s, u, rng) {
      const [pink, blue] = pick(s, { info: ['#ff48b0', '#1f5bff'], warn: ['#ff7a1a', '#1f5bff'], fatal: ['#ff3b3b', '#1d2f8f'], catch: ['#ff48b0', '#00a95c'] });
      const fs = fit(s.word, 300, 64, 0.8);
      return `<defs><pattern id="${u}h" width="6" height="6" patternUnits="userSpaceOnUse" patternTransform="rotate(18)"><circle cx="3" cy="3" r="2.3" fill="${pink}"/></pattern>
          <pattern id="${u}k" width="5" height="5" patternUnits="userSpaceOnUse" patternTransform="rotate(-27)"><circle cx="2.5" cy="2.5" r="1" fill="${blue}"/></pattern></defs>
        ${vinyl(u, { base: '#f1eadb', hi: '#e6dece', bands: false, rng })}
        ${circle(150, `fill="url(#${u}k)" opacity=".5"`)}
        <text x="200" y="290" text-anchor="middle" font-family="${F.anton}" font-size="240" fill="url(#${u}h)" textLength="290" lengthAdjust="spacingAndGlyphs">${esc(s.code)}</text>
        <g style="mix-blend-mode:multiply"><text x="203" y="${n(203 + fs * 0.36)}" text-anchor="middle" font-family="${F.black}" font-size="${fs}" fill="${blue}">${esc(s.word)}</text>
          ${circle(46, `fill="none" stroke="${blue}" stroke-width="3" transform="translate(3 -2)"`)}${circle(188, `fill="none" stroke="${blue}" stroke-width="2" transform="translate(-2 2)"`)}</g>
        ${arcText(u + 'b', 170, `RISO · 2 INKS · ${playing(s) ? '33⅓ RPM' : 'ERR ' + s.code}`, { at: 'bottom', size: 9, font: F.mono, fill: blue, ls: 3, weight: 700 })}`;
    },
  },
  {
    id: 'neon', name: 'Neon', note: 'Inline letters that echo the grooves, lit up.',
    draw(s, u, rng) {
      const ink = pick(s, { info: '#7fd8ff', warn: '#ffb84d', fatal: '#ff3d6e', catch: '#b6ff3b' });
      const fs = fit(s.word, 320, 60, 1.05);
      return `<defs><filter id="${u}f" x="-20%" y="-20%" width="140%" height="140%"><feGaussianBlur stdDeviation="3" result="b"/><feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge></filter></defs>
        ${vinyl(u, { base: '#0a0a0c', rng })}
        <g filter="url(#${u}f)">${circle(178, `fill="none" stroke="${ink}" stroke-width="1.5"`)}
          <text x="200" y="${n(124 + fs * 0.36)}" text-anchor="middle" font-family="${F.monoton}" font-size="${fs}" fill="${ink}">${esc(s.word)}</text>
          ${circle(40, `fill="none" stroke="${ink}" stroke-width="2"`)}</g>
        ${circle(38, `fill="#0a0a0c"`)}
        <text x="200" y="268" text-anchor="middle" font-family="${F.mono}" font-size="9" fill="${ink}" opacity=".85" letter-spacing="4">ERR ${esc(s.code)}</text>`;
    },
  },
  {
    id: 'swiss', name: 'Swiss', note: 'Grid, flush left, one red dot.',
    draw(s, u, rng) {
      const red = pick(s, { info: '#2355d6', warn: '#f29a00', fatal: '#e6301e', catch: '#6b2bff' });
      const ink = '#161616';
      const w = s.title.split(' ');
      const body = wrap(s.line, 18);
      return `${vinyl(u, { base: '#f4f2ee', hi: '#e9e6df', bands: false, rng })}
        ${circle(52, `fill="${red}"`)}
        <path d="M20 262H380M20 138H380" stroke="${ink}" stroke-width=".7"/>
        <text x="52" y="128" font-family="${F.black}" font-size="92" fill="${ink}" letter-spacing="-4">${esc(s.code)}</text>
        ${w.map((l, i) => `<text x="52" y="${288 + i * 23}" font-family="${F.archivo}" font-weight="800" font-size="${fit(l, 170, 22, 0.66)}" fill="${ink}">${esc(l)}</text>`).join('')}
        ${body.map((l, i) => `<text x="262" y="${282 + i * 11}" font-family="${F.archivo}" font-size="8" fill="${ink}">${esc(l)}</text>`).join('')}
        <text x="262" y="160" font-family="${F.mono}" font-size="7" fill="${ink}">${esc(s.sev.toUpperCase())}</text>`;
    },
  },
  {
    id: 'pixel', name: '8-bit', note: 'A record from a cartridge, ten pixels at a time.',
    sheen: false,
    draw(s, u, rng) {
      const lab = pick(s, ACC);
      const groups = {};
      const add = (c, x, y) => (groups[c] = (groups[c] || '') + `M${x} ${y}h10v10h-10z`);
      for (let y = 0; y < 400; y += 10) for (let x = 0; x < 400; x += 10) {
        const d = Math.hypot(x + 5 - C, y + 5 - C);
        if (d > R) continue;
        if (d < 52) add((x + y) % 20 ? lab : mix(lab, '#000000', 0.15), x, y);
        else if (d > 186) add('#33334a', x, y);
        else add(rng() < 0.03 ? '#4a4a66' : Math.floor(d / 14) % 2 ? '#1b1b26' : '#23232f', x, y);
      }
      const paths = Object.entries(groups).map(([c, d]) => `<path d="${d}" fill="${c}"/>`).join('');
      const fs = fit(s.word, 300, 38, 0.86);
      return `${paths}
        <g font-family="${F.pixel}" text-anchor="middle" font-weight="700"><text x="204" y="${n(204 + fs * 0.36)}" font-size="${fs}" fill="#000">${esc(s.word)}</text><text x="200" y="${n(200 + fs * 0.36)}" font-size="${fs}" fill="#fff">${esc(s.word)}</text>
          <text x="200" y="112" font-size="12" fill="${lab}">ERR ${esc(s.code)}</text><text x="200" y="300" font-size="10" fill="#fff" font-weight="400">PRESS ▶ TO RETRY</text></g>`;
    },
  },
  {
    id: 'barcode', name: 'Radial barcode', note: 'The error, scannable in a ring.',
    draw(s, u, rng) {
      const lab = pick(s, { info: '#1b1b1b', warn: '#1b1b1b', fatal: '#d72a1e', catch: '#1b1b1b' });
      const acc = pick(s, ACC);
      let bars = '', a = 0;
      const wedge = (a0, a1, r0, r1) => {
        const [x0, y0] = pt(r1, a0), [x1, y1] = pt(r1, a1), [x2, y2] = pt(r0, a1), [x3, y3] = pt(r0, a0);
        return `M${x0} ${y0}A${r1} ${r1} 0 0 1 ${x1} ${y1}L${x2} ${y2}A${r0} ${r0} 0 0 0 ${x3} ${y3}Z`;
      };
      let on = true;
      while (a < 356) {
        const w = 0.6 + Math.floor(rng() * 4) * 0.8;
        if (on) bars += wedge(a - 90, a - 90 + w, 112, 182);
        a += w; on = !on;
      }
      return `${vinyl(u, { base: '#efe9dc', hi: '#e2dbcc', bands: false, rng })}<path d="${bars}" fill="#161616"/>
        ${circle(74, `fill="${lab}"`)}
        ${arcText(u + 'b', 102, `0 ${s.code.replace('??', '99')}4170 ${s.code.replace('??', '99')}${Math.floor(rng() * 9e4 + 1e4)} 7`, { at: 'bottom', size: 7, font: F.mono, fill: '#161616', ls: 2.2 })}
        <text x="200" y="182" text-anchor="middle" font-family="${F.mono}" font-size="8" fill="${acc}" letter-spacing="3">ERR</text>
        <text x="200" y="216" text-anchor="middle" font-family="${F.black}" font-size="30" fill="#fff">${esc(s.code)}</text>
        <text x="200" y="240" text-anchor="middle" font-family="${F.archivo}" font-weight="600" font-size="${fit(s.title, 90, 7, 0.68)}" fill="#fff" letter-spacing="1">${esc(s.title)}</text>`;
    },
  },
  {
    id: 'sunburst', name: 'Sunburst', note: 'Seventies rays with a serif in the middle.',
    sheen: false,
    draw(s, u, rng) {
      const [a, b] = pick(s, { info: ['#f7c948', '#f29e4c'], warn: ['#ff7a00', '#ffb000'], fatal: ['#e63946', '#ff8fa3'], catch: ['#7bff4d', '#3dd6ff'] });
      let rays = '';
      for (let i = 0; i < 24; i++) {
        const [x0, y0] = pt(R, i * 15), [x1, y1] = pt(R, i * 15 + 15);
        rays += `<path d="M200 200L${x0} ${y0}A${R} ${R} 0 0 1 ${x1} ${y1}Z" fill="${i % 2 ? a : b}"/>`;
      }
      const fs = fit(s.word.toLowerCase(), 150, 46, 0.48);
      return `${rays}${circle(R, `fill="none" stroke="#2b1a10" stroke-width="3" stroke-opacity=".25"`)}${circle(170, `fill="none" stroke="#fff4e0" stroke-width="2"`)}
        ${circle(86, `fill="#fff4e0"`)}${circle(80, `fill="none" stroke="#2b1a10" stroke-width=".8"`)}
        <text x="200" y="${n(190 + fs * 0.2)}" text-anchor="middle" font-family="${F.serif}" font-style="italic" font-size="${fs}" fill="#2b1a10">${esc(s.word.toLowerCase())}</text>
        <text x="200" y="232" text-anchor="middle" font-family="${F.archivo}" font-weight="600" font-size="${fit(s.title, 110, 7, 0.68)}" letter-spacing="2" fill="#2b1a10">${esc(s.title)}</text>
        <text x="200" y="248" text-anchor="middle" font-family="${F.serif}" font-size="9" fill="#2b1a10">No. ${esc(s.code)}</text>`;
    },
  },
  {
    id: 'terminal', name: 'Terminal', note: 'The groove is the log, spiralling into the label.',
    sheen: false,
    draw(s, u) {
      const ink = pick(s, { info: '#39ff88', warn: '#ffb000', fatal: '#ff4d4d', catch: '#c8ff2e' });
      const r0 = 186, r1 = 58, gap = 9.5;
      const turns = (r0 - r1) / gap, tMax = turns * 2 * Math.PI;
      let d = '';
      for (let t = 0; t <= tMax; t += 0.06) {
        const r = r0 - gap * t / (2 * Math.PI);
        const [x, y] = [n(C + r * Math.cos(t - Math.PI / 2)), n(C + r * Math.sin(t - Math.PI / 2))];
        d += (d ? 'L' : 'M') + x + ' ' + y;
      }
      const log = playing(s) ? `[ok] playing: ${s.line.toLowerCase()} — ${s.hint} — ` : `[err ${s.code}] ${s.id}: ${s.line.toLowerCase()} — ${s.hint} — retrying… `;
      return `<defs><path id="${u}sp" d="${d}" fill="none"/>
          <radialGradient id="${u}fd" cx="200" cy="200" r="196" gradientUnits="userSpaceOnUse"><stop offset=".3" stop-color="${ink}" stop-opacity=".45"/><stop offset="1" stop-color="${ink}"/></radialGradient></defs>
        ${circle(R, `fill="#050806"`)}
        <text font-family="${F.mono}" font-size="7.2" fill="url(#${u}fd)"><textPath href="#${u}sp">${esc(log.repeat(40))}</textPath></text>
        ${circle(50, `fill="#050806" stroke="${ink}" stroke-opacity=".4"`)}
        <text x="176" y="186" font-family="${F.mono}" font-size="10" fill="${ink}">&gt; ${playing(s) ? 'play' : 'err'}</text>
        <text x="176" y="224" font-family="${F.mono}" font-size="10" fill="${ink}">${esc(s.code)}<tspan opacity=".8">_</tspan></text>`;
    },
  },
  {
    id: 'stamp', name: 'Rubber stamp', note: 'Pressed, labelled, and rejected at the plant.',
    draw(s, u, rng) {
      const ink = pick(s, { info: '#3b6cff', warn: '#ff9f1c', fatal: '#e2262e', catch: '#b4ff2e' });
      const fs = fit(s.word, 250, 56, 0.82);
      const w = s.title.split(' ');
      return `<defs><filter id="${u}d" x="0" y="0" width="100%" height="100%"><feTurbulence type="fractalNoise" baseFrequency=".75" numOctaves="2" seed="${Math.floor(rng() * 99)}" result="n"/>
          <feColorMatrix in="n" type="matrix" values="0 0 0 0 1  0 0 0 0 1  0 0 0 0 1  0 0 0 -2.4 1.75" result="m"/><feComposite in="SourceGraphic" in2="m" operator="in"/></filter></defs>
        ${vinyl(u, { base: '#121212', rng })}${circle(62, `fill="#efe7d6"`)}
        ${w.map((l, i) => `<text x="200" y="${178 + i * 16 + (w.length === 1 ? 8 : 0)}" text-anchor="middle" font-family="${F.archivo}" font-weight="800" font-size="${fit(l, 84, 14, 0.7)}" fill="#1a1a1a">${esc(l)}</text>`).join('')}
        <text x="200" y="236" text-anchor="middle" font-family="${F.mono}" font-size="7" fill="#555" letter-spacing="2">33⅓ · ERR ${esc(s.code)}</text>
        <g transform="rotate(-16 200 200)" filter="url(#${u}d)" opacity=".92">
          <rect x="62" y="150" width="276" height="100" rx="10" fill="none" stroke="${ink}" stroke-width="5"/><rect x="72" y="160" width="256" height="80" rx="6" fill="none" stroke="${ink}" stroke-width="1.5"/>
          <text x="200" y="${n(208 + fs * 0.3)}" text-anchor="middle" font-family="${F.black}" font-size="${fs}" fill="${ink}">${esc(s.word)}</text>
          <text x="200" y="178" text-anchor="middle" font-family="${F.mono}" font-weight="700" font-size="9" letter-spacing="4" fill="${ink}">VOID · ERR ${esc(s.code)}</text></g>`;
    },
  },
  {
    id: 'minimal', name: 'Minimal', note: 'Black on black, one scratch, one sentence.',
    draw(s, u, rng) {
      const acc = pick(s, ACC);
      const a = -40 + rng() * 80;
      const [x0, y0] = pt(188, a), [x1, y1] = pt(120, a + 70), [cx, cy] = pt(190, a + 40);
      return `${vinyl(u, { base: '#0e0e0e', hi: '#151515', rng })}
        <path d="M${x0} ${y0}Q${cx} ${cy} ${x1} ${y1}" fill="none" stroke="#fff" stroke-opacity=".5" stroke-width=".7"/>
        <path d="M${x0 - 2} ${y0 + 2}Q${cx - 3} ${cy} ${x1 - 1} ${y1 + 3}" fill="none" stroke="#fff" stroke-opacity=".18" stroke-width=".5"/>
        ${circle(52, `fill="#0e0e0e" stroke="#2c2c2c"`)}
        ${arcText(u + 't', 66, s.line.toLowerCase(), { size: fit(s.line, 190, 11, 0.42), font: F.serif, fill: '#d9d2c2', extra: 'font-style="italic"' })}
        <text x="200" y="232" text-anchor="middle" font-family="${F.mono}" font-size="8" fill="#6d6d6d" letter-spacing="3">${esc(s.code)}</text>
        ${circle(2.6, `fill="${acc}" transform="translate(${n(pt(30, -90)[0] - 200)} ${n(pt(30, -90)[1] - 200)})"`)}`;
    },
  },
  {
    id: 'signage', name: 'Road sign', note: 'Read from across the room: info, warning, no entry, unknown.',
    draw(s, u, rng) {
      const g = `<defs><radialGradient id="${u}g" cx="200" cy="200" r="2.4" gradientUnits="userSpaceOnUse" spreadMethod="repeat"><stop offset="0" stop-color="#000" stop-opacity="0"/><stop offset=".5" stop-color="#000" stop-opacity=".07"/><stop offset="1" stop-color="#000" stop-opacity="0"/></radialGradient></defs>`;
      const sign = {
        info: ['#1d5fc4', '#fff', `${circle(14, 'fill="#fff" transform="translate(0 -62)"')}<rect x="186" y="164" width="28" height="92" rx="4" fill="#fff"/>`],
        warn: ['#f5f1e6', '#111', `<path d="M${pt(126, -90).join(' ')}L${pt(126, 30).join(' ')}L${pt(126, 150).join(' ')}Z" fill="#fff" stroke="#d8262f" stroke-width="18" stroke-linejoin="round"/><rect x="192" y="140" width="16" height="64" rx="4" fill="#111"/>${circle(9, 'fill="#111" transform="translate(0 30)"')}`],
        fatal: ['#d81e2b', '#fff', `<rect x="84" y="182" width="232" height="36" rx="6" fill="#fff"/>`],
        ok: ['#1f9d55', '#fff', `<path d="M168 140L262 200L168 260Z" fill="#fff" stroke="#fff" stroke-width="10" stroke-linejoin="round"/>`],
        catch: ['#ffcc00', '#111', `<rect x="122" y="122" width="156" height="156" rx="8" fill="none" stroke="#111" stroke-width="8" transform="rotate(45 200 200)"/><text x="200" y="240" text-anchor="middle" font-family="${F.black}" font-size="110" fill="#111">?</text>`],
      };
      const [bg, ink, mark] = sign[s.sev] ?? sign.info;
      const ring = s.sev === 'info' || s.sev === 'ok' ? circle(176, 'fill="none" stroke="#fff" stroke-width="5"') : s.sev === 'warn' ? circle(180, 'fill="none" stroke="#111" stroke-width="2"') : circle(178, `fill="none" stroke="${ink}" stroke-width="3"`);
      return `${g}${circle(R, `fill="${bg}"`)}${circle(R, `fill="url(#${u}g)"`)}${ring}${mark}
        ${arcText(u + 't', 160, s.title, { size: fit(s.title, 300, 24, 0.5), font: F.shoulders, fill: ink, ls: 3, weight: 900 })}
        ${arcText(u + 'b', 160, playing(s) ? 'ON AIR' : `ERR ${s.code}`, { at: 'bottom', size: 20, font: F.shoulders, fill: ink, ls: 5, weight: 900 })}`;
    },
  },
  {
    id: 'liner', name: 'Liner notes', note: 'The failure, told gently, in a serif.',
    draw(s, u, rng) {
      const ink = '#2a241c';
      const acc = pick(s, { info: '#2f6fd6', warn: '#c26a00', fatal: '#b8281d', catch: '#6a2ad1' });
      const lines = wrap(s.line + '.', 26);
      const t = s.title.charAt(0) + s.title.slice(1).toLowerCase();
      return `${vinyl(u, { base: '#efe6d2', hi: '#e3d9c3', bands: false, rng })}
        <text x="200" y="104" text-anchor="middle" font-family="${F.serif}" font-style="italic" font-size="13" fill="${acc}">Liner notes, side B</text>
        <text x="200" y="154" text-anchor="middle" font-family="${F.serif}" font-size="${fit(t, 290, 42, 0.44)}" fill="${ink}">${esc(t)}</text>
        <path d="M168 174H192M208 174H232" stroke="${ink}" stroke-width=".7"/><rect x="196" y="170" width="8" height="8" transform="rotate(45 200 174)" fill="${acc}"/>
        ${lines.map((l, i) => `<text x="200" y="${236 + i * 19}" text-anchor="middle" font-family="${F.serif}" font-style="italic" font-size="16" fill="${ink}">${esc(l)}</text>`).join('')}
        <text x="200" y="${248 + lines.length * 19 + 8}" text-anchor="middle" font-family="${F.archivo}" font-weight="600" font-size="7" letter-spacing="3" fill="${ink}">— NO. ${esc(s.code)} —</text>`;
    },
  },
  {
    id: 'unbounded', name: 'Wide', note: 'Extended type pushed right to the rim.',
    draw(s, u, rng) {
      const [bg, ink, lab] = pick(s, { info: ['#d9ecff', '#0e2a4a', '#0e2a4a'], warn: ['#ffe6b8', '#3a1d00', '#ff8a00'], fatal: ['#ffd9d2', '#4a0c06', '#e8301c'], catch: ['#eaffc2', '#1f2b00', '#1f2b00'] });
      const w = [s.word, s.word, s.word];
      return `${vinyl(u, { base: bg, hi: mix(bg, '#000000', 0.05), bands: false, rng })}
        ${w.map((l, i) => `<text x="200" y="${[118, 214, 310][i]}" text-anchor="middle" font-family="${F.unb}" font-weight="800" font-size="56" fill="${ink}" opacity="${[0.25, 1, 0.25][i]}" textLength="${[300, 360, 300][i]}" lengthAdjust="spacingAndGlyphs">${esc(l)}</text>`).join('')}
        ${circle(30, `fill="${lab}"`)}
        ${arcText(u + 'b', 178, playing(s) ? `33⅓ RPM — ${s.title}` : `ERR ${s.code} — ${s.title}`, { at: 'bottom', size: 8, font: F.mono, fill: ink, ls: 3, weight: 700 })}`;
    },
  },
];

/** One record, as a standalone SVG string. The record spins inside `.spin`; the light on it stays put. */
export function record(state, style, uid, P) {
  const u = `${uid}${style.id.slice(0, 3)}${state.id.slice(0, 3)}`.replace(/[^a-z0-9]/gi, '');
  const rng = rngFor(style.id + (style.render ? '' : state.id));
  const body = style.render ? style.render(P || style.params(state), state, u, rng) : style.draw(state, u, rng);
  const sheen = style.sheen === false ? '' : (() => {
    const w = (a) => { const [x0, y0] = pt(R, a - 11), [x1, y1] = pt(R, a + 11); return `M200 200L${x0} ${y0}A${R} ${R} 0 0 1 ${x1} ${y1}Z`; };
    return `<defs><radialGradient id="${u}sh" cx="200" cy="200" r="196" gradientUnits="userSpaceOnUse"><stop offset=".25" stop-color="#fff" stop-opacity="0"/><stop offset="1" stop-color="#fff" stop-opacity=".09"/></radialGradient></defs>
      <path d="${w(-135)}${w(45)}" fill="url(#${u}sh)"/>`;
  })();
  return `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 400" role="img" aria-label="${esc(style.name)} record for ${esc(state.title.toLowerCase())}">
    <g class="spin">${body}</g>
    <g class="still" pointer-events="none">${sheen}${circle(4.2, 'fill="#0a0a0a"')}${circle(4.2, 'fill="none" stroke="#fff" stroke-opacity=".15" stroke-width=".6"')}</g></svg>`;
}
