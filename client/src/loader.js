// Detomate browser loader (ES module, no dependencies).
//
// Script element attributes: data-mode = interstitial|widget (default widget),
// data-return (interstitial: path to go back to), data-api (widget: service base URL,
// default: the service the script was loaded from), data-field (widget: hidden input
// name, default "detomate"). No cookies, no storage, no third-party requests.
import init, { sha256 } from './client.js';
import { readRealm } from './worker.js';
import { POOL_SIZE, readAsked, SCENES, SCENE_SIDE } from './glpool.js';

const SPIN_MS = 20; // fixed duration of the timer-resolution probe
const DEADLINE_MS = 30000; // overall limit for solving
const HEAVY_DEADLINE_MS = 90000; // the memory-hard puzzle takes longer; its challenge lives 300 s
const REQUEST_TIMEOUT_MS = 15000;
const BUSY_RETRIES = 3; // a 429 changes nothing on the server: the same body is sent again
const REFRESH_LEAD_MS = 60000; // a widget's note is renewed this long before it expires ...
const REFRESH_MIN_MS = 300000; // ... but never sooner than this, whatever the client's clock says
const PING_MAX = 6; // latency pings before the solve
const PING_BUDGET_MS = 1200; // wall time after which no further ping starts
const PING_SECOND_MAX_MS = 3000; // ...except the second ping, which is sent unless the first took longer than this
const UP_MAX = 4194304; // most bytes the upload test may send in total
const UP_RAMP = [32768, 65536, 131072, 262144]; // planned chunk sizes; the last repeats
const UP_MIN = 16384; // a chunk that would be smaller ends the upload
const UP_CHUNKS_MAX = 16;
const UP_BUDGET_MS = 1500; // when the server names no budget
const UP_SHARE = 0.5; // a chunk is sized to use at most this share of the time left
const DONE_PAUSE_MS = 450; // the interstitial shows every step ticked this long before it moves on
const UP_GRACE_MS = 400; // a chunk is aborted this long after the budget has run out
const HW_BUDGET_MS = 60; // hard stop for the hardware probes: the remaining ones are skipped
const RENDER_STOP_MS = 400; // hard stop for a Worker's answer (render_consistency and gl_signature)
const LEAK_FRAME = /eval at|\[as \w+\]|Proxy|<computed>/; // a first stack frame inside a wrapper
const HW_CHASE_KIB = [16, 64, 256, 1024];
const HW_CHASE_WARM = 20000;
const HW_CHASE_MAX = 400000;
const MAX_RESTARTS = 2;
const RESTARTABLE = ['bad_solution', 'expired', 'replayed', 'unknown_load']; // outside the interstitial

class Failure extends Error {
  constructor(code) {
    super(code);
    this.code = code;
  }
}

function b64uEncode(bytes) {
  let s = '';
  for (let i = 0; i < bytes.length; i++) s += String.fromCharCode(bytes[i]);
  return btoa(s).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
}

function b64uDecode(text) {
  const s = atob(text.replace(/-/g, '+').replace(/_/g, '/'));
  const out = new Uint8Array(s.length);
  for (let i = 0; i < s.length; i++) out[i] = s.charCodeAt(i);
  return out;
}

/** A same-origin absolute path: one leading slash, no scheme, no backslash. */
const isPath = (p) => typeof p === 'string' && p.length <= 2048 && /^\/(?![/\\])[\x21-\x7e]*$/.test(p);

/** Only http(s) URLs may be navigated to or linked. */
function isHttpUrl(u) {
  try {
    const p = new URL(u).protocol;
    return p === 'https:' || p === 'http:';
  } catch (_e) {
    return false;
  }
}

/**
 * Module `clock_tz_consistency` payload taken before solving. Spins for a fixed
 * duration (never a fixed iteration count) reading the performance clock.
 */
function collectS0(env) {
  const ts0 = env.dateNow();
  const p0 = env.perfNow();
  const end = p0 + SPIN_MS;
  let prev = p0;
  let res = 0;
  for (let n = 1, t = env.perfNow(); t < end; n++, t = env.perfNow()) {
    const d = t - prev;
    if (d > 0 && (res === 0 || d < res)) res = d;
    prev = t;
    // A frozen performance clock must not hang the page.
    if (n % 4096 === 0 && env.dateNow() - ts0 > 4 * SPIN_MS) break;
  }
  const clock = { ts0, p0, res };
  try {
    const tz = env.timeZone();
    if (typeof tz === 'string' && tz) clock.tz = tz;
  } catch (_e) {
    // Intl unavailable: leave the key out.
  }
  return { clock_tz_consistency: clock };
}

let chaseSink = 0; // keeps the pointer chase observable so it is never optimised away

