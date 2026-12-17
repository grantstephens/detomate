// Does this deployment's proxy chain STREAM the upload test, or buffer it? Drives the widget protocol
// (start, pings, hidden hit, stage-2 solve, answer) then sends ONE 128 KiB chunk, Content-Length known,
// dribbled out over about 1.2 s, then the heavy answer. The service records how long the body took to
// arrive: about 1200 ms means the path streams; about 0-1 ms means a proxy buffered it and the
// server-side upload readings are worthless.
//
//   node upload-path.mjs <base-url> <label> [--npm-ip 192.168.1.10]
//     base-url   http://host:port (site container) or https://site (through the proxies)
//     label      stored as the record's label (use test-upload-*; it stays out of human and bot counts)
//     --npm-ip   connect to this address instead of resolving the host (bypass Cloudflare, hit NPM)
// Then read the new heavy line: cli["upload_vs_network"].ms is the service-measured body time (about 0
// behind a buffering proxy) and .ms_adj is the chunk-spacing time that still tracks the real send time.
// Writes one test visit per run into the site's record data.
import http from 'node:http';
import https from 'node:https';
import { solveHeavy } from '../lib/heavy.mjs';
import { b64uDecode, b64uEncode, sha256, solve } from '../lib/pow.mjs';

const base = new URL(process.argv[2]);
const label = process.argv[3];
const npmIp = process.argv.includes('--npm-ip') ? process.argv[process.argv.indexOf('--npm-ip') + 1] : null;
const viaNpm = npmIp !== null;
const UA = 'Mozilla/5.0 (X11; Linux x86_64) upload-path-test'; // test traffic: easy to drop with live.mjs --drop-ua upload-path-test

function req(method, path, headers, bodyParts, gapMs = 0) {
  const mod = base.protocol === 'https:' ? https : http;
  const opts = { method, hostname: base.hostname, port: base.port || undefined, path, headers: { 'User-Agent': UA, Cookie: `dlabel=${label}`, ...headers } };
  if (viaNpm) opts.lookup = (_h, o, cb) => (o && o.all ? cb(null, [{ address: npmIp, family: 4 }]) : cb(null, npmIp, 4));
  return new Promise((resolve, reject) => {
    const r = mod.request(opts, (res) => {
      const chunks = [];
      res.on('data', (c) => chunks.push(c));
      res.on('end', () => resolve({ status: res.statusCode, text: Buffer.concat(chunks).toString('utf8'), server: res.headers.server, cf: res.headers['cf-ray'] }));
    });
    r.on('error', reject);
    (async () => {
      for (const part of bodyParts ?? []) { r.write(part); if (gapMs) await new Promise((x) => setTimeout(x, gapMs)); }
      r.end();
    })();
  });
}
const json = (o) => [Buffer.from(JSON.stringify(o))];
const post = (path, o) => req('POST', path, { 'Content-Type': 'application/json', 'Content-Length': Buffer.byteLength(JSON.stringify(o)) }, json(o));

const P = '/__detomate';
const s = await post(`${P}/api/start`, { v: 1 });
const ch = JSON.parse(s.text);
if (ch.next !== 'probe') { console.log(JSON.stringify({ label, note: 'no probe', got: ch.next, status: s.status })); process.exit(0); }
const rtts = [];
for (let i = 0; i < 4; i++) { const t = performance.now(); await req('GET', `${ch.ping}?i=${i}`, {}); rtts.push(Math.round((performance.now() - t) * 10) / 10); }
const s0 = { clock_tz_consistency: { ts0: Date.now(), p0: 400.7, res: 0.1, tz: 'Europe/London' }, latency_probe: { rtts } };
const s0b = Buffer.from(JSON.stringify(s0));
await req('GET', ch.h, { 'X-Detomate': ch.load });
const nonces = solve(ch.prefix, ch.bits, ch.count, sha256(s0b));
const a = JSON.parse((await post(ch.api, { v: 1, mode: 'widget', load: ch.load, chal: ch.chal, nonces, s0: b64uEncode(s0b), s1: { clock_tz_consistency: { ts1: Date.now(), p1: 450.2 } } })).text);
if (a.next !== 'heavy' || !a.up) { console.log(JSON.stringify({ label, note: 'no heavy/up', got: a.next ?? a.error })); process.exit(0); }

// One 128 KiB chunk, Content-Length known, dribbled out in 8 pieces 170 ms apart (about 1.4 s on the wire).
const PIECES = 8, PIECE = 16384, GAP = 170;
const body = Array.from({ length: PIECES }, () => Buffer.alloc(PIECE, 0x61));
const t0 = Date.now();
const up = await req('POST', a.up.api, { 'Content-Type': 'application/octet-stream', 'Content-Length': PIECES * PIECE }, body, GAP);
const upMs = Date.now() - t0;
const hn = solveHeavy({ prefix: b64uDecode(a.prefix), bits: a.bits, count: a.count, mem: a.mem });
const h = JSON.parse((await post(a.api, { v: 1, mode: 'widget', load: a.load, chal: a.chal, nonces: hn, up_ms: upMs })).text);
console.log(JSON.stringify({ label, via: base.origin + (viaNpm ? ` (connected to ${npmIp})` : ''), up_status: up.status, server: up.server, cf_ray: up.cf ? 'yes' : 'no', client_paced_ms: upMs, heavy: h.next ?? h.error }));
