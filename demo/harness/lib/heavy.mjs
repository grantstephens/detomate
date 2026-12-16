// sha256-romix heavy puzzle (docs/contracts/heavy-stage.md), native single-thread solver.
import { createHash } from 'node:crypto';

const h = (...parts) => { const x = createHash('sha256'); for (const p of parts) x.update(p); return x.digest(); };

function evalHeavy(prefix, nonce, m, V) {
  const n = Buffer.alloc(8);
  n.writeBigUInt64LE(BigInt(nonce));
  V[0] = h(prefix, Buffer.alloc(32), n);
  for (let i = 1; i < m; i++) V[i] = h(V[i - 1]);
  let X = V[m - 1];
  const t = Buffer.alloc(32);
  for (let r = 0; r < m; r++) {
    const v = V[X.readUInt32LE(0) & (m - 1)];
    for (let k = 0; k < 32; k++) t[k] = X[k] ^ v[k];
    X = h(t);
  }
  return X;
}

function zeroBits(b) {
  let n = 0;
  for (const x of b) {
    if (x === 0) { n += 8; continue; }
    return n + Math.clz32(x) - 24;
  }
  return n;
}

/** Find `count` nonces, counting up from 0, whose eval has >= bits leading zero bits. */
export function solveHeavy({ prefix, bits, count, mem }) {
  const m = 2 ** mem;
  const V = new Array(m);
  const out = [];
  for (let nonce = 0; out.length < count; nonce++) if (zeroBits(evalHeavy(prefix, nonce, m, V)) >= bits) out.push(nonce);
  return out;
}
