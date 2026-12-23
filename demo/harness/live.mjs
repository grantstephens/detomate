#!/usr/bin/env node
// Who has visited a live record-mode site? Reads record-*.jsonl[.gz] files (e.g. pulled from the
// site's /data/record volume) and sorts every visit into a bucket.
//   node live.mjs <dir-or-file>... [--since <iso>] [--infra-asn 13335,132892] [--drop-ua <regex>] [--list] | --selftest | --help
//
// Labels are SELF-DECLARED evidence. A bot can request one, so `human` means "claimed human", never verified
// ground truth. Since v0.2.0 the service signs labels: a line carries `label_ok: true` only when the signature
// verified. Lines written before that (no `label_ok` field) cannot be checked; they are bucketed by their label
// as before and the number of them is printed as "unverifiable".
//
// Buckets, first match wins:
//   (dropped)       label starts with test- (harness traffic), or an expired-challenge line (no visitor evidence).
//   infra           no user agent AND an ASN in --infra-asn (default Cloudflare: 13335, 132892).
//                   Cloudflare's own Early Hints / edge fetches look like "hosting, no UA" visits but are
//                   not visitors. Excluded from every other count. A UA-less client from any other
//                   network is NOT infra: that is exactly the kind of visitor this site collects.
//   human           a human-* label that is `label_ok: true`, or an old line without `label_ok`.
//                   `label_ok: false` or `label_bad` lines are never labelled.
//   calibrate       a calibrate-* label under the same rule: followed the /calibrate/start/ link, presumed human
//                   but NOT verified (no gesture seen). Kept apart so it is never counted as a confirmed person.
//   bot-ish         no UA, a UA naming a tool or a link-preview/audit fetcher (curl, python, go-http, wget,
//                   scrapy, headless, WhatsApp, Slackbot, Discordbot, facebookexternalhit, Twitterbot,
//                   TelegramBot, Chrome-Lighthouse, Google-InspectionTool, PageSpeed, ...), a bare
//                   "(compatible)" UA, or any other UA from a hosting/VPN network.
//   unknown-network a browser-looking UA from an ASN class `unknown`, or with no ASN: no evidence either way.
//   browser         everything else: a browser-looking UA from a residential/mobile/business network.
//
// Counts are VISITS. Lines that carry a `run` id are grouped by it (the passive, probe and heavy lines of one
// load share it); the visit takes the strongest bucket of its lines (human, calibrate, bot-ish,
// unknown-network, browser, infra). Old lines without `run`: each passive line opens a visit and later probe/heavy lines with the same UA and ASN join the latest one
// (a best guess; two simultaneous visitors behind one UA and ASN merge).
// Old guard lines were written twice per request (the challenge render re-evaluated the load); lines without
// `src` with the same stage, UA and ASN within 2 ms of an earlier kept line are dropped as duplicates.
//
// A calibration run opens 8 pages, so visits overcount PEOPLE (one person = about 8 visits). Every bucket
// therefore also prints `people`: an estimate of distinct people = distinct (browser string, ASN) pairs, with a new
// person counted when the same pair returns after 30 minutes of silence. It is a guess: two people on one
// network with the same Chrome user agent merge (undercount), one person who changes network splits
// (overcount). The human and calibrate buckets also print the refusal bound per PERSON (a person counts as
// refused if any of their lines was refused), which is the number the methodology wants: loads are not independent.
//
// Human buckets also print n (visits with a recorded decision `dec`), the refused count, and the one-sided 95%
// Clopper-Pearson upper bound on the refusal rate, computed exactly. 0 refusals of n=25 only shows the rate is
// below 11.3%; of n=300, below 1%. Lines that predate `dec` are reported as "no decision recorded".
//
// --drop-ua removes lines whose UA matches (use it for your own test traffic) before bucketing. Chrome's
// reduced UA string is shared by millions of people: a regex that matches your browser also matches strangers.
// Lines carry no IP address; networks come from the ASN fields only.
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';
import { gunzipSync } from 'node:zlib';
import assert from 'node:assert/strict';

