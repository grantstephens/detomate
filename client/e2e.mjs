// End-to-end smoke: the real JS loader + WASM solver against the real service binary.
// Usage: cargo build -p detomate-service && client/build.sh && node client/e2e.mjs   (DETOMATE_SERVICE_BIN=path overrides target/debug/detomate-service)
import { spawn } from 'node:child_process';
import { mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import assert from 'node:assert/strict';
import { Worker } from 'node:worker_threads';
import { interstitialDoc, interstitialCfg, loader, makeEnv, mockFetch } from './test/support.mjs';

const MODULES = ['asn_geo_rdns', 'tls_ua_coherence', 'resource_fetch_coherence', 'hash_rate_vs_device', 'clock_tz_consistency', 'hidden_url_timing'];
const dir = mkdtempSync(`${tmpdir()}/detomate-e2e-`);
const port = 18000 + Math.floor(Math.random() * 1000);
const base = `http://127.0.0.1:${port}`;
writeFileSync(`${dir}/c.toml`, `
[service]
listen = "127.0.0.1:${port}"
assets_dir = "client/dist"
secret_file = "${dir}/secret"
cookie_secure = false
[record]
dir = "${dir}/rec"
[engine.threshold.explicit]
low = 0.49 # node has ns timers, so it earns the "timer finer than browsers" finding a real browser would not
high = 0.8
${MODULES.map((m) => `[engine.modules.${m}]\nmode = "on"\n`).join('')}
`);
const svc = spawn(process.env.DETOMATE_SERVICE_BIN || 'target/debug/detomate-service', ['--config', `${dir}/c.toml`], { stdio: ['ignore', 'inherit', 'inherit'] });
const UA = 'Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36';
try {
  for (let i = 0; ; i++) {
    try { await fetch(`${base}/__detomate/healthz`); break; } catch { if (i > 50) throw new Error('service did not start'); await new Promise((r) => setTimeout(r, 100)); }
  }
  const page = await fetch(`${base}/__detomate/check`, { headers: { 'user-agent': UA, 'x-forwarded-uri': '/page?x=1' } });
  assert.equal(page.status, 401, 'interstitial expected');
  const html = await page.text();
  const challenge = JSON.parse(/<script type="application\/json" id="detomate-challenge">([\s\S]*?)<\/script>/.exec(html)[1]);
  console.log('challenge', { bits: challenge.bits, count: challenge.count, load: challenge.load });

  // Fetch the per-load resources like a rendering browser would.
  for (const p of [`r/${challenge.load}/s.css`, `r/${challenge.load}/b.js`, `r/${challenge.load}/i.gif`, `r/${challenge.load}/f.ico`, `hi/${challenge.load}`]) {
    assert.equal((await fetch(`${base}/__detomate/${p}`, { headers: { 'user-agent': UA } })).status, 200, p);
  }

  const seen = [];
  let jar = ''; // the pass cookie, as a browser would keep it: the loader asks api/pass whether it did
  const live = async (url, init = {}) => {
    const u = new URL(url);
    const res = await fetch(`${base}${u.pathname}${u.search}`, { ...init, headers: { ...(init.headers || {}), 'user-agent': UA, cookie: jar } });
    const text = await res.text();
    const set = res.headers.get('set-cookie');
    if (set) jar = set.split(';')[0];
    seen.push({ path: u.pathname, status: res.status, body: text, cookie: set });
    return { ok: res.ok, status: res.status, json: async () => JSON.parse(text) };
  };
  const document = interstitialDoc(challenge);
  const { env, loc } = makeEnv({ server: mockFetch(), document, env: { fetch: live, createWorker: () => { const w = new Worker(new URL('./e2e-worker.mjs', import.meta.url)); return { postMessage: (j) => w.postMessage(j), terminate: () => w.terminate(), set onmessage(f) { w.on('message', (d) => f({ data: d })); }, set onerror(f) { w.on('error', f); }, set onmessageerror(f) { w.on('messageerror', f); } }; } } });
  const outcome = await loader.run(interstitialCfg('/page?x=1'), env);
  const answer = seen.find((s) => s.path.endsWith('/api/answer'));
  console.log('outcome', outcome, 'answer', answer?.status, answer?.body.slice(0, 120), 'cookie', answer?.cookie?.slice(0, 40));
  assert.equal(outcome, 'pass');
  // When the service answers the probe with `heavy`, the loader must have solved it and posted to api/heavy.
  const heavy = seen.find((s) => s.path.endsWith('/api/heavy'));
  if (JSON.parse(answer.body).next === 'heavy') {
    assert.ok(heavy, 'heavy answer must be followed by a POST to api/heavy');
    console.log('heavy', heavy.status, heavy.body.slice(0, 120));
  }
  const grant = heavy?.cookie ? heavy : answer;
  assert.match(grant.cookie, /^detomate_pass=/);
  const cookie = grant.cookie.split(';')[0];
  const again = await fetch(`${base}/__detomate/check`, { headers: { 'user-agent': UA, cookie, 'x-forwarded-uri': '/page' } });
  assert.equal(again.status, 200);
  console.log('with cookie:', again.status, again.headers.get('x-detomate-band'));
  assert.deepEqual(loc.calls, [['replace', '/page?x=1']]);
  console.log('E2E OK');
} finally {
  svc.kill();
  console.log("record dir", dir);
}
