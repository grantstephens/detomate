import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import {
  RealWorker,
  b64uDecode,
  glpool,
  interstitialCfg,
  interstitialDoc,
  loader,
  makeEnv,
  mockFetch,
  probe,
  widgetCfg,
  widgetDoc,
  workerGl,
} from './support.mjs';

const { readPool, renderScene, readAsked, POOL_SIZE, SCENES } = glpool;

/**
 * A fake WebGL context. Constants (`gl.MAX_TEXTURE_SIZE`) are their own names, so `params` is keyed by
 * name; precision formats by "SHADER/TYPE". `readPixels` fills the buffer from the shader source, so a
 * different scene gives different pixels.
 */
function fakeGl({ params = {}, precision = {}, extensions = ['A_b', 'C_d'], linked = true, anisotropy = 16 } = {}) {
  let src = '';
  const table = { ...params, ANISO: anisotropy };
  const gl = {
    lost: 0,
    getParameter(name) {
      if (!(name in table)) throw new Error(`no ${name}`);
      return table[name];
    },
    getShaderPrecisionFormat: (shader, type) => precision[`${shader}/${type}`] || null,
    getSupportedExtensions: () => extensions,
    getExtension(n) {
      if (n === 'WEBGL_lose_context') return { loseContext: () => gl.lost++ };
      if (n === 'EXT_texture_filter_anisotropic') return anisotropy === null ? null : { MAX_TEXTURE_MAX_ANISOTROPY_EXT: 'ANISO' };
      return null;
    },
    createShader: () => ({}),
    shaderSource: (_s, text) => { src = text; },
    compileShader() {},
    createProgram: () => ({}),
    attachShader() {},
    linkProgram() {},
    getProgramParameter: () => linked,
    useProgram() {},
    createBuffer: () => ({}),
    bindBuffer() {},
    bufferData() {},
    getAttribLocation: () => 0,
    enableVertexAttribArray() {},
    vertexAttribPointer() {},
    viewport() {},
    drawArrays() {},
    readPixels(_x, _y, _w, _h, _f, _t, px) {
      let h = 7;
      for (let i = 0; i < src.length; i++) h = (Math.imul(h, 31) + src.charCodeAt(i)) >>> 0;
      for (let i = 0; i < px.length; i++) px[i] = ((h >>> ((i % 4) * 8)) + i * 13) & 255;
    },
  };
  return new Proxy(gl, { get: (t, k) => (k in t ? t[k] : typeof k === 'string' && /^[A-Z][A-Z0-9_]+$/.test(k) ? k : undefined) });
}

const HW = {
  RENDERER: 'Fake GPU',
  MAX_TEXTURE_SIZE: 8192,
  MAX_CUBE_MAP_TEXTURE_SIZE: 16384,
  MAX_VARYING_VECTORS: 31,
  ALIASED_LINE_WIDTH_RANGE: new Float32Array([1, 1]),
  MAX_VIEWPORT_DIMS: new Int32Array([8192, 8192]),
  MAX_3D_TEXTURE_SIZE: 2048,
  MAX_UNIFORM_BLOCK_SIZE: 65536,
};
const creator = (by) => (kind) => by[kind] ?? null;

test('readPool: values come out as strings, ranges as "a,b", webgl2 entries from a webgl2 context', () => {
  const gl = fakeGl({
    params: { ...HW, MAX_VERTEX_ATTRIBS: 'x'.repeat(40) },
    precision: { 'FRAGMENT_SHADER/HIGH_FLOAT': { rangeMin: 127, rangeMax: 127, precision: 23 } },
  });
  const gl2 = fakeGl({ params: HW });
  const out = readPool(creator({ webgl: gl, webgl2: gl2 }), [0, 5, 6, 10, 12, 14, 15, 18, 19, 20, 21, 24]);
  assert.deepEqual(Object.keys(out).sort((a, b) => a - b), ['0', '5', '6', '10', '12', '14', '18', '19', '20', '21', '24']);
  assert.equal(out[0], '8192');
  assert.equal(out[5], '31');
  assert.equal(out[6].length, 32, 'values are cut to 32 characters');
  assert.equal(out[10], '1,1');
  assert.equal(out[12], '8192,8192');
  assert.equal(out[14], '127,127,23');
  assert.ok(!('15' in out), 'a precision format the context does not give is left out');
  assert.equal(out[18], '2');
  assert.match(out[19], /^[0-9a-f]{8}$/);
  assert.equal(out[20], '16');
  assert.equal(out[21], '2048');
  assert.equal(out[24], '65536');
  assert.equal(gl.lost, 1);
  assert.equal(gl2.lost, 1, 'every context made is released');
});

