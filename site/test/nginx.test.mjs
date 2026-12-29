// Black-box tests of nginx/site.conf, run by test/nginx.sh inside the same network namespace
// as the site container and the stub upstream (stub-upstream.mjs).
import http from 'node:http';

const SITE = { host: '127.0.0.1', port: 8080 };
const CTL = { host: '127.0.0.1', port: 8788 };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
let failures = 0;
let passes = 0;
function check(name, ok, detail = '') {
  if (ok) passes++;
  else failures++;
  console.log(`${ok ? 'ok  ' : 'FAIL'} ${name}${ok ? '' : `  ${detail}`}`);
}

function request(target, { method = 'GET', path = '/', headers = {}, body, agent = false, localAddress } = {}) {
  return new Promise((resolve, reject) => {
    const t0 = performance.now();
    const req = http.request({ ...target, method, path, headers, agent, ...(localAddress ? { localAddress } : {}) }, (res) => {
      const chunks = [];
      res.on('data', (c) => chunks.push(c));
      res.on('end', () => resolve({ status: res.statusCode, headers: res.headers, raw: res.rawHeaders, body: Buffer.concat(chunks), ms: performance.now() - t0 }));
    });
    req.on('error', reject);
    req.end(body);
  });
}
const site = (opts) => request(SITE, opts);
const ctl = async (p) => (await request(CTL, { path: p })).body.toString();
const getLog = async (clear = true) => JSON.parse(await ctl(`/log${clear ? '?clear=1' : ''}`));
const median = (a) => [...a].sort((x, y) => x - y)[Math.floor(a.length / 2)];

async function upstreamAfter(action, wait = 700) {
  await getLog();
  const res = await action();
  await sleep(wait);
  return { res, log: await getLog() };
}

// ---------------------------------------------------------------- (a) mirror
{
  const { res, log } = await upstreamAfter(() =>
    site({ path: '/docs/?x=1', headers: { 'X-Forwarded-For': '203.0.113.9, 10.0.0.1', 'X-Forwarded-Proto': 'https', 'User-Agent': 'TestAgent/1.0', Accept: 'text/html', 'Accept-Language': 'en-GB' } }),
  );
  check('(a) page 200', res.status === 200, res.status);
  check('(a) exactly one upstream request for a page view', log.length === 1, JSON.stringify(log.map((l) => l.url)));
  const m = log[0] || { headers: {} };
  const h = m.headers;
  check('(a) mirror is GET /__detomate/check', m.method === 'GET' && m.url === '/__detomate/check', `${m.method} ${m.url}`);
  check('(a) X-Forwarded-For passed exactly, hop not appended', h['x-forwarded-for'] === '203.0.113.9, 10.0.0.1', h['x-forwarded-for']);
  check('(a) X-Forwarded-Uri keeps path and query', h['x-forwarded-uri'] === '/docs/?x=1', h['x-forwarded-uri']);
  check('(a) X-Forwarded-Method/Host/Proto', h['x-forwarded-method'] === 'GET' && h['x-forwarded-host'] === '127.0.0.1' && h['x-forwarded-proto'] === 'https', `${h['x-forwarded-method']} ${h['x-forwarded-host']} ${h['x-forwarded-proto']}`);
  check('(a) original User-Agent and other headers forwarded', h['user-agent'] === 'TestAgent/1.0' && h['accept-language'] === 'en-GB' && h.accept === 'text/html', JSON.stringify(h));
  check('(a) mirror has no body', m.body_bytes === 0);
}
{
  const { log } = await upstreamAfter(() => site({ path: '/' }));
  const h = (log[0] || { headers: {} }).headers;
  check('(a) no X-Forwarded-For sent when the client sent none', log.length === 1 && !('x-forwarded-for' in h), JSON.stringify(h));
  check('(a) X-Forwarded-Proto falls back to the scheme', h['x-forwarded-proto'] === 'http', h['x-forwarded-proto']);
}
{
  const { log } = await upstreamAfter(async () => {
    await site({ path: '/assets/style.css' });
    await site({ path: '/robots.txt' });
    await site({ path: '/sitemap.xml' });
    await site({ path: '/llms.txt' });
    await site({ path: '/assets/og.png' });
    await site({ path: '/favicon.ico' });
    await site({ path: '/opt-out/on' });
  });
  check('(a) assets, robots, sitemap, favicon and opt-out are not mirrored', log.length === 0, JSON.stringify(log.map((l) => l.headers['x-forwarded-uri'])));
}

// page unaffected by a down or slow upstream
async function pageStats(n = 7) {
  const fresh = [];
  let first;
  for (let i = 0; i < n; i++) {
    const r = await site({ path: '/how-it-works/' });
    first ??= r;
    fresh.push(r.ms);
    await sleep(50);
  }
  return { median: median(fresh), max: Math.max(...fresh), status: first.status, bytes: first.body.length, body: first.body.toString(), hdr: first.headers['content-length'] };
}
const base = await pageStats();
await ctl('/down');
const down = await pageStats();
await ctl('/up');
await ctl('/delay?ms=3000');
const slow = await pageStats();
// keep-alive: the next request on a reused connection must not wait for the 3 s mirror
const agent = new http.Agent({ keepAlive: true, maxSockets: 1 });
const ka = [];
for (let i = 0; i < 4; i++) ka.push((await site({ path: '/how-it-works/', agent })).ms);
agent.destroy();
await ctl('/delay?ms=0');
await sleep(3500);
await getLog();
console.log(`     latency (new connection, median/max ms): upstream ok ${base.median.toFixed(1)}/${base.max.toFixed(1)}, down ${down.median.toFixed(1)}/${down.max.toFixed(1)}, 3 s delay ${slow.median.toFixed(1)}/${slow.max.toFixed(1)}; keep-alive requests with the 3 s delay: ${ka.map((x) => x.toFixed(0)).join(', ')} ms`);
check('(a) upstream down: same status, bytes and body', down.status === 200 && down.bytes === base.bytes && down.body === base.body);
check('(a) upstream 3 s slow: same status, bytes and body', slow.status === 200 && slow.bytes === base.bytes && slow.body === base.body);
check('(a) upstream down adds no delay (median within 50 ms)', down.median < base.median + 50, `${down.median} vs ${base.median}`);
check('(a) upstream 3 s slow adds no delay (median within 50 ms, max < 500 ms)', slow.median < base.median + 50 && slow.max < 500, `${slow.median}/${slow.max} vs ${base.median}`);
check('(a) keep-alive follow-ups held back by a hung mirror for at most its 0.5 s timeout', Math.max(...ka) < 800, ka.join(','));

