import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import {
  HungWorker,
  assertSolution,
  b64uDecode,
  errorBody,
  heavyBody,
  interstitialDoc,
  interstitialCfg,
  loader,
  makeEnv,
  mockFetch,
  passBody,
  pingPath,
  probe,
  solveJob,
  statusOf,
  upSpec,
  widgetCfg,
  widgetDoc,
} from './support.mjs';

const { run, configFromScript } = loader;
const P = '/__detomate';

function interstitial(opts = {}) {
  const ch = probe();
  const server = mockFetch(opts);
  const document = interstitialDoc(ch);
  return { ch, document, ...makeEnv({ server, document }) };
}

function widget(opts = {}, attrs = {}) {
  const server = mockFetch(opts);
  const w = widgetDoc(attrs);
  return { ...w, ...makeEnv({ server, document: w.doc }) };
}

test('interstitial: hidden request first, nonces verify against the submitted s0', async () => {
  const { ch, env, loc, server, document } = interstitial();
  assert.equal(await run(interstitialCfg(), env), 'pass');

  const [hidden, answer] = server.log;
  assert.equal(hidden.url, `https://svc.example${ch.h}`);
  assert.equal(hidden.init.headers['X-Detomate'], ch.load);
  assert.equal(hidden.init.credentials, 'omit');
  assert.equal(hidden.init.cache, 'no-store');
  assert.equal(server.log.length, 2, 'no start request when the challenge is embedded');

  assert.equal(answer.url, `https://svc.example${ch.api}`);
  const body = answer.body;
  assert.deepEqual(Object.keys(body).sort(), ['chal', 'load', 'mode', 'nonces', 's0', 's1', 'v']);
  assert.equal(body.v, 1);
  assert.equal(body.mode, 'interstitial');
  assert.equal(body.load, ch.load);
  assert.equal(body.chal, ch.chal);
  assert.equal(body.nonces.length, ch.count);
  assertSolution(assert, body, ch.prefix, ch.bits);
  assert.ok(!/[+/=]/.test(body.s0), 's0 is unpadded base64url');

  // Contract shapes (modules.md section 5).
  const s0 = JSON.parse(b64uDecode(body.s0).toString('utf8'));
  assert.deepEqual(Object.keys(s0), ['clock_tz_consistency', 'latency_probe']);
  assert.deepEqual(Object.keys(s0.clock_tz_consistency).sort(), ['p0', 'res', 'ts0', 'tz']);
  assert.equal(s0.clock_tz_consistency.tz, 'Europe/London');
  for (const k of ['p0', 'res', 'ts0']) assert.equal(typeof s0.clock_tz_consistency[k], 'number');
  assert.deepEqual(Object.keys(body.s1), ['clock_tz_consistency']);
  assert.deepEqual(Object.keys(body.s1.clock_tz_consistency).sort(), ['p1', 'ts1']);
  assert.ok(body.s1.clock_tz_consistency.ts1 >= s0.clock_tz_consistency.ts0);
  assert.ok(body.s1.clock_tz_consistency.p1 > s0.clock_tz_consistency.p0 + 19);

  assert.equal(answer.init.credentials, 'same-origin');
  assert.deepEqual(loc.calls, [['replace', '/page?a=1&b=%20x#frag']]);
  assert.match(statusOf(document).textContent, /\S/);
});

test('interstitial: tz is omitted when Intl has no zone', async () => {
  const { env, server } = interstitial();
  env.timeZone = () => undefined;
  await run(interstitialCfg(), env);
  const s0 = JSON.parse(b64uDecode(server.log[1].body.s0).toString('utf8'));
  assert.ok(!('tz' in s0.clock_tz_consistency));
});

test('interstitial: an unsafe return path falls back to /', async () => {
  for (const ret of ['//evil.example/x', 'https://evil.example', '/\\evil', null]) {
    const { env, loc } = interstitial();
    await run(interstitialCfg(ret), env);
    assert.deepEqual(loc.calls, [['replace', '/']], String(ret));
  }
});

