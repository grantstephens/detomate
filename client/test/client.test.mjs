import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import {
  Doc,
  HungWorker,
  RealWorker,
  assertSolution,
  b64uDecode,
  errorBody,
  heavyBody,
  El,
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

  const [hidden, answer, kept] = server.log;
  assert.equal(hidden.url, `https://svc.example${ch.h}`);
  assert.equal(hidden.init.headers['X-Detomate'], ch.load);
  assert.equal(hidden.init.credentials, 'omit');
  assert.equal(hidden.init.cache, 'no-store');
  assert.equal(server.log.length, 3, 'no start request when the challenge is embedded');
  assert.equal(kept.path, `${P}/api/pass`);
  assert.equal(kept.init.credentials, 'same-origin');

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
  assert.deepEqual(Object.keys(s0), ['clock_tz_consistency', 'latency_probe', 'hardware_probes', 'render_consistency']);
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

test('interstitial: a pass cookie the browser did not keep stops the check instead of looping', async () => {
  const { env, loc, document } = interstitial({ kept: false });
  assert.equal(await run(interstitialCfg(), env), 'failed');
  assert.deepEqual(loc.calls, []);
  assert.match(statusOf(document).textContent, /needs cookies/);
});

test('interstitial: returning to the current address reloads it, keeping fragment and POST', async () => {
  const { env, loc } = interstitial();
  loc.pathname = '/page';
  loc.search = '?a=1';
  await run(interstitialCfg('/page?a=1'), env);
  assert.deepEqual(loc.calls, [['reload']]);
});

test('a 429 is answered by sending the same body again', async () => {
  const { env, server, script } = widget({ answers: [[429, { v: 1, error: 'busy' }], [200, passBody()]] });
  env.setTimeout = (f, ms) => (ms === 1000 ? setImmediate(f) : ms >= 60000 ? 0 : setTimeout(f, ms));
  assert.equal(await run(widgetCfg(script), env), 'pass');
  const [first, second] = server.answers();
  assert.deepEqual(second.body, first.body);
});

test('autostart runs every script tag that loaded the module', async () => {
  const url = 'https://svc.example/__detomate/a/widget.js';
  const doc = new Doc();
  const forms = [0, 1].map(() => doc.body.appendChild(new El('form')));
  doc.scripts = forms.map((f) => Object.assign(f.appendChild(new El('script')), { src: url }));
  const { env } = makeEnv({ server: mockFetch({ start: passBody() }), document: doc });
  loader.autostart(url, 'widget', doc, env);
  await new Promise((r) => setTimeout(r, 20));
  assert.deepEqual(forms.map((f) => f.querySelector('input')?.getAttribute('value')), ['NOTE.abc', 'NOTE.abc']);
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
    let frozen = false;
    const create = env.document.createElement.bind(env.document);
    env.document.createElement = (tag) => {
      frozen = tag === 'canvas' || frozen; // the hardware probes start here: keep them out of the span
      return create(tag);
    };
    env.perfNow = () => {
      reads++;
      return frozen ? t : (t += step);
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
  assert.equal(button.focused, false, 'a widget does not take the keyboard from the host form');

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
  for (const code of ['bad_request', 'too_large', 'unsupported']) {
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
  assert.equal(a.document.querySelector('h1').textContent, 'Access not granted', 'the heading no longer says the check is running');
  assert.deepEqual(a.loc.calls, []);

  const w = widget({ start: { v: 1, next: 'refuse' } });
  assert.equal(await run(widgetCfg(w.script), w.env), 'refuse');
  assert.match(statusOf(w.doc).textContent, /not granted/);
  assert.deepEqual(w.server.log.map((e) => e.path), [`${P}/api/start`], 'no hidden request, no solving');
  assert.equal(w.form.querySelectorAll('input').length, 0);
});

const stepsOf = (doc) => doc.querySelector('[class="dt-steps"]').children.map((li) => li.getAttribute('data-state'));
const boxOf = (doc) => doc.querySelector('[class="dt-box"]');

test('interstitial: the progress list shows what is being checked and ends with every step done', async () => {
  const a = interstitial();
  assert.equal(await run(interstitialCfg(), a.env), 'pass');
  assert.deepEqual(stepsOf(a.document), ['done', 'done', 'done']);
  assert.equal(boxOf(a.document).getAttribute('data-p'), '4');
  assert.equal(boxOf(a.document).getAttribute('data-outcome'), null);
  assert.equal(a.document.body.querySelectorAll('[aria-current="step"]').length, 0, 'nothing is still running');
  assert.match(statusOf(a.document).textContent, /Done/);
});

test('interstitial: a heavy stage adds its own step; a refusal stops the bar where it was and marks the running step', async () => {
  const heavy = interstitial({ answers: [[200, heavyBody()]] });
  assert.equal(await run(interstitialCfg(), heavy.env), 'pass');
  assert.deepEqual(stepsOf(heavy.document), ['done', 'done', 'done', 'done']);
  assert.match(heavy.document.querySelector('[class="dt-steps"]').children[3].children[1].children[0].textContent, /larger puzzle/i);

  const refused = interstitial({ answers: [[200, { v: 1, next: 'refuse' }]] });
  const lead = refused.document.querySelector('main').appendChild(new El('p'));
  lead.setAttribute('class', 'lead');
  assert.equal(await run(interstitialCfg(), refused.env), 'refuse');
  assert.equal(refused.document.querySelector('[class="lead"]'), null, 'the reassurance is gone from a refusal');
  assert.equal(boxOf(refused.document).getAttribute('data-outcome'), 'refused');
  assert.deepEqual(stepsOf(refused.document), ['done', 'done', 'stopped'], 'the step that was running is the one that stopped');
  assert.notEqual(boxOf(refused.document).getAttribute('data-p'), '4');
});

test('a widget has no progress list: only the interstitial shows one', async () => {
  const w = widget({ start: passBody() });
  assert.equal(await run(widgetCfg(w.script), w.env), 'pass');
  assert.equal(boxOf(w.doc), null);
});

test('immediate pass from /api/start skips the probe', async () => {
  const w = widget({ start: passBody() });
  assert.equal(await run(widgetCfg(w.script), w.env), 'pass');
  assert.deepEqual(w.server.log.map((e) => e.path), [`${P}/api/start`]);
  assert.equal(w.form.querySelector('input').getAttribute('value'), 'NOTE.abc');
});

test('an immediate pass runs no probe at all: no worker, no canvas', async () => {
  const w = widget({ start: passBody() });
  let canvases = 0;
  const create = w.doc.createElement.bind(w.doc);
  w.doc.createElement = (tag) => {
    canvases += tag === 'canvas';
    return create(tag);
  };
  assert.equal(await run(widgetCfg(w.script), w.env), 'pass');
  assert.equal(w.workers.length, 0);
  assert.equal(canvases, 0);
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
  env.setTimeout = (f, ms) => (ms === 30000 || ms === 400 ? setImmediate(f) : setTimeout(f, ms));
  // The heavy puzzle's longer deadline is covered by the heavy tests below.
  assert.equal(await run(widgetCfg(w.script), env), 'failed');
  assert.equal(workers.length, 2, 'the render probe and one solver; timeouts are not retried');
  assert.ok(workers.every((x) => x.terminated));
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
      if (n++ <= 1) return real(); // the render probe and the probe-stage solve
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

  assert.equal(d.credentials, 'omit');
  assert.equal(configFromScript(el({ credentials: 'same-origin' }), url, undefined, doc).credentials, 'same-origin');
  assert.equal(configFromScript(el({ credentials: 'include' }), url, undefined, doc).credentials, 'omit', 'only same-origin can be asked for');
});

test('widget with data-credentials=same-origin sends cookies on start and answer, never on the hidden fetch', async () => {
  const { env, server, script } = widget({}, {});
  assert.equal(await run({ ...widgetCfg(script), credentials: 'same-origin' }, env), 'pass');
  const by = (suffix) => server.log.find((e) => e.path.endsWith(suffix));
  assert.equal(by('/api/start').init.credentials, 'same-origin');
  assert.equal(by('/api/answer').init.credentials, 'same-origin');
  assert.equal(server.log.find((e) => e.path.includes('/h/')).init.credentials, 'omit');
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

test('pings: a slow path still gets a second ping (the server times the gap between two), a very slow one does not', async () => {
  const slow = widget({ start: probe({ ping: pingPath }), pingDelay: 1600 });
  assert.equal(await run(widgetCfg(slow.script), slow.env), 'pass');
  assert.equal(slow.server.pings().length, 2, 'past the 1.2 s budget after the first, but under 3 s: one more');
  assert.equal(s0Of(slow).latency_probe.rtts.length, 2);
  const vslow = widget({ start: probe({ ping: pingPath }), pingDelay: 3200 });
  assert.equal(await run(widgetCfg(vslow.script), vslow.env), 'pass');
  assert.equal(vslow.server.pings().length, 1, 'a first ping over 3 s ends the loop');
});

test('pings: a failed ping ends the loop; the stage still passes', async () => {
  for (const pingStatus of [0, 500]) {
    const t = widget({ start: probe({ ping: pingPath }), pingStatus });
    assert.equal(await run(widgetCfg(t.script), t.env), 'pass');
    assert.equal(t.server.pings().length, 1);
    assert.deepEqual(s0Of(t).latency_probe, { rtts: [] });
  }
});

test('nav timing: the page\'s own connection split is sent, and left out when the connection was reused', async () => {
  const entry = { connectStart: 10, secureConnectionStart: 30.04, connectEnd: 62, requestStart: 63, responseStart: 100.26, nextHopProtocol: 'h2' };
  const t = widget({ start: probe({ ping: pingPath }) });
  t.env.navEntry = () => entry;
  assert.equal(await run(widgetCfg(t.script), t.env), 'pass');
  const lp = s0Of(t).latency_probe;
  assert.deepEqual(lp.nav, [20, 32, 37.3]);
  assert.equal(lp.navp, 'h2');
  for (const reused of [{ ...entry, secureConnectionStart: 0 }, { ...entry, connectEnd: 30.04 }, { ...entry, nextHopProtocol: 'x'.repeat(20) }, null]) {
    const r = widget({ start: probe({ ping: pingPath }) });
    r.env.navEntry = () => reused;
    assert.equal(await run(widgetCfg(r.script), r.env), 'pass');
    const sent = s0Of(r).latency_probe;
    assert.equal(sent.nav === undefined, reused === null || reused.secureConnectionStart === 0 || reused.connectEnd === 30.04);
    assert.equal(sent.navp, undefined);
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
      this.slow = n++ > 1; // the render probe and the probe-stage solve come first
    }
    postMessage(job) {
      if (job.render) return this.answerRender();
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

  test(`${mode}: upload runs concurrently with the solve in growing chunks; up_ms is sent after both`, async () => {
    const marks = {};
    const t = setupUp({ upDelay: 60 }, slowHeavyWorker(600, marks));
    assert.equal(await run(t.cfg, t.env), 'pass');
    const ups = t.server.ups();
    assert.deepEqual(ups.map((u) => u.bytes), [32768, 65536, 131072, 262144, 32768]);
    for (const up of ups) {
      assert.equal(up.init.method, 'POST');
      assert.equal(up.init.cache, 'no-store');
      assert.equal(up.init.credentials, mode === 'interstitial' ? 'same-origin' : 'omit');
      assert.ok(up.init.body.some((b) => b !== 0), 'random bytes');
    }
    ups.slice(1).forEach((u, i) => assert.ok(u.at >= ups[i].doneAt, 'chunks are sequential'));
    assert.ok(ups.at(-1).doneAt < marks.respondedAt, 'upload finished while the solver was still running');
    const [h] = t.server.heavies();
    assert.ok(h.at >= marks.respondedAt);
    assert.equal(typeof h.body.up_ms, 'number');
    assert.ok(h.body.up_ms >= 5 * 55 && h.body.up_ms < 600, `up_ms ${h.body.up_ms}`);
  });

  test(`${mode}: a slow upload delays the heavy answer until it completes`, async () => {
    const t = setupUp({ upDelay: 150 });
    assert.equal(await run(t.cfg, t.env), 'pass');
    const ups = t.server.ups();
    assert.equal(ups.length, 5);
    assert.ok(t.server.heavies()[0].at >= ups.at(-1).doneAt);
    assert.ok(t.server.heavies()[0].body.up_ms >= 5 * 140);
  });

  test(`${mode}: a failed or rejected first chunk never fails the stage and sends no up_ms`, async () => {
    for (const upStatus of [0, 400, 409]) {
      const t = setupUp({ upStatus });
      assert.equal(await run(t.cfg, t.env), 'pass');
      assert.equal(t.server.ups().length, 1);
      assert.deepEqual(Object.keys(t.server.heavies()[0].body).sort(), ['chal', 'load', 'mode', 'nonces', 'v']);
    }
  });

  test(`${mode}: a failed later chunk ends the loop, never fails the stage, and up_ms is still sent`, async () => {
    for (const bad of [0, 500, 413]) {
      const t = setupUp({ upStatus: [204, 204, bad], upDelay: 20 });
      assert.equal(await run(t.cfg, t.env), 'pass');
      const ups = t.server.ups();
      assert.equal(ups.length, 3, 'no chunk after the failed one');
      const [h] = t.server.heavies();
      assert.equal(typeof h.body.up_ms, 'number');
      assert.ok(h.body.up_ms >= 35 && h.body.up_ms < ups[2].at - ups[0].at + 100, `up_ms ${h.body.up_ms}`);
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

const upWidget = (up, opts = {}) => {
  const server = mockFetch({ answers: [[200, heavyBody({ up })]], ...opts });
  const w = widgetDoc();
  return { ...makeEnv({ server, document: w.doc }), cfg: widgetCfg(w.script) };
};
const chunkSizes = (t) => t.server.ups().map((u) => u.bytes);
const sum = (a) => a.reduce((x, y) => x + y, 0);

test('upload: a fast link sends the full byte total in ramped chunks', async () => {
  const t = upWidget(upSpec(524288));
  assert.equal(await run(t.cfg, t.env), 'pass');
  assert.deepEqual(chunkSizes(t), [32768, 65536, 131072, 262144, 32768]);
  assert.equal(sum(chunkSizes(t)), 524288);
  assert.equal(typeof t.server.heavies()[0].body.up_ms, 'number');
});

test('upload: never sends past bytes and never more than 16 chunks', async () => {
  const small = upWidget(upSpec(100000));
  assert.equal(await run(small.cfg, small.env), 'pass');
  assert.deepEqual(chunkSizes(small), [32768, 65536]); // the 1696-byte tail is under the minimum
  assert.ok(sum(chunkSizes(small)) <= 100000);

  const big = upWidget(upSpec(4194304, 10000));
  assert.equal(await run(big.cfg, big.env), 'pass');
  const sizes = chunkSizes(big);
  assert.equal(sizes.length, 16);
  assert.ok(sizes.every((s) => s <= 262144));
  assert.deepEqual(sizes.slice(0, 5), [32768, 65536, 131072, 262144, 262144]);
});

test('upload: a 0.7 Mbit/s link sends a few chunks and the stage ends near the budget', async () => {
  const t = upWidget(upSpec(524288, 1500), { upByteDelay: 1 / 87.5 }); // 87.5 bytes per ms
  const t0 = performance.now();
  assert.equal(await run(t.cfg, t.env), 'pass');
  const elapsed = performance.now() - t0;
  const sizes = chunkSizes(t);
  assert.ok(sizes.length >= 2 && sizes.length <= 4, `chunks ${sizes}`);
  assert.equal(sizes[0], 32768);
  assert.ok(sizes[1] < 65536, `the second chunk uses half the time left, not all of it: ${sizes}`);
  assert.ok(sum(sizes) < 524288 / 4);
  assert.ok(elapsed < 1500 + 400, `elapsed ${elapsed}`);
  const { up_ms } = t.server.heavies()[0].body;
  assert.ok(up_ms >= 800 && up_ms < 1500, `up_ms ${up_ms}`);
});

test('upload: later chunks shrink to half the time left at the measured rate, at least 16 KiB', async () => {
  const t = upWidget(upSpec(524288, 1500), { upByteDelay: 1 / 87.5 });
  assert.equal(await run(t.cfg, t.env), 'pass');
  const sizes = chunkSizes(t);
  assert.ok(sizes.length >= 3, `chunks ${sizes}`);
  // Chunk 2 starts at about 375 ms: 87.5 B/ms * 1125 ms left * 0.5 = 49218 bytes, a little more when it starts early.
  assert.ok(sizes[1] >= 16384 && sizes[1] <= 50000, `second ${sizes[1]}`); // 49218 plus timer slack
  assert.ok(sizes.slice(1).every((s) => s >= 16384 && s < 65536), `chunks ${sizes}`);
  const ups = t.server.ups();
  assert.ok(ups.at(-1).doneAt - ups[0].at < 1500, 'the half share leaves headroom inside the budget');
});

test('upload: a link too slow for 16 KiB in half the time left stops early', async () => {
  const t = upWidget(upSpec(524288, 1500), { upByteDelay: 1 / 40 }); // 32 KiB takes 820 ms
  assert.equal(await run(t.cfg, t.env), 'pass');
  assert.deepEqual(chunkSizes(t), [32768]); // 40 B/ms * 680 ms * 0.5 = 13.6 KB
  assert.ok(t.server.heavies()[0].body.up_ms >= 800);
});

test('upload: a link that collapses after the first chunk is cut at the budget plus 400 ms', async () => {
  const t = upWidget(upSpec(524288, 1500), { upByteDelay: (i) => (i === 0 ? 1 / 175 : 1 / 17.5) });
  const t0 = performance.now();
  assert.equal(await run(t.cfg, t.env), 'pass');
  const elapsed = performance.now() - t0;
  assert.equal(chunkSizes(t).length, 2, 'the slow chunk was aborted and ended the loop');
  assert.equal(chunkSizes(t)[0], 32768);
  assert.ok(elapsed < 1500 + 400 + 150, `elapsed ${elapsed}`);
  const [h] = t.server.heavies();
  assert.ok(h.at - t0 >= 1500 + 350, 'the aborted chunk was waited for until the wall');
  assert.ok(h.body.up_ms > 100 && h.body.up_ms < 400, `up_ms is the end of the first chunk: ${h.body.up_ms}`);
});

test('upload: an aborted chunk ends the loop without failing the stage', async () => {
  const later = upWidget(upSpec(524288, 500), { upHang: 1 });
  assert.equal(await run(later.cfg, later.env), 'pass');
  assert.deepEqual(chunkSizes(later), [32768, 65536]);
  assert.equal(typeof later.server.heavies()[0].body.up_ms, 'number');

  const first = upWidget(upSpec(524288, 300), { upHang: 0 });
  const t0 = performance.now();
  assert.equal(await run(first.cfg, first.env), 'pass');
  assert.ok(performance.now() - t0 < 300 + 400 + 150);
  assert.equal(chunkSizes(first).length, 1);
  assert.deepEqual(Object.keys(first.server.heavies()[0].body).sort(), ['chal', 'load', 'mode', 'nonces', 'v']);
});

test('upload: a missing budget_ms counts as 1500', async () => {
  const { budget_ms: _b, ...up } = upSpec();
  const t = upWidget(up, { upByteDelay: 1 / 87.5 });
  const t0 = performance.now();
  assert.equal(await run(t.cfg, t.env), 'pass');
  assert.ok(performance.now() - t0 < 1500 + 400);
  assert.ok(chunkSizes(t).length >= 2 && chunkSizes(t).length <= 4);
});

// ---- hardware probes ------------------------------------------------------------------

function hwRun(setup = {}) {
  const t = widget();
  const doc = t.env.document;
  const orig = doc.createElement.bind(doc);
  doc.createElement = (tag) => (tag === 'canvas' ? setup.canvas : orig(tag));
  if (setup.navigator !== undefined) t.env.navigator = setup.navigator;
  if (setup.perfNow) t.env.perfNow = setup.perfNow;
  return t;
}

const glStub = (over = {}) => ({
  RENDERER: 1,
  VENDOR: 2,
  lost: 0,
  getExtension(n) {
    if (n === 'WEBGL_debug_renderer_info') return { UNMASKED_RENDERER_WEBGL: 10, UNMASKED_VENDOR_WEBGL: 11 };
    if (n === 'WEBGL_lose_context') return { loseContext: () => this.lost++ };
    return null;
  },
  getParameter: (p) => ({ 10: 'ANGLE (X)'.padEnd(300, 'x'), 11: 'Google Inc.', 1: 'plain', 2: 'plainv' })[p],
  ...over,
});

test('hardware probes: payload shape inside s0, covered by the signals hash', async () => {
  const gl = glStub();
  const t = hwRun({ canvas: { getContext: (k) => (k === 'webgl' ? gl : null) }, navigator: { hardwareConcurrency: 6, maxTouchPoints: 0, deviceMemory: undefined } });
  assert.equal(await run(widgetCfg(t.script), t.env), 'pass');
  const hw = s0Of(t).hardware_probes;
  assert.deepEqual(Object.keys(hw).sort(), ['chase', 'cores', 'gl', 'ms', 'nan', 'touch']);
  assert.equal(hw.nan, 255, 'computed 0/0 reads the x86 sign byte here');
  assert.equal(hw.gl.renderer.length, 200);
  assert.equal(hw.gl.vendor, 'Google Inc.');
  assert.equal(gl.lost, 2, 'both the hardware and the render probe released their contexts');
  assert.deepEqual(Object.keys(hw.chase), ['16', '64', '256', '1024']);
  assert.ok(Object.values(hw.chase).every((v) => Number.isFinite(v) && v > 0));
  assert.equal(hw.cores, 6);
  assert.ok(hw.ms >= 0);
});

test('hardware probes: wd is sent only when navigator.webdriver is true', async () => {
  for (const [webdriver, want] of [[true, true], [false, undefined], [undefined, undefined], ['true', undefined]]) {
    const t = hwRun({ canvas: {}, navigator: { webdriver } });
    assert.equal(await run(widgetCfg(t.script), t.env), 'pass');
    assert.equal(s0Of(t).hardware_probes.wd, want, String(webdriver));
  }
});

test('hardware probes: a thrown WebGL error only omits gl', async () => {
  const t = hwRun({ canvas: { getContext() { throw new Error('boom'); } } });
  assert.equal(await run(widgetCfg(t.script), t.env), 'pass');
  const hw = s0Of(t).hardware_probes;
  assert.ok(!('gl' in hw));
  assert.equal(typeof hw.nan, 'number');
  assert.ok('chase' in hw && 'ms' in hw);
});

test('hardware probes: gl is null when no context can be created', async () => {
  const t = hwRun({ canvas: { getContext: () => null } });
  assert.equal(await run(widgetCfg(t.script), t.env), 'pass');
  assert.equal(s0Of(t).hardware_probes.gl, null);
});

test('hardware probes: without a usable canvas or navigator the pieces are omitted', async () => {
  const t = hwRun({ canvas: {} });
  assert.equal(await run(widgetCfg(t.script), t.env), 'pass');
  const hw = s0Of(t).hardware_probes;
  assert.ok(!('gl' in hw) && !('cores' in hw) && !('touch' in hw) && !('mem' in hw));
  assert.ok('nan' in hw && 'chase' in hw);
});

test('hardware probes: the 60 ms budget omits the larger sizes', async () => {
  let hot = false;
  let off = 0;
  const canvas = { getContext: () => ((hot = true), null) }; // the clock jumps 25 ms per read from here on
  const t = hwRun({ canvas, perfNow: () => (hot ? performance.now() + (off += 25) : performance.now()) });
  assert.equal(await run(widgetCfg(t.script), t.env), 'pass');
  const hw = s0Of(t).hardware_probes;
  assert.deepEqual(Object.keys(hw.chase), ['16']);
  assert.ok(hw.ms >= 60);
});

test('hardware probes: chase reports nanoseconds per hop, to two decimals', async () => {
  // From the canvas on every clock read jumps 3 ms, so the first batch (2048 hops) takes 3 ms:
  // 3e6 ns / 2048 hops = 1464.84 ns per hop. (A 100x scale slip once read 14.65 here.)
  let hot = false;
  let off = 0;
  const canvas = { getContext: () => ((hot = true), null) };
  const t = hwRun({ canvas, perfNow: () => (hot ? (off += 3) : performance.now()) });
  assert.equal(await run(widgetCfg(t.script), t.env), 'pass');
  assert.equal(s0Of(t).hardware_probes.chase['16'], 1464.84);
});

test('hardware probes: the NaN byte is read from byte 7 of the stored double', async () => {
  const t = hwRun();
  const f64 = globalThis.Float64Array;
  globalThis.Float64Array = class {
    constructor() {
      this.buffer = new ArrayBuffer(8);
      return new Proxy(this, {
        set: (o, k, v) => {
          new Uint8Array(o.buffer)[7] = Number.isNaN(v) ? 0x7f : 0;
          return true;
        },
      });
    }
  };
  try {
    assert.equal(await run(widgetCfg(t.script), t.env), 'pass');
  } finally {
    globalThis.Float64Array = f64;
  }
  assert.equal(s0Of(t).hardware_probes.nan, 0x7f);
});

// ---- render consistency ----------------------------------------------------------------

/** A WebGL context stub reporting these strings (through the debug extension). */
const glWith = (renderer, vendor) => ({
  lost: 0,
  getExtension(n) {
    if (n === 'WEBGL_debug_renderer_info') return { UNMASKED_RENDERER_WEBGL: 10, UNMASKED_VENDOR_WEBGL: 11 };
    if (n === 'WEBGL_lose_context') return { loseContext: () => this.lost++ };
    return null;
  },
  getParameter: (p) => ({ 10: renderer, 11: vendor })[p],
});

const nav = (plat, hc, lang = 'en-US', ua = 'UA/1') => ({ platform: plat, hardwareConcurrency: hc, language: lang, userAgent: ua });

/** A Worker global whose OffscreenCanvas yields `gl` (or throws when `gl` is an Error). */
const workerScope = (gl, navigator) => ({
  OffscreenCanvas: class {
    getContext(kind) {
      if (gl instanceof Error) throw gl;
      return kind === 'webgl' ? gl : null;
    }
  },
  navigator,
});

/** Page with a canvas stub for the hardware probe's and render probe's contexts. */
function renderRun({ gl, navigator, scope, Worker, proto } = {}) {
  const t = widget();
  const doc = t.env.document;
  const orig = doc.createElement.bind(doc);
  doc.createElement = (tag) => (tag === 'canvas' ? { getContext: (k) => { if (gl instanceof Error) throw gl; return k === 'webgl' ? gl : null; } } : orig(tag));
  const made = makeEnv({ server: t.server, document: doc, scope, Worker });
  made.env.navigator = navigator;
  made.env.WebGLRenderingContext = proto;
  return { ...t, env: made.env, workers: made.workers };
}

const renderOf = (t) => s0Of(t).render_consistency;

test('render consistency: payload shape, page and worker read the same fields', async () => {
  const t = renderRun({
    gl: glWith('R'.repeat(300), 'Google Inc.'),
    navigator: nav('Win32', 4),
    scope: workerScope(glWith('SwiftShader', 'Google Inc.'), nav('Linux x86_64', 6)),
  });
  assert.equal(await run(widgetCfg(t.script), t.env), 'pass');
  const rc = renderOf(t);
  assert.deepEqual(Object.keys(rc), ['page', 'worker', 'leak', 'ms']);
  assert.equal(rc.page.renderer.length, 200, 'strings are capped at 200 characters');
  assert.deepEqual(rc.page, { renderer: 'R'.repeat(200), vendor: 'Google Inc.', plat: 'Win32', lang: 'en-US', ua: 'UA/1', hc: 4 });
  assert.deepEqual(rc.worker, { renderer: 'SwiftShader', vendor: 'Google Inc.', plat: 'Linux x86_64', lang: 'en-US', ua: 'UA/1', hc: 6 });
  assert.equal(rc.leak, false);
  assert.ok(Number.isFinite(rc.ms) && rc.ms >= 0);
  assert.equal(t.workers.length, 2, 'one render worker, one solver');
  assert.ok(t.workers[0].terminated, 'the render worker is terminated');
});

test('render consistency: without the debug extension the plain strings are read', async () => {
  const plain = {
    RENDERER: 1,
    VENDOR: 2,
    getExtension: () => null,
    getParameter: (p) => ({ 1: 'WebKit WebGL', 2: 'WebKit' })[p],
  };
  const t = renderRun({ gl: plain, navigator: nav('MacIntel', 8), scope: workerScope(plain, nav('MacIntel', 8)) });
  assert.equal(await run(widgetCfg(t.script), t.env), 'pass');
  const rc = renderOf(t);
  assert.equal(rc.page.renderer, 'WebKit WebGL');
  assert.deepEqual(rc.worker, rc.page, 'a consistent browser reports the same on both sides');
});

test('render consistency: no WebGL on the page omits renderer, a worker without OffscreenCanvas is null', async () => {
  const t = renderRun({ gl: null, navigator: nav('Linux x86_64', 2) });
  assert.equal(await run(widgetCfg(t.script), t.env), 'pass');
  const rc = renderOf(t);
  assert.deepEqual(rc.page, { plat: 'Linux x86_64', lang: 'en-US', ua: 'UA/1', hc: 2 });
  assert.equal(rc.worker, null);
  assert.ok('worker' in rc, 'attempted, so the key is present');
});

test('render consistency: a thrown WebGL error only omits its own half', async () => {
  // The page's WebGL throws: no page renderer, the worker half is intact.
  const a = renderRun({ gl: new Error('boom'), navigator: nav('Win32', 4), scope: workerScope(glWith('W', 'V'), nav('Win32', 4)) });
  assert.equal(await run(widgetCfg(a.script), a.env), 'pass');
  const pa = renderOf(a);
  assert.ok(!('renderer' in pa.page) && !('vendor' in pa.page));
  assert.equal(pa.page.plat, 'Win32');
  assert.equal(pa.worker.renderer, 'W');
  // The worker's WebGL throws: worker is null, the page half is intact.
  const b = renderRun({ gl: glWith('P', 'V'), navigator: nav('Win32', 4), scope: workerScope(new Error('boom'), nav('Win32', 4)) });
  assert.equal(await run(widgetCfg(b.script), b.env), 'pass');
  const pb = renderOf(b);
  assert.equal(pb.worker, null);
  assert.equal(pb.page.renderer, 'P');
  // A single unreadable parameter drops only that field.
  const half = { ...glWith('P', 'V'), getParameter: (p) => { if (p === 11) throw new Error('no'); return 'P'; } };
  const c = renderRun({ gl: half, navigator: nav('Win32', 4) });
  assert.equal(await run(widgetCfg(c.script), c.env), 'pass');
  assert.deepEqual(Object.keys(renderOf(c).page).sort(), ['hc', 'lang', 'plat', 'renderer', 'ua']);
});

test('render consistency: worker is null when the Worker errors, cannot be created or answers nothing usable', async () => {
  const erroring = () => {
    const worker = { terminate() { this.gone = true; }, postMessage() { setImmediate(() => worker.onerror(new Error('x'))); } };
    return worker;
  };
  for (const make of [
    erroring,
    () => { throw new Error('no workers here'); },
    () => ({ terminate() {}, postMessage: () => { throw new Error('clone'); } }),
    () => { const w = { terminate() {}, postMessage() { setImmediate(() => w.onmessage({ data: { render: 'text' } })); } }; return w; },
    () => { const w = { terminate() {}, postMessage() { setImmediate(() => w.onmessageerror(new Error('x'))); } }; return w; },
  ]) {
    const t = renderRun({ gl: glWith('P', 'V'), navigator: nav('Win32', 4) });
    const real = t.env.createWorker;
    let n = 0;
    t.env.createWorker = () => (n++ === 0 ? make() : real());
    assert.equal(await run(widgetCfg(t.script), t.env), 'pass', 'the solver still runs');
    assert.equal(renderOf(t).worker, null);
    assert.equal(renderOf(t).page.renderer, 'P');
  }
});

test('render consistency: a Worker that does not answer is cut off after 400 ms', async () => {
  class Mute extends RealWorker {
    postMessage(job) {
      if (job.render) return;
      super.postMessage(job);
    }
  }
  const t = renderRun({ gl: glWith('P', 'V'), navigator: nav('Win32', 4), Worker: Mute });
  const started = performance.now();
  assert.equal(await run(widgetCfg(t.script), t.env), 'pass');
  const waited = performance.now() - started;
  assert.equal(renderOf(t).worker, null);
  assert.ok(renderOf(t).ms >= 380, `ms ${renderOf(t).ms}`);
  assert.ok(waited >= 380 && waited < 3000, `waited ${waited}`);
  assert.ok(t.workers[0].terminated);
});

test('render consistency: a quick Worker is not waited for beyond its answer', async () => {
  const t = renderRun({ gl: glWith('P', 'V'), navigator: nav('Win32', 4), scope: workerScope(glWith('P', 'V'), nav('Win32', 4)) });
  const started = performance.now();
  assert.equal(await run(widgetCfg(t.script), t.env), 'pass');
  assert.ok(renderOf(t).ms < 300, `ms ${renderOf(t).ms}`);
  assert.ok(performance.now() - started < 3000);
});

/** A `WebGLRenderingContext` whose `getParameter` throws an error with this stack. */
const protoThrowing = (stack) => ({
  prototype: {
    getParameter(p) {
      calls.push([this, p]);
      const e = new TypeError('Illegal invocation');
      e.stack = stack;
      throw e;
    },
  },
});
const calls = [];

test('render consistency: leak is true for a wrapper frame and false for the page itself', async () => {
  const frames = {
    'TypeError: Illegal invocation\n    at newHandler.<computed> [as apply] (eval at <anonymous> (page.js:1:1), <anonymous>:12:30)\n    at main (page.js:4:9)': true,
    'TypeError: Illegal invocation\n    at Object.apply (eval at wrap (x.js:1:1), <anonymous>:3:3)': true,
    'TypeError: Illegal invocation\n    at Proxy.getParameter (<anonymous>)': true,
    'TypeError: Illegal invocation\n    at main (page.js:4:9)\n    at newHandler.<computed> [as apply] (x.js:1:1)': false,
    'TypeError: Illegal invocation\n    at webglWrapped (https://svc.example/__detomate/a/loader.js:230:9)': false,
    // The message itself never counts, only the first frame line.
    'TypeError: Illegal invocation [as apply] eval at Proxy <computed>\n    at main (page.js:4:9)': false,
    // Firefox and Safari: no `at` frames at all.
    'main@https://svc.example/page.js:4:9\nasync*go@https://svc.example/page.js:9:1': false,
    '': false,
  };
  for (const [stack, want] of Object.entries(frames)) {
    calls.length = 0;
    const t = renderRun({ gl: glWith('P', 'V'), navigator: nav('Win32', 4), proto: protoThrowing(stack) });
    assert.equal(await run(widgetCfg(t.script), t.env), 'pass');
    assert.equal(renderOf(t).leak, want, JSON.stringify(stack));
    assert.deepEqual(calls.map(([, p]) => p), [1], 'the probe calls getParameter(1) once');
    assert.deepEqual(Object.keys(calls[0][0]), [], 'on a plain object receiver');
  }
});

test('render consistency: leak is false when getParameter does not throw, is missing or the stack is not text', async () => {
  for (const proto of [
    undefined,
    {},
    { prototype: {} },
    { prototype: { getParameter: () => 1 } },
    { prototype: { getParameter() { throw 'plain string'; } } },
    { prototype: { getParameter() { const e = new Error('x'); e.stack = 42; throw e; } } },
    { prototype: { get getParameter() { throw new Error('getter'); } } },
  ]) {
    const t = renderRun({ gl: glWith('P', 'V'), navigator: nav('Win32', 4), proto });
    assert.equal(await run(widgetCfg(t.script), t.env), 'pass');
    assert.equal(renderOf(t).leak, false);
  }
});

test('render consistency: an interstitial without WebGL or navigator still reports the keys it can', async () => {
  const t = interstitial();
  const create = t.env.document.createElement.bind(t.env.document);
  t.env.document.createElement = (tag) => (tag === 'canvas' ? {} : create(tag));
  assert.equal(await run(interstitialCfg(), t.env), 'pass');
  const rc = renderOf(t);
  assert.deepEqual(rc.page, {});
  assert.equal(rc.worker, null);
  assert.equal(rc.leak, false);
});
