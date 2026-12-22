// Link and sanity checker for site/dist (run after `npm run build`; CI runs it).
//
//   node check.mjs                 # the real site (the section-3 page list must all exist)
//   node check.mjs --allow-missing # skip the required-page list (local testing with placeholders)
//
// Checks: every internal link and #anchor resolves; every page has a title and description;
// every required page exists; nothing the CSP would block or a third party could serve
// (inline script/style, on*= handlers, external scripts/styles/images/fonts).
import { readFile, readdir } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const root = path.dirname(fileURLToPath(import.meta.url));
const distDir = path.join(root, 'dist');
const allowMissing = process.argv.includes('--allow-missing');
const site = JSON.parse(await readFile(path.join(root, 'site.json'), 'utf8'));
const origin = site.url.replace(/\/+$/, '');

// Pages the spec (docs/contracts/site.md section 3) requires.
const REQUIRED = [
  '/', '/how-it-works/', '/docs/', '/docs/quickstart/', '/docs/configuration/', '/docs/modules/',
  '/docs/protocol/', '/docs/deployment/', '/field-notes/', '/research/', '/roadmap/', '/calibrate/',
  '/data/', '/privacy/',
];

// Routes answered by nginx, not by a file in dist/ (see nginx/site.conf).
const SERVER_ROUTES = new Set(['/opt-out/on', '/opt-out/off']);

const errors = [];
const err = (where, message) => {
  const line = `${where}: ${message}`;
  if (!errors.includes(line)) errors.push(line);
};

async function walk(dir) {
  const out = [];
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) out.push(...(await walk(full)));
    else out.push(full);
  }
  return out;
}

let files;
try {
  files = await walk(distDir);
} catch {
  console.error('check: dist/ not found, run `npm run build` first');
  process.exit(1);
}
const rel = (f) => path.relative(distDir, f).split(path.sep).join('/');
const fileSet = new Set(files.map(rel));
const htmlFiles = files.filter((f) => f.endsWith('.html'));

