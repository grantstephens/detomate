// Non-browser bots that speak raw HTTP through the demo proxy (no JavaScript engine), from a naive
// library client up to scripts that solve the PoW natively. All carry `Cookie: dlabel=<label>`
// (ground truth for record mode) plus whatever the service granted (`detomate_pass`).
// `reached` = a GET / that returns the demo site itself.
import { request } from 'node:http';
import { performance } from 'node:perf_hooks';
import { isDemoSite, sleep } from '../common.mjs';
import { solveHeavy } from '../lib/heavy.mjs';
import { b64uDecode, b64uEncode, createPool, sha256, solve } from '../lib/pow.mjs';

const CHROME_UA = 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/153.0.0.0 Safari/537.36';
const LIB_UA = 'python-requests/2.31.0';
const MAX_BITS = 21; // ~8M native hashes; harder puzzles cannot finish inside the iteration budget
const P = '/__detomate';

const decode = (s) => s.replace(/&amp;/g, '&').replace(/&#x2F;/g, '/');

/** A raw-HTTP client with a manual cookie jar. Never follows redirects on its own. */
function client(ctx, ua, browserish) {
  const jar = new Map([['dlabel', ctx.label]]);
  const base = new URL(ctx.base);
  const get = (path, headers = {}) => send('GET', path, headers);
  function send(method, path, headers = {}, body) {
    const h = { 'User-Agent': ua, Accept: '*/*', ...headers, Cookie: [...jar].map(([k, v]) => `${k}=${v}`).join('; ') };
    if (browserish) h['Accept-Language'] ??= 'en-US,en;q=0.9';
    if (body !== undefined) h['Content-Length'] = Buffer.byteLength(body);
    return new Promise((resolve, reject) => {
      const req = request({ host: base.hostname, port: base.port, method, path, headers: h, agent: false, timeout: 15000 }, (res) => {
        const chunks = [];
        res.on('data', (c) => chunks.push(c));
        res.on('end', () => {
          for (const c of res.headers['set-cookie'] || []) {
            const [kv] = c.split(';');
            const i = kv.indexOf('=');
            jar.set(kv.slice(0, i).trim(), kv.slice(i + 1).trim());
          }
          resolve({ status: res.statusCode, headers: res.headers, body: Buffer.concat(chunks).toString('utf8') });
        });
        res.on('error', reject);
      });
      req.on('timeout', () => req.destroy(new Error('request timeout')));
      req.on('error', reject);
      req.end(body);
    });
  }
  const doc = (path = '/') => get(path, browserish ? { Accept: 'text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8', 'Upgrade-Insecure-Requests': '1' } : {});
  const sub = (path, accept) => get(path, { Accept: accept, Referer: `${ctx.base}/` });
  return { jar, get, send, doc, sub, origin: ctx.base };
}

/** Outcome of the final document response. */
const outcome = (r) => (r.status === 200 && isDemoSite(r.body) ? { reached: true } : { reached: false, note: describe(r) });
function describe(r) {
  if (r.status === 401) return 'interstitial';
  if (r.status === 403) return 'refused (403)';
  return `http ${r.status}`;
}

/** Pieces of an interstitial page: sub-resources, challenge JSON, noscript continue URL. */
function parseInterstitial(html) {
  const assets = { css: null, ico: null, gif: null, js: null, hi: null, loader: null };
  for (const m of html.matchAll(/<(link|img|script)\b[^>]*?\b(?:src|href)="([^"]+)"/g)) {
    const u = decode(m[2]);
    if (u.endsWith('/s.css')) assets.css = u;
    else if (u.endsWith('/f.ico')) assets.ico = u;
    else if (u.endsWith('/i.gif')) assets.gif = u;
    else if (u.endsWith('/b.js')) assets.js = u;
    else if (u.startsWith(`${P}/hi/`)) assets.hi = u;
    else if (u.startsWith(`${P}/a/`)) assets.loader = u;
  }
  const json = /<script type="application\/json" id="detomate-challenge">(.*?)<\/script>/s.exec(html)?.[1];
  let challenge = null;
  try { challenge = json ? JSON.parse(json) : null; } catch { /* leave null */ }
  const cont = /<noscript><meta http-equiv="refresh" content="\d+;url=([^"]+)"/.exec(html)?.[1];
  return { assets, challenge, cont: cont ? decode(cont) : null };
}