const TOOL = /curl|wget|python|go-http|java\/|libwww|scrapy|httpx|aiohttp|okhttp|node-fetch|axios|headless|phantom|puppeteer|playwright|selenium|bot\b|spider|crawl|WhatsApp\/|Slackbot|Discordbot|facebookexternalhit|Twitterbot|TelegramBot|Chrome-Lighthouse|Google-InspectionTool|PageSpeed/i;

export const ORDER = ['human', 'calibrate', 'bot-ish', 'unknown-network', 'browser', 'infra'];
const DEDUPE_MS = 2;

const isStr = (v) => typeof v === 'string' && v !== '';
/** Label that counts: signed (`label_ok`) or, for lines that predate signing, any label. Never test-*. */
function effectiveLabel(line) {
  if (!isStr(line.label) || line.label.startsWith('test-')) return null;
  if (line.label_ok === false || line.label_bad === true) return null;
  return line.label;
}
/** True when a label is present on a line that cannot prove it (written before label signing). */
export const unverifiable = (line) => effectiveLabel(line) !== null && line.label_ok === undefined;

// Lines of another site's widget carry `site`; `verify` (its server asked about a token) and `outcome` (it later
// said what the visitor turned out to be) are not visits. The `sites:` section joins the three on `run`.
const NOT_VISITS = new Set(['expired', 'physics', 'verify', 'outcome']);

/**
 * Per site: how many flows ran, how many enforcement would have refused, what its server was told, and, for the
 * runs it later reported an outcome for, how many of the `real` ones enforcement would have refused (the
 * false-refusal figure, from the site's own ground truth) and of the `spam` ones it would have caught.
 */
export function sites(lines) {
  const by = new Map();
  const site = (name) => {
    let e = by.get(name);
    if (!e) by.set(name, (e = { runs: new Map(), verifies: new Map(), outcomes: new Map() }));
    return e;
  };
  for (const l of lines) {
    if (!isStr(l.site)) continue;
    const e = site(l.site);
    if (l.stage === 'verify') e.verifies.set(l.would, (e.verifies.get(l.would) ?? 0) + 1);
    else if (l.stage === 'outcome') e.outcomes.set(l.run, l.outcome);
    else if (isStr(l.run)) e.runs.set(l.run, e.runs.get(l.run) === true || l.dec === 'refuse');
  }
  return [...by].map(([name, e]) => {
    const judged = (kind) => {
      const known = [...e.outcomes].filter(([run, o]) => o === kind && e.runs.has(run));
      return { n: known.length, refused: known.filter(([run]) => e.runs.get(run)).length };
    };
    return {
      site: name,
      flows: e.runs.size,
      wouldRefuse: [...e.runs.values()].filter(Boolean).length,
      verifies: e.verifies,
      real: judged('real'),
      spam: judged('spam'),
    };
  });
}

/** Bucket of one line, or null when the line is dropped (test traffic, expired challenge, a line that is not a visit). */
export function bucket(line, { infraAsn = new Set([13335, 132892]) } = {}) {
  if (NOT_VISITS.has(line.stage)) return null;
  if (isStr(line.label) && line.label.startsWith('test-')) return null;
  const sig = line.sig ?? {};
  const ua = typeof sig.ua === 'string' ? sig.ua : '';
  if (ua === '' && infraAsn.has(sig.asn)) return 'infra';
  const label = effectiveLabel(line);
  if (label?.startsWith('human-')) return 'human';
  if (label?.startsWith('calibrate-')) return 'calibrate';
  if (ua === '' || TOOL.test(ua) || /^Mozilla\/5\.0 \(compatible\)$/.test(ua)) return 'bot-ish';
  if (sig.asn_class === 'hosting' || sig.asn_class === 'vpn') return 'bot-ish';
  if (sig.asn_class === 'unknown' || sig.asn == null) return 'unknown-network';
  return 'browser';
}