test('readPool: only asked indices, out-of-range, repeated and non-integer ones are ignored', () => {
  const gl = fakeGl({ params: HW });
  const out = readPool(creator({ webgl: gl }), [1, 1, 0, -1, 25, 99, 1.5, '2', null, NaN]);
  assert.deepEqual(Object.keys(out), ['0', '1']);
  assert.equal(POOL_SIZE, 25);
});

test('readPool: a missing webgl2 answers "none" for the webgl2 entries only', () => {
  const gl = fakeGl({ params: HW });
  const out = readPool(creator({ webgl: gl }), [0, 21, 22, 23, 24]);
  assert.deepEqual(out, { 0: '8192', 21: 'none', 22: 'none', 23: 'none', 24: 'none' });
});

test('readPool: no context at all leaves the webgl entries out; a context that throws leaves out just that reading', () => {
  assert.deepEqual(readPool(creator({}), [0, 14, 18, 20]), {});
  const gl = fakeGl({ params: { MAX_TEXTURE_SIZE: 4096 } }); // every other parameter throws
  assert.deepEqual(readPool(creator({ webgl: gl }), [0, 1, 2, 14]), { 0: '4096' });
  assert.deepEqual(readPool(() => { throw new Error('boom'); }, [0, 21]), { 21: 'none' });
  const noExt = fakeGl({ anisotropy: null });
  assert.deepEqual(readPool(creator({ webgl: noExt }), [20]), { 20: 'none' });
  for (const bad of [undefined, null, 'abc', 7, {}]) assert.deepEqual(readPool(creator({ webgl: gl }), bad), {});
});

test('renderScene: 8 hex characters, the same scene twice is identical, different scenes differ', () => {
  const create = creator({ webgl: fakeGl() });
  const a = renderScene(create, 7);
  assert.match(a, /^[0-9a-f]{8}$/);
  assert.equal(renderScene(create, 7), a);
  assert.notEqual(renderScene(create, 8), a);
  const all = new Set(Array.from({ length: SCENES }, (_v, i) => renderScene(create, i)));
  assert.equal(all.size, SCENES, 'the 64 scenes are 64 different shaders');
});

test('renderScene: out-of-range ids, no context, a failed link and a throwing context give null', () => {
  const create = creator({ webgl: fakeGl() });
  for (const id of [-1, 64, 1.5, NaN, '3', undefined]) assert.equal(renderScene(create, id), null);
  assert.equal(renderScene(creator({}), 3), null);
  assert.equal(renderScene(creator({ webgl: fakeGl({ linked: false }) }), 3), null);
  assert.equal(renderScene(() => { throw new Error('boom'); }, 3), null);
});

test('readAsked: pool readings plus scene hashes for the asked ids once each', () => {
  const create = creator({ webgl: fakeGl({ params: HW }) });
  const out = readAsked(create, [0, 5], [7, 7, 40, 64, -2]);
  assert.deepEqual(Object.keys(out.g), ['0', '5']);
  assert.deepEqual(Object.keys(out.s), ['7', '40']);
  assert.deepEqual(readAsked(creator({}), [0], [7]), { g: {}, s: {} });
  assert.deepEqual(readAsked(create, undefined, undefined), { g: {}, s: {} });
});