// ---------------------------------------------------------------- (c) opt-out
for (const [name, headers] of [
  ['detomate_optout cookie', { Cookie: 'detomate_optout=1' }],
  ['cookie among others', { Cookie: 'a=b; detomate_optout=1; dlabel=human-phone' }],
  ['Sec-GPC: 1', { 'Sec-GPC': '1' }],
  ['DNT: 1', { DNT: '1' }],
  ['all three', { Cookie: 'detomate_optout=1', 'Sec-GPC': '1', DNT: '1' }],
  ['Sec-Purpose: prefetch (speculative, not a visit)', { 'Sec-Purpose': 'prefetch' }],
  ['Sec-Purpose: prefetch;prerender', { 'Sec-Purpose': 'prefetch;prerender' }],
  ['opt-out cookie with a calibrating cookie that is not 1', { Cookie: 'detomate_optout=1; detomate_calibrating=0' }],
  ['Sec-Purpose: prefetch even during calibration', { 'Sec-Purpose': 'prefetch', Cookie: 'detomate_optout=1; detomate_calibrating=1' }],
]) {
  const { res, log } = await upstreamAfter(() => site({ path: '/privacy/', headers }));
  check(`(c) ${name}: page 200 and no upstream request`, res.status === 200 && log.length === 0, `${res.status} ${log.length}`);
}
for (const [name, headers] of [
  ['no signals', {}],
  ['DNT: 0', { DNT: '0' }],
  ['Sec-GPC: 0', { 'Sec-GPC': '0' }],
  ['unrelated cookie', { Cookie: 'x=detomate_optout' }],
  ['unrelated Sec-Purpose', { 'Sec-Purpose': 'navigate' }],
  ['calibrating cookie alone', { Cookie: 'detomate_calibrating=1' }],
  ['calibration run pauses the opt-out cookie', { Cookie: 'detomate_optout=1; detomate_calibrating=1' }],
  ['calibration run pauses Sec-GPC', { 'Sec-GPC': '1', Cookie: 'detomate_calibrating=1' }],
  ['calibration run pauses DNT', { DNT: '1', Cookie: 'detomate_calibrating=1' }],
]) {
  const { log } = await upstreamAfter(() => site({ path: '/privacy/', headers }));
  check(`(c) control, ${name}: mirrored`, log.length === 1, String(log.length));
}
{
  const on = await site({ path: '/opt-out/on' });
  const off = await site({ path: '/opt-out/off' });
  check('(c) /opt-out/on sets the cookie with the exact attributes and redirects', on.status === 303 && on.headers['set-cookie']?.[0] === 'detomate_optout=1; Path=/; Max-Age=31536000; SameSite=Lax; Secure' && on.headers.location === '/privacy/#opt-out', JSON.stringify([on.status, on.headers['set-cookie'], on.headers.location]));
  check('(c) /opt-out/off clears the cookie', off.status === 303 && off.headers['set-cookie']?.[0] === 'detomate_optout=; Path=/; Max-Age=0; SameSite=Lax; Secure', JSON.stringify(off.headers['set-cookie']));
}

// ---------------------------------------------------------------- (d) label cookie, (f) client label header
{
  const { log } = await upstreamAfter(() => site({ path: '/', headers: { Cookie: 'dlabel=human-phone' } }));
  check('(d) dlabel=human-phone becomes X-Detomate-Label on the mirror', log[0]?.headers['x-detomate-label'] === 'human-phone', JSON.stringify(log[0]?.headers));
}
{
  const { log } = await upstreamAfter(() => site({ method: 'POST', path: '/__detomate/api/start', headers: { Cookie: 'x=1; dlabel=human-tablet', 'Content-Type': 'application/json' }, body: '{}' }));
  check('(d) the label header is also sent with API calls', log[0]?.headers['x-detomate-label'] === 'human-tablet', JSON.stringify(log[0]?.headers));
}
{
  const m = await upstreamAfter(() => site({ path: '/', headers: { Cookie: 'dlabel=human-phone; detomate_optout=; other=secret' } }));
  const a = await upstreamAfter(() => site({ method: 'POST', path: '/__detomate/api/answer', headers: { Cookie: 'dlabel=human-phone; other=secret', 'Content-Type': 'application/json' }, body: '{}' }));
  check('(d) no Cookie header reaches the service, on the mirror or on API calls (only the label does)', m.log[0] && a.log[0] && !('cookie' in m.log[0].headers) && !('cookie' in a.log[0].headers), JSON.stringify([m.log[0]?.headers, a.log[0]?.headers]));
}
const hostile = [
  ['space', 'a b'],
  ['129 characters', 'a'.repeat(129)],
  ['quoted', '"human-phone"'],
  ['markup', '<script>alert(1)</script>'],
  ['encoded CRLF', 'x%0d%0aX-Evil:1'],
  ['semicolon payload', 'x;y'],
  ['slash', 'a/b'],
  ['non-ASCII', 'caf\u00e9'],
  ['comma', 'a,b'],
  ['colon', 'a:b'],
  ['empty', ''],
];
for (const [name, value] of hostile) {
  const { log } = await upstreamAfter(() => site({ path: '/', headers: { Cookie: `dlabel=${value}` } }), 400);
  const h = log[0]?.headers || {};
  const leaked = Object.keys(h).filter((k) => k.startsWith('x-evil'));
  const label = h['x-detomate-label'];
  // 'x;y' is a cookie "dlabel=x" followed by a cookie named "y": the label "x" is legal, so allow exactly that
  const expected = value === 'x;y' ? 'x' : undefined;
  check(`(d) hostile label (${name}) is not passed on`, log.length === 1 && label === expected && leaked.length === 0, JSON.stringify({ label, leaked }));
}
for (const value of ['a'.repeat(128), 'Human-Desktop_1.x-y', 'human-phone.k3j9x0a7q2zb.0123456789abcdef']) {
  const { log } = await upstreamAfter(() => site({ path: '/', headers: { Cookie: `dlabel=${value}` } }), 400);
  check(`(d) legal label (${value.length} chars) passes unchanged`, log[0]?.headers['x-detomate-label'] === value, log[0]?.headers['x-detomate-label']);
}
{
  const { log } = await upstreamAfter(() => site({ path: '/', headers: { 'X-Detomate-Label': 'evil', 'X-Detomate-Edge': 'e', 'X-Detomate-Edge-Sig': 's' } }));
  const h = log[0]?.headers || {};
  check('(f) client X-Detomate-Label dropped on the mirror (and edge headers)', log.length === 1 && !('x-detomate-label' in h) && !('x-detomate-edge' in h) && !('x-detomate-edge-sig' in h), JSON.stringify(h));
}
{
  const { log } = await upstreamAfter(() => site({ method: 'POST', path: '/__detomate/api/answer', headers: { 'X-Detomate-Label': 'evil', 'Content-Type': 'application/json' }, body: '{}' }));
  check('(f) client X-Detomate-Label dropped on API calls', log.length === 1 && !('x-detomate-label' in log[0].headers), JSON.stringify(log[0]?.headers));
}
{
  const { log } = await upstreamAfter(() => site({ path: '/', headers: { 'X-Detomate-Label': 'evil', Cookie: 'dlabel=human-desktop' } }));
  check('(f) with a valid cookie the cookie wins over a client header', log[0]?.headers['x-detomate-label'] === 'human-desktop', log[0]?.headers['x-detomate-label']);
}

