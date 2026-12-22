// A pool of 25 WebGL readings. The server picks a random subset per visit (`asked.idx`) so a bot cannot
// know in advance which parameters will be looked at, and must make every one of them coherent with the
// device it claims to be. The same code runs on the page and in Workers, so both realms read the same way.
//
//   readPool(create, idx) -> { "<index>": "<value>", ... }   never throws; a reading that cannot be made is left out
//
// `create(kind)` returns a WebGL context for kind 'webgl' or 'webgl2', or null. On a page it makes a canvas, in
// a Worker an OffscreenCanvas. Every value is a string of at most 32 characters; numbers are decimal, ranges
// are "a,b". 'none' means the feature is absent (an answer, not a failure). The index order is part of the
// wire contract (docs/contracts/randomness.md): never reorder, only append.

export const POOL_SIZE = 25;

const GL = [
  [0, 'webgl', 'MAX_TEXTURE_SIZE'], [1, 'webgl', 'MAX_CUBE_MAP_TEXTURE_SIZE'], [2, 'webgl', 'MAX_RENDERBUFFER_SIZE'],
  [3, 'webgl', 'MAX_VERTEX_UNIFORM_VECTORS'], [4, 'webgl', 'MAX_FRAGMENT_UNIFORM_VECTORS'], [5, 'webgl', 'MAX_VARYING_VECTORS'],
  [6, 'webgl', 'MAX_VERTEX_ATTRIBS'], [7, 'webgl', 'MAX_TEXTURE_IMAGE_UNITS'], [8, 'webgl', 'MAX_VERTEX_TEXTURE_IMAGE_UNITS'],
  [9, 'webgl', 'MAX_COMBINED_TEXTURE_IMAGE_UNITS'], [10, 'webgl', 'ALIASED_LINE_WIDTH_RANGE'], [11, 'webgl', 'ALIASED_POINT_SIZE_RANGE'],
  [12, 'webgl', 'MAX_VIEWPORT_DIMS'], [13, 'webgl', 'SUBPIXEL_BITS'],
  [21, 'webgl2', 'MAX_3D_TEXTURE_SIZE'], [22, 'webgl2', 'MAX_ARRAY_TEXTURE_LAYERS'], [23, 'webgl2', 'MAX_COLOR_ATTACHMENTS'],
  [24, 'webgl2', 'MAX_UNIFORM_BLOCK_SIZE'],
];
const PRECISION = {
  14: ['FRAGMENT_SHADER', 'HIGH_FLOAT'], 15: ['VERTEX_SHADER', 'HIGH_FLOAT'], 16: ['FRAGMENT_SHADER', 'MEDIUM_FLOAT'], 17: ['FRAGMENT_SHADER', 'HIGH_INT'],
};

const cap = (v) => String(v).slice(0, 32);
const fmt = (v) => (v && typeof v === 'object' && 'length' in v ? Array.from(v).join(',') : String(v));