/** Drop guard double-evaluations on old data (no `src`): same stage, UA and ASN within DEDUPE_MS of a kept line. */
export function dedupe(lines) {
  const kept = [];
  const last = new Map();
  let removed = 0;
  for (const l of [...lines].sort((a, b) => a.ts - b.ts)) {
    if (l.src === undefined) {
      const k = `${l.stage}\u0000${l.sig?.ua ?? ''}\u0000${l.sig?.asn ?? ''}`;
      const prev = last.get(k);
      if (prev !== undefined && l.ts - prev <= DEDUPE_MS) { removed++; continue; }
      last.set(k, l.ts);
    }
    kept.push(l);
  }
  return { lines: kept, removed };
}

/** Group lines into visits: by `run` when present, else passive line + the probe/heavy lines that follow it with the same UA and ASN. */
export function visits(lines, opts) {
  const byRun = new Map();
  const byKey = new Map();
  const out = [];
  for (const l of lines) {
    const b = bucket(l, opts);
    if (b === null) continue;
    if (isStr(l.run)) {
      let v = byRun.get(l.run);
      if (!v) { v = { bucket: b, lines: [] }; byRun.set(l.run, v); out.push(v); }
      if (ORDER.indexOf(b) < ORDER.indexOf(v.bucket)) v.bucket = b;
      v.lines.push(l);
    } else {
      // Old data, no run id: a passive line opens a visit; later probe/heavy lines with the same UA and ASN join the latest one.
      const k = `${l.sig?.ua ?? ''}\u0000${l.sig?.asn ?? ''}`;
      let v = l.stage === 'passive' ? undefined : byKey.get(k);
      if (!v) { v = { bucket: b, lines: [] }; out.push(v); byKey.set(k, v); }
      if (ORDER.indexOf(b) < ORDER.indexOf(v.bucket)) v.bucket = b;
      v.lines.push(l);
    }
  }
  return out;
}

export const SESSION_GAP_MS = 30 * 60 * 1000;

/**
 * Estimate distinct people from visits: one person per (browser string, ASN), starting a new one when the same pair
 * comes back after `gapMs` of silence. Returns `{ visits, lines }` per person (lines flattened, so `refusal` works on it).
 */
export function people(vs, gapMs = SESSION_GAP_MS) {
  const byClient = new Map();
  for (const v of vs) {
    const first = v.lines[0];
    const k = `${first.sig?.ua ?? ''}\u0000${first.sig?.asn ?? ''}`;
    if (!byClient.has(k)) byClient.set(k, []);
    byClient.get(k).push({ v, start: Math.min(...v.lines.map((l) => l.ts)), end: Math.max(...v.lines.map((l) => l.ts)) });
  }
  const out = [];
  for (const group of byClient.values()) {
    group.sort((a, b) => a.start - b.start);
    let cur = null;
    let last = 0;
    for (const { v, start, end } of group) {
      if (!cur || start - last > gapMs) { cur = { visits: 0, lines: [] }; out.push(cur); }
      cur.visits++;
      cur.lines.push(...v.lines);
      last = Math.max(last, end);
    }
  }
  return out;
}

/** Exact one-sided Clopper-Pearson upper bound at confidence 1-alpha: the p with P(X <= k | n, p) = alpha. */
export function cpUpper(k, n, alpha = 0.05) {
  if (n <= 0) return NaN;
  if (k >= n) return 1;
  if (k === 0) return 1 - alpha ** (1 / n);
  const lf = [0];
  for (let i = 1; i <= n; i++) lf[i] = lf[i - 1] + Math.log(i);
  const cdf = (p) => {
    let s = 0;
    for (let i = 0; i <= k; i++) s += Math.exp(lf[n] - lf[i] - lf[n - i] + i * Math.log(p) + (n - i) * Math.log1p(-p));
    return s;
  };
  let lo = k / n, hi = 1; // cdf falls as p rises; find cdf(p) = alpha
  for (let i = 0; i < 200; i++) {
    const mid = (lo + hi) / 2;
    if (cdf(mid) > alpha) lo = mid; else hi = mid;
  }
  return (lo + hi) / 2;
}