/** Nanoseconds per dependent load over one random cycle of `kib` KiB; null when the budget ran out first. */
function chase(env, kib, res, t0) {
  const n = kib * 256;
  const next = new Int32Array(n);
  for (let i = 0; i < n; i++) next[i] = i;
  for (let i = n - 1; i > 0; i--) {
    // Sattolo: one cycle through every slot.
    const j = Math.floor(Math.random() * i);
    const t = next[i];
    next[i] = next[j];
    next[j] = t;
  }
  let p = 0;
  for (let i = 0; i < HW_CHASE_WARM; i++) p = next[p];
  const want = Math.max(2, 20 * res);
  const start = env.perfNow();
  let hops = 0;
  let batch = 2048;
  let elapsed = 0;
  while (hops < HW_CHASE_MAX) {
    for (let i = 0; i < batch; i++) p = next[p];
    hops += batch;
    const now = env.perfNow();
    elapsed = now - start;
    if (elapsed >= want || now - t0 >= HW_BUDGET_MS) break;
    batch = Math.min(batch * 2, HW_CHASE_MAX - hops);
  }
  chaseSink = p;
  return hops > 0 && elapsed > 0 ? Math.round((elapsed * 1e8) / hops) / 100 : null; // ns per hop, 2 decimals
}

/**
 * Module `hardware_probes` payload: NaN sign byte, WebGL strings, cache pointer chase and
 * navigator numbers. Each probe is isolated; none runs after `HW_BUDGET_MS`. Never throws.
 */
function collectHardware(env, res) {
  const t0 = env.perfNow();
  const out = {};
  const over = () => env.perfNow() - t0 >= HW_BUDGET_MS;
  try {
    const zero = Number(String(0)); // not constant-foldable
    const f = new Float64Array(1);
    f[0] = zero / zero;
    out.nan = new Uint8Array(f.buffer)[7];
  } catch (_e) {
    // Typed arrays unavailable: leave the key out.
  }
  try {
    if (env.document && !over()) {
      const canvas = env.document.createElement('canvas');
      const gl = canvas.getContext('webgl') || canvas.getContext('experimental-webgl');
      if (!gl) {
        out.gl = null;
      } else {
        const str = (v) => String(v).slice(0, 200);
        const ext = gl.getExtension('WEBGL_debug_renderer_info');
        out.gl = ext
          ? { renderer: str(gl.getParameter(ext.UNMASKED_RENDERER_WEBGL)), vendor: str(gl.getParameter(ext.UNMASKED_VENDOR_WEBGL)) }
          : { renderer: str(gl.getParameter(gl.RENDERER)), vendor: str(gl.getParameter(gl.VENDOR)) };
        try {
          const lose = gl.getExtension('WEBGL_lose_context');
          if (lose) lose.loseContext();
        } catch (_e) {
          // Releasing is best effort.
        }
      }
    }
  } catch (_e) {
    // WebGL failed: leave the key out.
  }
  try {
    const sizes = {};
    for (const kib of HW_CHASE_KIB) {
      if (over()) break;
      const ns = chase(env, kib, res, t0);
      if (ns !== null) sizes[kib] = ns;
    }
    out.chase = sizes;
  } catch (_e) {
    // Leave the key out.
  }
  const nav = env.navigator;
  if (nav) {
    try {
      if (nav.webdriver === true) out.wd = true; // the automation flag; never sent otherwise
    } catch (_e) {
      // Leave the key out.
    }
    for (const [k, name] of [['cores', 'hardwareConcurrency'], ['touch', 'maxTouchPoints'], ['mem', 'deviceMemory']]) {
      try {
        if (Number.isFinite(nav[name])) out[k] = nav[name];
      } catch (_e) {
        // Leave the key out.
      }
    }
  }
  out.ms = Math.round((env.perfNow() - t0) * 10) / 10;
  return out;
}

/**
 * Send `message` to a fresh dedicated Worker. Resolves to `pick(reply)`, or `null` when the Worker is
 * unavailable, fails, or has not answered after `RENDER_STOP_MS`. Never rejects; the Worker is always terminated.
 */
function askWorker(env, message, pick) {
  return new Promise((resolve) => {
    let w = null;
    let timer;
    const done = (value) => {
      env.clearTimeout(timer);
      try {
        if (w) w.terminate();
      } catch (_e) {
        // Already gone.
      }
      resolve(value);
    };
    timer = env.setTimeout(() => done(null), RENDER_STOP_MS);
    try {
      w = env.createWorker();
      w.onmessage = ({ data }) => done(pick(data));
      w.onerror = w.onmessageerror = () => done(null);
      w.postMessage(message);
    } catch (_e) {
      done(null);
    }
  });
}

/** A Worker's WebGL and navigator readings for `render_consistency`, or `null`. */
const askRenderWorker = (env) =>
  askWorker(env, { render: true }, (data) => (data && data.render && typeof data.render === 'object' ? data.render : null));

