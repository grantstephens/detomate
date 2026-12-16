// Demo reverse proxy: forward-auth against the Detomate service, then static files.
// Same-origin layout: /__detomate/* goes to the service, everything else is checked first.
//   node demo/proxy.mjs   (env: PORT=8080 SERVICE=http://127.0.0.1:8787)
import { createServer, request as httpRequest } from 'node:http';
import { readFile } from 'node:fs/promises';
import { extname, join, normalize } from 'node:path';
import { fileURLToPath } from 'node:url';

const PORT = Number(process.env.PORT || 8080);
const SERVICE = new URL(process.env.SERVICE || 'http://127.0.0.1:8787');
const SITE = join(fileURLToPath(new URL('.', import.meta.url)), 'site');
const P = '/__detomate';
const TYPES = { '.html': 'text/html; charset=utf-8', '.css': 'text/css', '.js': 'text/javascript', '.svg': 'image/svg+xml', '.png': 'image/png', '.ico': 'image/x-icon' };

/** The label cookie set by /__demo/label; forwarded so record-mode lines carry ground truth. */
const labelOf = (req) => /(?:^|;\s*)dlabel=([\w.-]{1,64})/.exec(req.headers.cookie || '')?.[1];

function toService(req, path, { method = req.method, bodyless = false, extra = {} } = {}) {
  const headers = { ...req.headers, host: SERVICE.host, 'x-forwarded-for': req.socket.remoteAddress, 'x-forwarded-host': req.headers.host, 'x-forwarded-proto': 'http', 'x-forwarded-method': req.method, ...extra };
  const label = labelOf(req);
  if (label) headers['x-detomate-label'] = label;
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

createServer(async (req, res) => {
  try {
    const { pathname, searchParams } = new URL(req.url, 'http://x');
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
}).listen(PORT, '127.0.0.1', () => console.log(`demo proxy on http://127.0.0.1:${PORT} -> ${SERVICE.origin}`));
