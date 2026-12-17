// The same bot as the Cloudflare Worker (worker/vantage.mjs), but run from any machine with Node:
// it makes the requests, solves the puzzles itself and prints one JSON line per run. Used from a
// wired LAN host to get fixed-line datapoints for the latency and upload modules.
//
//   node run.mjs --target https://demo.demo.example.com [--n 3] [--label bot-lan] [--pings 1] [--upload 1]
//
// Needs Node 20+ and the harness lib/ next to it (../lib/pow.mjs, ../lib/heavy.mjs).
import { solveHeavy } from '../lib/heavy.mjs';
import { b64uDecode, solve } from '../lib/pow.mjs';
import { answer, heavy, init, start } from '../worker/vantage.mjs';

const args = process.argv.slice(2);
const opt = (k, d) => (args.includes(`--${k}`) ? args[args.indexOf(`--${k}`) + 1] : d);
const target = opt('target');
const n = Number(opt('n', 3));
const label = opt('label', 'bot-lan');
const pings = opt('pings', '1') !== '0';
const upload = opt('upload', '1') !== '0';
if (!target) { console.error('need --target'); process.exit(2); }
// The Worker module reads its key from a binding; here there is no caller to authenticate.
init(target);

for (let i = 0; i < n; i++) {
  const t0 = Date.now();
  const rep = { run: i + 1 };
  const s = await start({ label, pings });
  if (s.done) { console.log(JSON.stringify({ ...rep, ...s.done })); continue; }
  rep.rtts = s.rtts; rep.bits = s.ch.bits;
  const nonces = solve(s.ch.prefix, s.ch.bits, s.ch.count, Buffer.from(s.signals, 'hex'));
  const a = await answer({ state: { ch: s.ch, s0: s.s0, jar: s.jar }, nonces, upload });
  if (a.done) { console.log(JSON.stringify({ ...rep, ...a.done })); continue; }
  rep.heavy = { bits: a.next.bits, mem: a.next.mem, count: a.next.count };
  rep.upload = a.up && { sent: a.up.sent, chunks: a.up.chunks, ms: a.up.up_ms, log: a.up.log };
  const hn = solveHeavy({ prefix: b64uDecode(a.next.prefix), bits: a.next.bits, count: a.next.count, mem: a.next.mem });
  const h = await heavy({ state: { next: a.next, jar: a.jar }, nonces: hn, up_ms: a.up?.up_ms ?? null });
  rep.outcome = h.done;
  rep.wall_ms = Date.now() - t0;
  console.log(JSON.stringify(rep));
}