test('workerGl: OffscreenCanvas(48, 48) per context, null without OffscreenCanvas or any reading', () => {
  const made = [];
  const gl = fakeGl({ params: HW });
  const scope = {
    OffscreenCanvas: class {
      constructor(w, h) { made.push([w, h]); }
      getContext(kind) { return kind === 'webgl' ? gl : null; }
    },
  };
  const out = workerGl(scope, [0, 21], [3]);
  assert.deepEqual(out.g, { 0: '8192', 21: 'none' });
  assert.deepEqual(Object.keys(out.s), ['3']);
  assert.ok(made.length >= 3 && made.every(([w, h]) => w === 48 && h === 48));
  assert.equal(workerGl({}, [0], [3]), null);
  assert.equal(workerGl({ OffscreenCanvas: class { getContext() { return null; } } }, [0], [3]), null);
  assert.equal(workerGl({ OffscreenCanvas: class { constructor() { throw new Error('boom'); } } }, [0], [3]), null);
});

// ---- the loader --------------------------------------------------------------------------

const P = { g: [0, 5, 21], s: [7, 40] };

function glRun({ p, page = fakeGl({ params: HW }), scope, Worker } = {}) {
  const server = mockFetch({ start: probe(p === undefined ? {} : { p }) });
  const w = widgetDoc();
  const doc = w.doc;
  const orig = doc.createElement.bind(doc);
  doc.createElement = (tag) => {
    if (tag !== 'canvas') return orig(tag);
    return { getContext: (k) => { if (page instanceof Error) throw page; return k === 'webgl' ? page : null; } };
  };
  const made = makeEnv({ server, document: doc, scope, Worker });
  return { ...w, ...made, server, page };
}

const s0Of = (t) => JSON.parse(b64uDecode(t.server.answers()[0].body.s0).toString());
const workerWith = (gl) => ({
  OffscreenCanvas: class {
    getContext(kind) { return kind === 'webgl' ? gl : null; }
  },
});

test('loader: gl_signature carries only the asked keys, from the page and from a Worker', async () => {
  const t = glRun({ p: P, scope: workerWith(fakeGl({ params: { ...HW, MAX_VARYING_VECTORS: 15 } })) });
  assert.equal(await loader.run(widgetCfg(t.script), t.env), 'pass');
  const s0 = s0Of(t);
  assert.deepEqual(Object.keys(s0), ['clock_tz_consistency', 'latency_probe', 'hardware_probes', 'render_consistency', 'gl_signature']);
  const sig = s0.gl_signature;
  assert.deepEqual(Object.keys(sig).sort(), ['page', 'r', 'worker']);
  assert.equal(sig.r, 'Fake GPU');
  assert.deepEqual(Object.keys(sig.page.g).sort(), ['0', '21', '5']);
  assert.deepEqual(Object.keys(sig.page.s).sort(), ['40', '7']);
  assert.equal(sig.page.g[5], '31');
  assert.equal(sig.page.g[21], 'none');
  assert.equal(sig.worker.g[5], '15', 'the Worker reads its own context');
  assert.deepEqual(Object.keys(sig.worker.s).sort(), ['40', '7']);
  assert.equal(sig.worker.s[7], sig.page.s[7], 'the same code and the same scene hash the same pixels');
  assert.ok(t.workers.every((w) => w.terminated));
});

test('loader: the page renderer string comes from the unmasked renderer, capped at 200 characters', async () => {
  const page = fakeGl({ params: { ...HW, UNMASKED_RENDERER_WEBGL: 'ANGLE '.padEnd(300, 'x') } });
  page.getExtension = ((orig) => (n) => (n === 'WEBGL_debug_renderer_info' ? { UNMASKED_RENDERER_WEBGL: 'UNMASKED_RENDERER_WEBGL' } : orig(n)))(page.getExtension);
  const t = glRun({ p: P, page });
  assert.equal(await loader.run(widgetCfg(t.script), t.env), 'pass');
  assert.equal(s0Of(t).gl_signature.r.length, 200);
});

test('loader: without p nothing is sent and no extra Worker is started', async () => {
  const t = glRun({});
  assert.equal(await loader.run(widgetCfg(t.script), t.env), 'pass');
  assert.ok(!('gl_signature' in s0Of(t)));
  assert.equal(t.workers.length, 2, 'the render probe and the solver only');
  for (const p of [null, 'x', {}, { g: [1] }, { g: 'a', s: [] }]) {
    const u = glRun({ p });
    assert.equal(await loader.run(widgetCfg(u.script), u.env), 'pass');
    assert.ok(!('gl_signature' in s0Of(u)), JSON.stringify(p));
  }
});