const decode = (s) =>
  s.replace(/&amp;/g, '&').replace(/&lt;/g, '<').replace(/&gt;/g, '>').replace(/&quot;/g, '"').replace(/&#39;/g, "'");

// per-page data
const pages = new Map(); // url -> { ids:Set, html }
const urlOf = (file) => {
  const r = rel(file);
  if (r === 'index.html') return '/';
  if (r.endsWith('/index.html')) return `/${r.slice(0, -'index.html'.length)}`;
  return `/${r}`;
};
for (const file of htmlFiles) {
  const html = await readFile(file, 'utf8');
  const ids = new Set();
  for (const m of html.matchAll(/\s(?:id|name)="([^"]*)"/g)) ids.add(decode(m[1]));
  pages.set(urlOf(file), { file: rel(file), html, ids });
}

for (const required of REQUIRED) {
  if (!allowMissing && !pages.has(required)) err(required, 'required page is missing');
}
for (const asset of ['robots.txt', 'sitemap.xml', '404.html', 'assets/style.css', 'assets/measure.js']) {
  if (!fileSet.has(asset)) err(asset, 'missing from dist');
}

// Resolve a link found on page `from` to { url, hash }, or null when it is external.
function resolve(from, href) {
  href = decode(href.trim());
  if (/^(mailto:|tel:|javascript:|data:)/i.test(href)) return null;
  if (/^https?:\/\//i.test(href)) {
    if (href === origin || href.startsWith(`${origin}/`)) href = href.slice(origin.length) || '/';
    else return null;
  }
  if (href.startsWith('//')) return null;
  const hashAt = href.indexOf('#');
  const hash = hashAt >= 0 ? href.slice(hashAt + 1) : null;
  let p = hashAt >= 0 ? href.slice(0, hashAt) : href;
  p = p.replace(/\?.*$/, '');
  if (p === '') p = from;
  else if (!p.startsWith('/')) p = new URL(p, `http://x${from}`).pathname;
  return { url: p, hash: hash === null ? null : decodeURIComponent(hash) };
}

// ---- SEO: titles, descriptions, canonical, structured data, heading order, sitemap ----------------------
const seen = { title: new Map(), desc: new Map() };
function seoChecks(url, page) {
  const { html, file } = page;
  const noindex = /<meta name="robots" content="[^"]*noindex/.test(html);
  const title = decode((html.match(/<title>([\s\S]*?)<\/title>/) || [])[1] || '').trim();
  const desc = decode((html.match(/<meta name="description" content="([^"]*)"/) || [])[1] || '').trim();
  const og = html.match(/<meta property="og:image" content="([^"]*)"/);
  if (!og) err(file, 'no og:image');
  else if (og[1].startsWith(origin) && !fileSet.has(og[1].slice(origin.length).replace(/^\//, ''))) err(file, `og:image ${og[1]} is not a file in dist/`);
  if (!/<meta name="twitter:card"/.test(html)) err(file, 'no twitter:card');
  for (const m of html.matchAll(/<script type="application\/ld\+json">([\s\S]*?)<\/script>/g)) {
    try {
      JSON.parse(m[1]);
    } catch (e) {
      err(file, `JSON-LD does not parse: ${e.message}`);
    }
  }
  // The invitation to calibrate is revealed by measure.js only for a visitor who has not opted out: in the
  // markup it must start hidden, or a visitor without JavaScript or one who opted out would see it.
  for (const m of html.matchAll(/<[a-z]+\b[^>]*\sdata-calibrate-invite\b[^>]*>/g)) {
    if (!/\shidden(\s|>|=)/.test(m[0])) err(file, 'the calibration invitation must carry the hidden attribute');
  }
  const levels = [...html.matchAll(/<h([1-6])[\s>]/g)].map((m) => Number(m[1]));
  for (let i = 1; i < levels.length; i++) if (levels[i] > levels[i - 1] + 1) err(file, `heading level jumps from h${levels[i - 1]} to h${levels[i]}`);
  if (noindex || url === '/404.html') return;
  if (!/<link rel="canonical" href="https:\/\/[^"]+"/.test(html)) err(file, 'no canonical link');
  if (title.length > 60) err(file, `title is ${title.length} characters (60 at most for a search result): ${title}`);
  if (desc.length < 70 || desc.length > 160) err(file, `meta description is ${desc.length} characters (70 to 160): ${desc}`);
  for (const [kind, text] of [['title', title], ['desc', desc]]) {
    const other = seen[kind].get(text);
    if (other) err(file, `same ${kind === 'title' ? 'title' : 'description'} as ${other}`);
    else seen[kind].set(text, file);
  }
}

const LINK_RE = /<(a|link|script|img|source|iframe|form)\b[^>]*?\s(href|src|action)="([^"]*)"/gi;
for (const [url, page] of pages) {
  const { html, file } = page;
  seoChecks(url, page);
  const title = html.match(/<title>([\s\S]*?)<\/title>/);
  const desc = html.match(/<meta name="description" content="([^"]*)"/);
  if (!title || !decode(title[1]).trim()) err(file, 'no <title>');
  if (!desc || !decode(desc[1]).trim()) err(file, 'no meta description');
  if (!/<h1[\s>]/.test(html)) err(file, 'no <h1>');
  if ((html.match(/<h1[\s>]/g) || []).length > 1) err(file, 'more than one <h1>');

  // CSP-forbidden or third-party content
  if (/<script\b(?![^>]*\ssrc=)(?![^>]*\stype="application\/ld\+json")[^>]*>/i.test(html)) err(file, 'inline <script> (the CSP forbids it)');
  if (/<style\b/i.test(html)) err(file, 'inline <style> (the CSP forbids it)');
  if (/\sstyle\s*=/i.test(html)) err(file, 'inline style="" attribute (the CSP forbids it)');
  if (/\son[a-z]+\s*=/i.test(html.replace(/<pre[\s\S]*?<\/pre>/gi, '').replace(/<code[\s\S]*?<\/code>/gi, ''))) {
    err(file, 'inline on*= event handler (the CSP forbids it)');
  }

  for (const m of html.matchAll(LINK_RE)) {
    const [, tag, attr, raw] = m;
    const external = /^(https?:)?\/\//i.test(decode(raw)) && resolve(url, raw) === null;
    if (external && (tag === 'script' || tag === 'img' || tag === 'iframe' || tag === 'source' || (tag === 'link' && /rel="(stylesheet|icon|preload|modulepreload)"/.test(m[0])))) {
      err(file, `third-party resource <${tag} ${attr}="${raw}">`);
      continue;
    }
    const target = resolve(url, raw);
    if (!target) continue;
    if (SERVER_ROUTES.has(target.url)) continue;
    const isPage = pages.has(target.url);
    if (!isPage) {
      const asFile = target.url.replace(/^\//, '');
      if (target.url.endsWith('/')) err(file, `broken link ${raw}`);
      else if (!fileSet.has(asFile)) {
        err(file, pages.has(`${target.url}/`) ? `link ${raw} is missing its trailing slash` : `broken link ${raw}`);
      } else if (target.hash) err(file, `anchor on non-page link ${raw}`);
      continue;
    }
    if (target.hash && target.hash !== '' && !pages.get(target.url).ids.has(target.hash)) {
      err(file, `broken anchor ${raw} (no id "${target.hash}" on ${target.url})`);
    }
  }
}

// sitemap and robots
const sitemap = fileSet.has('sitemap.xml') ? await readFile(path.join(distDir, 'sitemap.xml'), 'utf8') : '';
for (const m of sitemap.matchAll(/<loc>([^<]*)<\/loc>/g)) {
  const u = m[1].startsWith(origin) ? m[1].slice(origin.length) || '/' : null;
  if (u === null || !pages.has(u)) err('sitemap.xml', `lists ${m[1]} which is not a built page`);
}
if (fileSet.has('robots.txt')) {
  const robots = await readFile(path.join(distDir, 'robots.txt'), 'utf8');
  if (!robots.includes(`Sitemap: ${origin}/sitemap.xml`)) err('robots.txt', 'does not point at sitemap.xml');
  const disallowed = [...robots.matchAll(/^\s*Disallow:\s*(\S*)/gm)].map((m) => m[1]).filter(Boolean);
  const want = ['/calibrate/', '/block-test/'];
  if (disallowed.join(' ') !== want.join(' ')) err('robots.txt', `must disallow exactly ${want.join(' and ')}, found: ${disallowed.join(' ') || 'nothing'}`);
  for (const m of sitemap.matchAll(/<loc>([^<]*)<\/loc>/g)) {
    const u = m[1].startsWith(origin) ? m[1].slice(origin.length) || '/' : '';
    if (want.some((d) => u.startsWith(d))) err('sitemap.xml', `lists ${m[1]} which robots.txt disallows`);
  }
}

if (errors.length) {
  console.error(errors.map((e) => `check: ${e}`).join('\n'));
  console.error(`check: ${errors.length} problem(s) in ${pages.size} pages`);
  process.exit(1);
}
console.log(`check: ${pages.size} pages, all internal links and anchors resolve`);
