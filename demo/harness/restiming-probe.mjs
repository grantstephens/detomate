// Experiment: does the browser's own Resource Timing show a proxy? A direct connection has one TCP
// leg; through an HTTP proxy the browser connects to the proxy, which connects on, so the connect
// phase and the TLS phase stretch differently. Loads one small cached page per fresh browser
// context (no connection reuse) and prints the navigation timing split.
//
//   node restiming-probe.mjs [--target URL] [--n 4] [--proxy-spec "gb:gb.decodo.com:30001,..."] [--out file.json]
//
// Proxy credentials come from ~/.config/detomate-proxy.env (DECODO_USER, DECODO_PASS), never printed.
import { readFileSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { chromium } from 'playwright-core';
import { CHROME } from './common.mjs';

const arg = (k, d) => { const i = process.argv.indexOf(`--${k}`); return i > 0 ? process.argv[i + 1] : d; };
const target = arg('target', 'https://detomate.hub13.xyz/robots.txt');
const n = Number(arg('n', '4'));
const out = arg('out', '/tmp/restiming.json');
const specs = (arg('proxy-spec', '') || '').split(',').filter(Boolean).map((s) => { const [name, host, port] = s.split(':'); return { name, host, port: Number(port) }; });

const env = Object.fromEntries(readFileSync(`${homedir()}/.config/detomate-proxy.env`, 'utf8').split('\n').filter((l) => l.includes('=')).map((l) => [l.slice(0, l.indexOf('=')).replace(/^export /, ''), l.slice(l.indexOf('=') + 1).replace(/^["']|["']$/g, '')]));

async function one(label, proxy) {
  const browser = await chromium.launch({
    executablePath: CHROME,
    headless: true,
    args: ['--no-sandbox', '--disable-http-cache', '--disable-quic'],
    ...(proxy && { proxy: { server: `http://${proxy.host}:${proxy.port}`, username: env.DECODO_USER, password: env.DECODO_PASS } }),
  });
  try {
    const ctx = await browser.newContext();
    const page = await ctx.newPage();
    const t0 = Date.now();
    const resp = await page.goto(target, { waitUntil: 'load', timeout: 25000 });
    const nav = await page.evaluate(() => {
      const e = performance.getEntriesByType('navigation')[0].toJSON();
      const { startTime, domainLookupStart, domainLookupEnd, connectStart, secureConnectionStart, connectEnd, requestStart, responseStart, responseEnd, nextHopProtocol } = e;
      return { startTime, domainLookupStart, domainLookupEnd, connectStart, secureConnectionStart, connectEnd, requestStart, responseStart, responseEnd, nextHopProtocol };
    });
    const h = resp.headers();
    const ray = h['cf-ray'] || '';
    return {
      label, ok: true, wall: Date.now() - t0, colo: ray.split('-').pop(), cache: h['cf-cache-status'] || '', ...nav,
      dns: nav.domainLookupEnd - nav.domainLookupStart,
      tcp: nav.secureConnectionStart - nav.connectStart,
      tls: nav.connectEnd - nav.secureConnectionStart,
      req: nav.responseStart - nav.requestStart,
    };
  } catch (e) {
    return { label, ok: false, err: String(e.message).split('\n')[0].slice(0, 120) };
  } finally {
    await browser.close();
  }
}

const rows = [];
for (let i = 0; i < n; i++) rows.push(await one('direct', null));
for (const s of specs) {
  for (let k = 0; k < n; k++) rows.push(await one(s.name, { ...s, port: s.port + k }));
}
writeFileSync(out, JSON.stringify(rows, null, 1));
const f = (x) => (x == null ? '   -' : String(Math.round(x)).padStart(5));
console.log('label   ok  colo cache    dns  tcp  tls  req  tls/tcp  proto');
for (const r of rows) {
  if (!r.ok) { console.log(r.label.padEnd(7), 'FAIL', r.err); continue; }
  console.log(r.label.padEnd(7), 'ok ', (r.colo || '').padEnd(4), (r.cache || '').padEnd(7), f(r.dns), f(r.tcp), f(r.tls), f(r.req), (r.tls / Math.max(r.tcp, 0.5)).toFixed(2).padStart(7), ' ', r.nextHopProtocol);
}
