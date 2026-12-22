#!/usr/bin/env node
// Visits the live record-mode site and the guard page from real browsers and devices on BrowserStack
// (Automate, W3C WebDriver over plain HTTP: no Selenium dependency).
//   node browserstack.mjs [--base https://detomate.hub13.xyz] [--only <regex>] [--parallel 3] [--out /tmp/bs] [--list] | --help
// Credentials: BS_USER and BS_KEY in the environment (e.g. `set -a; . ~/.config/detomate-browserstack.env`).
//
// What these visits ARE: scripted sessions on real devices in BrowserStack's data centres. They are NOT people and
// must never carry a human label: this script sets no label, never opens /calibrate/, and never presses anything.
// They answer "do the device, graphics, clock and worker checks cope with this browser family?", not
// "is a person on the other end?". The network checks will see a hosting network; ignore them for these visits.
//
// Per session: open `/` (the page that runs the record-mode measurement), wait until the measurement finished
// (localStorage `detomate-measured`), then open `/block-test/` (the guard) and wait for its verdict. One JSON line
// per session goes to <out>/results.jsonl, a screenshot of the guard result to <out>/<name>.png.

import { mkdirSync, appendFileSync, writeFileSync } from 'node:fs';

const HUB = 'https://hub-cloud.browserstack.com/wd/hub';
const arg = (name, fallback) => {
  const i = process.argv.indexOf(name);
  return i > 0 ? process.argv[i + 1] : fallback;
};
const has = (name) => process.argv.includes(name);

const desktop = (name, os, osVersion, browserName) => ({
  name,
  caps: { browserName, browserVersion: 'latest', 'bstack:options': { os, osVersion } },
});
const phone = (name, os, osVersion, deviceName, browserName) => ({
  name,
  caps: { browserName, 'bstack:options': { deviceName, osVersion, realMobile: 'true' } },
});

export const MATRIX = [
  desktop('mac-sequoia-safari', 'OS X', 'Sequoia', 'Safari'),
  desktop('mac-sonoma-safari', 'OS X', 'Sonoma', 'Safari'),
  desktop('mac-tahoe-safari', 'OS X', 'Tahoe', 'Safari'),
  desktop('mac-sequoia-chrome', 'OS X', 'Sequoia', 'Chrome'),
  desktop('mac-sequoia-firefox', 'OS X', 'Sequoia', 'Firefox'),
  desktop('win11-chrome', 'Windows', '11', 'Chrome'),
  desktop('win11-edge', 'Windows', '11', 'Edge'),
  desktop('win11-firefox', 'Windows', '11', 'Firefox'),
  desktop('win10-chrome', 'Windows', '10', 'Chrome'),
  phone('iphone-16-ios18', 'ios', '18', 'iPhone 16', 'safari'),
  phone('iphone-15-ios26', 'ios', '26', 'iPhone 15', 'safari'),
  phone('ipad-pro-13-ios26', 'ios', '26', 'iPad Pro 13 2025', 'safari'),
  phone('pixel-9-android15', 'android', '15.0', 'Google Pixel 9', 'chrome'),
  phone('pixel-8-android14', 'android', '14.0', 'Google Pixel 8', 'chrome'),
  phone('galaxy-s24-android14', 'android', '14.0', 'Samsung Galaxy S24', 'samsung'),
  phone('galaxy-s23-android13', 'android', '13.0', 'Samsung Galaxy S23', 'chrome'),
];

if (has('--help')) {
  console.log(
    'node browserstack.mjs [--base URL] [--only REGEX] [--parallel N] [--out DIR] [--list]\nneeds BS_USER and BS_KEY in the environment',
  );
  process.exit(0);
}
if (has('--list')) {
  for (const m of MATRIX) console.log(m.name);
  process.exit(0);
}

const USER = process.env.BS_USER;
const KEY = process.env.BS_KEY;
if (!USER || !KEY) {
  console.error('BS_USER and BS_KEY must be set');
  process.exit(2);
}
const BASE = arg('--base', 'https://detomate.hub13.xyz').replace(/\/$/, '');
const OUT = arg('--out', '/tmp/bs');
const PARALLEL = Number(arg('--parallel', '3'));
const only = arg('--only') ? new RegExp(arg('--only')) : null;
const AUTH = 'Basic ' + Buffer.from(`${USER}:${KEY}`).toString('base64');
mkdirSync(OUT, { recursive: true });

