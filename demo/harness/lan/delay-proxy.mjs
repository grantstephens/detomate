// A tiny HTTP CONNECT proxy that adds latency, to simulate a distant bot: put a browser stack behind
// it and the CDN (or the service) sees the proxy exit's short round trip, while the browser measures
// a long one. The gap between the two is what `latency_probe` reads (docs/contracts/render-and-transport.md, X3).
//
//   node delay-proxy.mjs --port 8899 --delay-ms 60
//   node ../matrix.mjs ... --proxy http://127.0.0.1:8899
//
// --delay-ms D holds every chunk of every tunnel for D ms before passing it on, in each direction, so
// one round trip through a tunnel takes 2 * D ms longer (D = 60 -> about +120 ms). Order is kept.
// Only CONNECT is served (every https site; plain-http targets are answered 405). It listens on
// 127.0.0.1 only and connects to whatever host:port the client asks for, so never expose it.
// It does not apply back pressure: meant for page loads, not bulk transfers.
import http from 'node:http';
import net from 'node:net';

const opt = (name, fallback) => {
  const i = process.argv.indexOf(`--${name}`);
  return i > 0 && i + 1 < process.argv.length ? process.argv[i + 1] : fallback;
};
const port = Number(opt('port', ''));
const delayMs = Number(opt('delay-ms', '0'));
if (!Number.isInteger(port) || port < 1 || port > 65535 || !Number.isFinite(delayMs) || delayMs < 0) {
  console.error('usage: node delay-proxy.mjs --port N [--delay-ms D]   (N 1..65535, D >= 0 milliseconds per chunk and direction)');
  process.exit(2);
}

// `fn` after the delay; same-delay timers fire in the order they were set, which keeps the stream ordered.
const later = (fn) => (delayMs > 0 ? setTimeout(fn, delayMs) : fn());

function relay(from, to) {
  from.on('data', (chunk) =>
    later(() => {
      if (!to.destroyed) to.write(chunk);
    }),
  );
  // The end of the stream is delayed like data, so it cannot overtake the last chunk.
  from.on('end', () =>
    later(() => {
      if (!to.destroyed) to.end();
    }),
  );
}

const server = http.createServer((req, res) => {
  res.writeHead(405, { Allow: 'CONNECT' });
  res.end('delay-proxy serves CONNECT only\n');
});

server.on('connect', (req, client, head) => {
  const m = /^(\[[0-9a-fA-F:.]+\]|[^:\s]+):(\d{1,5})$/.exec(req.url);
  if (!m) {
    client.end('HTTP/1.1 400 Bad Request\r\n\r\n');
    return;
  }
  const upstream = net.connect(Number(m[2]), m[1].replace(/^\[|\]$/g, ''));
  let established = false;
  client.on('error', () => {});
  client.on('close', () => upstream.destroy());
  upstream.on('error', () => {
    if (established) client.destroy();
    else client.end('HTTP/1.1 502 Bad Gateway\r\n\r\n');
  });
  upstream.on('connect', () => {
    established = true;
    client.write('HTTP/1.1 200 Connection Established\r\n\r\n');
    if (head.length) later(() => upstream.write(head));
    relay(client, upstream);
    relay(upstream, client);
  });
});
server.on('clientError', (_err, socket) => socket.destroy());

server.listen(port, '127.0.0.1', () => console.log(`delay proxy 127.0.0.1:${port}, +${delayMs} ms per chunk and direction (+${2 * delayMs} ms per round trip)`));