test('probe spin runs for a fixed duration whatever the timer resolution', async () => {
  for (const step of [0.005, 0.5]) {
    const { env, server } = interstitial();
    let t = 0;
    let reads = 0;
    env.perfNow = () => {
      reads++;
      return (t += step);
    };
    await run(interstitialCfg(), env);
    const body = server.log[1].body;
    const s0 = JSON.parse(b64uDecode(body.s0).toString('utf8')).clock_tz_consistency;
    const span = body.s1.clock_tz_consistency.p1 - s0.p0;
    assert.equal(s0.p0, step, 'p0 is the first performance read');
    assert.ok(Math.abs(s0.res - step) < 1e-6, `res ${s0.res} ~ ${step}`);
    assert.ok(span >= 20 && span <= 20 + 6 * step, `span ${span} ~ 20ms at step ${step}`);
    assert.ok(reads > 20 / step * 0.9, 'read count scales with resolution');
  }
});

test('a frozen performance clock cannot hang the spin', async () => {
  const { env, server } = interstitial();
  env.perfNow = () => 5;
  let wall = 1000;
  env.dateNow = () => (wall += 1);
  await run(interstitialCfg(), env);
  const s0 = JSON.parse(b64uDecode(server.log[1].body.s0).toString('utf8')).clock_tz_consistency;
  assert.equal(s0.res, 0);
});

test('widget: start, hidden request, answer; writes hidden field and fires detomate:pass', async () => {
  const { env, server, script, form, doc } = widget({}, { field: 'dt' });
  const ch = probe();
  assert.equal(await run(widgetCfg(script, 'dt'), env), 'pass');

  assert.deepEqual(server.log.map((e) => e.path), [`${P}/api/start`, `${P}/h/${ch.load}`, `${P}/api/answer`]);
  assert.deepEqual(server.log[0].body, { v: 1 });
  assert.equal(server.log[0].init.credentials, 'omit');
  assert.equal(server.log[2].body.mode, 'widget');
  assert.equal(server.log[2].init.credentials, 'omit');
  assertSolution(assert, server.log[2].body, ch.prefix, ch.bits);

  const inputs = form.querySelectorAll('input');
  assert.equal(inputs.length, 1);
  assert.equal(inputs[0].getAttribute('type'), 'hidden');
  assert.equal(inputs[0].getAttribute('name'), 'dt');
  assert.equal(inputs[0].getAttribute('value'), 'NOTE.abc');
  assert.equal(form.events.length, 1);
  assert.equal(form.events[0].type, 'detomate:pass');
  assert.equal(form.events[0].bubbles, true);
  assert.deepEqual(form.events[0].detail, { pass: 'NOTE.abc', exp: 1767225600, trust: 'full' });
  assert.match(statusOf(doc).textContent, /\S/);
});

test('widget without a form puts the field next to the script', async () => {
  const w = widgetDoc({}, false);
  const { env } = makeEnv({ server: mockFetch(), document: w.doc });
  await run(widgetCfg(w.script), env);
  const input = w.doc.body.querySelector('input');
  assert.equal(input.getAttribute('name'), 'detomate');
  assert.equal(input.getAttribute('value'), 'NOTE.abc');
});

test('widget: bad_solution is retried twice, then a retry button is offered', async () => {
  const { env, server, script, doc, form } = widget({ answers: [errorBody('bad_solution')] });
  assert.equal(await run(widgetCfg(script), env), 'failed');
  assert.equal(server.answers().length, 3);
  assert.equal(server.log.filter((e) => e.path === `${P}/api/start`).length, 3);
  assert.equal(form.querySelectorAll('input').length, 0);
  assert.equal(form.events.length, 0);
  assert.match(statusOf(doc).textContent, /did not complete/);
  const button = doc.querySelector('button');
  assert.ok(button, 'retry button');
  assert.equal(button.focused, true);

  // The button starts a fresh run with a fresh retry budget and reuses the status element.
  const before = server.answers().length;
  await button.click();
  assert.ok(server.answers().length > before);
  assert.equal(doc.body.querySelectorAll('[role="status"]').length, 1);
});