export function read(paths) {
  const lines = [];
  const files = [];
  for (const p of paths) {
    if (statSync(p).isDirectory()) {
      for (const f of readdirSync(p).sort()) if (/^record-.*\.jsonl(\.gz)?$/.test(f)) files.push(join(p, f));
    } else files.push(p);
  }
  for (const f of files) {
    const raw = readFileSync(f);
    const text = (f.endsWith('.gz') ? gunzipSync(raw) : raw).toString('utf8');
    for (const l of text.split('\n')) if (l.trim()) lines.push(JSON.parse(l));
  }
  return lines;
}

function family(ua) {
  if (!ua) return '(no UA)';
  const m = /(curl|wget|python-requests|python|go-http-client|okhttp|scrapy|node)[\/ ]?[\d.]*/i.exec(ua);
  if (m) return m[0];
  if (/^Mozilla\/5\.0 \(compatible\)$/.test(ua)) return 'Mozilla/5.0 (compatible)';
  if (/Firefox\/(\d+)/.test(ua)) return `Firefox ${/Firefox\/(\d+)/.exec(ua)[1]}`;
  if (/Chrome\/(\d+)/.test(ua)) return `${/Mobile/.test(ua) ? 'Chrome Mobile' : 'Chrome'} ${/Chrome\/(\d+)/.exec(ua)[1]}`;
  return ua.slice(0, 40);
}

function summarise(vs) {
  const by = new Map();
  for (const v of vs) {
    const e = by.get(v.bucket) ?? { visits: 0, lines: 0, stages: { passive: 0, probe: 0, heavy: 0 }, nets: new Map(), uas: new Map(), rows: [], vs: [] };
    by.set(v.bucket, e);
    e.visits++;
    e.vs.push(v);
    for (const l of v.lines) {
      e.lines++;
      e.stages[l.stage] = (e.stages[l.stage] ?? 0) + 1;
      e.rows.push(l);
    }
    const first = v.lines[0];
    const net = `${first.sig?.asn ?? '-'} ${first.sig?.asn_class ?? '-'} ${first.sig?.cc ?? '-'}`;
    e.nets.set(net, (e.nets.get(net) ?? 0) + 1);
    const fam = family(first.sig?.ua);
    e.uas.set(fam, (e.uas.get(fam) ?? 0) + 1);
  }
  return by;
}

/** Refusal figures for a bucket's visits: n with a recorded decision, refused, bound. */
export function refusal(vs) {
  const known = vs.filter((v) => v.lines.some((l) => l.dec !== undefined));
  const refused = known.filter((v) => v.lines.some((l) => l.dec === 'refuse')).length;
  return { n: known.length, refused, upper: known.length ? cpUpper(refused, known.length) : NaN, unknown: vs.length - known.length };
}

const top = (m, n = 6) => [...m].sort((a, b) => b[1] - a[1]).slice(0, n).map(([k, v]) => `${k} x${v}`).join(', ');
const pct = (x) => `${(100 * x).toFixed(2)}%`;

const USAGE = `usage: node live.mjs <dir-or-file>... [--since <iso>] [--infra-asn a,b] [--drop-ua <regex>] [--list] | --selftest | --help
  <dir-or-file>   directory of record-*.jsonl[.gz] files, or files
  --since <iso>   ignore lines before this time
  --infra-asn     ASNs whose UA-less lines are infrastructure (default 13335,132892)
  --drop-ua <re>  drop lines whose UA matches, to remove your own test traffic. WARNING: Chrome's reduced UA
                  string is shared by millions of people; a pattern matching your browser matches strangers too.
  --list          print every line per bucket
Counts are visits (grouped by run id), which are page loads; "people" is an estimate (distinct browser string + ASN,
a new person after 30 quiet minutes). human = claimed human: labels are self-declared.`;

