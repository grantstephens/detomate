// Real thread for the e2e smoke test (the solver blocks, as it does in a browser worker).
import { readFileSync } from 'node:fs';
import { parentPort } from 'node:worker_threads';
import { pathToFileURL } from 'node:url';
const dist = new URL('./dist/', import.meta.url);
const glue = await import(pathToFileURL(new URL('client.js', dist).pathname).href);
glue.initSync({ module: readFileSync(new URL('client_bg.wasm', dist)) });
parentPort.on('message', ({ prefix, bits, count, signalsHash, mem }) => {
  const nonces = mem === undefined ? glue.solve(prefix, bits, count, signalsHash) : glue.solve_heavy(prefix, bits, count, mem);
  parentPort.postMessage({ nonces });
});
