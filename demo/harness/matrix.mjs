// Bot matrix: drive every stack through ONE guarded page from one egress point, and record what
// the guard decided. Run it once per egress (home, a CI runner, a proxy) and join the outputs with
// matrix-report.mjs.
//
//   node matrix.mjs --egress home [--target https://detomate.hub13.xyz/block-test/] [--n 3]
//                   [--stacks a,b] [--proxy http://user:pass@host:port] [--gap 20] [--out file.json]
//
// A cell is one fresh browser (or one HTTP client) making one visit. Outcomes:
//   reached   the guarded page itself loaded (it has [data-guard-result]); `verdict` says how
//   refused   the guard said no (403 "Access denied", or the interstitial's "Access not granted")
//   stuck     neither, within --timeout seconds (still on "Checking your browser")
//   limited   nginx answered 429: the cell says nothing about the guard, and the runner backs off
//   error     the stack failed to run
// Production signs only calibrate/human labels, so bots are NOT labelled: each cell logs its
// start/end time and matrix-report.mjs joins them to the guard's record by that window.
import { writeFileSync } from 'node:fs';
import { CHROME, HEADLESS_SHELL, sleep } from './common.mjs';
import { STACKS, openStack } from './lib/stacks.mjs';

const args = process.argv.slice(2);
const opt = (k, d) => (args.includes(`--${k}`) ? args[args.indexOf(`--${k}`) + 1] : d);
const target = opt('target', 'https://detomate.hub13.xyz/block-test/');
const egress = opt('egress', '');
const n = Number(opt('n', 3));
const gapMs = Number(opt('gap', 20)) * 1000;
const timeoutMs = Number(opt('timeout', 45)) * 1000;
const proxy = opt('proxy', '');
const out = opt('out', `matrix-${egress || 'unnamed'}.json`);
if (!/^[\w.-]{1,32}$/.test(egress)) {
  console.error('--egress NAME is required (letters, digits, . _ -): it names the exit point in the report');
  process.exit(2);
}

const CURL_UA = 'curl/8.24.0';
const CHROME_UA = 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/153.0.0.0 Safari/537.36';
// No-JavaScript clients, for the floor: a bare tool, and the same tool wearing a browser UA.
const HTTP = {
  'http-curl': { 'User-Agent': CURL_UA, Accept: '*/*' },
  'http-chrome-ua': {
    'User-Agent': CHROME_UA,
    Accept: 'text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8',
    'Accept-Language': 'en-US,en;q=0.9',
  },
};

const safe = async (fn) => { try { return await fn(); } catch { return undefined; } };

async function httpCell(headers) {
  const res = await fetch(target, { headers, redirect: 'manual', signal: AbortSignal.timeout(20000) });
  const body = await res.text();
  if (res.status === 429) return { outcome: 'limited', status: 429 };
  if (res.status === 200 && body.includes('data-guard-result')) return { outcome: 'reached', status: 200, verdict: 'served' };
  if (res.status === 403 && /Access denied/.test(body)) return { outcome: 'refused', status: 403, verdict: 'denied at first request' };
  return { outcome: 'stuck', status: res.status, verdict: (body.match(/<title>([^<]*)/) || [])[1] || '' };
}

async function browserCell(name) {
  const stack = await openStack(name, { chrome: CHROME, headlessShell: HEADLESS_SHELL, proxy });
  try {
    let first;
    stack.page.on?.('response', (r) => { if (!first && r.url().startsWith(target.split('?')[0])) first = r.status(); });
    await safe(() => stack.page.goto(target, { waitUntil: 'domcontentloaded', timeout: 25000 }));
    const end = Date.now() + timeoutMs;
    let last = {};
    while (Date.now() < end) {
      last = (await safe(() => stack.page.evaluate(() => ({
        result: document.querySelector('[data-guard-result]')?.textContent || '',
        h1: document.querySelector('h1')?.textContent || '',
        body: document.body?.innerText.slice(0, 200) || '',
      })))) || last;
      if (last.result && !/^Reading your result/.test(last.result)) return { outcome: 'reached', status: first, verdict: last.result.slice(0, 90) };
      if (/Access not granted|Access denied/.test(last.h1 || last.body)) return { outcome: 'refused', status: first, verdict: last.h1 || last.body.slice(0, 60) };
      if (first === 429) return { outcome: 'limited', status: 429 };
      await sleep(400);
    }
    return { outcome: 'stuck', status: first, verdict: (last.h1 || last.body || '').slice(0, 60) };
  } finally {
    await stack.close();
  }
}

const names = (opt('stacks', '') ? opt('stacks', '').split(',') : [...Object.keys(STACKS), ...Object.keys(HTTP)]);
for (const s of names) if (!STACKS[s] && !HTTP[s]) { console.error(`unknown stack ${s}`); process.exit(2); }

const cells = [];
const save = () => writeFileSync(out, JSON.stringify({ target, egress, proxied: !!proxy, n, cells }, null, 1));
for (let i = 0; i < n; i++) {
  for (const stack of names) {
    const cell = { stack, egress, i, start: Date.now() };
    try {
      Object.assign(cell, await (HTTP[stack] ? httpCell(HTTP[stack]) : browserCell(stack)));
    } catch (e) {
      Object.assign(cell, { outcome: 'error', verdict: String(e.message || e).split('\n')[0].slice(0, 100) });
    }
    cell.end = Date.now();
    cells.push(cell);
    save();
    console.log(`${egress.padEnd(8)} ${stack.padEnd(26)} #${i}  ${cell.outcome.padEnd(8)} ${cell.status ?? '-'}  ${cell.verdict ?? ''}`);
    await sleep(cell.outcome === 'limited' ? 90000 : gapMs);
  }
}
console.log(`\nwrote ${out} (${cells.length} cells)`);