function main(argv) {
  const paths = [];
  const opts = { infraAsn: new Set([13335, 132892]) };
  let since = 0;
  let dropUa = null;
  let list = false;
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--help' || a === '-h') { console.log(USAGE); return; }
    if (a === '--since') since = Date.parse(argv[++i]);
    else if (a === '--infra-asn') opts.infraAsn = new Set(argv[++i].split(',').filter(Boolean).map(Number));
    else if (a === '--drop-ua') dropUa = new RegExp(argv[++i], 'i');
    else if (a === '--list') list = true;
    else if (a.startsWith('--')) throw new Error(`unknown option ${a}`);
    else paths.push(a);
  }
  if (paths.length === 0) throw new Error(USAGE);
  let lines = read(paths).filter((l) => !(l.ts < since));
  const total = lines.length;
  if (dropUa) lines = lines.filter((l) => !dropUa.test(l.sig?.ua ?? ''));
  const dropped = total - lines.length;
  const dd = dedupe(lines);
  const expired = dd.lines.filter((l) => l.stage === 'expired').length;
  const testLines = dd.lines.filter((l) => isStr(l.label) && l.label.startsWith('test-')).length;
  const vs = visits(dd.lines, opts);
  const by = summarise(vs);
  console.log(`${total} lines${dropped ? `, ${dropped} dropped by --drop-ua` : ''}${dd.removed ? `, ${dd.removed} duplicate guard evaluations removed` : ''}${testLines ? `, ${testLines} test-* lines dropped` : ''}${expired ? `, ${expired} expired-challenge lines not counted` : ''}`);
  console.log(`${vs.length} visits; ${by.get('infra')?.visits ?? 0} excluded as infrastructure`);
  const unver = dd.lines.filter(unverifiable).length;
  const noRun = dd.lines.filter((l) => !isStr(l.run) && !NOT_VISITS.has(l.stage)).length;
  if (unver) console.log(`${unver} labelled lines predate label signing and are unverifiable (self-declared); treat human/calibrate as claims.`);
  if (noRun) console.log(`${noRun} lines have no run id (old data): visits for those are inferred from passive lines and the same UA and ASN.`);
  for (const s of sites(dd.lines)) {
    console.log(`\nsite ${s.site}: ${s.flows} flows, ${s.wouldRefuse} would have been refused`);
    if (s.verifies.size) console.log(`  its server asked: ${top(s.verifies)}`);
    if (s.real.n) console.log(`  reported real: n=${s.real.n}, would have refused ${s.real.refused}, false-refusal upper bound ${pct(cpUpper(s.real.refused, s.real.n))} (one-sided 95%)`);
    if (s.spam.n) console.log(`  reported spam: n=${s.spam.n}, would have refused ${s.spam.refused}`);
  }
  for (const name of ORDER) {
    const e = by.get(name);
    if (!e) continue;
    console.log(`\n${name}${name === 'infra' ? ' (excluded)' : ''}: ${e.visits} visits, ${e.lines} lines  [passive ${e.stages.passive}, probe ${e.stages.probe}, heavy ${e.stages.heavy}]`);
    console.log(`  networks: ${top(e.nets)}`);
    console.log(`  clients:  ${top(e.uas)}`);
    const ppl = people(e.vs);
    console.log(`  people:   about ${ppl.length} (distinct browser and network, a new one after ${SESSION_GAP_MS / 60000} quiet minutes; ${e.visits} visits are page loads)`);
    if (name === 'human' || name === 'calibrate') {
      const rp = refusal(ppl);
      if (rp.n > 0) console.log(`  per person: n=${rp.n}, refused ${rp.refused} (${pct(rp.refused / rp.n)}), one-sided 95% Clopper-Pearson upper bound ${pct(rp.upper)}${rp.unknown ? `; ${rp.unknown} people without a recorded decision not counted` : ''}`);
      const r = refusal(e.vs);
      if (r.n === 0) console.log(`  refusal:  no decision recorded on any of ${e.visits} visits (old data); cannot bound the false-refusal rate`);
      else console.log(`  refusal:  n=${r.n}, refused ${r.refused} (${pct(r.refused / r.n)}), one-sided 95% Clopper-Pearson upper bound ${pct(r.upper)}${r.unknown ? `; ${r.unknown} visits without a recorded decision not counted` : ''}`);
    }
    if (list) {
      for (const l of e.rows) {
        console.log(`    ${new Date(l.ts).toISOString().slice(5, 19)}  ${l.stage.padEnd(7)} ${family(l.sig?.ua).padEnd(26)} ${l.sig?.asn ?? '-'} ${l.sig?.asn_class ?? '-'} ${l.sig?.cc ?? '-'}`);
      }
    }
  }
}