test('widget: expired then success restarts once and passes', async () => {
  const { env, server, script, form } = widget({ answers: [errorBody('expired'), [200, passBody()]] });
  assert.equal(await run(widgetCfg(script), env), 'pass');
  assert.equal(server.answers().length, 2);
  assert.equal(form.events.length, 1);
});

test('widget: errors that a restart cannot fix are not retried', async () => {
  for (const code of ['bad_request', 'too_large', 'unknown_load', 'unsupported']) {
    const { env, server, script } = widget({ answers: [errorBody(code)] });
    assert.equal(await run(widgetCfg(script), env), 'failed', code);
    assert.equal(server.answers().length, 1, code);
  }
});

test('interstitial: only bad_solution restarts; expired shows reload button', async () => {
  const a = interstitial({ answers: [errorBody('bad_solution')] });
  assert.equal(await run(interstitialCfg(), a.env), 'failed');
  assert.equal(a.server.answers().length, 3);
  assert.deepEqual(a.loc.calls, []);

  const b = interstitial({ answers: [errorBody('expired')] });
  assert.equal(await run(interstitialCfg(), b.env), 'failed');
  assert.equal(b.server.answers().length, 1);
  const button = b.document.querySelector('button');
  button.click();
  assert.deepEqual(b.loc.calls, [['reload']]);
});

test('refuse renders a message in the status element and nothing else happens', async () => {
  const a = interstitial({ answers: [[200, { v: 1, next: 'refuse' }]] });
  assert.equal(await run(interstitialCfg(), a.env), 'refuse');
  assert.match(statusOf(a.document).textContent, /not granted/);
  assert.deepEqual(a.loc.calls, []);

  const w = widget({ start: { v: 1, next: 'refuse' } });
  assert.equal(await run(widgetCfg(w.script), w.env), 'refuse');
  assert.match(statusOf(w.doc).textContent, /not granted/);
  assert.deepEqual(w.server.log.map((e) => e.path), [`${P}/api/start`], 'no hidden request, no solving');
  assert.equal(w.form.querySelectorAll('input').length, 0);
});

test('immediate pass from /api/start skips the probe', async () => {
  const w = widget({ start: passBody() });
  assert.equal(await run(widgetCfg(w.script), w.env), 'pass');
  assert.deepEqual(w.server.log.map((e) => e.path), [`${P}/api/start`]);
  assert.equal(w.form.querySelector('input').getAttribute('value'), 'NOTE.abc');
});

test('gate: interstitial navigates, widget renders a link, bad urls are refused', async () => {
  const url = 'https://gate.example/?detomate_token=NOTE';
  const gate = { v: 1, next: 'gate', url };
  const a = interstitial({ answers: [[200, gate]] });
  assert.equal(await run(interstitialCfg(), a.env), 'gate');
  assert.deepEqual(a.loc.calls, [['assign', url]]);

  const w = widget({ start: gate });
  assert.equal(await run(widgetCfg(w.script), w.env), 'gate');
  assert.equal(w.doc.querySelector('a').getAttribute('href'), url);

  const bad = interstitial({ answers: [[200, { v: 1, next: 'gate', url: 'javascript:alert(1)' }]] });
  assert.equal(await run(interstitialCfg(), bad.env), 'failed');
  assert.deepEqual(bad.loc.calls, []);
});

test('a solver that never answers hits the deadline, is terminated, and is a failure', async () => {
  const w = widget();
  const { env, workers } = makeEnv({ server: mockFetch(), document: w.doc, Worker: HungWorker });
  env.setTimeout = (f, ms) => (ms === 30000 ? setImmediate(f) : setTimeout(f, ms));
  assert.equal(await run(widgetCfg(w.script), env), 'failed');
  assert.equal(workers.length, 1, 'timeouts are not retried');
  assert.ok(workers[0].terminated);
  assert.match(statusOf(w.doc).textContent, /too long/);
});