function fnv(str) {
  let h = 0x811c9dc5;
  for (let i = 0; i < str.length; i++) {
    h ^= str.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h.toString(16).padStart(8, '0');
}

/**
 * @param {(kind: 'webgl'|'webgl2') => any} create
 * @param {number[]} idx indices into the pool (out-of-range and repeated entries are ignored)
 * @returns {Record<string, string>}
 */
export function readPool(create, idx) {
  const want = new Set((Array.isArray(idx) ? idx : []).filter((i) => Number.isInteger(i) && i >= 0 && i < POOL_SIZE));
  const out = {};
  const ctx = {};
  const get = (kind) => {
    if (!(kind in ctx)) {
      try {
        ctx[kind] = create(kind) || null;
      } catch (_e) {
        ctx[kind] = null;
      }
    }
    return ctx[kind];
  };
  const put = (i, fn) => {
    try {
      const v = fn();
      if (v !== undefined && v !== null) out[i] = cap(v);
    } catch (_e) {
      // Leave the reading out.
    }
  };
  for (const [i, kind, name] of GL) {
    if (!want.has(i)) continue;
    const gl = get(kind);
    if (!gl) {
      if (kind === 'webgl2') out[i] = 'none';
      continue;
    }
    put(i, () => fmt(gl.getParameter(gl[name])));
  }
  for (const [k, [shader, type]] of Object.entries(PRECISION)) {
    const i = Number(k);
    if (!want.has(i)) continue;
    const gl = get('webgl');
    if (!gl) continue;
    put(i, () => {
      const f = gl.getShaderPrecisionFormat(gl[shader], gl[type]);
      return f ? `${f.rangeMin},${f.rangeMax},${f.precision}` : null;
    });
  }
  if (want.has(18) || want.has(19)) {
    const gl = get('webgl');
    if (gl) {
      let names = null;
      try {
        names = (gl.getSupportedExtensions() || []).slice().sort();
      } catch (_e) {
        names = null;
      }
      if (names) {
        if (want.has(18)) out[18] = String(names.length);
        if (want.has(19)) out[19] = fnv(names.join(' '));
      }
    }
  }
  if (want.has(20)) {
    const gl = get('webgl');
    if (gl) {
      put(20, () => {
        const ext = gl.getExtension('EXT_texture_filter_anisotropic');
        return ext ? fmt(gl.getParameter(ext.MAX_TEXTURE_MAX_ANISOTROPY_EXT)) : 'none';
      });
    }
  }
  for (const kind of Object.keys(ctx)) {
    try {
      const lose = ctx[kind] && ctx[kind].getExtension('WEBGL_lose_context');
      if (lose) lose.loseContext();
    } catch (_e) {
      // Releasing is best effort.
    }
  }
  return out;
}

export const SCENES = 64;
const SCENE_PX = 48;
export const SCENE_SIDE = SCENE_PX; // canvas edge for the scene renders, on a page and in a Worker

/**
 * The readings a visit was asked for: `{ g: readPool(create, g), s: { "<scene>": "<hash>" } }`. A scene that
 * cannot be rendered is left out, repeated or out-of-range ids are ignored. Never throws.
 * @param {(kind: 'webgl'|'webgl2') => any} create
 * @param {number[]} g pool indices
 * @param {number[]} s scene ids
 */
export function readAsked(create, g, s) {
  const out = { g: readPool(create, g), s: {} };
  for (const id of Array.isArray(s) ? s.slice(0, SCENES) : []) {
    if (id in out.s) continue;
    const h = renderScene(create, id);
    if (h !== null) out.s[id] = h;
  }
  return out;
}

/**
 * Render scene `id` (0..SCENES-1) and hash the pixels. The scene is a fragment shader whose constants come
 * from `id` alone, mixing sin, pow, exp and fract so float rounding differs between GPUs and drivers: the same
 * scene on the same hardware gives the same hash, different hardware tends to differ. `null` when no context
 * or anything throws. A hash is a datapoint to group by (renderer, scene): the server holds no reference.
 * @param {(kind: 'webgl') => any} create
 * @param {number} id
 * @returns {string|null} 8 hex characters
 */
export function renderScene(create, id) {
  try {
    if (!Number.isInteger(id) || id < 0 || id >= SCENES) return null;
    const gl = create('webgl');
    if (!gl) return null;
    let s = (Math.imul(id + 1, 0x9e3779b1) ^ 0x85ebca6b) >>> 0;
    const rnd = () => {
      s = (Math.imul(s, 1664525) + 1013904223) >>> 0;
      return s / 4294967296;
    };
    const k = Array.from({ length: 8 }, () => (3 + rnd() * 40).toFixed(3));
    const fs = `precision highp float;void main(){vec2 q=gl_FragCoord.xy/${SCENE_PX}.;float a=${k[0]};float b=0.;
for(int i=0;i<24;i++){float f=float(i)+1.;a=fract(sin(a*${k[1]}+q.x*f*${k[2]})*${(Number(k[3]) * 1000).toFixed(1)});b+=pow(abs(sin(q.y*${k[4]}+a*f)),${k[5]})*exp(-b*0.01*${k[6]});}
gl_FragColor=vec4(fract(a*${k[7]}),fract(b),fract(a+b),1.);}`;
    const vs = gl.createShader(gl.VERTEX_SHADER);
    gl.shaderSource(vs, 'attribute vec2 p;void main(){gl_Position=vec4(p,0.,1.);}');
    gl.compileShader(vs);
    const fsh = gl.createShader(gl.FRAGMENT_SHADER);
    gl.shaderSource(fsh, fs);
    gl.compileShader(fsh);
    const prog = gl.createProgram();
    gl.attachShader(prog, vs);
    gl.attachShader(prog, fsh);
    gl.linkProgram(prog);
    if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) return null;
    gl.useProgram(prog);
    const buf = gl.createBuffer();
    gl.bindBuffer(gl.ARRAY_BUFFER, buf);
    gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
    const loc = gl.getAttribLocation(prog, 'p');
    gl.enableVertexAttribArray(loc);
    gl.vertexAttribPointer(loc, 2, gl.FLOAT, false, 0, 0);
    gl.viewport(0, 0, SCENE_PX, SCENE_PX);
    gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    const px = new Uint8Array(4 * SCENE_PX * SCENE_PX);
    gl.readPixels(0, 0, SCENE_PX, SCENE_PX, gl.RGBA, gl.UNSIGNED_BYTE, px);
    let h = 0x811c9dc5;
    for (let i = 0; i < px.length; i++) {
      h ^= px[i];
      h = Math.imul(h, 0x01000193) >>> 0;
    }
    try {
      const lose = gl.getExtension('WEBGL_lose_context');
      if (lose) lose.loseContext();
    } catch (_e) {
      // Releasing is best effort.
    }
    return h.toString(16).padStart(8, '0');
  } catch (_e) {
    return null;
  }
}
