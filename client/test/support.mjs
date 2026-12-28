// Test support: builds client/dist when stale, loads the real WASM, and fakes the DOM,
// the service and workers. Not a test file itself.
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, readdirSync, readFileSync, statSync } from 'node:fs';
import { fileURLToPath, pathToFileURL } from 'node:url';

const root = fileURLToPath(new URL('../../', import.meta.url));
const dist = `${root}client/dist/`;
const outputs = ['loader.js', 'widget.js', 'worker.js', 'glpool.js', 'api.js', 'frame.js', 'client.js', 'client_bg.wasm'];

function newest(dir, ext) {
  let t = 0;
  for (const f of readdirSync(dir)) if (f.endsWith(ext)) t = Math.max(t, statSync(dir + f).mtimeMs);
  return t;
}

function ensureBuilt() {
  const sources = Math.max(
    newest(`${root}client/src/`, '.js'),
    newest(`${root}crates/detomate-client/src/`, '.rs'),
    newest(`${root}crates/detomate-pow/src/`, '.rs'),
  );
  const stale = outputs.some((f) => !existsSync(dist + f) || statSync(dist + f).mtimeMs < sources);
  if (!stale) return;
  const r = spawnSync('bash', [`${root}client/build.sh`], { encoding: 'utf8' });
  if (r.status !== 0) throw new Error(`client/build.sh failed:\n${r.stdout}\n${r.stderr}`);
}

ensureBuilt();
const glue = await import(pathToFileURL(`${dist}client.js`).href);
glue.initSync({ module: readFileSync(`${dist}client_bg.wasm`) });

export const loader = await import(pathToFileURL(`${dist}loader.js`).href);
export const { boot: bootFrame } = await import(pathToFileURL(`${dist}frame.js`).href);
export const apiSource = readFileSync(`${dist}api.js`, 'utf8');
export const { solveJob, workerRender, workerGl, readRealm } = await import(pathToFileURL(`${dist}worker.js`).href);
export const glpool = await import(pathToFileURL(`${dist}glpool.js`).href);

export const b64uDecode = (s) => Buffer.from(s, 'base64url');
export const b64uEncode = (b) => Buffer.from(b).toString('base64url');

// ---- minimal DOM -----------------------------------------------------------------------