// ---------------------------------------------------------------- (e) allow-list
const L = 'abcdefghijklmnopqrstuv'; // a 22-character load id
const denied = [
  ['GET', '/__detomate/admin/mix'],
  ['GET', '/__detomate/admin/'],
  ['GET', '/__detomate/check'],
  ['POST', '/__detomate/check'],
  ['POST', '/__detomate/api/verify'],
  ['GET', '/__detomate/api/verify'],
  ['POST', '/__detomate/api/verify/'],
  ['GET', '/__detomate/healthz'],
  ['GET', '/__detomate/continue?l=x&r=/'],
  ['GET', '/__detomate/unknown'],
  ['GET', '/__detomate'],
  ['GET', '/__detomate/'],
  ['GET', '/__detomate/api/'],
  ['POST', '/__detomate/api/start/'],
  ['POST', '/__detomate/api/start/extra'],
  ['GET', '/__detomate/a/'],
  ['GET', '/__detomate/a/x/y'],
  ['GET', '//__detomate//admin/mix'],
  ['GET', '/__detomate/a/../admin/mix'],
  ['GET', '/__detomate/a/%2e%2e/admin/mix'],
  ['GET', '/__detomate/a/..%2fadmin/mix'],
  ['GET', '/__detomate/a/%2e%2e%2fadmin%2fmix'],
  ['GET', '/__detomate/h/x/../../admin/mix'],
  ['GET', '/__detomate/ping/%2e%2e/check'],
  ['GET', '/__detomate/r/' + L + '/../../check'],
  ['GET', '/%5f%5fdetomate/admin/mix'],
  ['GET', '/__detomate/%61dmin/mix'],
  ['GET', '/__detomate/a/widget.js%00'],
  ['GET', '/__detomate/a/widget.js/'],
  ['GET', '/_mirror'],
];
{
  await getLog();
  for (const [method, path] of denied) {
    const r = await site({ method, path, body: method === 'POST' ? '{}' : undefined, headers: method === 'POST' ? { 'Content-Type': 'application/json' } : {} });
    check(`(e) ${method} ${path} -> 404`, r.status === 404 || (path.includes('%00') && r.status === 400), String(r.status));
  }
  await sleep(500);
  const log = await getLog();
  check('(e) none of those reached the service', log.length === 0, JSON.stringify(log.map((l) => l.url)));
}
{
  const allowed = [
    ['GET', '/__detomate/a/widget.js', '/__detomate/a/widget.js'],
    ['GET', '/__detomate/a/client_bg.wasm', '/__detomate/a/client_bg.wasm'],
    ['POST', '/__detomate/api/start', '/__detomate/api/start'],
    ['POST', '/__detomate/api/answer', '/__detomate/api/answer'],
    ['POST', '/__detomate/api/heavy', '/__detomate/api/heavy'],
    ['POST', '/__detomate/api/label', '/__detomate/api/label'],
    ['POST', '/__detomate/api/physics', '/__detomate/api/physics'],
    ['POST', `/__detomate/api/up/${L}`, `/__detomate/api/up/${L}`],
    ['GET', `/__detomate/h/${L}`, `/__detomate/h/${L}`],
    ['GET', `/__detomate/hi/${L}`, `/__detomate/hi/${L}`],
    ['GET', `/__detomate/ping/${L}?t=1`, `/__detomate/ping/${L}?t=1`],
    ['GET', `/__detomate/r/${L}/s.css`, `/__detomate/r/${L}/s.css`],
    ['GET', `/__detomate/r/${L}/f.ico`, `/__detomate/r/${L}/f.ico`],
  ];
  for (const [method, path, want] of allowed) {
    const { res, log } = await upstreamAfter(() => site({ method, path, headers: { 'X-Forwarded-For': '198.51.100.7', 'X-Detomate': L, ...(method === 'POST' ? { 'Content-Type': 'application/json' } : {}) }, body: method === 'POST' ? '{"a":1}' : undefined }), 150);
    const l = log[0];
    check(`(e) ${method} ${path} reaches the service as ${want}`, (res.status === 200 || res.status === 204) && log.length === 1 && l.url === want && l.method === method && l.headers['x-forwarded-for'] === '198.51.100.7' && l.headers['x-detomate'] === L, JSON.stringify({ s: res.status, n: log.length, u: l?.url }));
  }
  for (const [method, path] of [['GET', '/__detomate/api/label'], ['GET', '/__detomate/api/physics'], ['GET', '/__detomate/api/start'], ['POST', '/__detomate/a/widget.js'], ['POST', `/__detomate/h/${L}`], ['GET', `/__detomate/api/up/${L}`], ['PUT', `/__detomate/api/answer`]]) {
    const { res, log } = await upstreamAfter(() => site({ method, path, body: method === 'GET' ? undefined : 'x' }), 150);
    check(`(e) ${method} ${path} -> 405, not forwarded`, res.status === 405 && log.length === 0, `${res.status} ${log.length}`);
  }
  const big = await site({ method: 'POST', path: '/__detomate/api/answer', headers: { 'Content-Type': 'application/json' }, body: 'x'.repeat(301 * 1024) });
  check('(e) a 301 KiB body is refused with 413', big.status === 413, String(big.status));
  const lbl = await site({ method: 'POST', path: '/__detomate/api/label', headers: { 'Content-Type': 'application/json' }, body: 'x'.repeat(2048) });
  check('(e) a 2 KiB body on the label call is refused with 413', lbl.status === 413, String(lbl.status));
  const phys = await site({ method: 'POST', path: '/__detomate/api/physics', headers: { 'Content-Type': 'application/json' }, body: 'x'.repeat(33 * 1024) });
  check('(e) a 33 KiB body on the physics call is refused with 413', phys.status === 413, String(phys.status));
  for (const [what, headers] of [['the opt-out cookie', { Cookie: 'detomate_optout=1' }], ['Sec-GPC', { 'Sec-GPC': '1' }], ['DNT', { DNT: '1' }]]) {
    const { res, log } = await upstreamAfter(() => site({ method: 'POST', path: '/__detomate/api/physics', headers: { 'Content-Type': 'application/json', 'X-Forwarded-For': '198.51.100.7', ...headers }, body: '{"v":1,"data":{}}' }), 150);
    check(`(e) physics dump with ${what}: 202 and nothing forwarded`, res.status === 202 && log.length === 0, `${res.status} ${log.length}`);
  }
  const chunk = await upstreamAfter(() => site({ method: 'POST', path: `/__detomate/api/up/${L}`, body: Buffer.alloc(262144, 1) }), 150);
  check('(e) a 256 KiB upload chunk is accepted', chunk.res.status === 204 && chunk.log[0]?.body_bytes === 262144, `${chunk.res.status} ${chunk.log[0]?.body_bytes}`);
}

// the shadow instance: other sites' widget. An allow-list, embeddable, never the admin or check paths.
{
  for (const [method, path] of [['GET', '/__shadow/check'], ['GET', '/__shadow/admin/mix'], ['POST', '/__shadow/api/verify'], ['GET', '/__shadow/healthz'], ['POST', '/__shadow/api/label']]) {
    const { res, log } = await upstreamAfter(() => site({ method, path, body: method === 'POST' ? '{}' : undefined }), 150);
    check(`(shadow) ${method} ${path} -> 404, not forwarded`, res.status === 404 && log.length === 0, `${res.status} ${log.length}`);
  }
  for (const [method, path] of [['GET', '/__shadow/turnstile/v0/api.js?mode=alongside'], ['GET', '/__shadow/turnstile/v0/frame?sitekey=a&host=b'], ['GET', '/__shadow/a/frame.js'], ['POST', '/__shadow/turnstile/v0/siteverify'], ['POST', '/__shadow/turnstile/v0/outcome'], ['POST', '/__shadow/api/start']]) {
    const { res, log } = await upstreamAfter(() => site({ method, path, headers: { Cookie: 'detomate_pass=x' }, body: method === 'POST' ? '{}' : undefined }), 150);
    check(`(shadow) ${method} ${path} reaches the service without cookies`, res.status === 200 && log.length === 1 && log[0].url === path && log[0].headers.cookie === undefined, `${res.status} ${log[0]?.url}`);
    check(`(shadow) ${path}: the service's frame policy, no X-Frame-Options, no site policy`, res.headers['content-security-policy'] === (method === 'GET' ? "default-src 'stub'" : undefined) && res.headers['x-frame-options'] === undefined && res.headers['cross-origin-resource-policy'] === undefined, JSON.stringify(res.headers));
  }
  const opted = await upstreamAfter(() => site({ path: '/__shadow/a/frame.js', headers: { DNT: '1' } }), 150);
  check('(shadow) an opted-out browser is evaluated but not recorded', opted.log[0]?.headers['x-detomate-no-record'] === '1', JSON.stringify(opted.log[0]?.headers));
}

