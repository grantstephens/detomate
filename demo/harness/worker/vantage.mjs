// The network half of a bot that runs from a Cloudflare Worker, i.e. from a datacenter address,
// against the demo. On the free plan a Worker may use only ~10 ms of CPU, so it cannot solve the
// puzzles itself: it does every request (assets, hidden hit, pings, answers, time-boxed upload) and a
// driver on another machine (drive.mjs) solves the puzzles natively and hands the nonces back.
// Stateless: the cookie jar and the load travel in the request and reply bodies.
//
//   POST /start  {key, label, pings}        -> challenge, signals, jar
//   POST /answer {key, state, nonces, upload} -> heavy challenge (+ what the upload did) or the end
//   POST /heavy  {key, state, nonces, up_ms}  -> outcome
//
// Needs `nodejs_compat`. The target comes from a binding on purpose: the worker is public, so it
// must never fetch a URL a caller supplies. Deploy with a throwaway name and delete afterwards.
import { createHash } from 'node:crypto';

// Set from the worker's plain-text bindings on every request.
let TARGET = '';
let KEY = '';
const P = '/__detomate';
const UA = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/153.0.0.0 Safari/537.36';

const sha256 = (...parts) => { const h = createHash('sha256'); for (const p of parts) h.update(p); return h.digest(); };
const b64uDecode = (s) => Buffer.from(s.replace(/-/g, '+').replace(/_/g, '/'), 'base64');
const b64uEncode = (b) => Buffer.from(b).toString('base64').replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
const decode = (s) => s.replace(/&amp;/g, '&').replace(/&#x2F;/g, '/');
const zeroBits = (b) => { let n = 0; for (const x of b) { if (x === 0) { n += 8; continue; } return n + Math.clz32(x) - 24; } return n; };
const le64 = (n) => { const b = Buffer.alloc(8); b.writeBigUInt64LE(BigInt(n)); return b; };

function client(label, saved) {
  const jar = new Map(saved ?? [['dlabel', label]]);
  const cookie = () => [...jar].map(([k, v]) => `${k}=${v}`).join('; ');
  async function send(method, path, headers = {}, body) {
    const r = await fetch(TARGET + path, { method, headers: { 'User-Agent': UA, Accept: '*/*', 'Accept-Language': 'en-US,en;q=0.9', Cookie: cookie(), ...headers }, body, redirect: 'manual' });
    for (const c of r.headers.getSetCookie?.() ?? []) { const [kv] = c.split(';'); const i = kv.indexOf('='); jar.set(kv.slice(0, i).trim(), kv.slice(i + 1).trim()); }
    return { status: r.status, text: await r.text(), headers: r.headers };
  }
  return { send, get: (p, h) => send('GET', p, h), jar: () => [...jar] };
}

function parse(html) {
  const assets = {};
  for (const m of html.matchAll(/<(link|img|script)\b[^>]*?\b(?:src|href)="([^"]+)"/g)) {
    const u = decode(m[2]);
    if (u.endsWith('/s.css')) assets.css = u; else if (u.endsWith('/f.ico')) assets.ico = u; else if (u.endsWith('/i.gif')) assets.gif = u; else if (u.endsWith('/b.js')) assets.js = u; else if (u.startsWith(`${P}/hi/`)) assets.hi = u;
  }
  const json = /<script type="application\/json" id="detomate-challenge">(.*?)<\/script>/s.exec(html)?.[1];
  return { assets, ch: json ? JSON.parse(json) : null };
}

/** The loader's ping loop: up to 6 sequential pings, stop after 1200 ms. */
async function pings(c, url) {
  const rtts = [];
  const t0 = Date.now();
  for (let i = 0; i < 6 && (i === 0 || Date.now() - t0 < 1200); i++) {
    const s = Date.now();
    const r = await c.get(`${url}?i=${i}`, { 'Cache-Control': 'no-store' });
    if (r.status !== 204 && r.status !== 200) break;
    rtts.push(Date.now() - s);
  }
  return rtts;
}

/** The loader's time-boxed chunked upload. Returns what it sent, for the report. */
async function upload(c, up) {
  const budget = up.budget_ms || 1500;
  const t0 = Date.now();
  let sent = 0, chunks = 0, rate = 0;
  const log = [];
  const plan = [32768, 65536, 131072, 262144, 262144];
  for (let i = 0; i < 16 && sent < up.bytes; i++) {
    let size = Math.min(plan[Math.min(i, plan.length - 1)], up.bytes - sent);
    if (i > 0) {
      const left = budget - (Date.now() - t0);
      if (left <= 0) break;
      size = Math.min(size, Math.floor(rate * left * 0.5));
      if (size < 16384) break;
    }
    const body = new Uint8Array(size);
    for (let o = 0; o < size; o += 65536) crypto.getRandomValues(body.subarray(o, Math.min(size, o + 65536)));
    const s = Date.now();
    const r = await c.send('POST', up.api, { 'Content-Type': 'application/octet-stream', 'Cache-Control': 'no-store' }, body);
    if (r.status !== 204) break;
    const ms = Date.now() - s;
    sent += size; chunks++; rate = size / Math.max(1, ms);
    log.push({ size, ms });
  }
  return { up_ms: chunks ? Date.now() - t0 : null, sent, chunks, log };
}