function selftest() {
  const L = (sig, label, extra = {}) => ({ ts: 1, stage: 'passive', label, sig, ...extra });
  const CH = 'Mozilla/5.0 (X11; Linux x86_64) Chrome/159.0';
  const PH = 'Mozilla/5.0 (Linux; Android 10) Chrome/159.0 Mobile';
  assert.equal(bucket(L({ ua: null, asn: 13335 })), 'infra');
  assert.equal(bucket(L({ asn: 132892 })), 'infra');
  assert.equal(bucket(L({ ua: null, asn: 64500, asn_class: 'hosting' })), 'bot-ish', 'UA-less from another network is a visitor');
  assert.equal(bucket(L({ ua: null, asn: null })), 'bot-ish');
  assert.equal(bucket(L({ ua: PH, asn: 64501, asn_class: 'residential' }, 'human-phone')), 'human', 'old line without label_ok');
  assert.equal(bucket(L({ ua: 'curl/8.0', asn: 64500, asn_class: 'residential' })), 'bot-ish');
  assert.equal(bucket(L({ ua: 'Mozilla/5.0 (compatible)', asn: 14618, asn_class: 'hosting' })), 'bot-ish');
  assert.equal(bucket(L({ ua: CH, asn: 14618, asn_class: 'hosting' })), 'bot-ish', 'browser UA from a datacenter');
  assert.equal(bucket(L({ ua: CH, asn: 64500, asn_class: 'residential' })), 'browser');
  assert.equal(bucket(L({ ua: 'Mozilla/5.0 (X11) Chrome/159.0', asn: 13335 }, 'human-desktop')), 'human', 'a labelled human is never infra when it has a UA');
  assert.equal(bucket(L({ ua: null, asn: 13335 }, 'human-phone')), 'infra', 'no UA from Cloudflare is infra even with a label');
  assert.equal(bucket(L({ ua: PH, asn: 64501, asn_class: 'residential' }, 'calibrate-phone')), 'calibrate');
  assert.equal(bucket(L({ ua: CH, asn: 15169, asn_class: 'hosting' }, 'calibrate-desktop')), 'calibrate', 'a calibrate label is not overridden by a datacenter network');
  assert.equal(bucket(L({ ua: null, asn: 13335 }, 'calibrate-phone')), 'infra', 'Cloudflare infrastructure is still excluded');
  assert.equal(bucket(L({ ua: null, asn: 99 })), 'bot-ish');
  assert.equal(bucket(L({ ua: null, asn: 99 }), { infraAsn: new Set([99]) }), 'infra', '--infra-asn overrides the default list');
  assert.equal(bucket(L({ ua: null, asn: 13335 }), { infraAsn: new Set([99]) }), 'bot-ish', 'and replaces it');

  // label_ok: signed labels count, unsigned ones never do, test-* is dropped.
  const res = { ua: CH, asn: 64500, asn_class: 'residential' };
  assert.equal(bucket(L(res, 'human-desktop', { label_ok: true })), 'human');
  assert.equal(bucket(L(res, 'calibrate-desktop', { label_ok: true })), 'calibrate');
  assert.equal(bucket(L(res, 'human-desktop', { label_ok: false })), 'browser', 'unsigned human label is not human');
  assert.equal(bucket(L(res, undefined, { label_ok: false, label_bad: true })), 'browser');
  assert.equal(bucket(L(res, 'human-desktop', { label_bad: true })), 'browser');
  assert.equal(bucket(L(res, 'test-upload-cf')), null, 'test-* dropped');
  assert.equal(bucket(L(res, 'test-x', { label_ok: false })), null);
  assert.equal(bucket({ ts: 1, stage: 'expired', run: 'r', sig: res }), null, 'expired lines are not visitors');
  assert.equal(bucket({ ts: 1, stage: 'physics', sig: res, data: {} }), null, 'physics dumps are not visits');
  assert.equal(unverifiable(L(res, 'human-desktop')), true, 'old labelled line');
  assert.equal(unverifiable(L(res, 'human-desktop', { label_ok: true })), false);
  assert.equal(unverifiable(L(res)), false);

  // tool / link-preview patterns
  for (const ua of ['WhatsApp/2.24 A', 'Slackbot-LinkExpanding 1.0', 'Mozilla/5.0 (compatible; Discordbot/2.0)', 'facebookexternalhit/1.1',
    'Twitterbot/1.0', 'TelegramBot (like TwitterBot)', 'Mozilla/5.0 Chrome-Lighthouse', 'Mozilla/5.0 (compatible; Google-InspectionTool/1.0)',
    'Mozilla/5.0 Chrome/120 PageSpeed Insights']) {
    assert.equal(bucket(L({ ua, asn: 64500, asn_class: 'residential' })), 'bot-ish', ua);
  }

  // unknown-network
  assert.equal(bucket(L({ ua: CH, asn: 64500, asn_class: 'unknown' })), 'unknown-network');
  assert.equal(bucket(L({ ua: CH, asn: null, asn_class: 'residential' })), 'unknown-network', 'null ASN');
  assert.equal(bucket(L({ ua: CH })), 'unknown-network', 'no network fields at all');
  assert.equal(bucket(L({ ua: CH, asn: 64500, asn_class: 'unknown' }, 'human-desktop', { label_ok: true })), 'human', 'a label wins over unknown network');
  assert.equal(bucket(L({ ua: 'curl/8', asn: 64500, asn_class: 'unknown' })), 'bot-ish', 'tool UA wins over unknown network');

  // dedupe: old guard lines written twice, 0 and 1 ms apart; src-carrying lines are never deduped
  const g = (ts, extra = {}) => ({ ts, stage: 'passive', sig: { ua: 'curl/8', asn: 1 }, ...extra });
  assert.equal(dedupe([g(100), g(101), g(1000), g(1000)]).lines.length, 2);
  assert.equal(dedupe([g(100), g(101), g(1000), g(1000)]).removed, 2);
  assert.equal(dedupe([g(100, { src: 'guard' }), g(100, { src: 'guard' })]).removed, 0, 'new lines carry src and are exact');
  assert.equal(dedupe([g(100), { ...g(100), stage: 'probe' }]).removed, 0, 'different stage');
  assert.equal(dedupe([g(100), { ...g(100), sig: { ua: 'other', asn: 1 } }]).removed, 0, 'different UA');
  assert.equal(dedupe([g(100), g(103)]).removed, 0, 'further apart than 2 ms is a new request');

  // visits: by run when present, passive lines otherwise; strongest bucket wins; test/expired excluded
  const v = visits([
    { ts: 1, stage: 'passive', run: 'a', sig: res },
    { ts: 2, stage: 'probe', run: 'a', label: 'human-desktop', label_ok: true, sig: res },
    { ts: 3, stage: 'passive', run: 'b', sig: res },
    { ts: 4, stage: 'expired', run: 'b', sig: res },
    { ts: 5, stage: 'passive', sig: res },
    { ts: 6, stage: 'probe', sig: res },
    { ts: 7, stage: 'passive', run: 'c', label: 'test-x', sig: res },
  ]);
  assert.deepEqual(v.map((x) => x.bucket), ['human', 'browser', 'browser']);
  assert.equal(v[0].lines.length, 2, 'two lines, one visit');
  assert.equal(v[2].lines.length, 2, 'runless probe joins the passive line before it');

  // Clopper-Pearson one-sided 95% upper bound, exact
  const near = (a, b, tol) => assert.ok(Math.abs(a - b) <= tol, `${a} vs ${b}`);
  near(cpUpper(0, 25), 0.1129, 0.002);
  near(cpUpper(0, 59), 0.0495, 0.001);
  near(cpUpper(0, 300), 0.00994, 0.0001);
  near(cpUpper(0, 4), 0.527, 0.001);
  near(cpUpper(2, 20), 0.2826, 0.001); // known exact value (R: qbeta(.95, 3, 18))
  assert.equal(cpUpper(5, 5), 1);
  const r = refusal([
    { lines: [{ dec: 'allow' }] }, { lines: [{ dec: 'challenge' }, { dec: 'refuse' }] }, { lines: [{}] },
  ]);
  assert.deepEqual([r.n, r.refused, r.unknown], [2, 1, 1], 'old lines without dec are not counted as allowed');
  // people: same (UA, ASN) within the gap is one person, a longer silence or another UA/ASN is another
  const pv = (ts, ua, asn, extra = {}) => ({ lines: [{ ts, stage: 'passive', sig: { ua, asn }, ...extra }] });
  const min = 60 * 1000;
  const pe = people([
    pv(0, 'A', 1), pv(1 * min, 'A', 1), pv(2 * min, 'A', 1), // one person: three page loads
    pv(2 * min, 'B', 1), // another browser on the same network
    pv(3 * min, 'A', 2), // the same browser on another network
    pv(100 * min, 'A', 1), // back after more than 30 minutes
  ]);
  assert.equal(pe.length, 4);
  assert.deepEqual(pe.map((p) => p.visits).sort(), [1, 1, 1, 3]);
  const rpp = refusal(people([pv(0, 'A', 1, { dec: 'pass' }), pv(1 * min, 'A', 1, { dec: 'refuse' }), pv(2 * min, 'B', 1, { dec: 'pass' })]));
  assert.deepEqual([rpp.n, rpp.refused], [2, 1], 'a person with any refused line counts once, as refused');
  const sl = (stage, extra) => ({ ts: 1, stage, site: 's', sig: res, ...extra });
  const report = sites([
    sl('passive', { run: 'a', dec: 'challenge' }), sl('probe', { run: 'a', dec: 'pass' }),
    sl('passive', { run: 'b', dec: 'challenge' }), sl('probe', { run: 'b', dec: 'refuse' }),
    sl('verify', { run: 'a', would: 'pass' }), sl('verify', { would: 'missing' }),
    sl('outcome', { run: 'a', outcome: 'real' }), sl('outcome', { run: 'b', outcome: 'real' }),
    sl('outcome', { run: 'zz', outcome: 'spam' }), // no flow on record: not counted
    { ts: 1, stage: 'passive', run: 'c', sig: res }, // not a site line
  ]);
  assert.equal(report.length, 1);
  assert.deepEqual([report[0].flows, report[0].wouldRefuse, report[0].real, report[0].spam], [2, 1, { n: 2, refused: 1 }, { n: 0, refused: 0 }]);
  assert.equal(bucket(sl('verify', { would: 'missing' })), null);
  assert.equal(bucket(sl('outcome', { run: 'a', outcome: 'real' })), null);
  console.log('selftest ok');
}

if (process.argv[1] && import.meta.url === new URL(`file://${process.argv[1]}`).href) {
  if (process.argv.includes('--selftest')) selftest();
  else main(process.argv.slice(2));
}