/** A Worker's answer to the asked `gl_signature` readings (`{ g, s }`), or `null`. */
const askGlWorker = (env, asked) =>
  askWorker(env, { gl: true, g: asked.g, s: asked.s }, (data) => (data && data.gl && typeof data.gl === 'object' ? data.gl : null));

/** The server's per-visit `p` (docs/contracts/randomness.md): the asked pool indices and scene ids, or `null` when it names none. */
function askedOf(p) {
  if (!p || typeof p !== 'object' || !Array.isArray(p.g) || !Array.isArray(p.s)) return null;
  const ints = (a, n) => [...new Set(a.filter((i) => Number.isInteger(i) && i >= 0 && i < n))];
  return { g: ints(p.g, POOL_SIZE), s: ints(p.s, SCENES) };
}

/**
 * Whether a WebGL function on the page looks wrapped: calling the real `getParameter` with an invalid
 * receiver throws, and the first stack frame of that error is the caller unless a wrapper sits in between.
 * Browsers whose stacks have no `at` frames (Firefox, Safari) never match. Never throws.
 */
function webglWrapped(env) {
  try {
    const gl = env.WebGLRenderingContext;
    const fn = gl && gl.prototype && gl.prototype.getParameter;
    if (typeof fn !== 'function') return false;
    try {
      fn.call({}, 1);
    } catch (e) {
      const stack = e && typeof e.stack === 'string' ? e.stack : '';
      const frame = stack.split('\n').find((l) => /^\s*at\s/.test(l));
      return frame !== undefined && LEAK_FRAME.test(frame);
    }
  } catch (_e) {
    // Not a reading.
  }
  return false;
}

/**
 * Module `render_consistency` payload: the page's WebGL and navigator readings against a Worker's
 * (`worker` is the pending reply from `askRenderWorker`, started earlier so it ran alongside the hardware
 * probes). Each half is isolated; the payload is always produced. Never throws.
 */
async function collectRender(env, worker, t0) {
  let gl = null;
  try {
    if (env.document) {
      const canvas = env.document.createElement('canvas');
      gl = canvas.getContext('webgl') || canvas.getContext('experimental-webgl');
    }
  } catch (_e) {
    // No WebGL half; the navigator values are still read.
  }
  const page = readRealm(gl, env.navigator);
  const leak = webglWrapped(env);
  const theirs = await worker;
  return { page, worker: theirs, leak, ms: Math.round((env.perfNow() - t0) * 10) / 10 };
}

/**
 * Module `gl_signature` payload: the asked WebGL readings and scene hashes as the page sees them, and as a
 * Worker does (`worker` is the pending reply from `askGlWorker`, started earlier). The page half runs before
 * the Worker is awaited so both overlap. Resolves to `null` on any failure; never rejects.
 */
async function collectGlSignature(env, asked, worker) {
  let page = null;
  let r;
  try {
    if (env.document) {
      const create = (kind) => {
        const canvas = env.document.createElement('canvas');
        canvas.width = canvas.height = SCENE_SIDE;
        return canvas.getContext(kind) || (kind === 'webgl' ? canvas.getContext('experimental-webgl') : null);
      };
      page = readAsked(create, asked.g, asked.s);
      r = readRealm(create('webgl'), null).renderer;
    }
  } catch (_e) {
    // The page half is left out.
  }
  try {
    const theirs = await worker;
    const out = {};
    if (r !== undefined) out.r = r;
    if (page) out.page = page;
    if (theirs) out.worker = theirs;
    return out;
  } catch (_e) {
    return null;
  }
}

/** Settle as `promise` does, or fail with `network` when it has not after `REQUEST_TIMEOUT_MS`. */
function withTimeout(env, promise) {
  return new Promise((resolve, reject) => {
    const timer = env.setTimeout(() => reject(new Failure('network')), REQUEST_TIMEOUT_MS);
    promise.then(resolve, reject).finally(() => env.clearTimeout(timer));
  });
}

/** Load the WASM. A download that fails or stalls is `network`; anything else means this browser cannot run it. */
const loadWasm = (env) =>
  withTimeout(
    env,
    init().catch((e) => {
      throw new Failure(e instanceof TypeError && typeof WebAssembly === 'object' ? 'network' : 'solver');
    }),
  );

/**
 * Whether the browser kept the pass cookie the answer set. Only an explicit `ok: false` says no: a proxy
 * that does not expose the endpoint, or any failure, must not stop a visitor who passed.
 */
async function cookieKept(cfg, env) {
  const ctl = new AbortController();
  const timer = env.setTimeout(() => ctl.abort(), REQUEST_TIMEOUT_MS);
  try {
    const res = await env.fetch(`${cfg.api}/api/pass`, { credentials: 'same-origin', cache: 'no-store', signal: ctl.signal });
    return !res.ok || (await res.json()).ok !== false;
  } catch (_e) {
    return true;
  } finally {
    env.clearTimeout(timer);
  }
}

