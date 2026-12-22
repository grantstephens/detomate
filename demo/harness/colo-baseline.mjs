// Derive `[net.origin_rtt_by_colo]` from a record directory: for each CDN data centre (`sig.colo`), the
// usual gap between the round trip the browser measures to the origin (server-timed, smallest) and the
// edge's own round trip to the visitor. That gap is the leg between the data centre and the origin plus
// whatever the visitor's own path adds, so a LOW quantile of many visits is the leg itself: visitors behind
// a proxy or VPN have a longer gap and sit in the upper quantiles.
//
//   node colo-baseline.mjs <record-dir> [--min 8] [--quantile 0.25] [--drop-ua REGEX] [--json]
//
// A data centre with fewer than --min usable visits is listed but gets no suggestion: a baseline learned
// from a handful of visits (or from a bot farm that happens to sit behind one data centre) is worse than
// none. Check the numbers, then paste the snippet into the service config by hand; nothing is automatic.
// UNVERIFIED on real traffic: until a data centre has many visits from ordinary visitors, treat the output
// as a hint. Usable visit: a `probe` line with `sig.colo`, `sig.client_rtt_us` and a `latency_probe`
// reason with at least two server-timed round trips (`srv_n >= 2`).
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import assert from 'node:assert/strict';

/** `[{colo, gap}]` of the usable visits in `lines` (parsed record lines). */
export function gaps(lines, dropUa = null) {
  const out = [];
  for (const l of lines) {
    if (l.stage !== 'probe' || !l.sig || !l.sig.colo || !l.sig.client_rtt_us) continue;
    if (typeof l.label === 'string' && l.label.startsWith('test-')) continue;
    if (dropUa && dropUa.test(l.sig.ua || '')) continue;
    const r = (l.scores?.reasons || []).find((x) => x.m === 'latency_probe');
    const v = r?.val;
    if (!v || !(v.srv_n >= 2) || typeof v.srv_min !== 'number') continue;
    out.push({ colo: l.sig.colo, gap: v.srv_min - l.sig.client_rtt_us / 1000 });
  }
  return out;
}

const quantile = (sorted, q) => {
  const i = (sorted.length - 1) * q;
  const lo = Math.floor(i);
  return sorted[lo] + (sorted[Math.ceil(i)] - sorted[lo]) * (i - lo);
};

/** Per data centre statistics and, where there are enough visits, the suggested leg in whole ms. */
export function baseline(rows, { min = 8, q = 0.25 } = {}) {
  const by = new Map();
  for (const r of rows) by.set(r.colo, [...(by.get(r.colo) || []), r.gap]);
  return [...by.entries()]
    .map(([colo, xs]) => {
      xs.sort((a, b) => a - b);
      const p = quantile(xs, q);
      return {
        colo,
        n: xs.length,
        min: xs[0],
        p25: quantile(xs, 0.25),
        median: quantile(xs, 0.5),
        p75: quantile(xs, 0.75),
        suggest: xs.length >= min ? Math.max(0, Math.min(5000, Math.floor(p))) : null,
      };
    })
    .sort((a, b) => b.n - a.n || a.colo.localeCompare(b.colo));
}

function selftest() {
  const line = (colo, srvMin, edgeMs, extra = {}) => ({
    stage: 'probe',
    sig: { colo, client_rtt_us: edgeMs * 1000, ua: 'Mozilla' },
    scores: { reasons: [{ m: 'latency_probe', val: { srv_n: 3, srv_min: srvMin } }] },
    ...extra,
  });
  const lines = [];
  // Ten ordinary visits through LHR (gap 18 to 27) plus a proxied one (gap 120): the low quantile ignores it.
  for (let i = 0; i < 10; i++) lines.push(line('LHR', 38 + i, 20));
  lines.push(line('LHR', 140, 20));
  // Three visits through JNB: too few to suggest anything.
  for (let i = 0; i < 3; i++) lines.push(line('JNB', 200 + i, 80));
  // Not usable: no colo, one server sample, a test label, a dropped UA, not a probe line.
  lines.push({ stage: 'probe', sig: { colo: null, client_rtt_us: 1000 }, scores: { reasons: [] } });
  lines.push({ ...line('LHR', 100, 20), scores: { reasons: [{ m: 'latency_probe', val: { srv_n: 1, srv_min: 100 } }] } });
  lines.push(line('LHR', 100, 20, { label: 'test-x' }));
  lines.push({ ...line('LHR', 100, 20), sig: { colo: 'LHR', client_rtt_us: 20000, ua: 'curl/8' } });
  lines.push({ ...line('LHR', 100, 20), stage: 'passive' });
  const rows = gaps(lines, /curl\//);
  assert.equal(rows.length, 14);
  const b = baseline(rows);
  const lhr = b.find((x) => x.colo === 'LHR');
  assert.equal(lhr.n, 11);
  assert.equal(lhr.suggest, 20, 'p25 of 18..27 and one 120: the proxied visit does not move it');
  assert.equal(lhr.min, 18);
  assert.equal(b.find((x) => x.colo === 'JNB').suggest, null, 'three visits are not a baseline');
  assert.deepEqual(baseline([]), []);
  console.log('selftest ok');
}

if (process.argv[2] === '--selftest') selftest();
else if (process.argv[1].endsWith('colo-baseline.mjs')) {
  const args = process.argv.slice(2);
  const dir = args.find((a, i) => !a.startsWith('--') && !args[i - 1]?.startsWith('--'));
  if (!dir) {
    console.error('usage: node colo-baseline.mjs <record-dir> [--min 8] [--quantile 0.25] [--drop-ua REGEX] [--json]');
    process.exit(2);
  }
  const opt = (k, d) => (args.includes(`--${k}`) ? args[args.indexOf(`--${k}`) + 1] : d);
  const min = Number(opt('min', 8));
  const q = Number(opt('quantile', 0.25));
  const dropUa = opt('drop-ua', '') ? new RegExp(opt('drop-ua', '')) : null;
  const lines = [];
  for (const f of readdirSync(dir).filter((f) => /^record-.*\.jsonl$/.test(f)).sort()) {
    for (const t of readFileSync(join(dir, f), 'utf8').split('\n')) if (t.trim()) lines.push(JSON.parse(t));
  }
  const b = baseline(gaps(lines, dropUa), { min, q });
  if (args.includes('--json')) console.log(JSON.stringify(b, null, 1));
  else {
    console.log(`data centres with usable visits (min ${min} for a suggestion, quantile ${q}):`);
    for (const r of b) {
      console.log(`  ${r.colo.padEnd(5)} n=${String(r.n).padStart(4)}  min ${r.min.toFixed(0).padStart(4)}  p25 ${r.p25.toFixed(0).padStart(4)}  median ${r.median.toFixed(0).padStart(4)}  p75 ${r.p75.toFixed(0).padStart(4)}  ${r.suggest === null ? '(too few visits)' : `-> ${r.suggest} ms`}`);
    }
    const ready = b.filter((r) => r.suggest !== null);
    console.log(ready.length ? `\n[net.origin_rtt_by_colo]\n${ready.map((r) => `${r.colo} = ${r.suggest}`).join('\n')}` : '\nno data centre has enough visits yet: leave [net.origin_rtt_by_colo] empty.');
  }
}
