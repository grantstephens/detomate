// Native solver for the stage-2 hash-cash (crates/detomate-pow): find `count` strictly increasing
// nonces, counting up from 0, with SHA256(prefix[16] || signals_hash[32] || nonce_le_u64) having at
// least `bits` leading zero bits. `signals_hash` is SHA256 of the raw (decoded) s0 bytes.
import { createHash, hash } from 'node:crypto';
import { availableParallelism } from 'node:os';
import { Worker, isMainThread, parentPort } from 'node:worker_threads';

export const sha256 = (buf) => createHash('sha256').update(buf).digest();

export const b64uEncode = (buf) => Buffer.from(buf).toString('base64url');
export const b64uDecode = (text) => Buffer.from(text, 'base64url');

function leadingZeroBits(d) {
  let n = 0;
  for (const b of d) {
    if (b === 0) n += 8;
    else return n + Math.clz32(b) - 24;
  }
  return n;
}

/** Solve a puzzle. `prefixB64` is the base64url challenge prefix, `signalsHashBuf` a 32-byte Buffer. */
export function solve(prefixB64, bits, count, signalsHashBuf) {
  const prefix = b64uDecode(prefixB64);
  if (prefix.length !== 16 || signalsHashBuf.length !== 32) throw new Error('bad pow input');
  const buf = Buffer.alloc(56);
  prefix.copy(buf, 0);
  signalsHashBuf.copy(buf, 16);
  const out = [];
  for (let nonce = 0; out.length < count; nonce++) {
    buf.writeUInt32LE(nonce >>> 0, 48);
    buf.writeUInt32LE(Math.floor(nonce / 2 ** 32), 52);
    if (leadingZeroBits(createHash('sha256').update(buf).digest()) >= bits) out.push(nonce);
  }
  return out;
}

/** Check an answer the way the server does (used to sanity-check the solver). */
export function verify(prefixB64, bits, count, signalsHashBuf, nonces) {
  if (nonces.length !== count) return false;
  const buf = Buffer.concat([b64uDecode(prefixB64), signalsHashBuf, Buffer.alloc(8)]);
  return nonces.every((n, i) => {
    if (i > 0 && n <= nonces[i - 1]) return false;
    buf.writeUInt32LE(n >>> 0, 48);
    buf.writeUInt32LE(Math.floor(n / 2 ** 32), 52);
    return leadingZeroBits(sha256(buf)) >= bits;
  });
}

// ---- Parallel variant: a pre-warmed pool of worker threads, each scanning 8192-nonce chunks. ----

const CHUNK = 1 << 13;

if (!isMainThread && parentPort && process.env.DETOMATE_POW_WORKER === '1') {
  parentPort.on('message', ({ id, from, buf: raw, bits }) => {
    const buf = Buffer.from(raw.buffer, raw.byteOffset, raw.length);
    const found = [];
    for (let n = from; n < from + CHUNK; n++) {
      buf.writeUInt32LE(n >>> 0, 48);
      buf.writeUInt32LE(Math.floor(n / 2 ** 32), 52);
      if (leadingZeroBits(hash('sha256', buf, 'buffer')) >= bits) found.push(n);
    }
    parentPort.postMessage({ id, from, found });
  });
  parentPort.postMessage('ready');
}

/** Start `n` solver threads and wait until all are up (so start-up is not inside a timed window). */
export async function createPool(n = Math.min(availableParallelism(), 8)) {
  const workers = await Promise.all(
    Array.from({ length: n }, () => new Promise((resolve, reject) => {
      const w = new Worker(new URL(import.meta.url), { env: { ...process.env, DETOMATE_POW_WORKER: '1' } });
      w.once('error', reject);
      w.once('message', () => resolve(w));
    })),
  );
  let jobId = 0;
  return {
    /** Same result as `solve`, computed on all threads. */
    solve(prefixB64, bits, count, signalsHashBuf) {
      const buf = Buffer.concat([b64uDecode(prefixB64), signalsHashBuf, Buffer.alloc(8)]);
      const id = ++jobId;
      return new Promise((resolve, reject) => {
        const chunks = new Map(); // chunk index -> found nonces
        let next = 0;
        let have = 0; // contiguous chunks finished
        const out = []; // their nonces, ascending
        let done = false;
        const feed = (w) => {
          if (!done) w.postMessage({ id, from: next++ * CHUNK, buf: new Uint8Array(buf), bits });
        };
        const onMsg = (w) => (m) => {
          if (done || m.id !== id) return;
          chunks.set(m.from / CHUNK, m.found);
          while (chunks.has(have)) out.push(...chunks.get(have++));
          if (out.length >= count) {
            done = true;
            for (const x of workers) x.removeAllListeners('message');
            resolve(out.slice(0, count));
          } else feed(w);
        };
        for (const w of workers) {
          w.removeAllListeners('message');
          w.on('message', onMsg(w));
          w.once('error', reject);
          feed(w);
        }
      });
    },
    close: () => Promise.all(workers.map((w) => w.terminate())),
  };
}
