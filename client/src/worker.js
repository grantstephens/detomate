// Module worker: loads the WASM solver and runs one puzzle off the main thread.
// Message in:  { prefix: Uint8Array(16), bits, count, signalsHash: Uint8Array(32) } (stage 2)
//           or { prefix: Uint8Array(16), bits, count, mem } (heavy: `mem` is mem_log2)
//           or { render: true } (the `render_consistency` probe: WebGL and navigator strings as this realm sees them)
//           or { gl: true, g: number[], s: number[] } (the `gl_signature` probe: the asked pool readings and scene hashes)
// Message out: { nonces: Float64Array } or { error: string } or { render: object | null } or { gl: { g, s } | null }
import init, { solve, solve_heavy } from './client.js';
import { readAsked, SCENE_SIDE } from './glpool.js';

const STR_MAX = 200;
const capped = (v) => String(v).slice(0, STR_MAX);

/**
 * The `render_consistency` readings of one realm: WebGL renderer and vendor from `gl` (omitted when
 * `gl` is null or a string cannot be read) and `plat`, `hc`, `lang`, `ua` from `nav`. Strings are cut to
 * 200 characters. A field that cannot be read is left out; never throws. Releases `gl`.
 * Shared by the page (loader.js) and the Worker, so both sides read the same way.
 */
export function readRealm(gl, nav) {
  const out = {};
  if (gl) {
    let ext = null;
    try {
      ext = gl.getExtension('WEBGL_debug_renderer_info');
    } catch (_e) {
      // Fall back to the plain strings.
    }
    for (const [key, unmasked, plain] of [
      ['renderer', 'UNMASKED_RENDERER_WEBGL', 'RENDERER'],
      ['vendor', 'UNMASKED_VENDOR_WEBGL', 'VENDOR'],
    ]) {
      try {
        const v = gl.getParameter(ext ? ext[unmasked] : gl[plain]);
        if (typeof v === 'string' && v) out[key] = capped(v);
      } catch (_e) {
        // Leave the field out.
      }
    }
    try {
      const lose = gl.getExtension('WEBGL_lose_context');
      if (lose) lose.loseContext();
    } catch (_e) {
      // Releasing is best effort.
    }
  }
  if (nav) {
    for (const [key, name] of [['plat', 'platform'], ['lang', 'language'], ['ua', 'userAgent']]) {
      try {
        const v = nav[name];
        if (typeof v === 'string' && v) out[key] = capped(v);
      } catch (_e) {
        // Leave the field out.
      }
    }
    try {
      if (Number.isFinite(nav.hardwareConcurrency)) out.hc = nav.hardwareConcurrency;
    } catch (_e) {
      // Leave the field out.
    }
  }
  return out;
}

/**
 * What a dedicated Worker reports for `render_consistency`: its own WebGL (an `OffscreenCanvas`) and
 * `navigator`. `null` when `scope` has no `OffscreenCanvas`, no WebGL context can be made, or anything throws.
 * @param {{OffscreenCanvas?: Function, navigator?: object}} scope
 */
export function workerRender(scope) {
  try {
    if (typeof scope.OffscreenCanvas !== 'function') return null;
    const canvas = new scope.OffscreenCanvas(1, 1);
    const gl = canvas.getContext('webgl') || canvas.getContext('experimental-webgl');
    return gl ? readRealm(gl, scope.navigator) : null;
  } catch (_e) {
    return null;
  }
}

/**
 * What a dedicated Worker reports for `gl_signature`: the asked pool readings `g` and scene hashes `s`, made
 * on `OffscreenCanvas` contexts. `null` when `scope` has no `OffscreenCanvas`, nothing could be read, or
 * anything throws.
 * @param {{OffscreenCanvas?: Function}} scope
 * @param {number[]} g
 * @param {number[]} s
 */
export function workerGl(scope, g, s) {
  try {
    if (typeof scope.OffscreenCanvas !== 'function') return null;
    const create = (kind) => new scope.OffscreenCanvas(SCENE_SIDE, SCENE_SIDE).getContext(kind);
    const out = readAsked(create, g, s);
    return Object.keys(out.g).length > 0 || Object.keys(out.s).length > 0 ? out : null;
  } catch (_e) {
    return null;
  }
}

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
    if (data && data.render === true) {
      self.postMessage({ render: workerRender(self) });
      return;
    }
    if (data && data.gl === true) {
      self.postMessage({ gl: workerGl(self, data.g, data.s) });
      return;
    }
    solveJob(data).then(
      (nonces) => self.postMessage({ nonces }, [nonces.buffer]),
      (e) => self.postMessage({ error: String((e && e.message) || e) }),
    );
  };
}
