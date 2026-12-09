// Renders every kept dream's record, in every state, to the WebP rasters the app samples:
//   assets/records/<style>/<state>.webp   (512 px square, the disc centred, transparent outside it)
// The records are SVG with web fonts, which only a browser draws faithfully, so this drives Google Chrome
// through playwright-core. Run after build.mjs:
//   npm i --prefix /tmp/pw playwright-core && PW=/tmp/pw/node_modules/playwright-core/index.mjs node docs/error-textures/raster.mjs
// ONLY=playing (a comma-separated list of states) redraws just those and leaves every other record as it is.
import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const { chromium } = await import(process.env.PW || 'playwright-core');
const CHROME = process.env.CHROME || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
const SIZE = 512;

const browser = await chromium.launch({ executablePath: CHROME, headless: true });
const page = await browser.newPage();
await page.goto(pathToFileURL(join(here, 'dream.html')).href);
await page.waitForFunction(() => typeof rasterSVG === 'function');
const out = join(here, '../../assets/records');
const only = process.env.ONLY ? process.env.ONLY.split(',') : null;
if (!only) rmSync(out, { recursive: true, force: true });
let n = 0, bytes = 0;
const jobs = (await page.evaluate(() => DREAMS.map(d => d.id).flatMap(id => SEQ.map(s => [id, s.id]))))
  .filter(([, state]) => !only || only.includes(state));
for (const [style, state] of jobs) {
  const b64 = await page.evaluate(async ([style, state, size]) => {
    const svg = await rasterSVG(BY_ID[style].style, SEQ.find(s => s.id === state));
    const url = URL.createObjectURL(new Blob([svg], { type: 'image/svg+xml' }));
    const img = new Image(); img.src = url; await img.decode();
    const c = document.createElement('canvas'); c.width = c.height = size;
    c.getContext('2d').drawImage(img, 0, 0, size, size);
    URL.revokeObjectURL(url);
    return c.toDataURL('image/webp', 0.8).split(',')[1];
  }, [style, state, SIZE]);
  const buf = Buffer.from(b64, 'base64');
  mkdirSync(join(out, style), { recursive: true });
  writeFileSync(join(out, style, `${state}.webp`), buf);
  n++; bytes += buf.length;
}
await browser.close();
console.log(`${n} records, ${(bytes / 1e6).toFixed(1)} MB in assets/records`);
