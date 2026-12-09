// Builds the galleries, the texture files and the shaders (the galleries and svg/ aren't checked in):
//   index.html      the gallery, one self-contained page (open it straight from disk)
//   dream.html      Dream pressings: the best record of each style as a live shader, to keep or cut
//   svg/            every record as a standalone SVG, named err-<code>-<state>-<style>.svg
//   crates/overlay-gpu/shaders/dream/   every kept dream shader as GLSL 450 for the app's renderer
//   crates/overlay-draw/src/scene/dream/styles.rs   the same list for the app
// Run: node docs/error-textures/build.mjs
import { readFileSync, writeFileSync, mkdirSync, rmSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { spawnSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import { STATES, STYLES, PLAYING, ACC, FONTS_URL, record } from './textures.js';
import { MORE_STYLES } from './more.js';
import { MORPH_STYLES, TRANSITIONS } from './morph.js';
import { DREAMS, STUDIO, GPU_HEAD, PRELUDE, GPU_MAIN, shaderFor } from './dream.js';

const here = dirname(fileURLToPath(import.meta.url));
const ALL = [...STYLES, ...MORE_STYLES, ...MORPH_STYLES];
const ids = new Set();
for (const s of ALL) { if (ids.has(s.id)) throw new Error(`duplicate style id ${s.id}`); ids.add(s.id); }
const stray = DREAMS.filter(d => !ids.has(d.id)).map(d => d.id);
if (stray.length) throw new Error(`dream for an unknown style: ${stray.join(', ')}`);

// The modules, in dependency order, as one classic script: drop the import lines and the export keywords.
const bundle = files => files
  .map(f => readFileSync(join(here, f), 'utf8').replace(/^import [^;]+;\n/gm, '').replace(/^export /gm, ''))
  .join('\n');
const excali = readFileSync(join(here, '../../assets/fonts/Excalifont-Regular.ttf')).toString('base64');
const page = (tpl, out, files) => {
  const html = readFileSync(join(here, tpl), 'utf8').replaceAll('/*EXCALI*/', excali).replace('/*TEXTURES*/', () => bundle(files));
  writeFileSync(join(here, out), html);
};
page('page.html', 'index.html', ['textures.js', 'more.js', 'morph.js']);
page('dream-page.html', 'dream.html', ['textures.js', 'more.js', 'morph.js', 'dream.js']);

const out = join(here, 'svg');
rmSync(out, { recursive: true, force: true });
mkdirSync(out);
const fonts = `<style>@import url('${FONTS_URL.replace(/&/g, '&amp;')}');</style>`;
for (const st of STATES) for (const sy of ALL) {
  const svg = record(st, sy, 'x').replace('<g class="spin">', `${fonts}<g class="spin">`);
  writeFileSync(join(out, `err-${st.code === '??' ? 'xx' : st.code}-${st.id}-${sy.id}.svg`), svg);
}

// Shaders: the app's copy of each kept dream goes into overlay-gpu, which compiles them (build.rs); the
// page's copy is only checked here. Both are compiled when glslangValidator is installed.
const repo = join(here, '../..');
const gpuDir = join(repo, 'crates/overlay-gpu/shaders/dream');
rmSync(gpuDir, { recursive: true, force: true });
mkdirSync(gpuDir, { recursive: true });
rmSync(join(here, 'shaders'), { recursive: true, force: true });
const tmp = join(tmpdir(), 'dream-shaders');
mkdirSync(tmp, { recursive: true });
const hasGlslang = spawnSync('glslangValidator', ['--version']).status === 0;
const failed = [];
for (const d of DREAMS) writeFileSync(join(gpuDir, `${d.id}.frag`), shaderFor(d, 'gpu'));
writeFileSync(join(gpuDir, 'prologue.glsl'), GPU_HEAD + PRELUDE);
writeFileSync(join(gpuDir, 'epilogue.glsl'), GPU_MAIN);
// The pipelines are made in this order, so the app finds a style's by its place here.
writeFileSync(join(gpuDir, 'ORDER'), DREAMS.map(d => d.id).join('\n') + '\n');
if (hasGlslang) for (const d of [...DREAMS, STUDIO]) {
  const es = join(tmp, `${d.id}.frag`);
  writeFileSync(es, shaderFor(d, 'gl'));
  const runs = [[es]];
  if (d !== STUDIO) runs.push(['-V', '--target-env', 'vulkan1.2', '-o', join(tmp, `${d.id}.spv`), join(gpuDir, `${d.id}.frag`)]);
  for (const args of runs) {
    const r = spawnSync('glslangValidator', args, { encoding: 'utf8' });
    if (r.status) failed.push(`${d.id}:\n${r.stdout}`);
  }
}
if (failed.length) { console.error(failed.join('\n')); process.exit(1); }

// The same list for the app: which styles there are, and each state's colour.
const rgb = h => [1, 3, 5].map(i => (parseInt(h.slice(i, i + 2), 16) / 255).toFixed(3));
const rs = s => JSON.stringify(s);
const styles = DREAMS.map(d => {
  const st = ALL.find(s => s.id === d.id);
  return `    DreamStyle { id: ${rs(d.id)}, name: ${rs(st.name)}, dream: ${rs(d.dream)}, transition: ${d.tr}, spin: ${Number(d.spin).toFixed(2)}, state: ${rs(d.state)} },`;
}).join('\n');
const rasters = DREAMS.map(d => `    (${rs(d.id)}, webps!(${rs(d.id)})),`).join('\n');
const states = [PLAYING, ...STATES].map(s =>
  `    DreamState { id: ${rs(s.id)}, code: ${rs(s.code)}, title: ${rs(s.title)}, accent: [${rgb(ACC[s.sev]).join(', ')}] },`).join('\n');
const webps = [PLAYING, ...STATES].map(s =>
  `        include_bytes!(concat!("../../../../../assets/records/", $style, "/${s.id}.webp")),`).join('\n');
writeFileSync(join(repo, 'crates/overlay-draw/src/scene/dream/styles.rs'), `//! Generated from docs/error-textures/dream.js by build.mjs. Edit that, then run it.

use super::{DreamState, DreamStyle};

/// The kept dream pressings, in the order overlay-gpu makes their pipelines.
pub static STYLES: &[DreamStyle] = &[
${styles}
];

/// Every state a record can show: playing, then each error in turn.
pub static STATES: &[DreamState] = &[
${states}
];

/// A style's WebPs (\`assets/records\`, made by raster.mjs), one per entry of \`STATES\`, in that order.
macro_rules! webps {
    ($style:literal) => {
        [
${webps}
        ]
    };
}

static RECORDS: &[(&str, [&[u8]; ${STATES.length + 1}])] = &[
${rasters}
];

/// A style's record in a state, as WebP.
pub(super) fn raster(style: &str, state: &str) -> Option<&'static [u8]> {
    let (_, files) = RECORDS.iter().find(|(id, _)| *id == style)?;
    Some(files[STATES.iter().position(|s| s.id == state)?])
}
`);

console.log(`${STATES.length} states × ${ALL.length} styles = ${STATES.length * ALL.length} records, ${TRANSITIONS.length} transitions`);
console.log(`${DREAMS.length} dream shaders written to overlay-gpu${hasGlslang ? ', all compile for WebGL2 and to SPIR-V' : ' (glslangValidator not found, not compiled)'}`);
