// Run the site's physics probe (site/src/assets/physics*.js, glpool.js) under harness stacks, locally.
//   node physics/run.mjs [--stacks a,b] [--n 3]
import http from 'node:http';
import { readFileSync } from 'node:fs';
import { CHROME, HEADLESS_SHELL } from '../common.mjs';
import { STACKS, openStack } from '../lib/stacks.mjs';
const args = process.argv.slice(2);
const opt = (k, d) => (args.includes(`--${k}`) ? args[args.indexOf(`--${k}`) + 1] : d);
const names = opt('stacks', 'playwright-headless-shell,playwright-new-headless,playwright-extra-stealth,patchright-both-realms').split(',');
const n = Number(opt('n', 3));
const assets = new URL('../../../site/src/assets/', import.meta.url);
const srv = http.createServer((q, r) => {
  if (q.url.startsWith('/assets/')) {
    r.setHeader('content-type', 'text/javascript');
    return r.end(readFileSync(new URL(q.url.slice('/assets/'.length).split('?')[0], assets)));
  }
  r.setHeader('content-type', 'text/html');
  r.end('<!doctype html><title>p</title><script type="module" src="/assets/physics.js"></script>');
}).listen(0);
await new Promise((r) => srv.on('listening', r));
for (const name of names) {
  if (!STACKS[name]) { console.error('unknown stack', name); continue; }
  for (let i = 0; i < n; i++) {
    const s = await openStack(name, { chrome: CHROME, headlessShell: HEADLESS_SHELL });
    try {
      await s.page.goto(`http://127.0.0.1:${srv.address().port}/`);
      const res = await s.page.evaluate(() => window.detomatePhysics());
      console.log(JSON.stringify({ stack: name, i, ...res }));
    } catch (e) { console.log(JSON.stringify({ stack: name, i, error: e.message.split('\n')[0] })); }
    await s.close();
  }
}
srv.close();