/** `postOnce`, sent again after a `429` (every heavy slot taken, or the proxy's rate limit). */
async function postJson(env, url, body, credentials) {
  for (let n = 1; ; n++) {
    const reply = await postOnce(env, url, body, credentials);
    if (reply !== null) return reply;
    if (n > BUSY_RETRIES) throw new Failure('busy');
    await new Promise((r) => env.setTimeout(r, n * 1000));
  }
}

/** The reply's JSON, or `null` for a `429`. */
async function postOnce(env, url, body, credentials) {
  const ctl = new AbortController();
  const timer = env.setTimeout(() => ctl.abort(), REQUEST_TIMEOUT_MS);
  try {
    const res = await env.fetch(url, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
      credentials,
      cache: 'no-store',
      signal: ctl.signal,
    });
    if (res.status === 429) return null;
    let data = null;
    try {
      data = await res.json();
    } catch (_e) {
      // Not JSON: handled below.
    }
    if (!data || typeof data !== 'object') throw new Failure(`http_${res.status}`);
    if (typeof data.error === 'string') throw new Failure(data.error);
    if (!res.ok) throw new Failure(`http_${res.status}`);
    return data;
  } catch (e) {
    throw e instanceof Failure ? e : new Failure('network');
  } finally {
    env.clearTimeout(timer);
  }
}

/**
 * `[tcp, tls, req]` in ms from this page's own navigation entry (null when the page reused a connection,
 * the entry is missing, or anything throws). Recorded for study, never judged: a proxied browser's connect
 * phase includes the proxy's onward connection, a direct one's does not (render-and-transport.md, 4g).
 */
function navTiming(env) {
  try {
    const e = env.navEntry?.();
    if (!e || !(e.secureConnectionStart > 0)) return null;
    const t = [e.secureConnectionStart - e.connectStart, e.connectEnd - e.secureConnectionStart, e.responseStart - e.requestStart];
    if (!(t[0] >= 0) || !(t[1] > 0) || !(t[2] > 0)) return null;
    const proto = typeof e.nextHopProtocol === 'string' && /^[A-Za-z0-9/.-]{1,12}$/.test(e.nextHopProtocol) ? e.nextHopProtocol : '';
    return { nav: t.map((x) => Math.round(x * 10) / 10), proto };
  } catch (_e) {
    return null;
  }
}

/** Sequential round trips to the ping path; a failed ping ends the loop. Never throws. */
async function pingRtts(env, url) {
  const rtts = [];
  const start = env.perfNow();
  // The server times the gap between two pings' arrivals, so a slow path (a distant proxy: 1.5 s round trips) must
  // still get a second ping or the server has nothing to measure: it is sent unless the first took over 3 s.
  for (let i = 0; i < PING_MAX; i++) {
    const elapsed = env.perfNow() - start;
    if (i > 0 && elapsed >= PING_BUDGET_MS && !(i === 1 && elapsed < PING_SECOND_MAX_MS)) break;
    const ctl = new AbortController();
    const timer = env.setTimeout(() => ctl.abort(), REQUEST_TIMEOUT_MS);
    try {
      const t0 = env.perfNow();
      const res = await env.fetch(`${url}?i=${i}`, { credentials: 'omit', cache: 'no-store', signal: ctl.signal });
      if (!res.ok) break;
      rtts.push(env.perfNow() - t0);
    } catch (_e) {
      break;
    } finally {
      env.clearTimeout(timer);
    }
  }
  return rtts;
}

/** POST one chunk of random bytes, aborted after `wall` ms; resolves to the fetch duration in ms, or null when it failed. Never rejects. */
async function uploadChunk(env, url, bytes, credentials, wall) {
  const ctl = new AbortController();
  const timer = env.setTimeout(() => ctl.abort(), Math.min(wall, REQUEST_TIMEOUT_MS));
  try {
    const body = new Uint8Array(bytes);
    for (let o = 0; o < bytes; o += 65536) env.getRandomValues(body.subarray(o, o + 65536));
    const t0 = env.perfNow();
    const res = await env.fetch(url, { method: 'POST', body, credentials, cache: 'no-store', signal: ctl.signal });
    return res.ok ? env.perfNow() - t0 : null;
  } catch (_e) {
    return null;
  } finally {
    env.clearTimeout(timer);
  }
}

/**
 * Time-boxed upload: growing chunks, one after another, until `total` bytes, `UP_CHUNKS_MAX`
 * chunks or `budget` ms; later chunks shrink to what the measured rate can send in half the time
 * left, and every chunk is aborted when the budget plus `UP_GRACE_MS` has passed. Resolves to the
 * wall time from the first chunk's start to the last successful chunk's end, or null when no chunk
 * succeeded. A failed or aborted chunk ends the loop. Never rejects.
 */