// upload path: request is streamed to the service, not buffered first
{
  await getLog();
  const t0 = Date.now();
  const stubT0 = JSON.parse(await ctl('/log')).length; // keep the log
  const r = await new Promise((resolve, reject) => {
    const req = http.request({ ...SITE, method: 'POST', path: `/__detomate/api/up/${L}`, headers: { 'Content-Length': 200000 } }, (res) => {
      res.resume();
      res.on('end', () => resolve(res.statusCode));
    });
    req.on('error', reject);
    req.write(Buffer.alloc(100000, 1));
    setTimeout(() => req.end(Buffer.alloc(100000, 2)), 900);
  });
  const log = await getLog();
  const l = log[0];
  const stubDelta = l ? l.t_end - l.t_headers : -1;
  console.log(`     upload: service saw headers ${l ? '' : '(none)'}, body took ${stubDelta} ms to arrive; client body took ~900 ms (${Date.now() - t0} ms total)`);
  check('(e) upload test: nginx streams the body (service sees the transfer take time)', r === 204 && l?.body_bytes === 200000 && stubDelta > 600, `${r} ${stubDelta}`);
  void stubT0;
}
{
  // the same, on a buffered location, for contrast: nginx would hand over the whole body at once
  await getLog();
  const r = await new Promise((resolve, reject) => {
    const req = http.request({ ...SITE, method: 'POST', path: '/__detomate/api/answer', headers: { 'Content-Length': 200000, 'Content-Type': 'application/json' } }, (res) => {
      res.resume();
      res.on('end', () => resolve(res.statusCode));
    });
    req.on('error', reject);
    req.write(Buffer.alloc(100000, 1));
    setTimeout(() => req.end(Buffer.alloc(100000, 2)), 900);
  });
  const l = (await getLog())[0];
  const d = l ? l.t_end - l.t_headers : -1;
  console.log(`     contrast (buffered location api/answer): body took ${d} ms to arrive at the service`);
  check('(e) contrast: other API calls are buffered (body arrives at once)', r === 200 && d < 300, `${r} ${d}`);
}