test('a worker error is a failure, never a pass', async () => {
  const w = widget();
  const { env, server } = makeEnv({ server: mockFetch(), document: w.doc });
  env.createWorker = () => {
    const worker = { terminate() {}, postMessage() { setImmediate(() => worker.onerror(new Error('boom'))); } };
    return worker;
  };
  assert.equal(await run(widgetCfg(w.script), env), 'failed');
  assert.equal(server.answers().length, 0);
});

test('wasm solve_heavy reproduces conformance/pow/heavy.json', async () => {
  const v = JSON.parse(readFileSync(new URL('../../conformance/pow/heavy.json', import.meta.url), 'utf8'));
  const nonces = await solveJob({
    prefix: Buffer.from(v.prefix_hex, 'hex'),
    bits: v.bits,
    count: v.count,
    mem: v.mem_log2,
  });
  assert.deepEqual(Array.from(nonces), v.nonces);
});

for (const mode of ['interstitial', 'widget']) {
  const setup = (opts) => {
    if (mode === 'interstitial') {
      const t = interstitial(opts);
      return { ...t, cfg: interstitialCfg() };
    }
    const t = widget(opts);
    return { ...t, cfg: widgetCfg(t.script) };
  };
  const heavyAnswers = { answers: [[200, heavyBody()]] };

  test(`${mode}: heavy after the probe answer is solved and posted, then passes`, async () => {
    const t = setup(heavyAnswers);
    assert.equal(await run(t.cfg, t.env), 'pass');
    const [h] = t.server.heavies();
    assert.equal(t.server.heavies().length, 1);
    assert.equal(h.url, 'https://svc.example/__detomate/api/heavy');
    assert.deepEqual(Object.keys(h.body).sort(), ['chal', 'load', 'mode', 'nonces', 'v']);
    assert.equal(h.body.mode, mode);
    assert.equal(h.body.chal, 'heavy-challenge-token');
    assert.deepEqual(h.body.nonces, [6, 22, 36, 40]);
    assert.equal(h.init.credentials, mode === 'interstitial' ? 'same-origin' : 'omit');
    if (mode === 'interstitial') assert.deepEqual(t.loc.calls, [['replace', '/page?a=1&b=%20x#frag']]);
  });

  test(`${mode}: heavy reply gate and refuse use the normal paths`, async () => {
    const gate = { v: 1, next: 'gate', url: 'https://gate.example/c' };
    const g = setup({ ...heavyAnswers, heavies: [[200, gate]] });
    assert.equal(await run(g.cfg, g.env), 'gate');
    const r = setup({ ...heavyAnswers, heavies: [[200, { v: 1, next: 'refuse' }]] });
    assert.equal(await run(r.cfg, r.env), 'refuse');
    assert.deepEqual(r.loc?.calls ?? [], []);
  });

  test(`${mode}: a second heavy, a worker error or an out-of-range puzzle is a failure`, async () => {
    const twice = setup({ ...heavyAnswers, heavies: [[200, heavyBody()]] });
    assert.equal(await run(twice.cfg, twice.env), 'failed');
    assert.equal(twice.server.heavies().length, 1);

    const big = setup({ answers: [[200, heavyBody({ mem: 21 })]] });
    assert.equal(await run(big.cfg, big.env), 'failed');
    assert.equal(big.server.heavies().length, 0);

    const w = setup(heavyAnswers);
    let n = 0;
    const real = w.env.createWorker;
    w.env.createWorker = () => {
      if (n++ === 0) return real();
      const worker = { terminate() {}, postMessage() { setImmediate(() => worker.onerror(new Error('oom'))); } };
      return worker;
    };
    assert.equal(await run(w.cfg, w.env), 'failed');
    assert.equal(w.server.heavies().length, 0);
  });
}

