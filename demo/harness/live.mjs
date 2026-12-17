#!/usr/bin/env node
// Who has visited a live record-mode site? Reads record-*.jsonl[.gz] files (e.g. pulled from the
// site's /data/record volume) and sorts every line into a bucket.
//   node live.mjs <dir-or-file>... [--since <iso>] [--infra-asn 13335,132892] [--drop-ua <regex>] [--list] | --selftest
//
// Buckets, first match wins:
//   infra        no user agent AND an ASN in --infra-asn (default Cloudflare: 13335, 132892).
//                Cloudflare's own Early Hints / edge fetches look like "hosting, no UA" visits but are
//                not visitors. Excluded from every other count. A UA-less client from any other
//                network is NOT infra: that is exactly the kind of visitor this site collects.
//   human        carries a human-* label (a /calibrate/ button, or a real tap/click/key seen during calibration).
//   calibrate    carries a calibrate-* label: followed the /calibrate/start/ link, presumed human but NOT verified (no
//                gesture seen). Kept apart so it is never counted as a confirmed person.
//   bot-ish      no UA, a UA naming a tool (curl, python, go-http, wget, scrapy, headless, ...),
//                a bare "(compatible)" UA, or any other UA from a hosting/VPN network (labelled lines
//                are never bot-ish: human and calibrate come first).
//   browser      everything else: a browser-looking UA from a residential/mobile/unknown network.
// --drop-ua removes lines whose UA matches (use it for your own test traffic) before bucketing.
// Lines carry no IP address; networks come from the ASN fields only.
import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';
import { gunzipSync } from 'node:zlib';
import assert from 'node:assert/strict';

const TOOL = /curl|wget|python|go-http|java\/|libwww|scrapy|httpx|aiohttp|okhttp|node-fetch|axios|headless|phantom|puppeteer|playwright|selenium|bot\b|spider|crawl/i;

export function bucket(line, { infraAsn = new Set([13335, 132892]) } = {}) {
  const sig = line.sig ?? {};
  const ua = typeof sig.ua === 'string' ? sig.ua : '';
  if (ua === '' && infraAsn.has(sig.asn)) return 'infra';
  if (typeof line.label === 'string' && line.label.startsWith('human-')) return 'human';
  if (typeof line.label === 'string' && line.label.startsWith('calibrate-')) return 'calibrate';
  if (ua === '' || TOOL.test(ua) || /^Mozilla\/5\.0 \(compatible\)$/.test(ua)) return 'bot-ish';
  if (sig.asn_class === 'hosting' || sig.asn_class === 'vpn') return 'bot-ish';
  return 'browser';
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

function summarise(lines, opts) {
  const by = new Map();
  for (const l of lines) {
    const b = bucket(l, opts);
    const e = by.get(b) ?? { lines: 0, stages: { passive: 0, probe: 0, heavy: 0 }, nets: new Map(), uas: new Map(), rows: [] };
    by.set(b, e);
    e.lines++;
    e.stages[l.stage] = (e.stages[l.stage] ?? 0) + 1;
    const net = `${l.sig?.asn ?? '-'} ${l.sig?.asn_class ?? '-'} ${l.sig?.cc ?? '-'}`;
    e.nets.set(net, (e.nets.get(net) ?? 0) + 1);
    const fam = family(l.sig?.ua);
    e.uas.set(fam, (e.uas.get(fam) ?? 0) + 1);
    e.rows.push(l);
  }
  return by;
}

const top = (m, n = 6) => [...m].sort((a, b) => b[1] - a[1]).slice(0, n).map(([k, v]) => `${k} x${v}`).join(', ');

function main(argv) {
  const paths = [];
  const opts = { infraAsn: new Set([13335, 132892]) };
  let since = 0;
  let dropUa = null;
  let list = false;
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i];
    if (a === '--since') since = Date.parse(argv[++i]);
    else if (a === '--infra-asn') opts.infraAsn = new Set(argv[++i].split(',').filter(Boolean).map(Number));
    else if (a === '--drop-ua') dropUa = new RegExp(argv[++i], 'i');
    else if (a === '--list') list = true;
    else if (a.startsWith('--')) throw new Error(`unknown option ${a}`);
    else paths.push(a);
  }
  if (paths.length === 0) throw new Error('usage: node live.mjs <dir-or-file>... [--since <iso>] [--infra-asn a,b] [--drop-ua <regex>] [--list]');
  let lines = read(paths).filter((l) => !(l.ts < since));
  const total = lines.length;
  if (dropUa) lines = lines.filter((l) => !dropUa.test(l.sig?.ua ?? ''));
  const dropped = total - lines.length;
  const by = summarise(lines, opts);
  console.log(`${total} lines${dropped ? `, ${dropped} dropped by --drop-ua` : ''}; ${by.get('infra')?.lines ?? 0} excluded as infrastructure`);
  for (const name of ['human', 'calibrate', 'bot-ish', 'browser', 'infra']) {
    const e = by.get(name);
    if (!e) continue;
    console.log(`\n${name}${name === 'infra' ? ' (excluded)' : ''}: ${e.lines} lines  [passive ${e.stages.passive}, probe ${e.stages.probe}, heavy ${e.stages.heavy}]`);
    console.log(`  networks: ${top(e.nets)}`);
    console.log(`  clients:  ${top(e.uas)}`);
    if (list) {
      for (const l of e.rows) {
        console.log(`    ${new Date(l.ts).toISOString().slice(5, 19)}  ${l.stage.padEnd(7)} ${family(l.sig?.ua).padEnd(26)} ${l.sig?.asn ?? '-'} ${l.sig?.asn_class ?? '-'} ${l.sig?.cc ?? '-'}`);
      }
    }
  }
}