// ---------------------------------------------------------------- headers, caching, 404, redirects
{
  const r = await site({ path: '/' });
  const h = r.headers;
  const csp = h['content-security-policy'] || '';
  check('headers: page Cache-Control public, max-age=300', h['cache-control'] === 'public, max-age=300', h['cache-control']);
  check('headers: nosniff, Referrer-Policy, frame protections', h['x-content-type-options'] === 'nosniff' && h['referrer-policy'] === 'strict-origin-when-cross-origin' && h['x-frame-options'] === 'DENY', JSON.stringify(h));
  // The single remote origin allowed is the owner's own Umami server; anything else remote, any wildcard or inline script fails.
  const remote = (csp.match(/https?:\/\/[^\s;]+/g) ?? []).filter((o) => o !== 'https://a7s.hub13.xyz');
  check("headers: CSP allows 'self' scripts (+wasm-unsafe-eval) and only the owner's Umami host, worker-src 'self', nothing else remote", /script-src 'self' 'wasm-unsafe-eval' https:\/\/a7s\.hub13\.xyz;/.test(csp) && /connect-src 'self' https:\/\/a7s\.hub13\.xyz;/.test(csp) && /worker-src 'self'/.test(csp) && remote.length === 0 && !/\*|unsafe-inline|unsafe-eval(?!')/.test(csp.replace(/'wasm-unsafe-eval'/g, '')), csp);
  check('headers: no Server version leaked', !/\d/.test(h.server || ''), h.server);
  check('headers: page is HTML with charset', /^text\/html; charset=utf-8$/.test(h['content-type']), h['content-type']);
  const dup = r.raw.filter((x, i) => i % 2 === 0 && x.toLowerCase() === 'content-security-policy').length;
  check('headers: exactly one CSP header', dup === 1, String(dup));
}
{
  const r = await site({ path: '/assets/style.css?v=abc' });
  const r2 = await site({ path: '/assets/style.css' });
  check('headers: versioned asset cached for a year, immutable', r.status === 200 && r.headers['cache-control'] === 'public, max-age=31536000, immutable' && /text\/css/.test(r.headers['content-type']), JSON.stringify(r.headers));
  check('headers: unversioned asset cached 5 minutes', r2.headers['cache-control'] === 'public, max-age=300', r2.headers['cache-control']);
  check('headers: assets carry the security headers', !!r.headers['content-security-policy'] && r.headers['x-content-type-options'] === 'nosniff');
}
{
  const nf = await site({ path: '/nope/nothing/' });
  check('404: unknown page is a 404 with the site 404 page, no-store, security headers', nf.status === 404 && /Page not found/.test(nf.body.toString()) && nf.headers['cache-control'] === 'no-store' && !!nf.headers['content-security-policy'], `${nf.status} ${nf.headers['cache-control']}`);
  const nf2 = await site({ path: '/__detomate/admin/mix' });
  check('404: service paths show the same site 404 page', nf2.status === 404 && /Page not found/.test(nf2.body.toString()));
  const direct = await site({ path: '/404.html' });
  check('404: /404.html is not directly reachable', direct.status === 404 && /Page not found/.test(direct.body.toString()));
  const red = await site({ path: '/docs' });
  check('redirect: /docs -> /docs/ (relative Location, no host or port)', red.status === 301 && red.headers.location === '/docs/', `${red.status} ${red.headers.location}`);
  const robots = (await site({ path: '/robots.txt' })).body.toString();
  check('robots.txt: allows the site, disallows exactly /calibrate/ and /block-test/, points at the sitemap', /^Allow: \/$/m.test(robots) && /^Disallow: \/calibrate\/$/m.test(robots) && /^Disallow: \/block-test\/$/m.test(robots) && [...robots.matchAll(/^Disallow:/gm)].length === 2 && /Sitemap: https:\/\/detomate\.hub13\.xyz\/sitemap\.xml/.test(robots), robots);
  const smap = (await site({ path: '/sitemap.xml' })).body.toString();
  check('sitemap.xml does not list the disallowed pages', !/\/calibrate\/|\/block-test\//.test(smap), smap);
  check('sitemap.xml lists the visible sitemap page and carries lastmod dates', /<loc>https:\/\/detomate\.hub13\.xyz\/sitemap\/<\/loc>/.test(smap) && /<lastmod>\d{4}-\d{2}-\d{2}<\/lastmod>/.test(smap), smap.slice(0, 400));
  for (const md of ['/agents.md', '/docs/index.md', '/docs/quickstart.md']) {
    const r = await site({ path: md });
    check(`${md}: served as Markdown`, r.status === 200 && /^text\/markdown/.test(r.headers['content-type']) && /^# /.test(r.body.toString()), `${r.status} ${r.headers['content-type']}`);
  }
  const full = await site({ path: '/llms-full.txt' });
  check('llms-full.txt: plain text holding the setup steps and the quickstart', full.status === 200 && /^text\/plain/.test(full.headers['content-type']) && /## Add it to a site/.test(full.body.toString()) && /# Quickstart/.test(full.body.toString()), `${full.status} ${full.headers['content-type']}`);
  const llms = await site({ path: '/llms.txt' });
  check('llms.txt: plain text, names the project and its licence, lists the pages', llms.status === 200 && /^text\/plain/.test(llms.headers['content-type']) && /^# Detomate/.test(llms.body.toString()) && /AGPL-3\.0/.test(llms.body.toString()) && /\/how-it-works\//.test(llms.body.toString()), `${llms.status} ${llms.headers['content-type']}`);
  const og = await site({ path: '/assets/og.png' });
  check('og.png: served as a PNG', og.status === 200 && /^image\/png/.test(og.headers['content-type']) && og.body.subarray(0, 4).toString('hex') === '89504e47', `${og.status} ${og.headers['content-type']}`);
  const home = (await site({ path: '/' })).body.toString();
  const ld = [...home.matchAll(/<script type="application\/ld\+json">([\s\S]*?)<\/script>/g)].map((m) => JSON.parse(m[1]));
  const nodes = ld.flatMap((d) => d['@graph'] || []);
  const soft = nodes.find((n) => n['@type'] === 'SoftwareApplication');
  const src = nodes.find((n) => n['@type'] === 'SoftwareSourceCode');
  check('home: JSON-LD has a SoftwareApplication (with a free Offer) and a separate SoftwareSourceCode, every @type a plain string', nodes.every((n) => typeof n['@type'] === 'string') && !!soft && !!src && soft.offers?.price === '0' && soft.offers?.paymentAccepted === 'None (free)' && src.targetProduct?.['@id'] === soft['@id'], JSON.stringify([soft, src]));
  check('home: JSON-LD names the software, its licence and its repository', !!soft && !!src && /agpl-3\.0/.test(soft.license) && /github\.com\/grantstephens\/detomate/.test(src.codeRepository), JSON.stringify([soft, src]));
  check('home: one robots meta (index, not noindex), canonical, og:image and twitter card', (home.match(/<meta name="robots"/g) || []).length === 1 && !/noindex/.test(home) && /<link rel="canonical" href="https:\/\/detomate\.hub13\.xyz\/">/.test(home) && /og:image" content="https:\/\/detomate\.hub13\.xyz\/assets\/og\.png"/.test(home) && /twitter:card" content="summary_large_image"/.test(home));
  const phys = await site({ path: '/physics/' });
  const physJs = await site({ path: '/assets/physics.js' });
  const physWorker = await site({ path: '/assets/physics-worker.js' });
  check('physics: the hidden page and its two same-origin scripts are served, and the page is noindex and not in the sitemap',
    phys.status === 200 && /name="robots" content="noindex"/.test(phys.body.toString()) && /src="\/assets\/physics\.js"/.test(phys.body.toString())
      && physJs.status === 200 && /javascript/.test(physJs.headers['content-type'] || '') && physWorker.status === 200 && !/\/physics\//.test(smap),
    `${phys.status} ${physJs.status} ${physWorker.status}`);
  check('physics: the CSP lets its worker run (worker-src \'self\', no blob:) and the page loads no other origin',
    /worker-src 'self'/.test(phys.headers['content-security-policy'] || '') && !/blob:/.test(phys.headers['content-security-policy'] || ''));
  const sm = await site({ path: '/sitemap.xml' });
  check('sitemap.xml served as XML', sm.status === 200 && /xml/.test(sm.headers['content-type']), sm.headers['content-type']);
  const gz = await site({ path: '/docs/', headers: { 'Accept-Encoding': 'gzip' } });
  check('gzip for pages', gz.headers['content-encoding'] === 'gzip' && gz.headers.vary === 'Accept-Encoding', JSON.stringify(gz.headers));
  const head = await site({ method: 'HEAD', path: '/' });
  check('HEAD / works', head.status === 200);
}

// ---------------------------------------------------------------- (g) the guard: /block-test/ enforces, nothing else does
{
  const guard = (answer, extra = {}) => ({ path: '/block-test/', headers: { 'X-Test-Guard': answer, ...extra } });
  const upUrls = (log) => log.map((l) => l.url);

  const clear = await upstreamAfter(() => site(guard('clear', { Cookie: 'dlabel=human-phone; other=secret' })));
  const ch = clear.res.headers;
  check('(g) cleared: the page is served with no-store and the guard\'s verdict in X-Detomate-* headers', clear.res.status === 200 && /Block test/.test(clear.res.body.toString()) && ch['cache-control'] === 'no-store' && ch['x-detomate-trust'] === 'full' && ch['x-detomate-auto'] === '0.312' && ch['x-detomate-reasons'] === 'asn_geo_rdns:-0.12' && !('x-detomate-pass' in ch), JSON.stringify(ch));
  check('(g) one guard call per request, none to the main service (the page is not mirrored)', JSON.stringify(upUrls(clear.log)) === '["/__guard/check"]', JSON.stringify(upUrls(clear.log)));
  const gh = clear.log[0]?.headers || {};
  check('(g) the guard call carries the original URI, the label, and no cookie', gh['x-forwarded-uri'] === '/block-test/' && gh['x-detomate-label'] === 'human-phone' && !('cookie' in gh), JSON.stringify(gh));
  check('(g) security headers on the guarded page are the site\'s', /default-src 'none'/.test(ch['content-security-policy'] || '') && ch['x-content-type-options'] === 'nosniff', JSON.stringify(ch));

  const pass = await upstreamAfter(() => site(guard('pass', { Cookie: 'detomate_pass=NOTE.abc_-123; dlabel=x; other=secret' })));
  check('(g) pass cookie: only detomate_pass is forwarded to the guard, and its band is exposed', pass.res.status === 200 && pass.log[0]?.headers.cookie === 'detomate_pass=NOTE.abc_-123' && pass.res.headers['x-detomate-pass'] === '1' && pass.res.headers['x-detomate-band'] === '2' && !('x-detomate-trust' in pass.res.headers), JSON.stringify([pass.log[0]?.headers, pass.res.headers]));

  const chal = await upstreamAfter(() => site(guard('challenge')));
  check('(g) challenged: 401 with the guard\'s check page, not the block-test page', chal.res.status === 401 && chal.res.body.toString() === 'stub challenge' && !/Block test/.test(chal.res.body.toString()), `${chal.res.status} ${chal.res.body}`);
  check('(g) the challenge is fetched from the guard again, never from the main service', JSON.stringify(upUrls(chal.log)) === '["/__guard/check","/__guard/check"]', JSON.stringify(upUrls(chal.log)));
  const chh = chal.res.raw.map((x, i, a) => (i % 2 === 0 ? a[i].toLowerCase() : null)).filter(Boolean);
  check('(g) the challenge has exactly one Cache-Control and the site\'s CSP', chh.filter((x) => x === 'cache-control').length === 1 && chh.filter((x) => x === 'content-security-policy').length === 1 && /default-src 'none'/.test(chal.res.headers['content-security-policy']), chal.res.raw.join(' | '));

  const ref = await upstreamAfter(() => site(guard('refuse')));
  check('(g) refused: 403 with the guard\'s refusal, and the page content is not sent', ref.res.status === 403 && ref.res.body.toString() === 'stub refused', `${ref.res.status} ${ref.res.body}`);

  // An enforcing page enforces whatever the browser asks: opted-out visitors are checked like anyone,
  // and the guard is told, on every call, to write nothing down.
  const nr = (log) => log.map((l) => l.headers['x-detomate-no-record']);
  for (const [name, headers] of [
    ['opt-out cookie', { Cookie: 'detomate_optout=1' }],
    ['Sec-GPC', { 'Sec-GPC': '1' }],
    ['DNT', { DNT: '1' }],
  ]) {
    const o = await upstreamAfter(() => site(guard('refuse', headers)));
    check(`(g) ${name}: still checked, and refused when the guard says so (403, no page)`, o.res.status === 403 && o.res.body.toString() === 'stub refused' && !/Block test/.test(o.res.body.toString()), `${o.res.status} ${JSON.stringify(upUrls(o.log))}`);
    check(`(g) ${name}: every guard call carries X-Detomate-No-Record: 1`, o.log.length === 2 && nr(o.log).every((v) => v === '1'), JSON.stringify(nr(o.log)));
    const c = await upstreamAfter(() => site(guard('challenge', headers)));
    check(`(g) ${name}: challenged like anyone (401, the check page, no block-test page)`, c.res.status === 401 && c.res.body.toString() === 'stub challenge', `${c.res.status}`);
    const k = await upstreamAfter(() => site(guard('clear', headers)));
    check(`(g) ${name}: served when the guard clears it, with one no-record call`, k.res.status === 200 && /Block test/.test(k.res.body.toString()) && k.log.length === 1 && nr(k.log)[0] === '1', `${k.res.status} ${JSON.stringify(nr(k.log))}`);
  }
  {
    // Not opted out: no such header, even when the client sends one.
    const plain = await upstreamAfter(() => site(guard('refuse', { 'X-Detomate-No-Record': '1' })));
    check('(g) not opted out: the guard calls carry no X-Detomate-No-Record, even when the client sent one', plain.log.length === 2 && nr(plain.log).every((v) => v === undefined), JSON.stringify(nr(plain.log)));
    // A calibration run pauses the opt-out, so what it sends is recorded as usual.
    const cal = await upstreamAfter(() => site(guard('clear', { Cookie: 'detomate_optout=1; detomate_calibrating=1' })));
    check('(g) opted out but in a calibration run: recorded as usual (no no-record header)', cal.log.length === 1 && nr(cal.log)[0] === undefined, JSON.stringify(nr(cal.log)));
  }

  {
    // The label cookie the calibration run sets reaches the guard too (as X-Detomate-Label), so the guard's
    // line carries the same run as the main site's. A value that is not shaped like a label is dropped.
    const lab = await upstreamAfter(() => site(guard('clear', { Cookie: 'dlabel=human-phone.abcdefghijkl.0123456789abcdef' })));
    check('(g) the calibration label reaches the guard as X-Detomate-Label', lab.log.length === 1 && lab.log[0].headers['x-detomate-label'] === 'human-phone.abcdefghijkl.0123456789abcdef', JSON.stringify(lab.log.map((l) => l.headers['x-detomate-label'])));
    const junk = await upstreamAfter(() => site(guard('clear', { Cookie: 'dlabel=a b;c' })));
    check('(g) a label-shaped-wrong cookie is not forwarded to the guard', junk.log.length === 1 && junk.log[0].headers['x-detomate-label'] === undefined, JSON.stringify(junk.log.map((l) => l.headers['x-detomate-label'])));
  }

  const spec = await upstreamAfter(() => site(guard('clear', { 'Sec-Purpose': 'prefetch' })));
  check('(g) a prefetch of the guarded page is refused without asking anyone (no usable copy to skip the check)', spec.res.status === 503 && spec.log.length === 0 && !/Block test/.test(spec.res.body.toString()), `${spec.res.status} ${JSON.stringify(upUrls(spec.log))}`);

  // Everything under the prefix is guarded: no spelling of the page's path reaches the file without the guard.
  const spellings = ['/block-test/index.html', '/block-test//index.html', '//block-test//index.html', '/block-test/%69ndex.html', '/block-test/./index.html', '/block-test/x/../index.html', '/%62lock-test/%69ndex.html'];
  for (const sp of spellings) {
    const r = await upstreamAfter(() => site({ path: sp, headers: { 'X-Test-Guard': 'refuse' } }), 200);
    check(`(g) ${sp}: refused by the guard like /block-test/ (403, no page)`, r.res.status === 403 && r.res.body.toString() === 'stub refused' && r.log.length === 2 && r.log.every((l) => l.url === '/__guard/check'), `${r.res.status} ${r.res.body.toString().slice(0, 60)} ${JSON.stringify(upUrls(r.log))}`);
    const c = await upstreamAfter(() => site({ path: sp, headers: { 'X-Test-Guard': 'challenge' } }), 200);
    check(`(g) ${sp}: challenged by the guard like /block-test/ (401, no page)`, c.res.status === 401 && c.res.body.toString() === 'stub challenge', `${c.res.status} ${c.res.body.toString().slice(0, 60)}`);
    const ok = await upstreamAfter(() => site({ path: sp, headers: { 'X-Test-Guard': 'clear' } }), 200);
    check(`(g) ${sp}: served only after the guard cleared it`, ok.res.status === 200 && /Block test/.test(ok.res.body.toString()) && upUrls(ok.log)[0] === '/__guard/check', `${ok.res.status} ${JSON.stringify(upUrls(ok.log))}`);
  }
  {
    // with the guard unreachable the page is a 500 under every spelling, never the file
    await ctl('/down');
    const bad = [];
    for (const sp of ['/block-test/', '/block-test/index.html', '/block-test//index.html', '/block-test/%69ndex.html']) {
      const r = await site({ path: sp });
      if (r.status !== 500 || /Block test/.test(r.body.toString())) bad.push(`${sp}:${r.status}`);
    }
    await ctl('/up');
    check('(g) guard down: every spelling of the page is a 500 and never serves the file', bad.length === 0, bad.join(' '));
  }
  for (const sp of ['/block-test/other', '/block-test/index.html.', '/block-test/index.htm', '/block-test/index.html/']) {
    const r = await upstreamAfter(() => site({ path: sp, headers: { 'X-Test-Guard': 'clear' } }), 200);
    check(`(g) ${sp}: nothing under the prefix but the page itself (404, no page)`, r.res.status === 404 && !/Block test/.test(r.res.body.toString()), `${r.res.status}`);
  }

  // X-Detomate-Render: 1 only on the render subrequest, cleared everywhere else
  {
    const hdr = (log) => log.map((l) => l.headers['x-detomate-render']);
    const ch = await upstreamAfter(() => site(guard('challenge', { 'X-Detomate-Render': '1' })));
    check('(g) challenge: the first guard call has no render header (even when the client sent one), the render call has 1', ch.log.length === 2 && hdr(ch.log)[0] === undefined && hdr(ch.log)[1] === '1', JSON.stringify(hdr(ch.log)));
    const clr = await upstreamAfter(() => site(guard('clear', { 'X-Detomate-Render': '1' })));
    check('(g) cleared: no render call at all, and the client-sent header is not forwarded', clr.log.length === 1 && hdr(clr.log)[0] === undefined, JSON.stringify(hdr(clr.log)));
    const refs = await upstreamAfter(() => site(guard('refuse', { 'X-Detomate-Render': '1' })));
    check('(g) refused: render header on the second call only', refs.log.length === 2 && hdr(refs.log)[0] === undefined && hdr(refs.log)[1] === '1', JSON.stringify(hdr(refs.log)));
    const R = { 'X-Detomate-Render': '1' };
    const probes = (H) => [
      ['mirror', () => site({ path: '/docs/', headers: H })],
      ['api start', () => site({ method: 'POST', path: '/__detomate/api/start', headers: { ...H, 'Content-Type': 'application/json' }, body: '{}' })],
      ['label call', () => site({ method: 'POST', path: '/__detomate/api/label', headers: { ...H, 'Content-Type': 'application/json' }, body: '{}' })],
      ['widget file', () => site({ path: '/__detomate/a/widget.js', headers: H })],
      ['guard asset', () => site({ path: '/__guard/a/loader.js', headers: H })],
      ['guard answer', () => site({ method: 'POST', path: '/__guard/api/answer', headers: { ...H, 'Content-Type': 'application/json' }, body: '{}' })],
      ['guard continue', () => site({ path: '/__guard/continue?l=abc&r=%2F', headers: H })],
    ];
    for (const [name, act] of probes(R)) {
      const r = await upstreamAfter(act, 250);
      check(`(g) ${name}: a client-sent X-Detomate-Render is not forwarded`, r.log.length >= 1 && r.log.every((l) => !('x-detomate-render' in l.headers)), JSON.stringify(hdr(r.log)));
    }
    const N = { 'X-Detomate-No-Record': '1' };
    for (const [name, act] of probes(N)) {
      const r = await upstreamAfter(act, 250);
      check(`(g) ${name}: a client-sent X-Detomate-No-Record is not forwarded`, r.log.length >= 1 && r.log.every((l) => !('x-detomate-no-record' in l.headers)), JSON.stringify(nr(r.log)));
    }
  }

  const other = await upstreamAfter(() => site({ path: '/docs/', headers: { 'X-Test-Guard': 'refuse' } }));
  check('(g) every other page is untouched by the guard (still mirrored, never refused)', other.res.status === 200 && JSON.stringify(upUrls(other.log)) === '["/__detomate/check"]', `${other.res.status} ${JSON.stringify(upUrls(other.log))}`);

  const slashless = await site({ path: '/block-test', headers: { 'X-Test-Guard': 'refuse' } });
  check('(g) /block-test (no slash) is only a redirect to the guarded URL', slashless.status === 301 && slashless.headers.location === '/block-test/' && slashless.body.length < 400, `${slashless.status} ${slashless.headers.location}`);

  // The guard's own endpoints: an allow-list, like the main service's.
  for (const [method, path] of [['GET', '/__guard/check'], ['GET', '/__guard/healthz'], ['GET', '/__guard/admin/mix'], ['POST', '/__guard/api/verify'], ['POST', '/__guard/api/start'], ['GET', '/__guard/a/../check']]) {
    const r = await upstreamAfter(() => site({ method, path }));
    check(`(g) ${method} ${path} is not exposed (404, nothing reaches the guard)`, r.res.status === 404 && r.log.length === 0, `${r.res.status} ${JSON.stringify(upUrls(r.log))}`);
  }
  const asset = await upstreamAfter(() => site({ path: '/__guard/a/loader.js', headers: { Cookie: 'detomate_pass=N; other=secret' } }));
  check('(g) the guard\'s files are proxied, without the visitor\'s cookies', asset.res.status === 200 && asset.log[0]?.url === '/__guard/a/loader.js' && !('cookie' in (asset.log[0]?.headers || {})), JSON.stringify(asset.log[0]?.headers));
  const ans = await upstreamAfter(() => site({ method: 'POST', path: '/__guard/api/answer', headers: { 'Content-Type': 'application/json', Cookie: 'dlabel=human-phone; other=secret', 'X-Detomate-Label': 'evil' }, body: '{}' }));
  check('(g) POST /__guard/api/answer is proxied with the validated label only', ans.res.status === 200 && ans.log[0]?.url === '/__guard/api/answer' && ans.log[0]?.headers['x-detomate-label'] === 'human-phone' && !('cookie' in ans.log[0].headers), JSON.stringify(ans.log[0]?.headers));
  const wrong = await upstreamAfter(() => site({ method: 'GET', path: '/__guard/api/answer' }));
  check('(g) GET on a POST endpoint is 405', wrong.res.status === 405 && wrong.log.length === 0, String(wrong.res.status));
  const up = await upstreamAfter(() => site({ method: 'POST', path: '/__guard/api/up/abc_DEF-123', headers: { 'Content-Type': 'application/octet-stream' }, body: Buffer.alloc(2048) }));
  check('(g) the guard\'s upload test is proxied', up.res.status === 204 && up.log[0]?.url === '/__guard/api/up/abc_DEF-123', `${up.res.status} ${JSON.stringify(upUrls(up.log))}`);
  const cont = await upstreamAfter(() => site({ path: '/__guard/continue?l=abc&r=%2Fblock-test%2F', headers: { Cookie: 'detomate_pass=N; other=secret' } }));
  check('(g) the no-script continuation is proxied with its query and the pass cookie only', cont.res.status === 200 && cont.log[0]?.url === '/__guard/continue?l=abc&r=%2Fblock-test%2F' && cont.log[0]?.headers.cookie === 'detomate_pass=N', JSON.stringify(cont.log[0]));
}

// ---------------------------------------------------------------- (i) the CDN's client round-trip headers reach the service
{
  const RTT = { 'X-Edge-Tcp-Rtt': '42', 'X-Edge-Quic-Rtt': '57', 'X-Edge-Http-Version': 'HTTP/2', 'X-Edge-Tls-Version': 'TLSv1.3', 'X-Forwarded-For': '198.51.100.230' };
  const post = { 'Content-Type': 'application/json' };
  const cases = [
    ['mirror (a page view)', () => site({ path: '/docs/', headers: RTT }), '/__detomate/check'],
    ['GET /__detomate/a/widget.js', () => site({ path: '/__detomate/a/widget.js', headers: RTT }), '/__detomate/a/widget.js'],
    ['GET /__detomate/ping', () => site({ path: `/__detomate/ping/${L}`, headers: RTT }), `/__detomate/ping/${L}`],
    ['GET /__detomate/h', () => site({ path: `/__detomate/h/${L}`, headers: RTT }), `/__detomate/h/${L}`],
    ['POST /__detomate/api/start', () => site({ method: 'POST', path: '/__detomate/api/start', headers: { ...RTT, ...post }, body: '{}' }), '/__detomate/api/start'],
    ['POST /__detomate/api/answer', () => site({ method: 'POST', path: '/__detomate/api/answer', headers: { ...RTT, ...post }, body: '{}' }), '/__detomate/api/answer'],
    ['POST /__detomate/api/heavy', () => site({ method: 'POST', path: '/__detomate/api/heavy', headers: { ...RTT, ...post }, body: '{}' }), '/__detomate/api/heavy'],
    ['POST /__detomate/api/label', () => site({ method: 'POST', path: '/__detomate/api/label', headers: { ...RTT, ...post }, body: '{}' }), '/__detomate/api/label'],
    ['POST /__detomate/api/up', () => site({ method: 'POST', path: `/__detomate/api/up/${L}`, headers: RTT, body: Buffer.alloc(1024) }), `/__detomate/api/up/${L}`],
    ['GET /__guard/a', () => site({ path: '/__guard/a/loader.js', headers: RTT }), '/__guard/a/loader.js'],
    ['GET /__guard/ping', () => site({ path: `/__guard/ping/${L}`, headers: RTT }), `/__guard/ping/${L}`],
    ['GET /__guard/continue', () => site({ path: '/__guard/continue?l=abc&r=%2F', headers: RTT }), '/__guard/continue?l=abc&r=%2F'],
    ['POST /__guard/api/answer', () => site({ method: 'POST', path: '/__guard/api/answer', headers: { ...RTT, ...post }, body: '{}' }), '/__guard/api/answer'],
    ['POST /__guard/api/heavy', () => site({ method: 'POST', path: '/__guard/api/heavy', headers: { ...RTT, ...post }, body: '{}' }), '/__guard/api/heavy'],
    ['POST /__guard/api/up', () => site({ method: 'POST', path: `/__guard/api/up/${L}`, headers: RTT, body: Buffer.alloc(1024) }), `/__guard/api/up/${L}`],
  ];
  for (const [name, action, url] of cases) {
    const { log } = await upstreamAfter(action, 250);
    const h = log[0]?.headers || {};
    check(`(i) ${name}: the CDN's headers reach the service`, log.length === 1 && log[0].url === url && h['x-edge-tcp-rtt'] === '42' && h['x-edge-quic-rtt'] === '57' && h['x-edge-http-version'] === 'HTTP/2' && h['x-edge-tls-version'] === 'TLSv1.3', JSON.stringify({ n: log.length, u: log[0]?.url, t: h['x-edge-tcp-rtt'], q: h['x-edge-quic-rtt'], hv: h['x-edge-http-version'], tv: h['x-edge-tls-version'] }));
  }
  // The guard's auth subrequest and its challenge-render call (two calls to /__guard/check).
  const chal = await upstreamAfter(() => site({ path: '/block-test/', headers: { ...RTT, 'X-Test-Guard': 'challenge' } }));
  check('(i) the guard\'s auth subrequest and challenge render both carry the RTT headers', chal.log.length === 2 && chal.log.every((l) => l.url === '/__guard/check' && l.headers['x-edge-tcp-rtt'] === '42' && l.headers['x-edge-quic-rtt'] === '57'), JSON.stringify(chal.log.map((l) => [l.url, l.headers['x-edge-tcp-rtt'], l.headers['x-edge-quic-rtt']])));
  const clear = await upstreamAfter(() => site({ path: '/block-test/', headers: { ...RTT, 'X-Test-Guard': 'clear' } }));
  check('(i) the guard\'s auth subrequest carries them when the page is cleared', clear.res.status === 200 && clear.log.length === 1 && clear.log[0].headers['x-edge-tcp-rtt'] === '42', JSON.stringify(clear.log.map((l) => l.headers['x-edge-tcp-rtt'])));
  // Absent stays absent: nothing is invented on the way.
  const none = await upstreamAfter(() => site({ path: `/__detomate/ping/${L}`, headers: { 'X-Forwarded-For': '198.51.100.231' } }), 250);
  const nh = none.log[0]?.headers || {};
  check('(i) no RTT header is sent when the visitor-facing request had none', none.log.length === 1 && !('x-edge-tcp-rtt' in nh) && !('x-edge-quic-rtt' in nh), JSON.stringify(nh));
  // Only one of the two present.
  const tcp = await upstreamAfter(() => site({ path: `/__detomate/ping/${L}`, headers: { 'X-Edge-Tcp-Rtt': '9', 'X-Forwarded-For': '198.51.100.232' } }), 250);
  const th = tcp.log[0]?.headers || {};
  check('(i) a lone TCP header is forwarded and no QUIC header is invented', th['x-edge-tcp-rtt'] === '9' && !('x-edge-quic-rtt' in th), JSON.stringify(th));
}

// ---------------------------------------------------------------- (h) real address and rate limits
{
  const post = (extra = {}) => site({ method: 'POST', path: '/__detomate/api/answer', headers: { 'Content-Type': 'application/json', ...extra }, body: '{}' });
  const run = async (n, headersFor, opts = {}) => {
    const out = [];
    for (let i = 0; i < n; i++) out.push((await site({ method: 'POST', path: '/__detomate/api/answer', headers: { 'Content-Type': 'application/json', ...headersFor(i) }, body: '{}', ...opts })).status);
    return out;
  };
  const count = (a, v) => a.filter((x) => x === v).length;

  await getLog();
  const calib = await run(25, () => ({ 'X-Forwarded-For': '198.51.100.210' }));
  check('(h) a calibration run (25 calls in a burst) is never limited', count(calib, 200) === 25, JSON.stringify(count(calib, 429)));

  const flood = await run(90, () => ({ 'X-Forwarded-For': '198.51.100.211' }));
  check('(h) a client that keeps going is answered 429 after the burst (about 60 calls pass)', count(flood, 200) >= 59 && count(flood, 200) <= 64 && count(flood, 429) >= 25 && count(flood, 200) + count(flood, 429) === 90, `${count(flood, 200)} ok, ${count(flood, 429)} limited`);
  const other = await post({ 'X-Forwarded-For': '198.51.100.212' });
  check('(h) another client address is unaffected by that flood', other.status === 200, String(other.status));

  const spoofLeft = await run(90, (i) => ({ 'X-Forwarded-For': `203.0.113.${(i % 200) + 1}, 198.51.100.213` }));
  check('(h) via a trusted proxy the rightmost untrusted address is the client: made-up entries on the left do not help', count(spoofLeft, 429) >= 25, `${count(spoofLeft, 200)} ok, ${count(spoofLeft, 429)} limited`);

  const distinct = await run(90, (i) => ({ 'X-Forwarded-For': `198.51.100.${(i % 30) + 100}` }));
  check('(h) via a trusted proxy distinct clients are counted separately (no limit for 30 clients with 3 calls each)', count(distinct, 200) === 90, `${count(distinct, 429)} limited`);

  // 127.0.0.2 is not in trusted-proxies.conf: whatever it sends, it is limited under its own address
  const untrusted = await run(90, (i) => ({ 'X-Forwarded-For': `203.0.113.${(i % 200) + 1}`, 'X-Real-IP': `203.0.113.${(i % 200) + 1}` }), { localAddress: '127.0.0.2' });
  check('(h) an untrusted peer cannot choose its address: forged X-Forwarded-For/X-Real-IP do not dodge the limit', count(untrusted, 429) >= 25, `${count(untrusted, 200)} ok, ${count(untrusted, 429)} limited`);
  const untrustedPage = await site({ path: '/privacy/', localAddress: '127.0.0.2', headers: { 'X-Forwarded-For': '203.0.113.7' } });
  check('(h) the untrusted peer still gets pages', untrustedPage.status === 200, String(untrustedPage.status));

  // the mirror: the page is always served; past the limit the COPY is dropped
  await getLog();
  const statuses = [];
  for (let i = 0; i < 100; i++) statuses.push((await site({ path: '/privacy/', headers: { 'X-Forwarded-For': '198.51.100.214' } })).status);
  await sleep(1200);
  const mirrored = (await getLog()).length;
  check('(h) mirror: 100 page views in a burst are all served', count(statuses, 200) === 100, JSON.stringify(statuses.filter((x) => x !== 200)));
  check('(h) mirror: past the burst the copy is dropped (about 60 of 100 reach the service)', mirrored >= 55 && mirrored <= 66, String(mirrored));
  const calmMirror = await upstreamAfter(() => site({ path: '/privacy/', headers: { 'X-Forwarded-For': '198.51.100.215' } }));
  check('(h) mirror: another client address is still mirrored', calmMirror.log.length === 1, String(calmMirror.log.length));
}

console.log(`\n${passes} passed, ${failures} failed`);
process.exit(failures ? 1 : 0);
