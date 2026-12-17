// Stand-in for the Detomate service, used only by test/nginx.sh. Logs what it receives.
//   :8787  the "service": answers 200 (or 204 for ping/h/up), after DELAY ms
//   :8788  control: GET /log[?clear=1] -> JSON log, /delay?ms=N, /down (stop :8787), /up (start it again)
import http from 'node:http';

let delay = 0;
let log = [];
const started = Date.now();

const service = http.createServer((req, res) => {
  const t0 = Date.now() - started;
  const chunks = [];
  let firstData = null;
  req.on('data', (c) => {
    if (firstData === null) firstData = Date.now() - started;
    chunks.push(c);
  });
  req.on('end', () => {
    log.push({ t_headers: t0, t_end: Date.now() - started, method: req.method, url: req.url, headers: req.headers, body_bytes: Buffer.concat(chunks).length });
    setTimeout(() => {
      res.setHeader('Content-Security-Policy', "default-src 'stub'"); // nginx must replace this
      // The guard's /check: the test picks the answer with an X-Test-Guard request header.
      const guard = req.url.startsWith('/__guard/check') ? req.headers['x-test-guard'] : undefined;
      if (guard) {
        res.setHeader('Cache-Control', 'no-store');
        if (guard === 'clear') res.setHeader('X-Detomate-Trust', 'full'), res.setHeader('X-Detomate-Auto', '0.312'), res.setHeader('X-Detomate-Reasons', 'asn_geo_rdns:-0.12');
        if (guard === 'pass') res.setHeader('X-Detomate-Pass', '1'), res.setHeader('X-Detomate-Band', '2');
        const [status, body] = { clear: [200, 'stub clear'], pass: [200, 'stub pass'], challenge: [401, 'stub challenge'], refuse: [403, 'stub refused'] }[guard] || [200, 'stub ok'];
        res.writeHead(status, { 'content-type': 'text/html; charset=utf-8' });
        res.end(body);
        return;
      }
      res.setHeader('X-Content-Type-Options', 'stub');
      res.writeHead(/\/(ping|h|up)\//.test(req.url) ? 204 : 200, { 'content-type': 'text/plain' });
      res.end(/\/(ping|h|up)\//.test(req.url) ? undefined : 'stub ok');
    }, delay);
  });
});

let listening = false;
const up = () => new Promise((ok) => (listening ? ok() : service.listen(8787, '127.0.0.1', () => ((listening = true), ok()))));
const down = () => new Promise((ok) => (listening ? (service.closeAllConnections(), service.close(() => ((listening = false), ok()))) : ok()));
await up();

http
  .createServer(async (req, res) => {
    const u = new URL(req.url, 'http://x');
    if (u.pathname === '/log') {
      const out = JSON.stringify(log);
      if (u.searchParams.get('clear')) log = [];
      res.end(out);
    } else if (u.pathname === '/delay') {
      delay = Number(u.searchParams.get('ms')) || 0;
      res.end('ok');
    } else if (u.pathname === '/down') {
      await down();
      res.end('ok');
    } else if (u.pathname === '/up') {
      await up();
      res.end('ok');
    } else {
      res.writeHead(404).end();
    }
  })
  .listen(8788, '127.0.0.1');
console.log('stub listening');