async function upload(env, url, total, budget, credentials) {
  const t0 = env.perfNow();
  let sent = 0;
  let rate = 0; // bytes per ms of the previous chunk
  let end = null;
  for (let n = 0; n < UP_CHUNKS_MAX && sent < total; n++) {
    let size = Math.min(UP_RAMP[Math.min(n, UP_RAMP.length - 1)], total - sent);
    const left = budget - (env.perfNow() - t0);
    if (n > 0) {
      if (left <= 0) break;
      size = Math.min(size, Math.floor(rate * left * UP_SHARE));
      if (size < UP_MIN) break;
    }
    const ms = await uploadChunk(env, url, size, credentials, left + UP_GRACE_MS);
    if (ms === null) break;
    sent += size;
    rate = size / ms;
    end = env.perfNow();
  }
  return end === null ? null : end - t0;
}

/** `heavy` is only valid as the reply to a probe answer (`allowHeavy`). */
function checkNext(d, allowHeavy = false) {
  switch (d && d.next) {
    case 'pass':
      if (typeof d.pass === 'string') return d;
      break;
    case 'gate':
      if (typeof d.url === 'string') return d;
      break;
    case 'refuse':
      return d;
    case 'heavy':
      if (
        allowHeavy && typeof d.load === 'string' && typeof d.chal === 'string' &&
        typeof d.prefix === 'string' && Number.isInteger(d.bits) && Number.isInteger(d.count) &&
        Number.isInteger(d.mem) && isPath(d.api)
      ) {
        return d;
      }
      break;
    case 'probe':
      if (
        typeof d.load === 'string' && typeof d.chal === 'string' && typeof d.prefix === 'string' &&
        Number.isInteger(d.bits) && Number.isInteger(d.count) && isPath(d.h) && isPath(d.api)
      ) {
        return d;
      }
      break;
  }
  throw new Failure('bad_response');
}

/** Run the solver in a worker with an overall deadline; a worker error is a failure. */
function solveInWorker(env, job) {
  return new Promise((resolve, reject) => {
    const w = env.createWorker();
    let timer;
    const done = (settle, value) => {
      env.clearTimeout(timer);
      w.terminate();
      settle(value);
    };
    timer = env.setTimeout(() => done(reject, new Failure('timeout')), job.mem === undefined ? DEADLINE_MS : HEAVY_DEADLINE_MS);
    w.onmessage = ({ data }) =>
      data && data.nonces && data.nonces.length === job.count
        ? done(resolve, Array.from(data.nonces))
        : done(reject, new Failure('solver'));
    w.onerror = w.onmessageerror = () => done(reject, new Failure('solver'));
    try {
      w.postMessage(job);
    } catch (_e) {
      done(reject, new Failure('solver'));
    }
  });
}

/**
 * Interstitial calls send same-origin cookies. A widget sends none unless its script tag says
 * data-credentials="same-origin" (a host that reads its own cookie, e.g. a ground-truth label, at its proxy).
 */
function credentialsOf(cfg) {
  return cfg.mode === 'interstitial' || cfg.credentials === 'same-origin' ? 'same-origin' : 'omit';
}

