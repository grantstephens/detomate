// A reverse proxy that BUFFERS every request body before forwarding it, the way Cloudflare does (and
// Nginx Proxy Manager does unless told otherwise). Put it in front of a local detomate-service to
// see what the upload test reads behind a buffering proxy:
//
//   node buffer-proxy.mjs <listen-port> <target-host:port> [--delay-ms 0]
//
// The service then sees each upload chunk arrive complete (`ms` about 0), while the spacing between
// chunks still carries the client's send time (`ms_adj`, docs/contracts/latency-upload.md 2b).
// --delay-ms adds a fixed forwarding delay per request (a proxy's per-request cost).
import http from 'node:http';

const [listen, target] = process.argv.slice(2).filter((a) => !a.startsWith('--'));
const delay = Number(process.argv.includes('--delay-ms') ? process.argv[process.argv.indexOf('--delay-ms') + 1] : 0);
if (!listen || !target) {
  console.error('usage: node buffer-proxy.mjs <listen-port> <target-host:port> [--delay-ms N]');
  process.exit(2);
}
const [thost, tport] = target.split(':');

http
  .createServer((req, res) => {
    const parts = [];
    req.on('data', (c) => parts.push(c));
    req.on('end', async () => {
      if (delay) await new Promise((r) => setTimeout(r, delay));
      const body = Buffer.concat(parts);
      const headers = { ...req.headers };
      headers['content-length'] = String(body.length);
      delete headers['transfer-encoding'];
      const up = http.request({ host: thost, port: Number(tport), method: req.method, path: req.url, headers }, (r) => {
        res.writeHead(r.statusCode, r.headers);
        r.pipe(res);
      });
      up.on('error', () => {
        res.writeHead(502);
        res.end();
      });
      up.end(body);
    });
  })
  .listen(Number(listen), '127.0.0.1', () => console.log(`buffering proxy 127.0.0.1:${listen} -> ${target}`));
