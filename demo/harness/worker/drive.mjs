// Driver for the Cloudflare Worker bot (vantage.mjs): the Worker makes every request from a
// datacenter address, this machine solves the puzzles natively and hands the nonces back.
//
//   node drive.mjs --url https://detomate-vantage.<sub>.workers.dev --key <KEY> [--n 3] [--label bot-cfworker] [--pings 1] [--upload 1]
import { solveHeavy } from '../lib/heavy.mjs';
import { b64uDecode, solve } from '../lib/pow.mjs';

const args = process.argv.slice(2);
const opt = (k, d) => (args.includes(`--${k}`) ? args[args.indexOf(`--${k}`) + 1] : d);
const url = opt('url');
const key = opt('key');
const n = Number(opt('n', 3));
const label = opt('label', 'bot-cfworker');
const pings = opt('pings', '1') !== '0';
const upload = opt('upload', '1') !== '0';
if (!url || !key) { console.error('need --url and --key'); process.exit(2); }

async function call(path, body) {
  const r = await fetch(`${url}${path}`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ key, ...body }) });
  const text = await r.text();
  try { return JSON.parse(text); } catch { throw new Error(`${path} ${r.status}: ${text.slice(0, 120)}`); }
}

for (let i = 0; i < n; i++) {
  const t0 = Date.now();
  const rep = { run: i + 1 };
  let s = await call('/start', { label, pings });
  if (s.error) { console.log(JSON.stringify({ ...rep, error: s.error })); continue; }
  if (s.done) { console.log(JSON.stringify({ ...rep, ...s.done })); continue; }
  rep.colo = s.colo; rep.asn = s.asn; rep.rtts = s.rtts; rep.bits = s.ch.bits;
  const nonces = solve(s.ch.prefix, s.ch.bits, s.ch.count, Buffer.from(s.signals, 'hex'));
  const a = await call('/answer', { state: { ch: s.ch, s0: s.s0, jar: s.jar }, nonces, upload });
  if (a.error) { console.log(JSON.stringify({ ...rep, error: a.error })); continue; }
  if (a.done) { console.log(JSON.stringify({ ...rep, ...a.done })); continue; }
  rep.heavy = { bits: a.next.bits, mem: a.next.mem, count: a.next.count };
  rep.upload = a.up && { sent: a.up.sent, chunks: a.up.chunks, ms: a.up.up_ms, log: a.up.log };
  const hn = solveHeavy({ prefix: b64uDecode(a.next.prefix), bits: a.next.bits, count: a.next.count, mem: a.next.mem });
  const h = await call('/heavy', { state: { next: a.next, jar: a.jar }, nonces: hn, up_ms: a.up?.up_ms ?? null });
  rep.outcome = h.done ?? h;
  rep.wall_ms = Date.now() - t0;
  console.log(JSON.stringify(rep));
}
