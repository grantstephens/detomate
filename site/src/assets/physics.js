// Physics probe: things a browser cannot fake by changing strings.
//   gl:   how long a heavy full-screen fragment shader takes, against a trivial draw on the same context.
//         Software rendering (SwiftShader, llvmpipe) is orders of magnitude slower on the heavy one; the ratio
//         removes most of the device speed.
//   par:  how many cores really run in parallel: k workers each doing the same fixed integer loop; the best
//         k * t1 / wall(k) over k estimates the physical parallelism. Independent of navigator.hardwareConcurrency.
//   pool, scenes: the 25 WebGL readings and the 64 small seeded renders the service asks 8 and 2 of per visit
//         (docs/contracts/randomness.md), so real devices give the reference values.
// ES module (<script type="module">): defines window.detomatePhysics(opts) (opts.workerUrl, opts.ks, opts.n). The
// worker is a real file because the site's CSP allows workers from 'self' only (no blob:). On a page with
// [data-physics] it also wires the Run and Copy buttons. Pressing Run measures and then sends the result to
// POST /__detomate/api/physics (kept in the record; 202 means the visitor opted out and nothing was kept).
import { POOL_SIZE, SCENES, SCENE_SIDE, readPool, renderScene } from '/assets/glpool.js';

window.detomatePhysics = async function detomatePhysics(opts = {}) {
  const workerUrl = opts.workerUrl || '/assets/physics-worker.js';
  const t0 = performance.now();
  const out = { hc: navigator.hardwareConcurrency };

  // ---- GL fill ---------------------------------------------------------------------------------------------
  try {
    const c = document.createElement('canvas');
    c.width = 512; c.height = 512;
    const gl = c.getContext('webgl');
    if (!gl) { out.gl = null; } else {
      const prog = (fsrc) => {
        const vs = gl.createShader(gl.VERTEX_SHADER);
        gl.shaderSource(vs, 'attribute vec2 p;void main(){gl_Position=vec4(p,0.,1.);}'); gl.compileShader(vs);
        const fs = gl.createShader(gl.FRAGMENT_SHADER); gl.shaderSource(fs, fsrc); gl.compileShader(fs);
        const p = gl.createProgram(); gl.attachShader(p, vs); gl.attachShader(p, fs); gl.linkProgram(p); return p;
      };
      const buf = gl.createBuffer(); gl.bindBuffer(gl.ARRAY_BUFFER, buf);
      gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
      const px = new Uint8Array(4);
      const run = (p, n) => {
        gl.useProgram(p);
        const loc = gl.getAttribLocation(p, 'p'); gl.enableVertexAttribArray(loc); gl.vertexAttribPointer(loc, 2, gl.FLOAT, false, 0, 0);
        gl.viewport(0, 0, 512, 512);
        gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4); gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, px); // warm up and sync
        const s = performance.now();
        for (let i = 0; i < n; i++) gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
        gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE, px);
        return performance.now() - s;
      };
      const heavy = prog('precision highp float;void main(){vec2 q=gl_FragCoord.xy/512.;float a=0.;for(int i=0;i<96;i++){a+=sin(q.x*float(i)+a)*cos(q.y*float(i)-a);}gl_FragColor=vec4(fract(a),fract(a*3.),fract(a*7.),1.);}');
      const triv = prog('precision mediump float;void main(){gl_FragColor=vec4(.2,.4,.6,1.);}');
      const best = (p, n, reps) => { let m = Infinity; for (let r = 0; r < reps; r++) m = Math.min(m, run(p, n)); return m; };
      const fill = best(heavy, 8, 3), triv_ms = best(triv, 8, 3);
      let renderer = null;
      try { const x = gl.getExtension('WEBGL_debug_renderer_info'); renderer = x && gl.getParameter(x.UNMASKED_RENDERER_WEBGL); } catch (_e) { /* omit */ }
      out.gl = { renderer, fill_ms: +fill.toFixed(2), triv_ms: +triv_ms.toFixed(2), ratio: +(fill / Math.max(triv_ms, 0.05)).toFixed(1) };
      try { gl.getExtension('WEBGL_lose_context')?.loseContext(); } catch (_e) { /* best effort */ }
    }
  } catch (e) { out.gl = { error: String(e && e.message || e) }; }

  // ---- the pool and the scene bank (the same code the loader runs, on a fresh canvas per context) -----------
  try {
    const create = (kind) => {
      const c = document.createElement('canvas');
      c.width = c.height = SCENE_SIDE;
      return c.getContext(kind);
    };
    out.pool = readPool(create, Array.from({ length: POOL_SIZE }, (_v, i) => i));
    out.scenes = Array.from({ length: SCENES }, (_v, i) => renderScene(create, i));
  } catch (e) { out.pool = { error: String(e && e.message || e) }; }

  // ---- parallel scaling ------------------------------------------------------------------------------------
  try {
    const url = workerUrl;
    const ks = opts.ks || [1, 2, 4, 8, 12, 16];
    const N = opts.n || 12e6;
    const wall = async (k) => {
      const ws = Array.from({ length: k }, () => new Worker(url));
      await Promise.all(ws.map((w) => new Promise((r) => { w.onmessage = r; w.postMessage(1000); }))); // spin up
      const s = performance.now();
      await Promise.all(ws.map((w) => new Promise((r) => { w.onmessage = r; w.postMessage(N); })));
      const t = performance.now() - s;
      ws.forEach((w) => w.terminate());
      return t;
    };
    const walls = {};
    for (const k of ks) { let m = Infinity; for (let r = 0; r < 3; r++) m = Math.min(m, await wall(k)); walls[k] = +m.toFixed(1); }
    const t1 = walls[1];
    let eff = 0;
    for (const k of ks) eff = Math.max(eff, (k * t1) / walls[k]);
    out.par = { t1, walls, eff: +eff.toFixed(2) };
  } catch (e) { out.par = { error: String(e && e.message || e) }; }

  out.ms = +(performance.now() - t0).toFixed(0);
  return out;
};

