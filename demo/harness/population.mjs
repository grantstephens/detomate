// Population analysis: is a claimed device identity a TEMPLATE shared by many visits, with suspiciously
// tight measured numbers underneath? Needs no labels, only record lines that carry the client evidence
// (the main site's record; the guard's `on` mode strips the evidence).
//
//   node population.mjs DIR [DIR...] [--since ISO] [--until ISO] [--bot-from ISO --bot-to ISO]
//                       [--min-n 5] [--min-asns 1] [--drop-ua REGEX]
//
// Identity = (WebGL renderer, vendor, navigator.platform, hardwareConcurrency, deviceMemory, touch points,
// timezone, user agent) as the page reports them. For each identity: visits, distinct networks (ASN), and the
// coefficient of variation (CV = standard deviation / mean) of two measured numbers that a spoofed string
// does not change: the stage-2 hash rate and the memory pointer-chase at 1 MiB. A template served from one
// machine (or one fleet of identical VMs) repeats the same numbers; different real people who happen to share
// a string do not. A visit is "template-like" when its identity has at least --min-n visits AND the hash-rate
// CV is under --cv. Visits inside --bot-from/--bot-to are the known simulated farm, so the report can say how
// many of them it catches and how many other visits it also flags.
import { readFileSync, readdirSync } from 'node:fs';
import path from 'node:path';

const args = process.argv.slice(2);
const dirs = [];
const opts = {};
for (let i = 0; i < args.length; i++) {
  if (args[i].startsWith('--')) opts[args[i].slice(2)] = args[++i];
  else dirs.push(args[i]);
}
if (dirs.length === 0) { console.error('usage: node population.mjs DIR [DIR...] [--since ISO] [--until ISO] [--bot-from ISO --bot-to ISO] [--min-n 5] [--min-asns 1] [--drop-ua REGEX]'); process.exit(2); }
const ms = (k) => (opts[k] ? Date.parse(opts[k]) : null);
const since = ms('since') ?? -Infinity, until = ms('until') ?? Infinity;
const botFrom = ms('bot-from'), botTo = ms('bot-to');
const minN = Number(opts['min-n'] ?? 5), minAsns = Number(opts['min-asns'] ?? 1);
const dropUa = opts['drop-ua'] ? new RegExp(opts['drop-ua']) : null;

const files = [];
for (const d of dirs) {
  const rec = readdirSync(d).includes('record') ? path.join(d, 'record') : d;
  for (const f of readdirSync(rec)) if (f.endsWith('.jsonl')) files.push(path.join(rec, f));
}
const lines = [];
for (const f of files) for (const l of readFileSync(f, 'utf8').split('\n')) { if (l.trim()) { try { lines.push(JSON.parse(l)); } catch { /* skip */ } } }

const reasonVal = (l, m) => {
  const r = (l.scores?.reasons || []).find((x) => x.m === m && x.val);
  return r ? r.val : null;
};
const visits = [];
for (const l of lines) {
  if (l.stage !== 'probe' || l.ts < since || l.ts > until) continue;
  const ua = l.sig?.ua || '';
  if (dropUa && dropUa.test(ua)) continue;
  const hw = reasonVal(l, 'hardware_probes');
  const rc = reasonVal(l, 'render_consistency');
  if (!hw && !rc) continue; // no client evidence on this line (guard `on` mode, or the client did not run)
  const tz = reasonVal(l, 'clock_tz_consistency');
  const hps = reasonVal(l, 'hash_rate_vs_device')?.hps ?? null;
  const key = JSON.stringify([
    hw?.renderer ?? rc?.page_renderer ?? null, hw?.vendor ?? rc?.page_vendor ?? null,
    rc?.page_plat ?? null, rc?.page_hc ?? hw?.cores ?? null, hw?.mem ?? null, hw?.touch ?? null,
    tz?.tz ?? null, ua,
  ]);
  visits.push({
    key, ts: l.ts, asn: l.sig?.asn ?? null, hps, c1024: hw?.c1024 ?? null, ua,
    renderer: hw?.renderer ?? rc?.page_renderer ?? null,
    bot: botFrom !== null && l.ts >= botFrom && l.ts <= botTo,
  });
}

const stat = (xs) => {
  const v = xs.filter((x) => Number.isFinite(x));
  if (v.length < 2) return { n: v.length, cv: null };
  const mean = v.reduce((a, b) => a + b, 0) / v.length;
  const sd = Math.sqrt(v.reduce((a, b) => a + (b - mean) ** 2, 0) / (v.length - 1));
  return { n: v.length, cv: mean > 0 ? sd / mean : null };
};
const groups = new Map();
for (const v of visits) { if (!groups.has(v.key)) groups.set(v.key, []); groups.get(v.key).push(v); }

const rows = [...groups.entries()].map(([key, vs]) => {
  const hps = stat(vs.map((v) => v.hps)), c = stat(vs.map((v) => v.c1024));
  const k = JSON.parse(key);
  return {
    key, n: vs.length, asns: new Set(vs.map((v) => v.asn)).size, hpsCv: hps.cv, chaseCv: c.cv,
    bots: vs.filter((v) => v.bot).length, template: vs.length >= minN && new Set(vs.map((v) => v.asn)).size >= minAsns,
    label: `${(k[0] || '?').slice(0, 38)} | ${k[2] || '?'} hc${k[3] ?? '?'} | ${(k[7] || '').replace(/Mozilla\/5.0 /, '').slice(0, 34)}`,
  };
}).sort((a, b) => b.n - a.n);

const f = (x) => (x === null ? '  -  ' : x.toFixed(2).padStart(5));
console.log(`visits with client evidence: ${visits.length} in ${rows.length} identities (flag: >= ${minN} visits from >= ${minAsns} networks)\n`);
console.log('   n asn  hpsCV chaseCV bots tmpl  identity');
for (const r of rows.slice(0, 25)) console.log(`${String(r.n).padStart(4)} ${String(r.asns).padStart(3)}  ${f(r.hpsCv)}   ${f(r.chaseCv)} ${String(r.bots).padStart(4)}  ${r.template ? ' YES' : '  no'}  ${r.label}`);

const templateKeys = new Set(rows.filter((r) => r.template).map((r) => r.key));
const flagged = visits.filter((v) => templateKeys.has(v.key));
if (botFrom !== null) {
  const bots = visits.filter((v) => v.bot), rest = visits.filter((v) => !v.bot);
  const fl = new Set(flagged);
  console.log(`\nknown farm visits: ${bots.length}, flagged template-like: ${bots.filter((v) => fl.has(v)).length}`);
  console.log(`all other visits:  ${rest.length}, flagged template-like: ${rest.filter((v) => fl.has(v)).length}`);
  for (const v of rest.filter((x) => fl.has(x)).slice(0, 8)) console.log(`   other flagged: ${new Date(v.ts).toISOString()} asn ${v.asn} ${v.ua.slice(0, 70)}`);
}