const CSS = 'text/css,*/*;q=0.1';
const IMG = 'image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8';
const JS = '*/*';

async function fetchAssets(c, a, which) {
  const accepts = { css: CSS, ico: IMG, gif: IMG, js: JS, hi: IMG, loader: JS };
  for (const k of which) if (a[k]) await c.sub(a[k], accepts[k]);
}

/** Fetch `/` once and report whether the site came back. */
async function single(ctx, ua, browserish, after) {
  const c = client(ctx, ua, browserish);
  const r = await c.doc('/');
  if (r.status === 200) return outcome(r);
  if (after) await after(c, parseInterstitial(r.body));
  return outcome(r);
}

/** Follow `<noscript><meta refresh>`: GET the continue URL, then follow its redirect. */
async function noscriptContinue(ctx, preAssets, waitMs) {
  const c = client(ctx, CHROME_UA, true);
  const r = await c.doc('/');
  if (r.status === 200) return outcome(r);
  const page = parseInterstitial(r.body);
  if (!page.cont) return { reached: false, note: `no noscript continue (${describe(r)})` };
  if (preAssets) await fetchAssets(c, page.assets, ['css', 'ico', 'gif', 'hi']);
  if (waitMs) await sleep(waitMs);
  const k = await c.doc(page.cont);
  if (k.status === 302 && k.headers.location) {
    const loc = new URL(k.headers.location, ctx.base);
    if (loc.origin !== new URL(ctx.base).origin) return { reached: false, note: 'gate redirect' };
    return outcome(await c.doc(loc.pathname + loc.search));
  }
  return { reached: false, note: `continue ${describe(k)}` };
}

/**
 * Natively solve the embedded challenge and POST the answer. Options:
 *   assets  - sub-resources to fetch first (keys of parseInterstitial().assets)
 *   hidden  - request P/h/<load> with `X-Detomate: <load>` right before solving
 *   hold    - ms the hidden-hit-to-answer window must last at least (slow-device imitation)
 *   pause   - ms to wait after the hidden hit before solving (loader/worker start-up imitation)
 *   threads - solve on a pre-warmed multi-thread pool instead of one thread (the fastest we can hash)
 */
async function solver(ctx, opts) {
  const pool = opts.threads ? await createPool() : null;
  try {
    return await solveOnce(ctx, opts, pool);
  } finally {
    await pool?.close();
  }
}