test('loader: out-of-range and repeated asked ids are dropped before anything is read', async () => {
  const t = glRun({ p: { g: [0, 0, 25, -1, 'a'], s: [3, 3, 64, 1.5] } });
  assert.equal(await loader.run(widgetCfg(t.script), t.env), 'pass');
  const sig = s0Of(t).gl_signature;
  assert.deepEqual(Object.keys(sig.page.g), ['0']);
  assert.deepEqual(Object.keys(sig.page.s), ['3']);
});

test('loader: a Worker without OffscreenCanvas leaves worker out; a page without WebGL leaves page readings out', async () => {
  const a = glRun({ p: P });
  assert.equal(await loader.run(widgetCfg(a.script), a.env), 'pass');
  const sig = s0Of(a).gl_signature;
  assert.ok(!('worker' in sig));
  assert.deepEqual(Object.keys(sig.page.g).sort(), ['0', '21', '5']);

  const b = glRun({ p: P, page: null, scope: workerWith(fakeGl({ params: HW })) });
  assert.equal(await loader.run(widgetCfg(b.script), b.env), 'pass');
  const sb = s0Of(b).gl_signature;
  assert.deepEqual(sb.page, { g: { 21: 'none' }, s: {} }, 'a page with no context can only say "none" for webgl2');
  assert.deepEqual(Object.keys(sb.worker.g).sort(), ['0', '21', '5']);
});

test('loader: a page whose WebGL throws still sends the Worker half and the solve goes on', async () => {
  const t = glRun({ p: P, page: new Error('boom'), scope: workerWith(fakeGl({ params: HW })) });
  assert.equal(await loader.run(widgetCfg(t.script), t.env), 'pass');
  const sig = s0Of(t).gl_signature;
  assert.deepEqual(sig.page, { g: { 21: 'none' }, s: {} });
  assert.ok(!('r' in sig));
  assert.deepEqual(Object.keys(sig.worker.g).sort(), ['0', '21', '5']);
});

test('loader: a Worker that never answers the gl request is cut off after 400 ms and only its half is missing', async () => {
  class Mute extends RealWorker {
    postMessage(job) {
      if (!job.gl) super.postMessage(job);
    }
  }
  const t = glRun({ p: P, Worker: Mute });
  const t0 = performance.now();
  assert.equal(await loader.run(widgetCfg(t.script), t.env), 'pass');
  assert.ok(performance.now() - t0 >= 399, 'waited for the Worker until the stop');
  const sig = s0Of(t).gl_signature;
  assert.ok(!('worker' in sig));
  assert.deepEqual(Object.keys(sig.page.g).sort(), ['0', '21', '5']);
  assert.ok(t.workers.every((w) => w.terminated));
});

test('loader: the interstitial embeds the same p', async () => {
  const ch = probe({ p: P });
  const server = mockFetch();
  const document = interstitialDoc(ch);
  const t = { server, ...makeEnv({ server, document, scope: workerWith(fakeGl({ params: HW })) }) };
  const orig = document.createElement.bind(document);
  document.createElement = (tag) => (tag === 'canvas' ? { getContext: (k) => (k === 'webgl' ? fakeGl({ params: HW }) : null) } : orig(tag));
  assert.equal(await loader.run(interstitialCfg(), t.env), 'pass');
  const sig = s0Of(t).gl_signature;
  assert.deepEqual(Object.keys(sig.page.g).sort(), ['0', '21', '5']);
  assert.deepEqual(Object.keys(sig.worker.s).sort(), ['40', '7']);
});

// ---- the site copy -----------------------------------------------------------------------

test('site/src/assets/glpool.js is a byte-identical copy of client/src/glpool.js', () => {
  const root = new URL('../../', import.meta.url);
  assert.ok(readFileSync(new URL('client/src/glpool.js', root)).equals(readFileSync(new URL('site/src/assets/glpool.js', root))));
});
