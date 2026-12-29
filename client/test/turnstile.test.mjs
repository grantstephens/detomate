// The Turnstile-compatible browser side: api.js in a hand-rolled host page, frame.js against the mock service.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createContext, runInContext } from 'node:vm';
import {
  Doc,
  El,
  apiSource,
  bootFrame,
  errorBody,
  heavyBody,
  makeEnv,
  mockFetch,
  passBody,
  statusOf,
} from './support.mjs';

const SERVICE = 'https://svc.example';
const API = `${SERVICE}/__shadow/turnstile/v0/api.js`;

/**
 * A host page that has run api.js. Timers and idle callbacks are collected, not run: `flush()` runs those
 * due at once (delay 0), `fire(delay)` the pending one with that delay.
 */
function host({ query = '', readyState = 'interactive', boxes = [], navigator = {}, cookie = '', window: extra = {} } = {}) {
  const doc = new Doc();
  doc.readyState = readyState;
  doc.cookie = cookie;
  doc.currentScript = { src: API + query };
  doc.querySelectorAll = (s) => doc.body.querySelectorAll(s);
  const docEvents = new Map();
  doc.addEventListener = (type, fn) => docEvents.set(type, fn);
  doc.createElement = (tag) => {
    const el = new El(tag);
    if (tag === 'iframe') el.contentWindow = {};
    return el;
  };
  const elements = boxes.map((attrs) => {
    const form = doc.body.appendChild(new El('form'));
    const box = form.appendChild(new El('div'));
    for (const [k, v] of Object.entries(attrs)) box.setAttribute(k, v);
    return box;
  });

  const timers = new Map();
  let next = 0;
  const events = new Map();
  const window = Object.assign(extra, {
    location: { hostname: 'forum.example' },
    navigator,
    addEventListener: (type, fn) => events.set(type, fn),
    setTimeout: (fn, ms) => (timers.set(++next, { fn, ms }), next),
    clearTimeout: (id) => timers.delete(id),
  });
  runInContext(apiSource, createContext({ window, document: doc, URL, URLSearchParams, console }));

  const fire = (ms) => {
    for (const [id, t] of [...timers]) {
      if (t.ms !== ms) continue;
      timers.delete(id);
      t.fn();
    }
  };
  const frames = () => doc.body.querySelectorAll('iframe');
  const query_ = (frame) => new URL(frame.getAttribute('src')).searchParams;
  /** A message as `frame` would post it, with any part overridden. */
  const message = (frame, data, { origin = SERVICE, source = frame.contentWindow } = {}) =>
    events.get('message')({ origin, source, data: { detomate: 1, id: query_(frame).get('id'), ...data } });
  const token = (frame, value = 'TOKEN', would = 'pass', opts) => message(frame, { type: 'token', token: value, would }, opts);
  return { window, doc, boxes: elements, events, docEvents, timers, fire, flush: () => fire(0), frames, params: query_, message, token };
}

const box = (extra = {}) => ({ class: 'cf-turnstile', 'data-sitekey': 'pkcf', ...extra });
const field = (el) => el.querySelector('input');

test('implicit render: a frame on the service and the hidden field under the Turnstile name', () => {
  const got = [];
  const page = host({
    boxes: [box({ 'data-action': 'login', 'data-cdata': 'c1', 'data-callback': 'done' })],
    window: { done: (t) => got.push(t) },
  });
  page.flush();
  const [frame] = page.frames();
  assert.equal(page.frames().length, 1);
  assert.equal(frame.parentNode, page.boxes[0]);
  const url = new URL(frame.getAttribute('src'));
  assert.equal(url.origin + url.pathname, `${SERVICE}/__shadow/turnstile/v0/frame`);
  assert.deepEqual(Object.fromEntries(url.searchParams), {
    host: 'forum.example',
    sitekey: 'pkcf',
    id: page.params(frame).get('id'),
    action: 'login',
    cdata: 'c1',
  });
  page.token(frame, 'TOKEN', 'refuse');
  assert.equal(field(page.boxes[0]).getAttribute('type'), 'hidden');
  assert.equal(field(page.boxes[0]).getAttribute('name'), 'cf-turnstile-response');
  assert.equal(field(page.boxes[0]).getAttribute('value'), 'TOKEN');
  assert.deepEqual(got, ['TOKEN'], 'a refusing token is delivered like any other: the server decides');
  assert.equal(page.window.turnstile.getResponse(), 'TOKEN');
});