function selftest() {
  const L = (sig, label) => ({ ts: 1, stage: 'passive', label, sig });
  assert.equal(bucket(L({ ua: null, asn: 13335 })), 'infra');
  assert.equal(bucket(L({ asn: 132892 })), 'infra');
  assert.equal(bucket(L({ ua: null, asn: 64500, asn_class: 'hosting' })), 'bot-ish', 'UA-less from another network is a visitor');
  assert.equal(bucket(L({ ua: null, asn: null })), 'bot-ish');
  assert.equal(bucket(L({ ua: 'Mozilla/5.0 (Linux; Android 10) Chrome/159.0 Mobile', asn: 51265, asn_class: 'residential' }, 'human-phone')), 'human');
  assert.equal(bucket(L({ ua: 'curl/8.0', asn: 13037, asn_class: 'residential' })), 'bot-ish');
  assert.equal(bucket(L({ ua: 'Mozilla/5.0 (compatible)', asn: 14618, asn_class: 'hosting' })), 'bot-ish');
  assert.equal(bucket(L({ ua: 'Mozilla/5.0 (X11; Linux x86_64) Chrome/159.0', asn: 14618, asn_class: 'hosting' })), 'bot-ish', 'browser UA from a datacenter');
  assert.equal(bucket(L({ ua: 'Mozilla/5.0 (X11; Linux x86_64) Chrome/159.0', asn: 13037, asn_class: 'residential' })), 'browser');
  assert.equal(bucket(L({ ua: 'Mozilla/5.0 (X11) Chrome/159.0', asn: 13335 }, 'human-desktop')), 'human', 'a labelled human is never infra when it has a UA');
  assert.equal(bucket(L({ ua: null, asn: 13335 }, 'human-phone')), 'infra', 'no UA from Cloudflare is infra even with a label');
  assert.equal(bucket(L({ ua: 'Mozilla/5.0 (Linux; Android 10) Chrome/159.0 Mobile', asn: 51265, asn_class: 'residential' }, 'calibrate-phone')), 'calibrate');
  assert.equal(bucket(L({ ua: 'Mozilla/5.0 (X11) Chrome/159.0', asn: 15169, asn_class: 'hosting' }, 'calibrate-desktop')), 'calibrate', 'a calibrate label is not overridden by a datacenter network: it is its own bucket, to be inspected');
  assert.equal(bucket(L({ ua: null, asn: 13335 }, 'calibrate-phone')), 'infra', 'Cloudflare infrastructure is still excluded');
  assert.equal(bucket(L({ ua: null, asn: 99 })), 'bot-ish');
  assert.equal(bucket(L({ ua: null, asn: 99 }), { infraAsn: new Set([99]) }), 'infra', '--infra-asn overrides the default list');
  assert.equal(bucket(L({ ua: null, asn: 13335 }), { infraAsn: new Set([99]) }), 'bot-ish', 'and replaces it');
  console.log('selftest ok');
}

if (process.argv[1] && import.meta.url === new URL(`file://${process.argv[1]}`).href) {
  if (process.argv.includes('--selftest')) selftest();
  else main(process.argv.slice(2));
}