/** One challenge -> answer (-> heavy) round trip. Returns a validated `pass|gate|refuse` response. */
async function attempt(cfg, env, ui) {
  let ch;
  if (cfg.mode === 'interstitial') {
    const el = env.document.getElementById('detomate-challenge');
    try {
      ch = JSON.parse(el.textContent);
    } catch (_e) {
      throw new Failure('bad_response');
    }
  } else {
    ch = await postJson(env, `${cfg.api}/api/start`, { v: 1, turnstile: cfg.turnstile, stamp: cfg.stamp }, credentialsOf(cfg));
  }
  ch = checkNext(ch);
  if (ch.next !== 'probe') return ch;

  ui.stage('look');
  const wasm = loadWasm(env);
  wasm.catch(() => {}); // surfaced when awaited below
  // Before the hidden request and the solve: no CPU contention, bracket unchanged.
  const rtts = isPath(ch.ping) ? await pingRtts(env, cfg.origin + ch.ping) : [];
  const sig = collectS0(env);
  sig.latency_probe = { rtts };
  const nav = navTiming(env);
  if (nav) {
    sig.latency_probe.nav = nav.nav;
    if (nav.proto) sig.latency_probe.navp = nav.proto;
  }
  // The Worker starts first so its round trip overlaps the hardware probes.
  const renderT0 = env.perfNow();
  const worker = askRenderWorker(env);
  const asked = askedOf(ch.p);
  const glWorker = asked ? askGlWorker(env, asked) : null;
  sig.hardware_probes = collectHardware(env, sig.clock_tz_consistency.res);
  const glSignature = asked ? collectGlSignature(env, asked, glWorker) : null;
  sig.render_consistency = await collectRender(env, worker, renderT0);
  const gl = glSignature && (await glSignature);
  if (gl) sig.gl_signature = gl;
  const s0 = new TextEncoder().encode(JSON.stringify(sig));
  await wasm;
  ui.stage('solve');
  const signalsHash = sha256(s0);
  // Fired right before the solve starts: the server brackets the solve between this
  // hit and the answer, and its timing is evidence in its own right.
  try {
    env
      .fetch(cfg.origin + ch.h, {
        headers: { 'X-Detomate': ch.load },
        credentials: 'omit',
        cache: 'no-store',
      })
      .catch(() => {});
  } catch (_e) {
    // Ignored by design.
  }
  const nonces = await solveInWorker(env, {
    prefix: b64uDecode(ch.prefix),
    bits: ch.bits,
    count: ch.count,
    signalsHash,
  });
  const s1 = { clock_tz_consistency: { ts1: env.dateNow(), p1: env.perfNow() } };
  ui.stage('send');
  const answer = await postJson(
    env,
    cfg.origin + ch.api,
    { v: 1, mode: cfg.mode, load: ch.load, chal: ch.chal, nonces, s0: b64uEncode(s0), s1 },
    credentialsOf(cfg),
  );
  const next = checkNext(answer, true);
  if (next.next !== 'heavy') return next;
  ui.stage('heavy');

  // Heavy stage: memory-hard puzzle bound to a zero signals hash, in the worker.
  const creds = credentialsOf(cfg);
  const up = next.up;
  // The upload runs on the main thread while the worker solves.
  const uploading = up && isPath(up.api) && Number.isInteger(up.bytes) && up.bytes > 0 && up.bytes <= UP_MAX
    ? upload(env, cfg.origin + up.api, up.bytes, Number.isFinite(up.budget_ms) && up.budget_ms > 0 ? up.budget_ms : UP_BUDGET_MS, creds)
    : Promise.resolve(null);
  const [heavyNonces, upMs] = await Promise.all([
    solveInWorker(env, { prefix: b64uDecode(next.prefix), bits: next.bits, count: next.count, mem: next.mem }),
    uploading,
  ]);
  const heavy = await postJson(
    env,
    cfg.origin + next.api,
    { v: 1, mode: cfg.mode, load: next.load, chal: next.chal, nonces: heavyNonces, ...(upMs === null ? {} : { up_ms: upMs }) },
    creds,
  );
  return checkNext(heavy);
}

/** The stages the interstitial shows, in order. `heavy` is only added when the server asks for it. */
const STEPS = {
  look: ['Looking at your browser', 'Screen, clock, graphics and a few timing checks.'],
  solve: ['Solving a small puzzle', 'A short calculation: cheap for one real browser, costly for a bot making thousands of requests.'],
  send: ['Sending the answer', 'Your browser reports what it found.'],
  heavy: ['A larger puzzle', 'The first check was not conclusive, so this one is bigger and comes with a short upload test.'],
};
const STEP_ORDER = ['look', 'solve', 'send', 'heavy'];

/** The progress list under the interstitial's status line. Absent (a no-op) outside the interstitial. */
function makeSteps(doc, after) {
  const box = doc.createElement('div');
  box.setAttribute('class', 'dt-box');
  box.setAttribute('data-p', '0');
  const bar = doc.createElement('div');
  bar.setAttribute('class', 'dt-bar');
  bar.appendChild(doc.createElement('i'));
  const list = doc.createElement('ol');
  list.setAttribute('class', 'dt-steps');
  list.setAttribute('aria-label', 'Progress');
  box.appendChild(bar);
  box.appendChild(list);
  after.parentNode.insertBefore(box, after.nextSibling);
  const items = {};
  const add = (name) => {
    const li = doc.createElement('li');
    li.setAttribute('data-state', 'todo');
    const mark = doc.createElement('span');
    mark.setAttribute('class', 'dt-mark');
    mark.setAttribute('aria-hidden', 'true');
    const body = doc.createElement('span');
    const title = doc.createElement('b');
    title.textContent = STEPS[name][0];
    const dots = doc.createElement('span');
    dots.setAttribute('class', 'dt-dots');
    dots.setAttribute('aria-hidden', 'true');
    for (let i = 0; i < 3; i++) dots.appendChild(doc.createElement('i'));
    title.appendChild(dots);
    const what = doc.createElement('small');
    what.textContent = STEPS[name][1];
    body.appendChild(title);
    body.appendChild(what);
    li.appendChild(mark);
    li.appendChild(body);
    list.appendChild(li);
    items[name] = li;
  };
  for (const n of ['look', 'solve', 'send']) add(n);
  return {
    /** `look`, `solve`, `send`, `heavy` (active from there), `done`, or an outcome that stopped it. */
    set(name) {
      if (name === 'refused' || name === 'failed') {
        // Stop where it was: keep the finished steps, mark the running one, leave the bar alone.
        box.setAttribute('data-outcome', name);
        for (const n of STEP_ORDER) {
          if (items[n] && items[n].getAttribute('data-state') === 'active') {
            items[n].setAttribute('data-state', 'stopped');
            items[n].setAttribute('aria-current', 'false');
          }
        }
        return;
      }
      if (name === 'heavy' && !items.heavy) add('heavy');
      const shown = STEP_ORDER.filter((n) => items[n]);
      const at = shown.indexOf(name);
      shown.forEach((n, i) => {
        const li = items[n];
        li.setAttribute('data-state', name === 'done' || i < at ? 'done' : i === at ? 'active' : 'todo');
        li.setAttribute('aria-current', i === at ? 'step' : 'false');
      });
      // The bar: 0 to 3 while a step runs, 4 when everything is done.
      box.setAttribute('data-p', name === 'done' ? '4' : String(Math.max(0, at)));
    },
  };
}