test('a message is accepted only from the service origin and from that widget\'s own frame', () => {
  const got = [];
  const page = host({
    boxes: [box({ 'data-callback': 'done' }), box({ 'data-callback': 'done' })],
    window: { done: (t) => got.push(t) },
  });
  page.flush();
  const [a, b] = page.frames();
  page.token(a, 'X', 'pass', { origin: 'https://evil.example' });
  page.token(a, 'X', 'pass', { source: {} });
  page.token(a, 'X', 'pass', { source: b.contentWindow });
  page.token(a, 'X', 'pass', { source: null });
  page.events.get('message')({ origin: SERVICE, source: a.contentWindow, data: null });
  assert.deepEqual(got, []);
  assert.equal(page.boxes.map((el) => field(el).getAttribute('value')).join(''), '');
  page.token(b, 'Y');
  assert.equal(field(page.boxes[0]).getAttribute('value'), '');
  assert.equal(field(page.boxes[1]).getAttribute('value'), 'Y');
});

test('explicit render: onload, named field, callbacks, reset and remove', () => {
  const calls = [];
  const page = host({
    query: '?render=explicit&onload=loaded',
    boxes: [box()],
    window: { loaded: () => calls.push('onload') },
  });
  page.flush();
  assert.deepEqual(calls, ['onload']);
  assert.equal(page.frames().length, 0, 'explicit: nothing renders by itself');

  const api = page.window.turnstile;
  const id = api.render(page.boxes[0], {
    sitekey: 'pkcf',
    'response-field-name': 'captcha',
    callback: (t) => calls.push(t),
    'error-callback': (c) => calls.push(`error ${c}`),
  });
  assert.equal(api.render(page.boxes[0]), id, 'a container renders once');
  page.message(page.frames()[0], { type: 'error', code: 'timeout' });
  page.token(page.frames()[0], 'T1');
  assert.deepEqual(calls.slice(1), ['error timeout', 'T1']);
  assert.equal(field(page.boxes[0]).getAttribute('name'), 'captcha');

  const before = page.frames()[0];
  api.reset(id);
  assert.equal(field(page.boxes[0]).getAttribute('value'), '');
  assert.equal(api.getResponse(id), undefined);
  assert.equal(page.frames().length, 1);
  assert.notEqual(page.frames()[0], before);
  page.token(before, 'STALE');
  assert.equal(api.getResponse(id), undefined, 'the replaced frame is no longer listened to');

  api.remove(id);
  assert.equal(page.frames().length, 0);
  assert.equal(field(page.boxes[0]), null);
});

test('response-field false writes no field; a throwing callback and a bad container do not reach the page', (t) => {
  t.mock.method(console, 'error', () => {});
  const page = host({
    boxes: [box({ 'data-response-field': 'false', 'data-callback': 'boom' })],
    window: {
      boom: () => {
        throw new Error('host bug');
      },
    },
  });
  page.flush();
  assert.equal(field(page.boxes[0]), null);
  assert.doesNotThrow(() => page.token(page.frames()[0]));
  assert.equal(page.window.turnstile.getResponse(), 'TOKEN');
  assert.equal(page.window.turnstile.render('.missing', { sitekey: 'pkcf' }), undefined);
});