test('heavy is not accepted as the first response', async () => {
  const w = widget({ start: heavyBody() });
  assert.equal(await run(widgetCfg(w.script), w.env), 'failed');
  assert.equal(w.server.heavies().length, 0);
});

test('invalid challenges and unreachable service fail without throwing', async () => {
  const w = widget({ start: probe({ h: 'https://evil.example/h' }) });
  assert.equal(await run(widgetCfg(w.script), w.env), 'failed');
  assert.deepEqual(w.server.log.map((e) => e.path), [`${P}/api/start`]);

  const n = widget();
  n.env.fetch = async () => {
    throw new TypeError('offline');
  };
  assert.equal(await run(widgetCfg(n.script), n.env), 'failed');
});

test('configFromScript: defaults come from the script URL, attributes override', () => {
  const doc = { baseURI: 'https://site.example/a/page' };
  const el = (attrs) => ({ getAttribute: (k) => attrs[k.slice(5)] ?? null });
  const url = 'https://svc.example/__detomate/a/loader.js';

  const d = configFromScript(el({}), url, undefined, doc);
  assert.equal(d.mode, 'widget');
  assert.equal(d.api, 'https://svc.example/__detomate');
  assert.equal(d.origin, 'https://svc.example');
  assert.equal(d.field, 'detomate');

  const i = configFromScript(el({ mode: 'interstitial', return: '/x' }), url, undefined, doc);
  assert.equal(i.mode, 'interstitial');
  assert.equal(i.ret, '/x');
  assert.equal(i.anchor, null);

  const a = configFromScript(el({ api: '/svc/', field: 'tok' }), url, undefined, doc);
  assert.equal(a.api, 'https://site.example/svc');
  assert.equal(a.field, 'tok');

  assert.equal(configFromScript(el({ mode: 'interstitial' }), url, 'widget', doc).mode, 'widget');
});

const s0Of = (t) => JSON.parse(b64uDecode(t.server.answers()[0].body.s0).toString());

test('pings: up to PING_MAX sequential no-store pings before the hidden request, rtts in s0', async () => {
  const t = widget({ start: probe({ ping: pingPath }) });
  assert.equal(await run(widgetCfg(t.script), t.env), 'pass');
  const log = t.server.log.map((e) => e.path);
  const pings = t.server.pings();
  assert.equal(pings.length, 6);
  pings.forEach((p, i) => {
    assert.equal(p.url, `https://svc.example${pingPath}?i=${i}`);
    assert.equal(p.init.cache, 'no-store');
  });
  assert.ok(log.indexOf(`${P}/api/answer`) > log.findIndex((p) => p.startsWith(`${P}/h/`)));
  assert.equal(log.findLastIndex((p) => p.startsWith(`${P}/ping/`)) + 1, log.findIndex((p) => p.startsWith(`${P}/h/`)));
  const { rtts } = s0Of(t).latency_probe;
  assert.equal(rtts.length, 6);
  assert.ok(rtts.every((r) => Number.isFinite(r) && r >= 0));
  assertSolution(assert, t.server.answers()[0].body, probe().prefix, 8);
});

test('pings: the 1200 ms budget stops the loop (slow link does 2)', async () => {
  const t = widget({ start: probe({ ping: pingPath }), pingDelay: 700 });
  assert.equal(await run(widgetCfg(t.script), t.env), 'pass');
  assert.equal(t.server.pings().length, 2);
  const { rtts } = s0Of(t).latency_probe;
  assert.equal(rtts.length, 2);
  assert.ok(rtts.every((r) => r >= 650));
});

test('pings: a failed ping ends the loop; the stage still passes', async () => {
  for (const pingStatus of [0, 500]) {
    const t = widget({ start: probe({ ping: pingPath }), pingStatus });
    assert.equal(await run(widgetCfg(t.script), t.env), 'pass');
    assert.equal(t.server.pings().length, 1);
    assert.deepEqual(s0Of(t).latency_probe, { rtts: [] });
  }
});

