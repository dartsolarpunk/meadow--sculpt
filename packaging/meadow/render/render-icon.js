#!/usr/bin/env node
// Renders the Meadow Sculpt icon masters from icon-render.html with headless Chrome (software WebGL is enough).
//
//   NODE_PATH=<dir with puppeteer-core and three> node packaging/meadow/render/render-icon.js [chrome]
//
// Writes packaging/meadow/render/masters/{full,fg,bg}.png at 2048 px; packaging/meadow/make-icon.py downsamples them
// into every icon size and Android asset.
const http = require('http');
const fs = require('fs');
const path = require('path');
const puppeteer = require('puppeteer-core');

const here = __dirname;
const threeDir = path.dirname(require.resolve('three/package.json'));
const chrome = process.argv[2] || '/usr/bin/google-chrome';
const out = path.join(here, 'masters');
fs.mkdirSync(out, { recursive: true });

const types = { '.html': 'text/html', '.js': 'text/javascript' };
const server = http.createServer((req, res) => {
  const url = decodeURIComponent(req.url.split('?')[0]);
  const file = url.startsWith('/three/') ? path.join(threeDir, url.slice(7)) : path.join(here, url);
  const root = url.startsWith('/three/') ? threeDir : here;
  if (!path.resolve(file).startsWith(root) || !fs.existsSync(file)) { res.writeHead(404); res.end(); return; }
  res.writeHead(200, { 'Content-Type': types[path.extname(file)] || 'application/octet-stream' });
  fs.createReadStream(file).pipe(res);
});

(async () => {
  await new Promise(r => server.listen(0, '127.0.0.1', r));
  const port = server.address().port;
  const browser = await puppeteer.launch({
    executablePath: chrome, headless: 'new',
    args: ['--use-angle=swiftshader', '--enable-unsafe-swiftshader', '--ignore-gpu-blocklist', '--no-sandbox', '--no-proxy-server'],
  });
  try {
    for (const layer of ['full', 'fg', 'bg']) {
      const page = await browser.newPage();
      page.on('console', m => console.log(`[${layer}]`, m.text()));
      page.on('pageerror', e => console.error(`[${layer}] error`, e.message));
      await page.setViewport({ width: 2048, height: 2048 });
      await page.goto(`http://127.0.0.1:${port}/icon-render.html?layer=${layer}&size=2048`, { waitUntil: 'domcontentloaded', timeout: 0 });
      await page.waitForFunction('window.RENDER_DONE === true', { timeout: 600000, polling: 500 });
      const data = await page.evaluate(() => document.querySelector('canvas').toDataURL('image/png'));
      fs.writeFileSync(path.join(out, `${layer}.png`), Buffer.from(data.split(',')[1], 'base64'));
      console.log('rendered', layer);
      await page.close();
    }
  } finally {
    await browser.close();
    server.close();
  }
})();
