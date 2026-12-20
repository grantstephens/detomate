// Join matrix.mjs outputs (one file per egress) into a stack x egress table, optionally with what
// the guard recorded for each cell.
//
//   node matrix-report.mjs matrix-home.json matrix-actions.json [--record DIR] [--detail]
//
// --record DIR  the guard's record directory (DIR/*.jsonl, or DIR/record/*.jsonl). Each cell is
//               joined to the guard lines (src "guard") written inside its start/end window, which
//               is why cells run one at a time. Adds the highest automation score and the last
//               decision the guard recorded.
// --detail      one line per cell instead of the summary table.
import { readFileSync, readdirSync, existsSync } from 'node:fs';
import { join } from 'node:path';

const args = process.argv.slice(2);
const files = args.filter((a) => a.endsWith('.json'));
const flag = (k) => args.includes(`--${k}`);
const recDir = args.includes('--record') ? args[args.indexOf('--record') + 1] : '';
if (!files.length) {
  console.error('usage: node matrix-report.mjs matrix-<egress>.json ... [--record DIR] [--detail]');
  process.exit(2);
}

let lines = [];
if (recDir) {
  const dir = existsSync(join(recDir, 'record')) ? join(recDir, 'record') : recDir;
  for (const f of readdirSync(dir).filter((f) => f.endsWith('.jsonl'))) {
    for (const l of readFileSync(join(dir, f), 'utf8').split('\n')) {
      if (!l.trim()) continue;
      try { lines.push(JSON.parse(l)); } catch { /* a torn line */ }
    }
  }
  lines = lines.filter((l) => l.src === 'guard');
}

const runs = files.map((f) => JSON.parse(readFileSync(f, 'utf8')));
const egresses = runs.map((r) => r.egress);
const stacks = [...new Set(runs.flatMap((r) => r.cells.map((c) => c.stack)))];

const join_ = (c) => {
  const w = lines.filter((l) => l.ts >= c.start - 1000 && l.ts <= c.end + 3000);
  if (!w.length) return null;
  return {
    n: w.length,
    auto: Math.max(...w.map((l) => l.scores?.auto ?? 0)),
    dec: w.sort((a, b) => a.ts - b.ts).at(-1).dec ?? '-',
    asn: w[0].sig?.asn,
    cls: w[0].sig?.asn_class,
  };
};

if (flag('detail')) {
  for (const r of runs) {
    for (const c of r.cells) {
      const j = recDir ? join_(c) : null;
      const extra = j ? ` | guard n=${j.n} auto=${j.auto.toFixed(2)} dec=${j.dec} AS${j.asn} ${j.cls}` : recDir ? ' | no guard line in window' : '';
      console.log(`${r.egress.padEnd(8)} ${c.stack.padEnd(26)} #${c.i} ${c.outcome.padEnd(8)} ${String(c.status ?? '-').padEnd(4)} ${(c.verdict ?? '').slice(0, 60)}${extra}`);
    }
  }
  process.exit(0);
}

const cell = (r, stack) => {
  const cs = r.cells.filter((c) => c.stack === stack);
  if (!cs.length) return '-';
  const by = (o) => cs.filter((c) => c.outcome === o).length;
  const parts = [`${by('reached')}/${cs.length} in`];
  if (by('refused')) parts.push(`${by('refused')} refused`);
  if (by('stuck')) parts.push(`${by('stuck')} stuck`);
  if (by('limited')) parts.push(`${by('limited')} limited`);
  if (by('error')) parts.push(`${by('error')} error`);
  return parts.join(', ');
};

const w0 = Math.max(...stacks.map((s) => s.length), 5);
const cw = egresses.map((e, k) => Math.max(e.length, ...stacks.map((s) => cell(runs[k], s).length)));
console.log(`${'stack'.padEnd(w0)}  ${egresses.map((e, k) => e.padEnd(cw[k])).join('  ')}`);
for (const s of stacks) console.log(`${s.padEnd(w0)}  ${runs.map((r, k) => cell(r, s).padEnd(cw[k])).join('  ')}`);
console.log('\n"in" = the guarded page itself loaded. A stack that gets in is a miss: nothing here is a human.');
