// Renders the first-run intro's layers (crates/oxy-app/assets/intro) from the icon's point clouds.
//   node render-intro-layers.js DATA_DIR OUT_DIR
// DATA_DIR holds three.min.js (r132), meadow.bin, tree.bin, bird.bin and mantis.bin (the studio's point clouds, the
// same data as icon-scene.html). Needs puppeteer-core and Chrome; software WebGL is enough
// (--use-angle=swiftshader). Then: python3 encode-intro-layers.py OUT_DIR ../../../crates/oxy-app/assets/intro
const puppeteer = require('puppeteer-core');
const fs = require('fs'), path = require('path');
(async () => {
  const [data, out] = process.argv.slice(2);
  const page = path.join(__dirname, 'intro-layers.html');
  const b = await puppeteer.launch({
    executablePath: process.env.CHROME || '/usr/bin/google-chrome',
    args: ['--no-sandbox', '--use-gl=angle', '--use-angle=swiftshader', '--enable-unsafe-swiftshader'],
  });
  for (const layer of ['tree', 'meadow', 'bloom', 'bird', 'bfly_a', 'bfly_b']) {
    const p = await b.newPage();
    await p.setViewport({ width: 1536, height: 1024 });
    await p.setRequestInterception(true);
    p.on('request', r => {
      const u = new URL(r.url());
      const f = u.pathname === '/layers.html' ? page : path.join(data, path.basename(u.pathname));
      if (u.host === 'local' && fs.existsSync(f)) {
        const type = f.endsWith('.html') ? 'text/html' : f.endsWith('.js') ? 'application/javascript' : 'application/octet-stream';
        return r.respond({ status: 200, contentType: type, body: fs.readFileSync(f) });
      }
      r.abort();
    });
    await p.goto(`http://local/layers.html?w=1536&h=1024&layer=${layer}`);
    await p.waitForFunction('window.DONE', { timeout: 180000 });
    await p.screenshot({ path: path.join(out, layer + '.png'), omitBackground: true });
    await p.close();
    console.log('rendered', layer);
  }
  await b.close();
})();
