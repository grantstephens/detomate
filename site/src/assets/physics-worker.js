// Worker for physics.js: a fixed integer loop, timed inside the worker. Replies { ms }.
onmessage = (e) => {
  const n = e.data;
  let x = 1;
  const s = performance.now();
  for (let i = 0; i < n; i++) { x = Math.imul(x ^ (x >>> 15), 2246822519) + i | 0; x ^= x << 13; }
  postMessage({ ms: performance.now() - s, x });
};
