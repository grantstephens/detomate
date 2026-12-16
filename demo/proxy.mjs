// Demo reverse proxy: forward-auth against the Detomate service, then static files.
// Same-origin layout: /__detomate/* goes to the service, everything else is checked first.
//   node demo/proxy.mjs   (env: PORT=8080 SERVICE=http://127.0.0.1:8787)
import { createServer, request as httpRequest } from 'node:http';
import { readFile } from 'node:fs/promises';
import { readFileSync, existsSync } from 'node:fs';
import { extname, join, normalize } from 'node:path';
import { fileURLToPath } from 'node:url';

const PORT = Number(process.env.PORT || 8080);
const HOST = process.env.HOST || '127.0.0.1'; // HOST=0.0.0.0 to let phones and other machines on the LAN in
const SERVICE = new URL(process.env.SERVICE || 'http://127.0.0.1:8787');
const SITE = join(fileURLToPath(new URL('.', import.meta.url)), 'site');
const P = '/__detomate';
const TYPES = { '.html': 'text/html; charset=utf-8', '.css': 'text/css', '.js': 'text/javascript', '.svg': 'image/svg+xml', '.png': 'image/png', '.ico': 'image/x-icon' };

/**
 * The label cookie set by /__demo/label, forwarded so record-mode lines carry ground truth. The
 * widget fetches without cookies, so the last label seen for a client (address + user agent) is
 * remembered for 30 minutes and applied to its cookie-less requests. Demo convenience only.
 */
const remembered = new Map();
const labelOf = (req) => {
  const key = `${clientIp(req)}|${req.headers['user-agent'] || ''}`;
  const fresh = /(?:^|;\s*)dlabel=([\w.-]{1,64})/.exec(req.headers.cookie || '')?.[1];
  if (fresh) {
    remembered.set(key, { label: fresh, until: Date.now() + 30 * 60_000 });
    return fresh;
  }
  const m = remembered.get(key);
  return m && m.until > Date.now() ? m.label : undefined;
};
const IP = /^[0-9a-fA-F:.]{3,45}$/;

/** Request came over the tailnet (Tailscale adds identity headers there; public Funnel traffic has none). */
const viaTailnet = (req) => 'tailscale-user-login' in req.headers;

// IPv4 ranges from the same iptoasn table the service uses, for the whoami diagnostic only.
const ASN_FILE = join(fileURLToPath(new URL('.', import.meta.url)), 'data', 'ip2asn-combined.tsv');
const v4 = (s) => s.split('.').reduce((a, o) => a * 256 + Number(o), 0);
const RANGES = existsSync(ASN_FILE)
  ? readFileSync(ASN_FILE, 'utf8').split('\n').map((l) => l.split('\t')).filter((c) => c.length >= 5 && /^\d+\.\d+\.\d+\.\d+$/.test(c[0])).map((c) => [v4(c[0]), v4(c[1]), c[2], c[3], c[4]])
  : [];
function asnOf(ip) {
  if (!/^\d+\.\d+\.\d+\.\d+$/.test(ip)) return null;
  const x = v4(ip);
  let lo = 0, hi = RANGES.length - 1;
  while (lo <= hi) {
    const m = (lo + hi) >> 1;
    if (RANGES[m][1] < x) lo = m + 1; else if (RANGES[m][0] > x) hi = m - 1; else return { asn: RANGES[m][2], cc: RANGES[m][3], name: RANGES[m][4] };
  }
  return null;
}
/**
 * The client address. Behind a Cloudflare tunnel (TRUST_CF=1; the proxy only listens on loopback,
 * so only the tunnel client can reach it) that is CF-Connecting-IP. DEMO_ALLOW_FAKE_IP=1 additionally
 * lets the local harness pose as another address with X-Demo-Ip; never set it on a public demo.
 * DEMO_FORCE_IP=<ip> (and DEMO_LABEL_SUFFIX=-dc) does the same for every request of a separate
 * loopback-only proxy instance, which is how the harness is run from a hosting address.
 */
const clientIp = (req) => {
  if (process.env.DEMO_FORCE_IP) return process.env.DEMO_FORCE_IP; // local harness only: every request poses as this address
  if (process.env.DEMO_ALLOW_FAKE_IP && IP.test(req.headers['x-demo-ip'] || '')) return req.headers['x-demo-ip'];
  if (process.env.TRUST_CF && IP.test(req.headers['cf-connecting-ip'] || '')) return req.headers['cf-connecting-ip'];
  // Tailscale Funnel (TRUST_XFF=1) appends the client address; the proxy only listens on loopback.
  const xff = process.env.TRUST_XFF && (req.headers['x-forwarded-for'] || '').split(',').pop().trim();
  if (xff && IP.test(xff)) return xff;
  return req.socket.remoteAddress;
};

