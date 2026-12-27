// Takes pictures of the page: node dev/shot.mjs <url> <out.png> [width] [height] [wait ms] [steps.mjs]
// steps.mjs may export default async (page) => {...}, run before the picture.
import puppeteer from 'puppeteer-core';
import { pathToFileURL } from 'node:url';
import { resolve } from 'node:path';

const [url, out, width = 1600, height = 900, wait = 4000, steps] = process.argv.slice(2);
// SHOT_CHROME names a Chrome to use instead of Firefox, where there is no display.
const chrome = process.env.SHOT_CHROME;
const browser = await puppeteer.launch(chrome ? {
  executablePath: chrome,
  headless: true,
  args: ['--no-sandbox', '--use-angle=gl-egl', '--ignore-gpu-blocklist'],
} : {
  browser: 'firefox',
  executablePath: '/usr/bin/firefox',
  headless: true,
  extraPrefsFirefox: { 'webgl.force-enabled': true },
});
try {
  const page = await browser.newPage();
  page.on('console', (m) => console.log(`[${m.type()}]`, m.text()));
  page.on('pageerror', (e) => console.log('[pageerror]', e.message));
  const scale = Number(process.env.SHOT_SCALE) || 1;
  await page.setViewport({ width: +width, height: +height, deviceScaleFactor: scale });
  await page.goto(url, { waitUntil: 'load' });
  await new Promise((r) => setTimeout(r, +wait));
  if (steps) await (await import(pathToFileURL(resolve(steps)))).default(page);
  await page.screenshot({ path: out });
} finally {
  await browser.close();
}