function makeUi(cfg, env) {
  const doc = env.document;
  let el = cfg.mode === 'interstitial' ? doc.querySelector('[role="status"]') : null;
  if (!el) {
    el = doc.createElement('p');
    el.setAttribute('role', 'status');
    el.setAttribute('aria-live', 'polite');
    if (cfg.anchor) {
      cfg.anchor.parentNode.insertBefore(el, cfg.anchor.nextSibling);
    } else {
      (doc.querySelector('main') || doc.body).appendChild(el);
    }
  }
  let extra = null;
  const clear = () => {
    if (extra) extra.remove();
    extra = null;
  };
  const steps = cfg.mode === 'interstitial' ? makeSteps(doc, el) : null;
  return {
    /** Move the interstitial's progress list to `name`; nothing outside the interstitial. */
    stage(name) {
      if (!steps) return;
      steps.set(name);
      if (STEPS[name]) {
        clear();
        el.textContent = STEPS[name][0] + '\u2026';
      }
    },
    status(text) {
      clear();
      el.textContent = text;
    },
    link(href, text) {
      clear();
      el.textContent = '';
      extra = doc.createElement('a');
      extra.setAttribute('href', href);
      extra.textContent = text;
      el.appendChild(extra);
    },
    retry(text, onRetry) {
      clear();
      el.textContent = text;
      extra = doc.createElement('button');
      extra.setAttribute('type', 'button');
      extra.textContent = 'Try again';
      extra.addEventListener('click', onRetry);
      el.parentNode.insertBefore(extra, el.nextSibling);
      // A widget must not pull the keyboard away from the host page's form.
      if (cfg.mode === 'interstitial') extra.focus();
    },
  };
}

function writeField(cfg, env, next) {
  const host = cfg.anchor.closest('form') || cfg.anchor.parentNode;
  let input = null;
  for (const i of host.querySelectorAll('input')) {
    if (i.getAttribute('name') === cfg.field) input = i;
  }
  if (!input) {
    input = env.document.createElement('input');
    input.setAttribute('type', 'hidden');
    input.setAttribute('name', cfg.field);
    host.appendChild(input);
  }
  input.setAttribute('value', next.pass);
  host.dispatchEvent(
    new env.CustomEvent('detomate:pass', {
      bubbles: true,
      detail: { pass: next.pass, exp: next.exp, trust: next.trust },
    }),
  );
}

/**
 * Check again shortly before the widget's note expires (`exp`, unix seconds), so the form never submits a
 * stale one. Timers pause while a device sleeps, so a return to the page looks at the clock too.
 */
function refreshBefore(cfg, env, ui, exp) {
  if (!Number.isFinite(exp)) return;
  const wait = Math.max(REFRESH_MIN_MS, exp * 1000 - env.dateNow() - REFRESH_LEAD_MS);
  if (!(wait < 2 ** 31)) return;
  const due = env.dateNow() + wait;
  const doc = env.document;
  let timer;
  const again = () => {
    env.clearTimeout(timer);
    doc.removeEventListener?.('visibilitychange', woke);
    if (cfg.anchor.isConnected !== false) run(cfg, env, ui);
  };
  const woke = () => {
    if (doc.visibilityState === 'visible' && env.dateNow() >= due) again();
  };
  timer = env.setTimeout(again, wait);
  doc.addEventListener?.('visibilitychange', woke);
}

/**
 * Run the whole flow. Resolves to `pass`, `gate`, `refuse` or `failed` once the
 * outcome has been shown or acted on.
 * @param {{mode: string, ret: string, api: string, origin: string, field: string, anchor: ?Element}} cfg
 *   frame.js adds `turnstile` and `stamp` (both sent with `start`) and `reply` (takes over every terminal reply)
 * @param {object} env browser services (see `browserEnv`)
 * @param {object} [ui] status renderer to reuse (retries)
 */