const HTML = 'text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8';

export function init(target) { TARGET = target; }
export async function start({ label, pings: doPings }) {
  const c = client(label);
  const r = await c.get('/', { Accept: HTML, 'Upgrade-Insecure-Requests': '1' });
  if (r.status === 200) return { done: { reached: true, note: 'no challenge' } };
  const { assets, ch } = parse(r.text);
  if (!ch || ch.next !== 'probe') return { done: { reached: false, note: `no challenge (${r.status})` } };
  for (const k of ['css', 'ico', 'gif', 'js', 'hi']) if (assets[k]) await c.get(assets[k], { Referer: `${TARGET}/` });
  const rtts = doPings && ch.ping ? await pings(c, ch.ping) : [];
  const s0 = { clock_tz_consistency: { ts0: Date.now(), p0: 400.7, res: 0.1, tz: 'UTC' } };
  if (doPings) s0.latency_probe = { rtts };
  const s0b = Buffer.from(JSON.stringify(s0));
  await c.get(ch.h, { 'X-Detomate': ch.load, Referer: `${TARGET}/` });
  return { ch, s0: b64uEncode(s0b), signals: sha256(s0b).toString('hex'), rtts, jar: c.jar() };
}

export async function answer({ state, nonces, upload: doUpload }) {
  const c = client('', state.jar);
  const { ch } = state;
  const s1 = { clock_tz_consistency: { ts1: Date.now(), p1: 450.2 } };
  const a = await c.send('POST', ch.api, { 'Content-Type': 'application/json', Origin: TARGET, Referer: `${TARGET}/` }, JSON.stringify({ v: 1, mode: 'interstitial', load: ch.load, chal: ch.chal, nonces, s0: state.s0, s1 }));
  let next;
  try { next = JSON.parse(a.text); } catch { return { done: { reached: false, note: `answer ${a.status}` } }; }
  if (next.error) return { done: { reached: false, note: `answer error ${next.error}` } };
  if (next.next !== 'heavy') return { done: await finish(c, next) };
  const up = doUpload && next.up ? await upload(c, next.up) : null;
  return { next, up, jar: c.jar() };
}

export async function heavy({ state, nonces, up_ms }) {
  const c = client('', state.jar);
  const { next } = state;
  const body = { v: 1, mode: 'interstitial', load: next.load, chal: next.chal, nonces };
  if (up_ms != null) body.up_ms = up_ms;
  const a = await c.send('POST', next.api, { 'Content-Type': 'application/json', Origin: TARGET, Referer: `${TARGET}/` }, JSON.stringify(body));
  let r;
  try { r = JSON.parse(a.text); } catch { return { done: { reached: false, note: `heavy answer ${a.status}` } }; }
  if (r.error) return { done: { reached: false, note: `heavy error ${r.error}` } };
  return { done: await finish(c, r) };
}

async function finish(c, next) {
  if (next.next === 'gate' || next.next === 'refuse') return { reached: false, note: next.next };
  const r = await c.get('/', { Accept: 'text/html,*/*' });
  return { reached: r.status === 200 && /<title>Demo site<\/title>/.test(r.text), status: r.status };
}

export default {
  async fetch(req, env) {
    TARGET = env.TARGET;
    KEY = env.KEY;
    const u = new URL(req.url);
    if (req.method !== 'POST' || !['/start', '/answer', '/heavy'].includes(u.pathname)) return new Response('not found', { status: 404 });
    let body;
    try { body = await req.json(); } catch { return new Response('bad json', { status: 400 }); }
    if (body.key !== KEY) return new Response('not found', { status: 404 });
    if (body.label !== undefined) body.label = String(body.label).replace(/[^\w.-]/g, '').slice(0, 64);
    const fn = { '/start': start, '/answer': answer, '/heavy': heavy }[u.pathname];
    try {
      const out = await fn(body);
      return new Response(JSON.stringify({ ...out, colo: req.cf?.colo, asn: req.cf?.asn }), { headers: { 'content-type': 'application/json' } });
    } catch (e) {
      return new Response(JSON.stringify({ error: String(e.message || e).slice(0, 200) }), { status: 500, headers: { 'content-type': 'application/json' } });
    }
  },
};