test('a token expires after 290 s: field cleared, expired-callback, a fresh frame', () => {
  let expired = 0;
  const page = host({ boxes: [box({ 'data-expired-callback': 'gone' })], window: { gone: () => expired++ } });
  page.flush();
  const first = page.frames()[0];
  const id = page.params(first).get('id');
  page.token(first);
  assert.deepEqual([...page.timers.values()].map((t) => t.ms), [290000]);
  // A frame that never says anything is reported; see the load-timeout test.
  assert.equal(page.window.turnstile.isExpired(id), false);
  page.fire(290000);
  assert.equal(expired, 1);
  assert.equal(page.window.turnstile.isExpired(id), true);
  assert.equal(page.window.turnstile.getResponse(id), undefined);
  assert.equal(field(page.boxes[0]).getAttribute('value'), '');
  assert.equal(page.frames().length, 1);
  assert.notEqual(page.frames()[0], first);
  page.token(page.frames()[0], 'NEW');
  assert.equal(page.window.turnstile.isExpired(id), false);
  assert.equal(field(page.boxes[0]).getAttribute('value'), 'NEW');
});

test('alongside: window.detomate, .detomate widgets invisible, window.turnstile never touched', () => {
  let touched = 0;
  const window = Object.defineProperty({}, 'turnstile', { get: () => void touched++, set: () => void touched++ });
  const page = host({
    query: '?mode=alongside',
    window,
    boxes: [box(), { class: 'detomate', 'data-sitekey': 'pkcf' }],
  });
  page.flush();
  const [frame] = page.frames();
  assert.equal(page.frames().length, 1);
  assert.equal(frame.parentNode, page.boxes[1], 'only .detomate is rendered');
  assert.equal(frame.style.visibility, 'hidden');
  assert.equal(frame.getAttribute('width'), null);
  page.token(frame);
  assert.equal(field(page.boxes[1]).getAttribute('name'), 'detomate-response');
  assert.equal(field(page.boxes[1]).getAttribute('value'), 'TOKEN');
  assert.equal(window.detomate.getResponse(), 'TOKEN');
  assert.equal(touched, 0);
});

test('page mode: one invisible frame after load and idle, no fields', () => {
  const idle = [];
  const page = host({
    query: '?mode=page&sitekey=perthshire',
    readyState: 'interactive',
    boxes: [box()],
    window: { requestIdleCallback: (fn) => idle.push(fn) },
  });
  assert.equal(page.frames().length, 0);
  assert.equal(idle.length, 0, 'not before load');
  page.events.get('load')();
  assert.equal(page.frames().length, 0, 'not before idle');
  idle[0]();
  const [frame] = page.frames();
  assert.equal(page.frames().length, 1);
  assert.equal(frame.parentNode, page.doc.body);
  assert.equal(page.params(frame).get('sitekey'), 'perthshire');
  assert.equal(page.params(frame).get('host'), 'forum.example');
  assert.equal(frame.style.visibility, 'hidden');
  assert.equal(field(page.boxes[0]), null);
  assert.equal(page.window.turnstile, undefined);
});

test('page mode does nothing under GPC, Do Not Track or the opt-out cookie', () => {
  for (const opts of [
    { navigator: { globalPrivacyControl: true } },
    { navigator: { doNotTrack: '1' } },
    { cookie: 'a=1; detomate_optout=1' },
  ]) {
    const page = host({ query: '?mode=page&sitekey=perthshire', readyState: 'complete', ...opts });
    assert.equal(page.events.size + page.timers.size, 0, JSON.stringify(opts));
    assert.equal(page.frames().length, 0);
  }
  const other = host({ query: '?mode=page&sitekey=perthshire', readyState: 'complete', cookie: 'not_detomate_optout=1' });
  other.fire(1000);
  assert.equal(other.frames().length, 1);
});

test('a frame that says nothing calls error-callback; a ready one does not', () => {
  const errors = [];
  const page = host({ boxes: [box({ 'data-error-callback': 'bad' }), box({ 'data-error-callback': 'bad' })], window: { bad: (c) => errors.push(c) } });
  page.flush();
  page.message(page.frames()[0], { type: 'ready' });
  page.fire(30000);
  assert.deepEqual(errors, ['load_timeout']);
});