async function wd(method, path, body) {
  const res = await fetch(HUB + path, {
    method,
    headers: { Authorization: AUTH, 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: AbortSignal.timeout(120_000),
  });
  const text = await res.text();
  let json = {};
  try {
    json = JSON.parse(text);
  } catch {
    /* not JSON */
  }
  if (!res.ok) throw new Error(`${method} ${path} -> ${res.status} ${json.value?.message || text.slice(0, 200)}`);
  return json.value;
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function runOne({ name, caps }, build) {
  const started = Date.now();
  const startedIso = new Date(started).toISOString();
  const result = { name, started: startedIso };
  let sid = null;
  try {
    const opts = { ...caps['bstack:options'], sessionName: name, buildName: build, projectName: 'detomate' };
    const created = await wd('POST', '/session', {
      capabilities: { alwaysMatch: { ...caps, 'bstack:options': opts } },
    });
    sid = created.sessionId;
    const exec = (script) => wd('POST', `/session/${sid}/execute/sync`, { script, args: [] });

    await wd('POST', `/session/${sid}/url`, { url: BASE + '/' });
    result.env = await exec(
      'return {ua: navigator.userAgent, webdriver: navigator.webdriver === true, w: screen.width, h: screen.height, dpr: devicePixelRatio, cores: navigator.hardwareConcurrency || 0, gpc: navigator.globalPrivacyControl === true, dnt: navigator.doNotTrack || null}',
    );
    // The measurement starts after load; wait until the page says it finished (or give up).
    let measuredAt = null;
    for (let i = 0; i < 25 && !measuredAt; i++) {
      await sleep(2000);
      measuredAt = await exec('try { return localStorage.getItem("detomate-measured"); } catch (e) { return "storage-blocked"; }');
    }
    result.measured = measuredAt ? measuredAt : false;
    result.measure_ms = Date.now() - started;

    await wd('POST', `/session/${sid}/url`, { url: BASE + '/block-test/' });
    let text = '';
    for (let i = 0; i < 40; i++) {
      await sleep(2000);
      text = await exec('return document.body ? document.body.innerText.slice(0, 400) : ""');
      if (text && !/Checking your browser|Working|Starting/i.test(text) && i >= 2) break;
    }
    result.guard_text = text.replace(/\s+/g, ' ').slice(0, 160);
    const h1 = await exec('var h = document.querySelector("h1"); return h ? h.innerText : ""');
    result.guard_h1 = h1;
    result.guard = /Access not granted/i.test(text) ? 'refused' : h1.trim() === 'Block test' ? 'passed' : 'unclear';
    result.guard_url = await wd('GET', `/session/${sid}/url`);
    try {
      const png = await wd('GET', `/session/${sid}/screenshot`);
      writeFileSync(`${OUT}/${name}.png`, Buffer.from(png, 'base64'));
    } catch (e) {
      result.screenshot_error = String(e.message).slice(0, 100);
    }
    result.ok = true;
  } catch (e) {
    result.ok = false;
    result.error = String(e.message).slice(0, 300);
  } finally {
    if (sid) await wd('DELETE', `/session/${sid}`).catch(() => {});
    result.ended = new Date().toISOString();
    appendFileSync(`${OUT}/results.jsonl`, JSON.stringify(result) + '\n');
    console.log(`${result.ok ? 'ok  ' : 'FAIL'} ${name} measured=${result.measured ? 'yes' : 'no'} guard=${result.guard || '-'} ${result.error || ''}`);
  }
}

const queue = MATRIX.filter((m) => !only || only.test(m.name));
const build = `detomate-${new Date().toISOString().slice(0, 16)}`;
console.log(`${queue.length} sessions, ${PARALLEL} at a time, base ${BASE}, started ${new Date().toISOString()}`);
await Promise.all(
  Array.from({ length: PARALLEL }, async () => {
    for (let m = queue.shift(); m; m = queue.shift()) await runOne(m, build);
  }),
);
console.log('finished', new Date().toISOString());