function matcher(selector) {
  const m = /^([a-z0-9]*)((?:\.[a-z-]+)?)((?:\[[a-z-]+="[^"]*"\])*)$/.exec(selector);
  if (!m) throw new Error(`fake DOM: unsupported selector ${selector}`);
  const cls = m[2].slice(1);
  const attrs = [...m[3].matchAll(/\[([a-z-]+)="([^"]*)"\]/g)].map((a) => [a[1], a[2]]);
  return (el) =>
    (!m[1] || el.tag === m[1]) &&
    (!cls || (el.getAttribute('class') || '').split(' ').includes(cls)) &&
    attrs.every(([k, v]) => el.getAttribute(k) === v);
}

export class El {
  constructor(tag) {
    this.tag = tag;
    this.attrs = new Map();
    this.children = [];
    this.parentNode = null;
    this.text = '';
    this.listeners = new Map();
    this.events = [];
    this.focused = false;
    this.style = {};
  }
  setAttribute(k, v) {
    this.attrs.set(k, String(v));
  }
  getAttribute(k) {
    return this.attrs.has(k) ? this.attrs.get(k) : null;
  }
  get textContent() {
    return this.text;
  }
  set textContent(v) {
    this.text = String(v);
    this.children = [];
  }
  get nextSibling() {
    const sibs = this.parentNode.children;
    return sibs[sibs.indexOf(this) + 1] || null;
  }
  appendChild(c) {
    c.remove();
    c.parentNode = this;
    this.children.push(c);
    return c;
  }
  insertBefore(c, ref) {
    c.remove();
    c.parentNode = this;
    this.children.splice(ref ? this.children.indexOf(ref) : this.children.length, 0, c);
    return c;
  }
  remove() {
    if (this.parentNode) this.parentNode.children.splice(this.parentNode.children.indexOf(this), 1);
    this.parentNode = null;
  }
  closest(tag) {
    for (let e = this; e; e = e.parentNode) if (e.tag === tag) return e;
    return null;
  }
  querySelectorAll(selector) {
    const match = matcher(selector);
    const out = [];
    const walk = (e) => {
      for (const c of e.children) {
        if (match(c)) out.push(c);
        walk(c);
      }
    };
    walk(this);
    return out;
  }
  querySelector(selector) {
    return this.querySelectorAll(selector)[0] || null;
  }
  addEventListener(type, fn) {
    this.listeners.set(type, fn);
  }
  click() {
    return this.listeners.get('click')();
  }
  dispatchEvent(ev) {
    this.events.push(ev);
    return true;
  }
  focus() {
    this.focused = true;
  }
}

export class Doc {
  constructor() {
    this.body = new El('body');
    this.baseURI = 'https://site.example/page';
  }
  createElement(tag) {
    return new El(tag);
  }
  querySelector(s) {
    return this.body.querySelector(s);
  }
  getElementById(id) {
    return this.body.querySelector(`[id="${id}"]`);
  }
}

/** Interstitial page: `<main>` holding the embedded challenge JSON. */
export function interstitialDoc(challenge) {
  const doc = new Doc();
  const main = doc.body.appendChild(new El('main'));
  main.appendChild(new El('h1')).textContent = 'Checking your browser';
  const json = main.appendChild(new El('script'));
  json.setAttribute('id', 'detomate-challenge');
  json.textContent = JSON.stringify(challenge);
  return doc;
}

/** Widget page: `<form><script data-field=...></form>`; returns the pieces. */
export function widgetDoc(attrs = {}, withForm = true) {
  const doc = new Doc();
  const form = withForm ? doc.body.appendChild(new El('form')) : null;
  const script = (form || doc.body).appendChild(new El('script'));
  for (const [k, v] of Object.entries(attrs)) script.setAttribute(`data-${k}`, v);
  return { doc, form, script };
}

export const statusOf = (doc) => doc.querySelector('[role="status"]');

// ---- fake service, location, worker ---------------------------------------------------------

const ORIGIN = 'https://svc.example';
const P = '/__detomate';

export function probe(overrides = {}) {
  const load = 'LOAD'.repeat(5) + 'xy';
  return {
    v: 1,
    next: 'probe',
    load,
    chal: 'signed-challenge-token',
    prefix: b64uEncode(Buffer.from('0123456789abcdef')),
    bits: 8,
    count: 4,
    ttl_s: 300,
    h: `${P}/h/${load}`,
    hi: `${P}/hi/${load}`,
    api: `${P}/api/answer`,
    ...overrides,
  };
}

/**
 * Mock `fetch`. `start` is the body returned by /api/start; `answers` is a queue of
 * `[httpStatus, body]` for /api/answer (the last one repeats); `heavies` likewise for /api/heavy.
 */
export function mockFetch({ start = probe(), answers = [[200, passBody()]], heavies = [[200, passBody()]], kept = true, pingDelay = 0, pingStatus = 204, upDelay = 0, upByteDelay = 0, upHang = Infinity, upStatus = 204 } = {}) {
  const log = [];
  let i = 0;
  let j = 0;
  let k = 0;
  const reply = (status, body) => ({
    ok: status >= 200 && status < 300,
    status,
    json: async () => {
      if (body === undefined) throw new SyntaxError('no body');
      return body;
    },
  });
  const fetch = async (url, init = {}) => {
    const u = new URL(url);
    const json = typeof init.body === 'string';
    const entry = { url, path: u.pathname, init, body: json ? JSON.parse(init.body) : undefined, at: performance.now() };
    if (init.body && !json) entry.bytes = init.body.length;
    log.push(entry);
    if (u.pathname === `${P}/api/start`) return reply(200, start);
    if (u.pathname === `${P}/api/answer`) {
      const [status, body] = answers[Math.min(i++, answers.length - 1)];
      return reply(status, body);
    }
    if (u.pathname === `${P}/api/heavy`) {
      const [status, body] = heavies[Math.min(j++, heavies.length - 1)];
      return reply(status, body);
    }
    if (u.pathname.startsWith(`${P}/h/`)) return reply(204);
    if (u.pathname === `${P}/api/pass`) return reply(200, { v: 1, ok: kept });
    if (u.pathname.startsWith(`${P}/ping/`)) {
      await new Promise((r) => setTimeout(r, pingDelay));
      if (pingStatus === 0) throw new TypeError('network down');
      return reply(pingStatus);
    }
    if (u.pathname.startsWith(`${P}/api/up/`)) {
      // Per chunk: `upDelay` ms plus `upByteDelay` ms per byte (a number, or a function of the chunk index);
      // `upStatus` is one status or one per chunk (the last repeats); chunks from index `upHang` on never
      // answer. The request rejects with an AbortError when its signal fires.
      const idx = k++;
      const status = Array.isArray(upStatus) ? upStatus[Math.min(idx, upStatus.length - 1)] : upStatus;
      const perByte = typeof upByteDelay === 'function' ? upByteDelay(idx) : upByteDelay;
      await new Promise((resolve, reject) => {
        const abort = () => {
          clearTimeout(timer);
          reject(new DOMException('aborted', 'AbortError'));
        };
        const timer = idx >= upHang ? null : setTimeout(() => {
          init.signal?.removeEventListener('abort', abort);
          resolve();
        }, upDelay + perByte * entry.bytes);
        if (init.signal?.aborted) abort();
        else init.signal?.addEventListener('abort', abort, { once: true });
      });
      entry.doneAt = performance.now();
      if (status === 0) throw new TypeError('network down');
      return reply(status, status === 204 ? undefined : { v: 1, error: 'too_large' });
    }
    throw new Error(`unexpected fetch ${url}`);
  };
  return {
    fetch,
    log,
    answers: () => log.filter((e) => e.path === `${P}/api/answer`),
    heavies: () => log.filter((e) => e.path === `${P}/api/heavy`),
    pings: () => log.filter((e) => e.path.startsWith(`${P}/ping/`)),
    ups: () => log.filter((e) => e.path.startsWith(`${P}/api/up/`)),
  };
}

/** The `Next` a probe answer returns when the heavy stage follows. */
export function heavyBody(overrides = {}) {
  return {
    v: 1,
    next: 'heavy',
    load: 'LOAD'.repeat(5) + 'xy',
    chal: 'heavy-challenge-token',
    prefix: b64uEncode(Buffer.from('0123456789abcdef')),
    bits: 3,
    count: 4,
    mem: 10,
    ttl_s: 300,
    api: `${P}/api/heavy`,
    ...overrides,
  };
}

export const upSpec = (bytes = 524288, budget_ms = 1500) => ({ api: `${P}/api/up/${'LOAD'.repeat(5)}xy`, bytes, budget_ms });
export const pingPath = `${P}/ping/${'LOAD'.repeat(5)}xy`;

export const passBody = () => ({ v: 1, next: 'pass', pass: 'NOTE.abc', exp: 1767225600, trust: 'full' });
export const errorBody = (error) => [400, { v: 1, error }];

export function fakeLocation() {
  const calls = [];
  return {
    origin: ORIGIN,
    calls,
    replace: (u) => calls.push(['replace', u]),
    assign: (u) => calls.push(['assign', u]),
    reload: () => calls.push(['reload']),
  };
}

/**
 * Worker double running the real `worker.js` solver, render probe and gl probe. `scope` stands for the Worker's
 * global (`OffscreenCanvas`, `navigator`); the default has no `OffscreenCanvas`, so the render probe answers `null`.
 */
export class RealWorker {
  constructor(scope = {}) {
    this.terminated = false;
    this.scope = scope;
  }
  /** The reply to a `{ render: true }` message. */
  answerRender() {
    queueMicrotask(() => this.onmessage?.({ data: { render: workerRender(this.scope) } }));
  }
  /** The reply to a `{ gl: true, g, s }` message. */
  answerGl(job) {
    queueMicrotask(() => this.onmessage?.({ data: { gl: workerGl(this.scope, job.g, job.s) } }));
  }
  postMessage(job) {
    if (job.render) return this.answerRender();
    if (job.gl) return this.answerGl(job);
    solveJob(job).then(
      (nonces) => this.onmessage?.({ data: { nonces } }),
      () => this.onmessage?.({ data: { error: 'x' } }),
    );
  }
  terminate() {
    this.terminated = true;
  }
}

/** Worker that never answers. */
export class HungWorker extends RealWorker {
  postMessage() {}
}

export function makeEnv(overrides = {}) {
  const loc = fakeLocation();
  const server = overrides.server || mockFetch();
  const workers = [];
  const env = {
    fetch: server.fetch,
    document: overrides.document,
    location: loc,
    dateNow: () => Date.now(),
    perfNow: () => performance.now(),
    timeZone: () => 'Europe/London',
    setTimeout: (f, ms) => {
      const t = setTimeout(f, ms);
      if (ms >= 60000) t.unref(); // a widget's renewal must not hold the test process open
      return t;
    },
    clearTimeout: (t) => clearTimeout(t),
    createWorker: () => {
      const w = new (overrides.Worker || RealWorker)(overrides.scope);
      workers.push(w);
      return w;
    },
    CustomEvent,
    getRandomValues: (a) => crypto.getRandomValues(a),
    ...overrides.env,
  };
  return { env, loc, server, workers };
}

export const interstitialCfg = (ret = '/page?a=1&b=%20x#frag') => ({
  mode: 'interstitial',
  ret,
  api: `${ORIGIN}${P}`,
  origin: ORIGIN,
  field: 'detomate',
  anchor: null,
});

export const widgetCfg = (script, field = 'detomate') => ({
  mode: 'widget',
  ret: null,
  api: `${ORIGIN}${P}`,
  origin: ORIGIN,
  field,
  anchor: script,
});

/** Check every nonce against the puzzle bound to the submitted `s0`, with node:crypto. */
export function assertSolution(assert, answer, prefixB64, bits) {
  const prefix = b64uDecode(prefixB64);
  const signalsHash = createHash('sha256').update(b64uDecode(answer.s0)).digest();
  let last = -1;
  for (const n of answer.nonces) {
    assert.ok(Number.isSafeInteger(n) && n > last, `nonce ${n} increasing integer`);
    last = n;
    const nonce = Buffer.alloc(8);
    nonce.writeBigUInt64LE(BigInt(n));
    const d = createHash('sha256').update(prefix).update(signalsHash).update(nonce).digest();
    let zeros = 0;
    for (const byte of d) {
      if (byte === 0) zeros += 8;
      else {
        zeros += Math.clz32(byte) - 24;
        break;
      }
    }
    assert.ok(zeros >= bits, `nonce ${n} has ${zeros} < ${bits} zero bits`);
  }
}
