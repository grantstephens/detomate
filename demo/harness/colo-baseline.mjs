// Derive `[net.origin_rtt_by_colo]` from a record directory: for each CDN data centre (`sig.colo`), the
// usual gap between the round trip the browser measures to the origin (server-timed, smallest) and the
// edge's own round trip to the visitor. That gap is the leg between the data centre and the origin plus
// whatever the visitor's own path adds, so a LOW quantile of many visits is the leg itself: visitors behind
// a proxy or VPN have a longer gap and sit in the upper quantiles.
//
//   node colo-baseline.mjs <record-dir> [--min 8] [--quantile 0.25] [--drop-ua REGEX] [--json]
//   node colo-baseline.mjs --model --origin LAT,LON      # a MODEL seed from distance, no record needed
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

// ---- a distance MODEL, for data centres with no data yet ---------------------------------------------------
// leg_ms = 18 + 1.2 ms per 100 km of great-circle distance from the origin to the data centre's airport.
// MODEL, NOT MEASURED. Calibrated on two points only: a data centre next to the origin measured 18 ms, and
// Johannesburg (about 9,000 km) measured 118 ms from one real visitor (the model says 126). Real paths are
// longer than great circles, so a real visitor can sit above the model; the bot line is 150 ms ABOVE the
// leg precisely so that room exists. Replace an entry with the measured p25 as soon as a data centre has
// real visits (`--min`). Approximate airport coordinates (lat, lon), enough for a distance in 100 km steps.
export const COLOS = {
  MAN: [53.35, -2.27], LHR: [51.47, -0.46], DUB: [53.43, -6.27], AMS: [52.31, 4.76], BRU: [50.9, 4.48],
  CDG: [49.01, 2.55], DUS: [51.29, 6.77], FRA: [50.03, 8.57], ZRH: [47.46, 8.55], MUC: [48.35, 11.79],
  MXP: [45.63, 8.72], VIE: [48.11, 16.57], PRG: [50.1, 14.26], WAW: [52.17, 20.97], BUD: [47.44, 19.26],
  CPH: [55.62, 12.65], ARN: [59.65, 17.92], OSL: [60.19, 11.1], HEL: [60.32, 24.96], MAD: [40.47, -3.56],
  BCN: [41.3, 2.08], LIS: [38.77, -9.13], ATH: [37.94, 23.94], SOF: [42.7, 23.41], OTP: [44.57, 26.08],
  IST: [41.26, 28.74], TLV: [32.01, 34.89], CAI: [30.12, 31.41], DXB: [25.25, 55.36], DEL: [28.56, 77.1],
  BOM: [19.09, 72.87], SIN: [1.36, 103.99], BKK: [13.69, 100.75], HKG: [22.31, 113.91], ICN: [37.46, 126.44],
  NRT: [35.77, 140.39], KIX: [34.43, 135.24], SYD: [-33.94, 151.18], MEL: [-37.67, 144.84], AKL: [-37.01, 174.79],
  JFK: [40.64, -73.78], EWR: [40.69, -74.17], BOS: [42.36, -71.01], IAD: [38.95, -77.46], ATL: [33.64, -84.43],
  MIA: [25.79, -80.29], CMH: [40.0, -82.89], ORD: [41.98, -87.9], YYZ: [43.68, -79.63], YUL: [45.47, -73.74],
  DFW: [32.9, -97.04], DEN: [39.86, -104.67], SEA: [47.45, -122.31], SFO: [37.62, -122.38], SJC: [37.36, -121.93],
  LAX: [33.94, -118.41], GRU: [-23.43, -46.47], EZE: [-34.82, -58.54], SCL: [-33.39, -70.79], JNB: [-26.14, 28.25],
  CPT: [-33.97, 18.6], LOS: [6.58, 3.32], NBO: [-1.32, 36.93],
};

/** Great-circle distance in km. */
export function km([la1, lo1], [la2, lo2]) {
  const r = (d) => (d * Math.PI) / 180;
  const a = Math.sin(r(la2 - la1) / 2) ** 2 + Math.cos(r(la1)) * Math.cos(r(la2)) * Math.sin(r(lo2 - lo1) / 2) ** 2;
  return 2 * 6371 * Math.asin(Math.sqrt(a));
}

/** The model's whole-millisecond leg for every known data centre, from an origin `[lat, lon]`. */
export function modelLegs(origin) {
  return Object.fromEntries(Object.entries(COLOS).map(([c, at]) => [c, Math.round(18 + (1.2 * km(origin, at)) / 100)]));
}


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
  // The model: London to New York is about 5,540 km; a data centre at the origin costs the 18 ms base.
  assert.ok(Math.abs(km(COLOS.LHR, COLOS.JFK) - 5540) < 40, String(km(COLOS.LHR, COLOS.JFK)));
  const legs = modelLegs(COLOS.MAN);
  assert.equal(legs.MAN, 18);
  assert.ok(legs.LHR > 18 && legs.LHR < 25 && legs.JNB > 115 && legs.JNB < 140 && legs.SYD > 200, JSON.stringify(legs));
  console.log('selftest ok');
}

if (process.argv[2] === '--selftest') selftest();
else if (process.argv[2] === '--model') {
  const a = process.argv.slice(2);
  const o = (a[a.indexOf('--origin') + 1] || '').split(',').map(Number);
  if (o.length !== 2 || o.some((x) => !Number.isFinite(x))) {
    console.error('usage: node colo-baseline.mjs --model --origin LAT,LON');
    process.exit(2);
  }
  console.log('# MODEL seed (distance from the origin), not measured: see colo-baseline.mjs\n[net.origin_rtt_by_colo]');
  for (const [c, ms] of Object.entries(modelLegs(o)).sort((x, y) => x[1] - y[1] || x[0].localeCompare(y[0]))) console.log(`${c} = ${ms}`);
}
else if (process.argv[1]?.endsWith('colo-baseline.mjs')) {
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
