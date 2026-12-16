// Module worker: loads the WASM solver and runs one puzzle off the main thread.
// Message in:  { prefix: Uint8Array(16), bits, count, signalsHash: Uint8Array(32) } (stage 2)
//           or { prefix: Uint8Array(16), bits, count, mem } (heavy: `mem` is mem_log2)
// Message out: { nonces: Float64Array } or { error: string }
import init, { solve, solve_heavy } from './client.js';

/**
 * Solve one puzzle. Rejects when the WASM refuses the arguments (it returns an
 * empty array for anything invalid) so a bad job is a failure, never a pass.
 * @param {{prefix: Uint8Array, bits: number, count: number, signalsHash?: Uint8Array, mem?: number}} job
 * @returns {Promise<Float64Array>}
 */
export async function solveJob({ prefix, bits, count, signalsHash, mem }) {
  await init();
  const nonces = mem === undefined
    ? solve(prefix, bits, count, signalsHash)
    : solve_heavy(prefix, bits, count, mem);
  if (nonces.length === 0) throw new Error('invalid puzzle');
  return nonces;
}

if (typeof WorkerGlobalScope !== 'undefined' && self instanceof WorkerGlobalScope) {
  self.onmessage = ({ data }) => {
    solveJob(data).then(
      (nonces) => self.postMessage({ nonces }, [nonces.buffer]),
      (e) => self.postMessage({ error: String((e && e.message) || e) }),
    );
  };
}