document.addEventListener('DOMContentLoaded', () => {
  const root = document.querySelector('[data-physics]');
  if (!root) return;
  const run = root.querySelector('[data-physics-run]');
  const copy = root.querySelector('[data-physics-copy]');
  const out = root.querySelector('[data-physics-out]');
  const note = root.querySelector('[data-physics-note]');
  run.addEventListener('click', async () => {
    run.disabled = true;
    note.textContent = '';
    out.textContent = 'Measuring, about five seconds. Please leave this tab in front.';
    // The server refuses to keep an opted-out visitor's result; do not send it at all. A calibration run the
    // visitor started pauses the opt-out (the server honours the same cookie).
    const cookies = '; ' + document.cookie;
    const optedOut = !cookies.includes('; detomate_calibrating=1')
      && (/; detomate_optout=[^;]/.test(cookies) || navigator.globalPrivacyControl === true
        || navigator.doNotTrack === '1' || window.doNotTrack === '1' || navigator.msDoNotTrack === '1');
    try {
      const r = await window.detomatePhysics();
      r.ua = navigator.userAgent;
      out.textContent = JSON.stringify(r, null, 1);
      copy.hidden = false;
      const notSent = 'Not sent: your opt-out (or Global Privacy Control, or Do Not Track) is on, so nothing was kept.';
      if (optedOut) note.textContent = notSent;
      else try {
        const res = await fetch('/__detomate/api/physics', {
          method: 'POST', credentials: 'same-origin', headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ v: 1, data: r }),
        });
        note.textContent = res.status === 204 ? 'Sent to the server and kept in the log.'
          : res.status === 202 ? 'Sent, but not kept: the server saw your opt-out.'
          : 'Not kept by the server (it answered ' + res.status + '). You can still copy the result.';
      } catch (_e) { note.textContent = 'Could not reach the server. You can still copy the result.'; }
    } catch (e) {
      out.textContent = 'The measurement failed: ' + String((e && e.message) || e);
    }
    run.disabled = false;
  });
  copy.addEventListener('click', async () => {
    try { await navigator.clipboard.writeText(out.textContent); copy.textContent = 'Copied'; } catch (_e) { copy.textContent = 'Select the text and copy it by hand'; }
  });
});