test('Back from the back-forward cache drops a token that may be spent', () => {
  const page = host({ boxes: [box()] });
  page.flush();
  const first = page.frames()[0];
  page.token(first);
  page.events.get('pageshow')({ persisted: false });
  assert.equal(page.window.turnstile.getResponse(), 'TOKEN');
  page.events.get('pageshow')({ persisted: true });
  assert.equal(page.window.turnstile.getResponse(), undefined);
  assert.equal(field(page.boxes[0]).getAttribute('value'), '');
  assert.notEqual(page.frames()[0], first);
});

/** The fixed frame document with a fake parent window; runs frame.js's flow against the mock service. */
function frameRun(server, { referrer = 'https://forum.example/', ancestorOrigins } = {}) {
  const doc = new Doc();
  const line = doc.body.appendChild(new El('main')).appendChild(new El('p'));
  line.setAttribute('role', 'status');
  const meta = doc.body.appendChild(new El('meta'));
  meta.setAttribute('name', 'detomate-stamp');
  meta.setAttribute('content', 'STAMP');
  const posted = [];
  const win = {
    document: { referrer },
    location: { search: '?sitekey=pkcf&host=forum.example&id=w1&action=login&cdata=', ancestorOrigins },
    parent: { postMessage: (data, origin) => posted.push({ data, origin }) },
  };
  const t = makeEnv({ server, document: doc });
  return { ...t, doc, posted, done: bootFrame(win, t.env, `${SERVICE}/__detomate/a/frame.js`) };
}

test('frame: sends the turnstile object and its stamp with start and posts the token on pass', async () => {
  const server = mockFetch({
    answers: [[200, heavyBody()]],
    heavies: [[200, { ...passBody(), response: 'TOK' }]],
  });
  const t = frameRun(server);
  assert.equal(await t.done, 'pass');
  assert.deepEqual(server.log[0].body, {
    v: 1,
    turnstile: { sitekey: 'pkcf', host: 'forum.example', action: 'login', cdata: '' },
    stamp: 'STAMP',
  });
  assert.ok(server.log.every((e) => e.init.credentials !== 'same-origin'));
  assert.deepEqual(t.posted, [
    { data: { detomate: 1, id: 'w1', type: 'ready' }, origin: 'https://forum.example' },
    { data: { detomate: 1, id: 'w1', type: 'token', token: 'TOK', would: 'pass' }, origin: 'https://forum.example' },
  ]);
  assert.equal(statusOf(t.doc).textContent, 'Verified.');
});

test('frame: posts the token on refuse and on gate, as would = refuse', async () => {
  for (const reply of [{ next: 'refuse' }, { next: 'gate', url: 'https://gate.example/' }]) {
    const server = mockFetch({ answers: [[200, { v: 1, ...reply, response: 'NO' }]] });
    const t = frameRun(server, { ancestorOrigins: ['https://www.forum.example'] });
    assert.equal(await t.done, reply.next);
    assert.deepEqual(t.posted.slice(1), [
      { data: { detomate: 1, id: 'w1', type: 'token', token: 'NO', would: 'refuse' }, origin: 'https://www.forum.example' },
    ]);
    assert.equal(t.doc.querySelector('a'), null);
    assert.deepEqual(t.loc.calls, []);
  }
});

test('frame: a failed flow posts the error and offers a retry that can still deliver', async () => {
  const server = mockFetch({ start: { v: 1, error: 'bad_site' } });
  const t = frameRun(server, { referrer: '' });
  assert.equal(await t.done, 'failed');
  assert.deepEqual(t.posted.slice(1), [{ data: { detomate: 1, id: 'w1', type: 'error', code: 'bad_site' }, origin: '*' }]);
  assert.ok(t.doc.querySelector('button'));

  const flaky = mockFetch({ answers: [errorBody('too_large'), [200, { v: 1, next: 'refuse', response: 'LATER' }]] });
  const again = frameRun(flaky);
  assert.equal(await again.done, 'failed');
  await again.doc.querySelector('button').click();
  assert.equal(again.posted.at(-1).data.token, 'LATER');
  assert.equal(again.doc.querySelector('button'), null);
});
