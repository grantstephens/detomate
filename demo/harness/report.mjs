#!/usr/bin/env node
// Summarise record-mode data (demo/record-data/*.jsonl) per ground-truth label, to calibrate default weights.
//   node report.mjs [--dir ../record-data] [--since <iso>] [--label <prefix>] [--home-asn 64501,64500] [--ends -dc | --not-ends -dc] | --selftest
//   --home-asn splits every human-* label into <label>-home (ASN in the list, not hosting/vpn) and <label>-away.
import { readdirSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import assert from 'node:assert/strict';

// Per-module defaults (weight, cap, first feed, silence factor); see docs/contracts/modules.md.
// silence factor: decl.silence ignore=0, mild=0.5, strong=1.0.
const MODULES = {
  asn_geo_rdns: { w: 0.6, cap: 0.6, feed: 'proxy', silence: 0 },
  tls_ua_coherence: { w: 1.0, cap: 0.6, feed: 'bot', silence: 0 },
  widget_frame: { w: 0.4, cap: 0.4, feed: 'bot', silence: 0 },
  resource_fetch_coherence: { w: 0.4, cap: 0.5, feed: 'bot', silence: 0 },
  hash_rate_vs_device: { w: 0.6, cap: 0.6, feed: 'bot', silence: 0.5 },
  clock_tz_consistency: { w: 0.5, cap: 0.5, feed: 'bot', silence: 0.5 },
  hidden_url_timing: { w: 0.6, cap: 0.6, feed: 'bot', silence: 0.5 },
  heavy_rate_vs_probe: { w: 0.6, cap: 0.6, feed: 'bot', silence: 0.5 },
  heavy_rate_vs_device: { w: 0.6, cap: 0.6, feed: 'bot', silence: 0 },
  latency_probe: { w: 0.4, cap: 0.4, feed: 'proxy', silence: 0 },
  upload_vs_network: { w: 0.4, cap: 0.4, feed: 'proxy', silence: 0 },
  hardware_probes: { w: 0.6, cap: 0.6, feed: 'bot', silence: 0 },
  render_consistency: { w: 1.0, cap: 0.6, feed: 'bot', silence: 0 },
};
const PASSIVE = ['asn_geo_rdns', 'tls_ua_coherence', 'widget_frame'];
const HEAVY = ['heavy_rate_vs_probe', 'heavy_rate_vs_device', 'upload_vs_network']; // judged on heavy-stage lines
const PRESETS = { relaxed: [0.45, 0.75], balanced: [0.4, 0.64], strict: [0.35, 0.57] };
const MARGIN = 0.07; // Config::probe_margin: pass line from the probe stage on is low + MARGIN
const K = 0.5, B0 = 0.5; // docs/contracts/scoring.md proxy context

const sigma = (x) => 1 / (1 + Math.exp(-x));

/** Log-odds contributions of one line's reasons under the module defaults (everything ON). */
export function project(reasons, humanScale = 1) {
  let lBot = 0, lProxy = 0;
  for (const r of reasons ?? []) {
    const d = MODULES[r.m];
    if (!d) continue;
    let c;
    if (r.why === 'no answer') c = d.silence * Math.min(d.w, d.cap);
    else {
      const str = Math.min(1, Math.max(0, r.str ?? 0));
      c = r.dir === 'bot' ? Math.min(str * d.w, d.cap) : -Math.min(str * d.w * humanScale, d.cap * humanScale);
    }
    if ((r.feed ?? d.feed) === 'proxy') lProxy += c;
    else lBot += c;
  }
  return sigma(lBot + K * Math.max(0, lProxy) * sigma(lBot - B0));
}

function selftest() {
  const R = (m, dir, str, why = 'x', feed = MODULES[m].feed) => ({ m, dir, str, why, feed });
  // bot-heavy: hash bot 0.6 + clock bot 0.5 + hidden silent 0.5*0.6 = L_bot 1.4; proxy 0.6 -> gate sigma(0.9)
  // auto = sigma(1.4 + 0.5*0.6*sigma(0.9)) = sigma(1.613285) = 0.83386
  const bot = project([R('hash_rate_vs_device', 'bot', 1), R('clock_tz_consistency', 'bot', 1),
    R('hidden_url_timing', 'bot', 0, 'no answer'), R('asn_geo_rdns', 'bot', 1, 'x', 'proxy')]);
  assert.ok(Math.abs(bot - 0.83386) < 1e-4, `bot-heavy auto ${bot}`);
  // human-heavy: hash -0.5*0.6 + clock -0.5 + hidden -0.5*0.6 + resource -0.4 = L_bot -1.5; proxy 0 -> sigma(-1.5) = 0.18243
  const human = project([R('hash_rate_vs_device', 'human', 0.5), R('clock_tz_consistency', 'human', 1),
    R('hidden_url_timing', 'human', 0.5), R('resource_fetch_coherence', 'human', 1)]);
  assert.ok(Math.abs(human - 0.18243) < 1e-4, `human-heavy auto ${human}`);
  // analysed through the whole pipeline on in-memory lines
  const lines = [{ stage: 'probe', label: 'a', scores: { reasons: [R('hash_rate_vs_device', 'bot', 1)] }, cli: {} }];
  assert.ok(buildReport(lines).includes('| a |'));
  // data-first measurements: zero-strength evidence moves nothing, and the table quotes its val
  const lat = { m: 'latency_probe', dir: 'human', str: 0, why: 'latency measured', feed: 'proxy', val: { srv_min: 20, srv_jit: 2, cli_min: 18 } };
  const upl = { m: 'upload_vs_network', dir: 'human', str: 0, why: 'upload measured', feed: 'proxy', val: { mbps: 12.5, cli_mbps: 11, mbps_adj: 9.5, rate_first: 6, rate_last: 14 } };
  assert.equal(project([lat, upl]), project([]));
  const rep = buildReport([{ stage: 'probe', label: 'b', scores: { reasons: [lat] }, cli: {} }, { stage: 'heavy', label: 'b', scores: { reasons: [upl] }, cli: {} }]);
  assert.ok(/\| b \| 20 \[20 \.\. 20\] \(1\) \| 2 \[2 \.\. 2\] \(1\) \| 18 \[18 \.\. 18\] \(1\) \| 12\.5 \[12\.5 \.\. 12\.5\] \(1\) \| 11 \[11 \.\. 11\] \(1\) \|/.test(rep), rep);
  assert.ok(/\| 11 \[11 \.\. 11\] \(1\) \| 9\.50 \[9\.50 \.\. 9\.50\] \(1\) \| 6 \[6 \.\. 6\] \(1\) \| 14 \[14 \.\. 14\] \(1\) \|/.test(rep), 'chunk-spacing columns');
  const hw = { m: 'hardware_probes', dir: 'human', str: 0, why: 'hardware measured', feed: 'bot', val: { nan: 255, renderer: 'ANGLE (NVIDIA)', gl_null: false, c16: 1.6, c1024: 8.8, r1024_16: 5.5 } };
  assert.equal(project([hw]), project([]));
  const hrep = buildReport([{ stage: 'probe', label: 'c', scores: { reasons: [hw] }, cli: {} }]);
  assert.ok(/\| c \| 255 \(1\) \| 0% \| ANGLE \(NVIDIA\) \| 1\.60 \[1\.60 \.\. 1\.60\] \(1\) \| 8\.80 \[8\.80 \.\. 8\.80\] \(1\) \| 5\.50 \[5\.50 \.\. 5\.50\] \(1\) \|/.test(hrep), hrep);
  const rcm = { m: 'render_consistency', dir: 'bot', str: 0.9, why: 'WebGL renderer differs between the page and a worker', feed: 'bot', val: { page_renderer: 'Intel Iris', worker_renderer: 'SwiftShader', leak: false, worker: true, mismatch: 'renderer' } };
  assert.ok(Math.abs(project([rcm]) - sigma(0.6)) < 1e-9, `render_consistency projects at its 0.6 cap, got ${project([rcm])}`);
  const rrep = buildReport([{ stage: 'probe', label: 'f', scores: { reasons: [rcm] }, cli: {} }, { stage: 'probe', label: 'f', scores: { reasons: [{ ...rcm, dir: 'human', str: 0, why: 'page and worker agree', val: { page_renderer: 'SwiftShader', worker_renderer: 'SwiftShader', leak: false, worker: true, mismatch: null } }] }, cli: {} }]);
  assert.ok(/\| f \| 2 \| 100% \| 0% \| renderer x1 \| (Intel Iris|SwiftShader) \| SwiftShader \|/.test(rrep), rrep);
  // v0.2.0 fields: columns appear only when present; old lines still report
  const plain = buildReport([{ stage: 'probe', label: 'd', scores: { reasons: [] }, cli: {} }]);
  assert.ok(!/\| dec \|/.test(plain) && !/\| src \|/.test(plain), 'no new columns on old data');
  const v2 = buildReport([
    { stage: 'passive', label: 'e', dec: 'challenge', src: 'mirror', rel: '0.2.0/ab12cd34', scores: { reasons: [] }, cli: {} },
    { stage: 'probe', label: 'e', dec: 'refuse', src: 'widget', rel: '0.2.0/ab12cd34', price: { bits: 12, mem_kib: 1024, count: 3, ms: 400 }, scores: { reasons: [] }, cli: {} },
    { stage: 'probe', label: 'e', dec: 'pass', src: 'widget', rel: '0.2.0/ab12cd34', price: { bits: 14, mem_kib: 1024, count: 3 }, scores: { reasons: [] }, cli: {} },
  ]);
  assert.ok(/\| label \| probe \| passive \| dec \| price \(median \(n\)\) \| rel \| src \|/.test(v2), v2);
  assert.ok(/\| e \| 2 \| 1 \| challenge x1, refuse x1, pass x1 \| bits 13 \(2\), mem_kib 1024 \(2\), count 3 \(2\), ms 400 \(1\) \| 0\.2\.0\/ab12cd34 x3 \| widget x2, mirror x1 \|/.test(v2), v2);
  console.log('selftest ok');
}

const args = process.argv.slice(2);
const opt = (n) => { const i = args.indexOf(n); return i >= 0 ? args[i + 1] : undefined; };

const pct = (a, b) => (b ? `${((100 * a) / b).toFixed(0)}%` : '-');
function quantile(sorted, q) {
  const p = (sorted.length - 1) * q, lo = Math.floor(p), hi = Math.ceil(p);
  return sorted[lo] + (sorted[hi] - sorted[lo]) * (p - lo);
}
const num = (v) => (Number.isInteger(v) ? String(v) : Math.abs(v) >= 100 ? v.toFixed(0) : v.toPrecision(3));
const table = (head, rows) => [`| ${head.join(' | ')} |`, `|${head.map(() => '---').join('|')}|`, ...rows.map((r) => `| ${r.join(' | ')} |`)].join('\n');
const top = (m) => [...m].sort((a, b) => b[1] - a[1])[0]?.[0] ?? '-';

const cls = (l) => (l.label ?? 'unlabelled').split('-')[0];
const share = (xs, f) => (xs.length ? `${((100 * xs.filter(f).length) / xs.length).toFixed(0)}%` : '-');

/** Threshold analysis: projected auto score per label, `low` sweep, and human-evidence scale; probe lines of human-* and bot-* only. */
function thresholdAnalysis(lines, scales = [1, 2, 3]) {
  const probe = lines.filter((l) => l.stage === 'probe' && ['human', 'bot'].includes(cls(l)));
  if (!probe.length) return [];
  const auto = (l, s = 1) => project(l.scores?.reasons, s);
  const labels = [...new Set(probe.map((l) => l.label))].sort();
  const out = ['## 5. Threshold analysis (probe lines, all modules ON, default weights)', '', 'Projected auto score per label (p10 / median / p90):', ''];
  out.push(table(['label', 'n', 'p10', 'median', 'p90'], labels.map((k) => {
    const v = probe.filter((l) => l.label === k).map((l) => auto(l)).sort((a, b) => a - b);
    return [k, v.length, ...[0.1, 0.5, 0.9].map((q) => quantile(v, q).toFixed(3))];
  })));
  const groups = [...new Set(probe.map(cls))].sort().flatMap((c) => {
    const ls = probe.filter((l) => cls(l) === c);
    const subs = c === 'human' ? [...new Set(ls.map((l) => l.label.replace(/^human-[a-z]+-?/, '').replace(/^$/, 'all')))].filter((s) => ['home', 'away'].includes(s)) : [];
    return [[c, ls], ...subs.map((s) => [`${c}/${s}`, ls.filter((l) => l.label.endsWith(`-${s}`))])];
  });
  out.push('', 'Share of probe-stage loads below `low` (let in after paying the probe; the rest go to heavy or the gate) as the threshold moves, at today\'s human evidence weights:', '');
  out.push(table(['low', ...groups.map(([g, ls]) => `${g} (${ls.length})`)],
    [0.35, 0.375, 0.4, 0.42, 0.45, 0.475, 0.5].map((lo) => [lo, ...groups.map(([, ls]) => share(ls, (l) => auto(l) < lo))])));
  out.push('', 'Human evidence scaled (weights and caps on human-direction items multiplied; bot items untouched). Share let in after the probe (below `low` 0.40), and share at or above `high` 0.64:', '');
  out.push(table(['human scale', 'max-human-evidence floor', ...groups.map(([g]) => `${g} <0.40`), ...groups.map(([g]) => `${g} >=0.64`)],
    scales.map((s) => {
      const floor = project(['hash_rate_vs_device', 'clock_tz_consistency', 'hidden_url_timing'].map((m) => ({ m, dir: 'human', str: 1, why: 'x' })), s).toFixed(3);
      return [`x${s}`, floor, ...groups.map(([, ls]) => share(ls, (l) => auto(l, s) < 0.4)), ...groups.map(([, ls]) => share(ls, (l) => auto(l, s) >= 0.64))];
    })));
  return out;
}

export function buildReport(lines) {
  const by = new Map();
  for (const l of lines) {
    const k = l.label ?? 'unlabelled';
    if (!by.has(k)) by.set(k, []);
    by.get(k).push(l);
  }
  const labels = [...by.keys()].sort();
  const out = [];

  out.push('## 1. Volume (probe line = a load that answered; passive-only = never answered)', '');
  // v0.2.0 record fields (docs/contracts/hardening.md I1): columns appear only when some line carries them.
  const tally = (xs) => { const m = new Map(); for (const x of xs) if (x != null) m.set(x, (m.get(x) ?? 0) + 1); return m; };
  const counts = (m) => ([...m].sort((a, b) => b[1] - a[1]).map(([k, v]) => `${k} x${v}`).join(', ') || '-');
  const medOf = (xs) => { const v = xs.filter((x) => typeof x === 'number' && isFinite(x)).sort((a, b) => a - b); return v.length ? `${num(quantile(v, 0.5))} (${v.length})` : '-'; };
  const priceOf = (ls) => {
    const p = ls.filter((l) => l.price);
    return p.length ? `bits ${medOf(p.map((l) => l.price.bits))}, mem_kib ${medOf(p.map((l) => l.price.mem_kib))}, count ${medOf(p.map((l) => l.price.count))}, ms ${medOf(p.map((l) => l.price.ms))}` : '-';
  };
  const extra = [
    ['dec', 'dec', (ls) => counts(tally(ls.map((l) => l.dec)))],
    ['price (median (n))', 'price', priceOf],
    ['rel', 'rel', (ls) => counts(tally(ls.map((l) => l.rel)))],
    ['src', 'src', (ls) => counts(tally(ls.map((l) => l.src)))],
  ].filter(([, f]) => lines.some((l) => l[f] != null));
  out.push(table(['label', 'probe', 'passive', ...extra.map((e) => e[0])], labels.map((k) => [k, by.get(k).filter((l) => l.stage === 'probe').length, by.get(k).filter((l) => l.stage === 'passive').length, ...extra.map(([, , f]) => f(by.get(k)))])));

  const mods = new Set(Object.keys(MODULES));
  for (const l of lines) for (const r of l.scores?.reasons ?? []) mods.add(r.m);
  out.push('', '## 2. Module findings (share of lines: bot / human / nothing; top why). Passive modules use all lines, heavy modules heavy-stage lines, others probe lines.', '');
  const rows2 = [];
  for (const k of labels) {
    for (const m of mods) {
      const sel = by.get(k).filter((l) => PASSIVE.includes(m) || l.stage === (HEAVY.includes(m) ? 'heavy' : 'probe'));
      if (!sel.length) continue;
      const c = { bot: 0, human: 0, none: 0 }, why = { bot: new Map(), human: new Map(), none: new Map() };
      for (const l of sel) {
        const rs = (l.scores?.reasons ?? []).filter((r) => r.m === m);
        const kind = rs.find((r) => r.why !== 'no answer' && r.dir === 'bot') ? 'bot' : rs.find((r) => r.why !== 'no answer' && r.dir === 'human') ? 'human' : 'none';
        c[kind]++;
        const w = kind === 'none' ? (rs[0]?.why ?? '(absent)') : rs.find((r) => r.dir === kind && r.why !== 'no answer').why;
        why[kind].set(w, (why[kind].get(w) ?? 0) + 1);
      }
      const n = sel.length;
      rows2.push([k, m, n, pct(c.bot, n), pct(c.human, n), pct(c.none, n), c.bot ? top(why.bot) : '-', c.human ? top(why.human) : '-', c.none ? top(why.none) : '-']);
    }
  }
  out.push(table(['label', 'module', 'n', 'bot', 'human', 'nothing', 'top bot why', 'top human why', 'top nothing why'], rows2));

  out.push('', '## 3. Raw measurements (probe lines): median [p10 .. p90] (n)', '');
  const M = [
    ['hps', (l) => l.cli?.hash_rate_vs_device?.hps],
    ['clock res', (l) => l.cli?.clock_tz_consistency?.res],
    ['srv_dt_ms', (l) => l.cli?.clock_tz_consistency?.srv_dt_ms],
    ['hidden dt', (l) => (l.scores?.reasons ?? []).find((r) => r.m === 'hidden_url_timing')?.val?.dt],
    ['html_age_ms', (l) => l.cli?.resource_fetch_coherence?.html_age_ms],
  ];
  out.push(table(['label', ...M.map((x) => x[0])], labels.map((k) => [k, ...M.map(([, f]) => {
    const v = by.get(k).filter((l) => l.stage === 'probe').map(f).filter((x) => typeof x === 'number' && isFinite(x)).sort((a, b) => a - b);
    return v.length ? `${num(quantile(v, 0.5))} [${num(quantile(v, 0.1))} .. ${num(quantile(v, 0.9))}] (${v.length})` : '-';
  })])));

  const H = [
    ['heavy hps', (l) => (l.scores?.reasons ?? []).find((r) => r.m === 'heavy_rate_vs_device')?.val?.heavy_hps],
    ['heavy / probe', (l) => (l.scores?.reasons ?? []).find((r) => r.m === 'heavy_rate_vs_probe')?.val?.r],
  ];
  const heavyRows = labels.filter((k) => by.get(k).some((l) => l.stage === 'heavy')).map((k) => [k, ...H.map(([, f]) => {
    const v = by.get(k).filter((l) => l.stage === 'heavy').map(f).filter((x) => typeof x === 'number' && isFinite(x)).sort((a, b) => a - b);
    return v.length ? `${num(quantile(v, 0.5))} [${num(quantile(v, 0.1))} .. ${num(quantile(v, 0.9))}] (${v.length})` : '-';
  })]);
  if (heavyRows.length) out.push('', 'Heavy-stage lines: median [p10 .. p90] (n)', '', table(['label', ...H.map((x) => x[0])], heavyRows));

  // Data-first measurements (zero-strength evidence; the value is in the module's `val`).
  const val = (l, m) => (l.scores?.reasons ?? []).find((r) => r.m === m && r.why !== 'no answer')?.val;
  const D = [
    ['srv_min', 'probe', (l) => val(l, 'latency_probe')?.srv_min],
    ['srv_jit', 'probe', (l) => val(l, 'latency_probe')?.srv_jit],
    ['cli_min', 'probe', (l) => val(l, 'latency_probe')?.cli_min],
    ['upload mbps', 'heavy', (l) => val(l, 'upload_vs_network')?.mbps],
    ['cli_mbps', 'heavy', (l) => val(l, 'upload_vs_network')?.cli_mbps],
    // Chunk-spacing figures (docs/contracts/latency-upload.md 2b): correct for proxies that buffer the body.
    ['mbps_adj', 'heavy', (l) => val(l, 'upload_vs_network')?.mbps_adj],
    ['rate_first', 'heavy', (l) => val(l, 'upload_vs_network')?.rate_first],
    ['rate_last', 'heavy', (l) => val(l, 'upload_vs_network')?.rate_last],
  ];
  const dataRows = labels.map((k) => [k, ...D.map(([, stage, f]) => {
    const v = by.get(k).filter((l) => l.stage === stage).map(f).filter((x) => typeof x === 'number' && isFinite(x)).sort((a, b) => a - b);
    return v.length ? `${num(quantile(v, 0.5))} [${num(quantile(v, 0.1))} .. ${num(quantile(v, 0.9))}] (${v.length})` : '-';
  })]).filter((r) => r.slice(1).some((c) => c !== '-'));
  if (dataRows.length) out.push('', 'Latency (ms, probe lines) and upload (Mbit/s, heavy lines): median [p10 .. p90] (n)', '', table(['label', ...D.map((x) => x[0])], dataRows));

  // Hardware probes (probe lines): the module's `val`, per label.
  const hw = (l) => val(l, 'hardware_probes');
  const hwRows = labels.map((k) => {
    const sel = by.get(k).filter((l) => l.stage === 'probe' && hw(l));
    if (!sel.length) return null;
    const med = (f) => {
      const v = sel.map((l) => f(hw(l))).filter((x) => typeof x === 'number' && isFinite(x)).sort((a, b) => a - b);
      return v.length ? `${num(quantile(v, 0.5))} [${num(quantile(v, 0.1))} .. ${num(quantile(v, 0.9))}] (${v.length})` : '-';
    };
    const nan = sel.map((l) => hw(l).nan).filter((x) => typeof x === 'number').sort((a, b) => a - b);
    const gls = new Map();
    for (const l of sel) { const r = hw(l).renderer; if (typeof r === 'string') gls.set(r, (gls.get(r) ?? 0) + 1); }
    return [k, nan.length ? `${num(quantile(nan, 0.5))} (${nan.length})` : '-', share(sel, (l) => hw(l).gl_null === true), top(gls),
      ...['c16', 'c1024', 'r1024_16'].map((f) => med((v) => v[f]))];
  }).filter(Boolean);
  if (hwRows.length) out.push('', 'Hardware probes (probe lines): median nan byte (n), share with no WebGL, most common renderer, ns per dependent load at 16 KiB and 1024 KiB and their ratio: median [p10 .. p90] (n)', '', table(['label', 'nan', 'gl_null', 'top renderer', 'c16', 'c1024', 'r1024_16'], hwRows));

  // Render consistency (probe lines): page against Worker, per label. A row exists when the module answered
  // (a worker reading was compared) or leaked; `no worker` lines are NoAnswer and carry no val.
  const rc = (l) => val(l, 'render_consistency');
  const rcRows = labels.map((k) => {
    const sel = by.get(k).filter((l) => l.stage === 'probe' && rc(l));
    if (!sel.length) return null;
    const pages = new Map(), workers = new Map(), rules = new Map();
    for (const l of sel) {
      const v = rc(l);
      if (typeof v.page_renderer === 'string') pages.set(v.page_renderer, (pages.get(v.page_renderer) ?? 0) + 1);
      if (typeof v.worker_renderer === 'string') workers.set(v.worker_renderer, (workers.get(v.worker_renderer) ?? 0) + 1);
      if (typeof v.mismatch === 'string') rules.set(v.mismatch, (rules.get(v.mismatch) ?? 0) + 1);
    }
    const mism = [...rules].sort((a, b) => b[1] - a[1]).map(([r, n]) => `${r} x${n}`).join(', ');
    return [k, sel.length, share(sel, (l) => rc(l).worker === true), share(sel, (l) => rc(l).leak === true), mism || '-', top(pages), top(workers)];
  }).filter(Boolean);
  if (rcRows.length) out.push('', 'Render consistency (probe lines where the module answered): share with a worker reading, share with a wrapped WebGL function, which rules fired (count), most common page renderer, most common worker renderer', '', table(['label', 'n', 'worker', 'leak', 'mismatch', 'page renderer', 'worker renderer'], rcRows));

  out.push('', '## 4. Projected funnel, all modules ON at default weights: share auto < pass line (low, +0.07 from the probe stage) / pass line..high / >= high', '',
    'Each line is projected independently (passive and probe lines of one load are not merged).', '');
  const rows4 = [];
  for (const k of labels) {
    for (const stage of ['heavy', 'probe', 'passive']) {
      const sel = by.get(k).filter((l) => l.stage === stage);
      if (!sel.length) continue;
      const autos = sel.map((l) => project(l.scores?.reasons));
      rows4.push([k, stage, sel.length, ...Object.values(PRESETS).map(([lo0, hi]) => {
        const lo = lo0 + (stage !== 'passive' ? MARGIN : 0);
        const a = autos.filter((x) => x < lo).length, h = autos.filter((x) => x >= hi).length;
        return `${pct(a, sel.length)} / ${pct(sel.length - a - h, sel.length)} / ${pct(h, sel.length)}`;
      })]);
    }
  }
  out.push(table(['label', 'stage', 'n', ...Object.entries(PRESETS).map(([n, [lo, hi]]) => `${n} ${lo}/${hi}`)], rows4));
  out.push('', ...thresholdAnalysis(lines));
  out.push('', 'Targets: ~1% of real humans at or above `high` (heavy stage) and ~0.01% at the top gate; only labelled-human traffic can be judged against them.');
  return out.join('\n');
}

if (args.includes('--selftest')) { selftest(); process.exit(0); }

const dir = resolve(opt('--dir') ?? join(dirname(fileURLToPath(import.meta.url)), '..', 'record-data'));
const since = opt('--since') ? Date.parse(opt('--since')) : -Infinity;
const prefix = opt('--label');
const homeAsn = opt('--home-asn')?.split(',');
const ends = opt('--ends'), notEnds = opt('--not-ends'); // label suffix filter, e.g. -dc for the hosting-address run
if (Number.isNaN(since)) { console.error('bad --since'); process.exit(2); }
const lines = [];
for (const f of readdirSync(dir).filter((f) => f.endsWith('.jsonl')).sort()) {
  for (const s of readFileSync(join(dir, f), 'utf8').split('\n')) {
    if (!s.trim()) continue;
    let l;
    try { l = JSON.parse(s); } catch { continue; }
    if (l.ts < since) continue;
    if (homeAsn && cls(l) === 'human') {
      const away = ['hosting', 'vpn'].includes(l.sig?.asn_class) || !homeAsn.includes(String(l.sig?.asn));
      l.label = `${l.label}-${away ? 'away' : 'home'}`;
    }
    if (prefix && !(l.label ?? '').startsWith(prefix)) continue;
    if (ends && !(l.label ?? '').endsWith(ends)) continue;
    if (notEnds && (l.label ?? '').endsWith(notEnds)) continue;
    lines.push(l);
  }
}
console.log(buildReport(lines));