export async function run(cfg, env, ui = makeUi(cfg, env)) {
  const interstitial = cfg.mode === 'interstitial';
  const again = () => (interstitial ? env.location.reload() : run(cfg, env, ui));
  if (!interstitial) ui.status('Checking your browser\u2026');
  // Tells the watchdog in the check page's `b.js` that the modules loaded.
  else globalThis.__detomate_started = true;
  for (let restarts = 0; ; restarts++) {
    let next;
    try {
      next = await attempt(cfg, env, ui);
    } catch (e) {
      const code = e instanceof Failure ? e.code : 'solver';
      // A replayed or expired embedded challenge cannot be redeemed again.
      const restartable = interstitial ? code === 'bad_solution' : RESTARTABLE.includes(code);
      if (restartable && restarts < MAX_RESTARTS) continue;
      ui.stage('failed');
      ui.retry(
        code === 'timeout'
          ? 'The check took too long.'
          : code === 'solver'
            ? 'This browser could not run the check. WebAssembly may be turned off or blocked.'
            : 'The check did not complete.',
        again,
        code,
      );
      return 'failed';
    }
    if (cfg.reply) return cfg.reply(next);
    if (next.next === 'refuse') {
      // The interstitial's heading still says "Checking your browser": replace it, so a refusal is a
      // blocked page and not a check that seems to be stuck.
      const heading = interstitial ? env.document.querySelector('h1') : null;
      if (heading) heading.textContent = 'Access not granted';
      if (interstitial) env.document.title = 'Access not granted';
      // "It takes a few seconds and needs nothing from you" would be wrong under a refusal.
      const lead = interstitial ? env.document.querySelector('[class="lead"]') : null;
      if (lead) lead.remove();
      ui.stage('refused');
      ui.status('Access was not granted for this request.');
      return 'refuse';
    }
    if (next.next === 'gate') {
      if (!isHttpUrl(next.url)) {
        ui.retry('The check did not complete.', again);
        return 'failed';
      }
      if (interstitial) {
        ui.stage('done');
        ui.status('Continuing\u2026');
        env.location.assign(next.url);
      } else {
        ui.link(next.url, 'Continue to the verification step');
      }
      return 'gate';
    }
    if (interstitial) {
      // Without the cookie the next request gets the check page again, for ever.
      if (!(await cookieKept(cfg, env))) {
        ui.stage('failed');
        ui.retry('This site needs cookies. Allow them for this site, then try again.', again);
        return 'failed';
      }
      ui.stage('done');
      ui.status('Done. Continuing\u2026');
      // A beat with every step ticked, so a fast check is still seen to finish.
      await new Promise((r) => env.setTimeout(r, DONE_PAUSE_MS));
      const to = isPath(cfg.ret) ? cfg.ret : '/';
      // A reload of the same address keeps its #fragment and lets the browser offer to resend a POST.
      if (to === env.location.pathname + env.location.search) env.location.reload();
      else env.location.replace(to);
    } else {
      writeField(cfg, env, next);
      ui.status('Verified.');
      refreshBefore(cfg, env, ui, next.exp);
    }
    return 'pass';
  }
}

/** Build the run configuration from the loading `<script>` element. */
export function configFromScript(el, scriptUrl, mode, doc) {
  const attr = (n) => el.getAttribute(`data-${n}`);
  const m = mode || (attr('mode') === 'interstitial' ? 'interstitial' : 'widget');
  const api = new URL(attr('api') || '../', attr('api') ? doc.baseURI : scriptUrl);
  return {
    mode: m,
    ret: attr('return'),
    api: api.href.replace(/\/$/, ''),
    origin: api.origin,
    field: attr('field') || 'detomate',
    credentials: attr('credentials') === 'same-origin' ? 'same-origin' : 'omit',
    anchor: m === 'widget' ? el : null,
  };
}

export function browserEnv(base) {
  return {
    fetch: (...a) => fetch(...a),
    document,
    navigator: typeof navigator === 'undefined' ? undefined : navigator,
    location,
    dateNow: () => Date.now(),
    perfNow: () => performance.now(),
    navEntry: () => performance.getEntriesByType('navigation')[0],
    timeZone: () => Intl.DateTimeFormat().resolvedOptions().timeZone,
    setTimeout: (f, ms) => setTimeout(f, ms),
    clearTimeout: (t) => clearTimeout(t),
    createWorker: () => new Worker(new URL('worker.js', base), { type: 'module' }),
    CustomEvent,
    WebGLRenderingContext: typeof WebGLRenderingContext === 'undefined' ? undefined : WebGLRenderingContext,
    getRandomValues: (a) => crypto.getRandomValues(a),
  };
}

/**
 * Start from every `<script>` element that loaded `url` (an `import.meta.url`): a module runs once per
 * URL, however many tags name it. Does nothing outside a page that includes that script.
 */
export function autostart(url, mode, doc = globalThis.document, env) {
  if (!doc) return;
  for (const el of Array.from(doc.scripts)) {
    if (el.src === url) run(configFromScript(el, url, mode, doc), env || browserEnv(url));
  }
}

autostart(import.meta.url);