function toService(req, path, { method = req.method, bodyless = false, extra = {} } = {}) {
  const headers = { ...req.headers, host: SERVICE.host, 'x-forwarded-for': clientIp(req), 'x-forwarded-host': req.headers.host, 'x-forwarded-proto': 'http', 'x-forwarded-method': req.method, ...extra };
  // Labels come from the cookie (or its memory), never straight from a client header, unless
  // DEMO_ALLOW_LABEL_HEADER=1 (local harness use).
  if (!process.env.DEMO_ALLOW_LABEL_HEADER) delete headers['x-detomate-label'];
  delete headers['x-demo-ip'];
  // Tailnet traffic reaches the demo through Tailscale, so its address and ASN say nothing about the
  // device's real network; keep it apart in the records.
  const label = labelOf(req);
  const suffix = process.env.DEMO_LABEL_SUFFIX || ''; // e.g. -dc for a hosting-address harness run
  if (label) headers['x-detomate-label'] = viaTailnet(req) ? `${label}-tailnet`.slice(0, 64) : `${label}${suffix}`.slice(0, 64);
  delete headers.connection;
  if (bodyless) for (const h of ['content-length', 'content-type', 'transfer-encoding']) delete headers[h];
  return { host: SERVICE.hostname, port: SERVICE.port, method, path, headers };
}

function pipe(req, res, path) {
  const up = httpRequest(toService(req, path), (r) => {
    res.writeHead(r.statusCode, r.headers);
    r.pipe(res);
  });
  up.on('error', () => { res.writeHead(502).end('service unavailable'); });
  req.pipe(up);
}

function check(req) {
  return new Promise((resolve, reject) => {
    const up = httpRequest(toService(req, `${P}/check`, { method: 'GET', bodyless: true, extra: { 'x-forwarded-uri': req.url } }), (r) => {
      const chunks = [];
      r.on('data', (c) => chunks.push(c));
      r.on('end', () => resolve({ status: r.statusCode, headers: r.headers, body: Buffer.concat(chunks) }));
    });
    up.on('error', reject);
    up.end();
  });
}

async function serveStatic(url, res, extra) {
  const path = normalize(decodeURIComponent(new URL(url, 'http://x').pathname));
  const file = join(SITE, path.endsWith('/') ? `${path}index.html` : path);
  if (!file.startsWith(SITE)) return res.writeHead(403).end();
  try {
    const body = await readFile(file);
    res.writeHead(200, { 'content-type': TYPES[extname(file)] || 'application/octet-stream', ...extra }).end(body);
  } catch {
    res.writeHead(404, { 'content-type': 'text/plain' }).end('not found');
  }
}

const HUMAN_PAGE = `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Demo: human session</title>
<style>body{font:16px/1.5 system-ui,sans-serif;max-width:34rem;margin:2rem auto;padding:0 1rem}a.b{display:block;margin:.5rem 0;padding:.8rem;border:1px solid #888;border-radius:6px;text-decoration:none}</style>
<h1>Help calibrate Detomate</h1>
<p>You are a real person on a real device. Pick what you are using, then browse the demo site normally for a minute: open a few pages and send the Contact form. Nothing is blocked; the check only measures. Your address is never stored.</p>
<a class="b" href="/__demo/label?l=human-desktop">Desktop or laptop</a>
<a class="b" href="/__demo/label?l=human-phone">Phone</a>
<a class="b" href="/__demo/label?l=human-tablet">Tablet</a>`;

createServer(async (req, res) => {
  try {
    const { pathname, searchParams } = new URL(req.url, 'http://x');
    if (pathname === '/__demo/whoami') {
      // What this proxy believes about the caller (shown to the caller only), for checking tunnels.
      return res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify({ ip: clientIp(req), peer: req.socket.remoteAddress, label: labelOf(req) || null, path: viaTailnet(req) ? 'tailnet' : 'public', asn: asnOf(clientIp(req)), via: Object.fromEntries(Object.entries(req.headers).filter(([k]) => /^(x-forwarded|tailscale-|cf-|forwarded|x-real|via)/.test(k))) }));
    }
    if (pathname === '/__demo/human') {
      return res.writeHead(200, { 'content-type': 'text/html; charset=utf-8' }).end(HUMAN_PAGE);
    }
    if (pathname === '/__demo/label') {
      const l = (searchParams.get('l') || '').replace(/[^\w.-]/g, '').slice(0, 64);
      res.writeHead(302, { 'set-cookie': `dlabel=${l}; Path=/; Max-Age=86400`, location: '/' }).end();
      return;
    }
    if (pathname.startsWith(`${P}/`)) return pipe(req, res, req.url);
    const verdict = await check(req);
    if (verdict.status !== 200) {
      const h = {};
      for (const k of ['content-type', 'cache-control', 'location', 'set-cookie']) if (verdict.headers[k]) h[k] = verdict.headers[k];
      return res.writeHead(verdict.status, h).end(verdict.body);
    }
    const score = Object.fromEntries(Object.entries(verdict.headers).filter(([k]) => k.startsWith('x-detomate-')));
    if (req.method === 'POST' && pathname === '/submit') {
      const body = await new Promise((ok) => { let b = ''; req.on('data', (c) => (b += c)); req.on('end', () => ok(b)); });
      const pass = new URLSearchParams(body).get('detomate') || '';
      const v = await fetch(`${SERVICE.origin}${P}/api/verify`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ v: 1, pass }) }).then((r) => r.json());
      return res.writeHead(v.ok ? 200 : 400, { 'content-type': 'text/html; charset=utf-8' }).end(`<!doctype html><title>Submitted</title><p id="result">${v.ok ? `Thanks, verified (band ${v.band})` : 'Verification failed'}</p><a href="/">Home</a>`);
    }
    await serveStatic(req.url, res, score);
  } catch (e) {
    res.writeHead(500, { 'content-type': 'text/plain' }).end('proxy error');
    console.error(e);
  }
}).listen(PORT, HOST, () => console.log(`demo proxy on http://${HOST}:${PORT} -> ${SERVICE.origin}`));
