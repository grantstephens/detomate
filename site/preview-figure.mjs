// node preview-figure.mjs <name> [out.html]: one figure on a minimal page with the site's real stylesheet, for a
// quick look in a browser (light or dark through the browser's colour scheme setting). Writes /tmp/fig-<name>.html.
import { readFileSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
const root = path.dirname(fileURLToPath(import.meta.url));
const name = process.argv[2];
if (!/^[a-z0-9-]+$/.test(name || '')) { console.error('usage: node preview-figure.mjs <name> [out.html]'); process.exit(2); }
const css = readFileSync(path.join(root, 'src/assets/style.css'), 'utf8');
const svg = readFileSync(path.join(root, 'src/figures', `${name}.svg`), 'utf8');
const out = process.argv[3] || `/tmp/fig-${name}.html`;
writeFileSync(out, `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="color-scheme" content="light dark"><style>${css}</style><body><main class="content" style="padding:1rem;max-width:50rem;margin:0 auto"><figure class="fig fig-${name}">${svg}<figcaption>Caption goes here, as it will on the page.</figcaption></figure></main></body>`);
console.log(out);
