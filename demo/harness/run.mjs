// Run every scenario in scenarios/*.mjs against the demo and print what got through.
//   node run.mjs [--base http://127.0.0.1:8080] [--n 3] [--only a,b] [--list] [--timeout 90]
import { readdirSync } from 'node:fs';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { CHROME, HEADLESS_SHELL } from './common.mjs';

const args = process.argv.slice(2);
const opt = (k, d) => (args.includes(`--${k}`) ? args[args.indexOf(`--${k}`) + 1] : d);
const base = opt('base', 'http://127.0.0.1:8080');
const n = Number(opt('n', 3));
const only = opt('only', '') ? opt('only', '').split(',') : null;
const timeoutMs = Number(opt('timeout', 90)) * 1000;

const dir = fileURLToPath(new URL('./scenarios/', import.meta.url));
const scenarios = [];
for (const f of readdirSync(dir).filter((f) => f.endsWith('.mjs')).sort()) {
  const list = (await import(pathToFileURL(dir + f).href)).default;
  for (const s of list) {
    if (!/^[\w.-]{1,64}$/.test(s.label)) throw new Error(`${f}: bad label ${s.label}`);
    scenarios.push({ ...s, file: f });
  }
}
if (args.includes('--list')) {
  for (const s of scenarios) console.log(`${s.name.padEnd(34)} label=${s.label}  (${s.file})`);
  process.exit(0);
}
try {
  const h = await fetch(`${base}/__detomate/healthz`);
  if (!h.ok) throw new Error(String(h.status));
} catch (e) {
  console.error(`demo not reachable at ${base} (${e.message}); start it with demo/run.sh`);
  process.exit(2);
}

const rows = [];
for (const s of scenarios.filter((s) => !only || only.includes(s.name))) {
  let reached = 0;
  const notes = new Set();
  for (let i = 0; i < n; i++) {
    const ctx = { base, label: s.label, cookie: `dlabel=${s.label}`, chrome: CHROME, headlessShell: HEADLESS_SHELL, iteration: i };
    let timer;
    try {
      const r = await Promise.race([
        s.run(ctx),
        new Promise((_, rej) => (timer = setTimeout(() => rej(new Error('timeout')), timeoutMs))),
      ]);
      if (r?.reached) reached++;
      if (r?.note) notes.add(r.note);
    } catch (e) {
      notes.add(`error: ${String(e.message || e).split('\n')[0].slice(0, 100)}`);
    } finally {
      clearTimeout(timer);
    }
  }
  rows.push({ name: s.name, label: s.label, reached: `${reached}/${n}`, notes: [...notes].join('; ').slice(0, 120) });
  console.log(`${s.name.padEnd(34)} reached ${reached}/${n}  ${[...notes].join('; ').slice(0, 100)}`);
}
console.log('\nrecords: demo/record-data (summarise with: node report.mjs)');