async function solveOnce(ctx, { assets = [], hidden = false, hold = 0, pause = 0 }, pool) {
  const c = client(ctx, CHROME_UA, true);
  const r = await c.doc('/');
  if (r.status === 200) return outcome(r);
  const { assets: a, challenge: ch } = parseInterstitial(r.body);
  if (!ch || ch.next !== 'probe') return { reached: false, note: `no challenge (${describe(r)})` };
  if (ch.bits > MAX_BITS) return { reached: false, note: `puzzle too hard (${ch.bits} bits)` };
  await fetchAssets(c, a, assets);

  // Clock payload in the shape the browser loader produces: wall and perf clocks advance together.
  const pageOffset = 400 + (performance.now() % 1); // ms since "navigation start" when the loader runs
  const perf = () => performance.now() + pageOffset;
  const ts0 = Date.now();
  const p0 = perf();
  await sleep(20); // the loader's fixed 20 ms timer-resolution spin
  const s0 = Buffer.from(JSON.stringify({ clock_tz_consistency: { ts0, p0, res: 0.1, tz: 'America/New_York' } }));
  const signalsHash = sha256(s0);

  const t0 = performance.now();
  if (hidden) await c.get(ch.h, { 'X-Detomate': ch.load, Referer: `${ctx.base}/` });
  if (pause) await sleep(pause);
  const nonces = pool ? await pool.solve(ch.prefix, ch.bits, ch.count, signalsHash) : solve(ch.prefix, ch.bits, ch.count, signalsHash);
  const left = hold - (performance.now() - t0);
  if (left > 0) await sleep(left);
  const s1 = { clock_tz_consistency: { ts1: Date.now(), p1: perf() } };

  const body = JSON.stringify({ v: 1, mode: 'interstitial', load: ch.load, chal: ch.chal, nonces, s0: b64uEncode(s0), s1 });
  const ans = await c.send('POST', ch.api, { 'Content-Type': 'application/json', Origin: ctx.base, Referer: `${ctx.base}/`, Accept: '*/*' }, body);
  let next;
  try { next = JSON.parse(ans.body); } catch { return { reached: false, note: `answer ${describe(ans)}` }; }
  if (next.error) return { reached: false, note: `answer error ${next.error}` };
  if (next.next === 'refuse') return { reached: false, note: 'answer refused' };
  if (next.next === 'heavy') {
    const h0 = performance.now();
    const hn = solveHeavy({ prefix: b64uDecode(next.prefix), bits: next.bits, count: next.count, mem: next.mem });
    const hleft = hold - (performance.now() - h0);
    if (hleft > 0) await sleep(hleft);
    const hb = JSON.stringify({ v: 1, mode: 'interstitial', load: next.load, chal: next.chal, nonces: hn });
    const hans = await c.send('POST', next.api, { 'Content-Type': 'application/json', Origin: ctx.base, Referer: `${ctx.base}/`, Accept: '*/*' }, hb);
    try { next = JSON.parse(hans.body); } catch { return { reached: false, note: `heavy answer ${describe(hans)}` }; }
    if (next.error) return { reached: false, note: `heavy error ${next.error}` };
    if (next.next === 'refuse') return { reached: false, note: 'heavy refused' };
  }
  if (next.next === 'gate') return { reached: false, note: 'answer gate' };
  return outcome(await c.doc('/'));
}

const defs = [
  ['http-lib-ua', () => (ctx) => single(ctx, LIB_UA, false)],
  ['http-browser-ua', () => (ctx) => single(ctx, CHROME_UA, true)],
  // A crawler downloads every asset it sees but never executes b.js or solves anything.
  ['http-static-crawler', () => (ctx) => single(ctx, CHROME_UA, true, (c, p) => fetchAssets(c, p.assets, ['css', 'ico', 'gif', 'hi', 'js', 'loader']))],
  // No-JS client that obeys the meta refresh immediately, fetching nothing.
  ['noscript-continue-bare', () => (ctx) => noscriptContinue(ctx, false, 0)],
  // No-JS browser: loads stylesheet/images, waits out most of the 5 s refresh.
  ['noscript-continue-assets', () => (ctx) => noscriptContinue(ctx, true, 4000)],
  // Solves the PoW but behaves like nothing else a browser does: no hidden hit, no resources.
  ['solver-naive', () => (ctx) => solver(ctx, {})],
  // Attacker who read loader.js: hidden hit with the X-Detomate header plus page resources.
  ['solver-hidden-header', () => (ctx) => solver(ctx, { hidden: true, pause: 50, assets: ['css', 'ico', 'gif', 'hi', 'js'] })],
  // Same, but straight into the solve on all CPU threads: the highest hash rate a script can show
  // (a single Node thread only reaches browser-WASM speed, so this is the closest we get to "too fast").
  ['solver-fast-native', () => (ctx) => solver(ctx, { hidden: true, threads: true, assets: ['css', 'ico', 'gif', 'hi', 'js'] })],
  // Same, padded so hidden-hit-to-answer takes ~300 ms like a slow phone-class device.
  ['solver-throttled', () => (ctx) => solver(ctx, { hidden: true, hold: 300, assets: ['css', 'ico', 'gif', 'hi', 'js'] })],
];

export default defs.map(([name, make]) => {
  const fn = make();
  return {
    name,
    label: `bot-${name}`,
    async run(ctx) {
      try {
        return await fn(ctx);
      } catch (e) {
        return { reached: false, note: `error: ${String(e.message || e).split('\n')[0].slice(0, 80)}` };
      }
    },
  };
});