test('pings: a missing ping field means no ping and empty rtts', async () => {
  const t = widget();
  assert.equal(await run(widgetCfg(t.script), t.env), 'pass');
  assert.equal(t.server.pings().length, 0);
  assert.deepEqual(s0Of(t).latency_probe, { rtts: [] });
});

/** Real solver whose answer is held back, so the upload has time to run alongside. */
function slowHeavyWorker(ms, marks) {
  let n = 0;
  return class extends HungWorker {
    constructor() {
      super();
      this.slow = n++ > 0;
    }
    postMessage(job) {
      solveJob(job).then((nonces) => {
        const send = () => {
          if (this.slow) marks.respondedAt = performance.now();
          this.onmessage({ data: { nonces } });
        };
        if (this.slow) setTimeout(send, ms);
        else send();
      });
    }
  };
}

for (const mode of ['interstitial', 'widget']) {
  const setupUp = (opts, Worker) => {
    const o = { answers: [[200, heavyBody({ up: upSpec() })]], ...opts };
    if (mode === 'interstitial') {
      const server = mockFetch(o);
      const document = interstitialDoc(probe());
      return { ...makeEnv({ server, document, Worker }), cfg: interstitialCfg() };
    }
    const server = mockFetch(o);
    const w = widgetDoc();
    return { ...makeEnv({ server, document: w.doc, Worker }), cfg: widgetCfg(w.script) };
  };

  test(`${mode}: upload runs concurrently with the solve; up_ms is sent after both`, async () => {
    const marks = {};
    const t = setupUp({ upDelay: 100 }, slowHeavyWorker(300, marks));
    assert.equal(await run(t.cfg, t.env), 'pass');
    const [up] = t.server.ups();
    assert.equal(t.server.ups().length, 1);
    assert.equal(up.init.method, 'POST');
    assert.equal(up.init.cache, 'no-store');
    assert.equal(up.init.credentials, mode === 'interstitial' ? 'same-origin' : 'omit');
    assert.equal(up.bytes, 200000);
    assert.ok(up.init.body.some((b) => b !== 0), 'random bytes');
    assert.ok(up.doneAt < marks.respondedAt, 'upload finished while the solver was still running');
    const [h] = t.server.heavies();
    assert.ok(h.at >= marks.respondedAt);
    assert.equal(typeof h.body.up_ms, 'number');
    assert.ok(h.body.up_ms >= 90 && h.body.up_ms < 300);
  });

  test(`${mode}: a slow upload delays the heavy answer until it completes`, async () => {
    const t = setupUp({ upDelay: 250 });
    assert.equal(await run(t.cfg, t.env), 'pass');
    const [up] = t.server.ups();
    assert.ok(t.server.heavies()[0].at >= up.doneAt);
    assert.ok(t.server.heavies()[0].body.up_ms >= 240);
  });

  test(`${mode}: a failed or rejected upload never fails the stage and sends no up_ms`, async () => {
    for (const upStatus of [0, 400, 409]) {
      const t = setupUp({ upStatus });
      assert.equal(await run(t.cfg, t.env), 'pass');
      assert.equal(t.server.ups().length, 1);
      assert.deepEqual(Object.keys(t.server.heavies()[0].body).sort(), ['chal', 'load', 'mode', 'nonces', 'v']);
    }
  });

  test(`${mode}: without up (or with a malformed one) no upload happens`, async () => {
    for (const up of [undefined, { api: 'https://evil.example/x', bytes: 10 }, { api: upSpec().api, bytes: 1e9 }]) {
      const t = setupUp({ answers: [[200, heavyBody({ up })]] });
      assert.equal(await run(t.cfg, t.env), 'pass');
      assert.equal(t.server.ups().length, 0);
      assert.deepEqual(Object.keys(t.server.heavies()[0].body).sort(), ['chal', 'load', 'mode', 'nonces', 'v']);
    }
  });
}
