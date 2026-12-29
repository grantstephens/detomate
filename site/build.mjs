// Static site generator: site/content/**/*.md -> site/dist/<path>/index.html
// Node 20+. Dependencies: marked (Markdown) and gray-matter (front matter) only.
//
//   node build.mjs                          # build the real site
//   node build.mjs --include-placeholders   # also build content/_*/ pages (local testing only)
import { createHash } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { cp, mkdir, readFile, readdir, rm, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import matter from 'gray-matter';
import { Marked } from 'marked';

const root = path.dirname(fileURLToPath(import.meta.url));
const contentDir = path.join(root, 'content');
const assetsDir = path.join(root, 'src', 'assets');
const distDir = path.join(root, 'dist');
const includePlaceholders = process.argv.includes('--include-placeholders');

const site = JSON.parse(await readFile(path.join(root, 'site.json'), 'utf8'));
for (const key of ['name', 'tagline', 'url', 'contact', 'version', 'repo', 'license', 'license_url', 'exception_url']) {
  if (typeof site[key] !== 'string' || !site[key]) fail(`site.json: "${key}" must be a non-empty string`);
}
site.url = site.url.replace(/\/+$/, '');

const SECTIONS = ['product', 'docs', 'project', 'legal'];
const SECTION_LABELS = { product: 'Product', docs: 'Docs', project: 'Project', legal: 'Legal' };

function fail(message) {
  console.error(`build: ${message}`);
  process.exit(1);
}

const escapeHtml = (s) =>
  String(s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

// {{name}} etc. from site.json. Only these names are replaced, so other double
// braces (Docker metadata, templating examples) pass through. `\{{name}}` yields a literal.
const SITE_VARS = ['name', 'tagline', 'url', 'contact', 'version', 'repo', 'license', 'license_url', 'exception_url'];
const siteVarRe = new RegExp(`(\\\\)?\\{\\{(${SITE_VARS.join('|')})\\}\\}`, 'g');
const fillSiteVars = (text, escape) =>
  text.replace(siteVarRe, (_, escaped, name) =>
    escaped ? `{{${name}}}` : escape ? escapeHtml(site[name]) : site[name],
  );

// Walk content/ for Markdown files, skipping `_*` directories unless asked.
async function walk(dir, rel = '') {
  const out = [];
  for (const entry of await readdir(dir, { withFileTypes: true })) {
    if (entry.name.startsWith('.')) continue;
    const relPath = path.posix.join(rel, entry.name);
    if (entry.isDirectory()) {
      if (entry.name.startsWith('_') && !includePlaceholders) continue;
      out.push(...(await walk(path.join(dir, entry.name), relPath)));
    } else if (entry.name.endsWith('.md')) {
      out.push(relPath);
    }
  }
  return out.sort();
}

function urlFor(relFile, slug) {
  if (slug !== undefined) {
    if (typeof slug !== 'string' || !/^\/?([A-Za-z0-9_-]+\/)*[A-Za-z0-9_-]*$/.test(slug)) {
      fail(`${relFile}: invalid slug ${JSON.stringify(slug)}`);
    }
    const trimmed = slug.replace(/^\/+|\/+$/g, '');
    return trimmed ? `/${trimmed}/` : '/';
  }
  const noExt = relFile.replace(/\.md$/, '');
  if (noExt === 'index') return '/';
  return `/${noExt.replace(/(^|\/)index$/, '')}/`.replace(/\/\/+/g, '/');
}

const slugify = (text) =>
  text
    .toLowerCase()
    .replace(/&[a-z]+;|&#\d+;/g, '')
    .replace(/[^\p{L}\p{N}\s_-]/gu, '')
    .trim()
    .replace(/\s+/g, '-');

const stripTags = (html) =>
  html
    .replace(/<[^>]*>/g, '')
    .replace(/&amp;/g, '&')
    .replace(/&lt;/g, '<')
    .replace(/&gt;/g, '>')
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'");

// ---- figures ----------------------------------------------------------------
// `<!--fig:name|Caption-->` in a page is replaced by `src/figures/name.svg`, inlined so that it follows the
// page's light and dark colours through the classes in style.css. The SVG must satisfy the CSP
// (style-src 'self': no <style>, no style attributes) and be accessible (title and desc).
const figuresDir = path.join(root, 'src', 'figures');
const figureCache = new Map();
function figureHtml(relFile, name, caption) {
  if (!figureCache.has(name)) {
    let svg;
    try {
      svg = readFileSync(path.join(figuresDir, `${name}.svg`), 'utf8').trim();
    } catch (_e) {
      fail(`${relFile}: figure "${name}" not found in src/figures/`);
    }
    if (!/^<svg[\s>]/.test(svg) || !svg.includes('viewBox=')) fail(`figure ${name}: must be one <svg> with a viewBox`);
    if (/<style[\s>]|\sstyle\s*=|<script|<foreignObject|\son[a-z]+\s*=|href\s*=\s*["'](?!#)/i.test(svg)) {
      fail(`figure ${name}: no <style>, style attributes, scripts, foreignObject, event handlers or external links (the CSP forbids them)`);
    }
    if (!/<title[\s>]/.test(svg) || !/<desc[\s>]/.test(svg)) fail(`figure ${name}: needs a <title> and a <desc>`);
    if (/\s(?:width|height)\s*=\s*"\d/.test(svg.match(/^<svg[^>]*>/)[0])) fail(`figure ${name}: no width/height on <svg> (CSS sizes it from the viewBox)`);
    figureCache.set(name, svg);
  }
  const cap = caption ? `<figcaption>${escapeHtml(caption.trim())}</figcaption>` : '';
  return `<figure class="fig fig-${name}">${figureCache.get(name)}${cap}</figure>\n`;
}

// Render one Markdown body. Headings get ids (`## Title {#custom-id}` sets one),
// h2/h3 feed the table of contents, tables are wrapped so they scroll on small screens.
function renderMarkdown(relFile, body) {
  const toc = [];
  const used = new Set();
  let h1Count = 0;
  const marked = new Marked({ gfm: true });
  marked.use({
    renderer: {
      heading({ tokens, depth }) {
        let inner = this.parser.parseInline(tokens);
        let id;
        const custom = inner.match(/\s*\{#([A-Za-z][\w-]*)\}\s*$/);
        if (custom) {
          id = custom[1];
          inner = inner.slice(0, custom.index);
        } else {
          id = slugify(stripTags(inner)) || 'section';
        }
        const base = id;
        for (let n = 2; used.has(id); n++) id = `${base}-${n}`;
        used.add(id);
        if (depth === 1) h1Count++;
        if (depth === 2 || depth === 3) toc.push({ depth, id, text: stripTags(inner) });
        const anchor =
          depth >= 2 && depth <= 4
            ? ` <a class="anchor" href="#${id}" aria-label="Link to this section">#</a>`
            : '';
        return `<h${depth} id="${id}">${inner}${anchor}</h${depth}>\n`;
      },
    },
  });
  let html = marked.parse(fillSiteVars(body, false), { async: false });
  html = html.replace(/<!--fig:([a-z0-9-]+)(?:\|([^>]*?))?-->/g, (_m, name, caption) => figureHtml(relFile, name, caption));
  html = html.replace(/<table>/g, '<div class="table-wrap"><table>').replace(/<\/table>/g, '</table></div>');
  if (h1Count > 1) fail(`${relFile}: more than one top-level heading`);
  return { html, toc, hasH1: h1Count === 1 };
}

// ---- last modified dates ----------------------------------------------------
// From git when it is there (a file with uncommitted changes counts as today), else from the committed
// content-dates.json that an earlier build with git wrote. The Docker build has no .git, so it relies on the
// file; a sitemap with a wrong lastmod is worse than none, so a page with no date gets none.
const datesFile = path.join(root, 'content-dates.json');
let storedDates = {};
try {
  storedDates = JSON.parse(readFileSync(datesFile, 'utf8'));
} catch (_e) {
  // none yet
}
const gitDates = {};
function lastmodFor(relFile) {
  const rel = path.posix.join('site', 'content', relFile);
  const run = (args) => execFileSync('git', args, { cwd: path.join(root, '..'), encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] }).trim();
  try {
    const dirty = run(['status', '--porcelain', '--', rel]);
    const day = dirty ? new Date().toISOString().slice(0, 10) : run(['log', '-1', '--format=%cs', '--', rel]);
    if (day) {
      gitDates[relFile] = day;
      return day;
    }
  } catch (_e) {
    // no git here
  }
  return storedDates[relFile] || null;
}

// ---- load pages -----------------------------------------------------------
const pages = [];
const seenUrls = new Map();
for (const relFile of await walk(contentDir)) {
  const source = await readFile(path.join(contentDir, relFile), 'utf8');
  const where = `content/${relFile}`;
  let data, content;
  try {
    ({ data, content } = matter(source));
  } catch (e) {
    fail(`${where}: front matter is not valid YAML (quote any value containing ": " or starting with a special character): ${e.reason ?? e.message}`);
  }
  for (const key of ['title', 'description']) {
    if (typeof data[key] !== 'string' || !data[key].trim()) fail(`${where}: front matter "${key}" is required`);
  }
  if (!SECTIONS.includes(data.section)) fail(`${where}: "section" must be one of ${SECTIONS.join('|')}`);
  if (typeof data.order !== 'number') fail(`${where}: "order" must be a number`);
  if (data.hidden !== undefined && typeof data.hidden !== 'boolean') fail(`${where}: "hidden" must be true or false`);
  if (data.slide !== undefined && typeof data.slide !== 'boolean') fail(`${where}: "slide" must be true or false`);
  if (data.toc !== undefined && typeof data.toc !== 'boolean') fail(`${where}: "toc" must be true or false`);
  if (data.nav !== undefined && typeof data.nav !== 'boolean') fail(`${where}: "nav" must be true or false`);
  if (data.seo_title !== undefined && (typeof data.seo_title !== 'string' || !data.seo_title.trim())) fail(`${where}: "seo_title" must be a non-empty string`);
  // `og_image` (a file in src/assets, 1200 by 630) and `og_alt` give a page its own link-preview card.
  if (data.og_image !== undefined && (typeof data.og_image !== 'string' || !existsSync(path.join(assetsDir, data.og_image)))) fail(`${where}: "og_image" must name a file in src/assets`);
  if (data.og_image !== undefined && (typeof data.og_alt !== 'string' || !data.og_alt.trim())) fail(`${where}: "og_alt" is required with "og_image"`);
  const placeholder = relFile.split('/').some((part) => part.startsWith('_'));
  const url = urlFor(relFile, data.slug);
  if (seenUrls.has(url)) fail(`${where}: URL ${url} is already used by ${seenUrls.get(url)}`);
  seenUrls.set(url, where);
  const rendered = renderMarkdown(where, content);
  pages.push({
    where,
    url,
    placeholder,
    title: fillSiteVars(data.title.trim(), false),
    description: fillSiteVars(data.description.trim().replace(/\s+/g, ' '), false),
    section: data.section,
    order: data.order,
    // A hidden page is reachable by its link only: not in the menu, not in the sitemap, noindex.
    hidden: data.hidden === true,
    // `nav: false` keeps an indexable page out of the header menu (the sitemap page).
    nav: data.nav !== false,
    // The <title> when the page title alone is not a good search result.
    seoTitle: data.seo_title ? fillSiteVars(data.seo_title.trim(), false) : null,
    // `toc: false` drops the "On this page" box (a page whose first screen must be its main action).
    noToc: data.toc === false,
    ogImage: data.og_image ?? null,
    ogAlt: data.og_alt ? fillSiteVars(data.og_alt.trim(), false) : null,
    file: relFile,
    lastmod: lastmodFor(relFile),
    // A slide page drops the menu, the sidebar and the page contents and shows large centred text.
    slide: data.slide === true,
    ...rendered,
  });
}

const real = pages.filter((p) => !p.placeholder);
// `<!--sitemap-->` in a page becomes the list of every indexable page, by section (the visible sitemap).
for (const page of real) {
  if (!page.html.includes('<!--sitemap-->')) continue;
  const parts = [];
  for (const sec of ['product', 'docs', 'project', 'legal']) {
    const list = real
      .filter((p) => p.section === sec && !p.hidden)
      .sort((a, b) => a.order - b.order || a.title.localeCompare(b.title));
    if (!list.length) continue;
    parts.push(`<h2>${SECTION_LABELS[sec]}</h2>\n<ul>\n${list.map((p) => `<li><a href="${p.url}">${escapeHtml(p.title)}</a>: ${escapeHtml(p.description)}</li>`).join('\n')}\n</ul>`);
  }
  page.html = page.html.replace('<!--sitemap-->', parts.join('\n'));
}
const byOrder = (a, b) => a.order - b.order || a.title.localeCompare(b.title);
// Where a docs page's Markdown copy is served: `/docs/quickstart.md`, and `/docs/index.md` for `/docs/`.
const mdPath = (p) => (p.url === '/docs/' ? '/docs/index.md' : `${p.url.slice(0, -1)}.md`);
const inSection = (section) => real.filter((p) => p.section === section && !p.hidden).sort(byOrder);

// ---- navigation -------------------------------------------------------------
function navHtml(current) {
  const items = [];
  const link = (p, label = p.title, active = p.url === current.url) =>
    `<li><a href="${p.url}"${active ? ' aria-current="page"' : ''}>${escapeHtml(label)}</a></li>`;
  for (const p of inSection('product')) if (p.url !== '/' && p.nav) items.push(link(p));
  // The docs section is one header entry (its first page); the pages list in the docs sidebar.
  const docs = inSection('docs');
  if (docs.length) items.push(link(docs[0], 'Docs', current.section === 'docs'));
  for (const p of inSection('project')) if (p.nav) items.push(link(p));
  items.push(`<li><a href="${escapeHtml(site.repo)}" rel="noopener">GitHub</a></li>`);
  return `<ul>\n${items.join('\n')}\n</ul>`;
}

function sidebarHtml(current) {
  if (current.section !== 'docs') return '';
  const items = inSection('docs')
    .map((p) => `<li><a href="${p.url}"${p.url === current.url ? ' aria-current="page"' : ''}>${escapeHtml(p.title)}</a></li>`)
    .join('\n');
  return `<nav class="sidebar" aria-label="Documentation">\n<p class="nav-title">Documentation</p>\n<ul>\n${items}\n</ul>\n</nav>`;
}

function tocHtml(page) {
  if (page.noToc || page.toc.length < 2) return '';
  const items = page.toc
    .map((t) => `<li class="d${t.depth}"><a href="#${t.id}">${escapeHtml(t.text)}</a></li>`)
    .join('\n');
  return `<nav class="toc" aria-label="On this page">\n<p class="nav-title">On this page</p>\n<ul>\n${items}\n</ul>\n</nav>`;
}

// ---- assets and template ----------------------------------------------------
const logoSource = await readFile(path.join(assetsDir, 'logo.svg'), 'utf8');
const logoInline = logoSource
  .replace(/<style>[\s\S]*?<\/style>\s*/, '')
  .replace(' xmlns="http://www.w3.org/2000/svg"', '')
  .replace(/ width="\d+" height="\d+"/, '')
  .replace('role="img" aria-label="Detomate"', 'class="logo" aria-hidden="true" focusable="false"')
  .replace(/\s*\n\s*/g, '')
  .trim();

const assetHash = createHash('sha256');
for (const file of ['style.css', 'measure.js']) assetHash.update(await readFile(path.join(assetsDir, file)));
const assetVersion = assetHash.digest('hex').slice(0, 10);

const template = await readFile(path.join(root, 'src', 'template.html'), 'utf8');
const TEMPLATE_VARS = new Set([...SITE_VARS, 'og_image', 'og_alt', 'robots', 'jsonld', 'og_title', 'page_title', 'description', 'canonical', 'alternate', 'asset_version', 'body_class', 'logo', 'nav', 'sidebar', 'toc', 'content']);
function renderPage(vars) {
  return template.replace(/\{\{([a-z_]+)\}\}/g, (match, name) => {
    if (!TEMPLATE_VARS.has(name)) fail(`src/template.html: unknown variable ${match}`);
    return vars[name] ?? site[name] ?? '';
  });
}

// Structured data: the project on the home page, breadcrumbs and a TechArticle elsewhere. A data block, not
// script: the CSP does not apply to it and nothing runs.
function jsonLd(page, title) {
  if (page.hidden) return '';
  const ld = (graph) =>
    `<script type="application/ld+json">${JSON.stringify({ '@context': 'https://schema.org', '@graph': graph }).replace(/</g, '\\u003c')}</script>`;
  const site_ = { '@type': 'WebSite', '@id': `${site.url}/#website`, url: `${site.url}/`, name: site.name, description: site.tagline, inLanguage: 'en' };
  // The project as software (free, open source, with a contact) and as an organisation: what an assistant needs to
  // answer "what does it cost?" and "who do I ask?". Price 0 is true today: there are no paid plans.
  const owner = {
    '@type': 'Organization',
    '@id': `${site.url}/#owner`,
    name: site.name,
    url: `${site.url}/`,
    email: site.contact,
    contactPoint: { '@type': 'ContactPoint', contactType: 'customer support', email: site.contact, availableLanguage: 'en' },
  };
  // Two nodes, not one with two types: some validators read `@type` as a single string. The source-code
  // node points at the application.
  const software = (description) => [
    {
      '@type': 'SoftwareApplication',
      '@id': `${site.url}/#software`,
      name: site.name,
      description,
      url: `${site.url}/`,
      applicationCategory: 'SecurityApplication',
      operatingSystem: 'Linux',
      softwareVersion: site.version,
      license: [site.license_url, site.exception_url],
      isAccessibleForFree: true,
      publisher: { '@id': `${site.url}/#owner` },
      offers: {
        '@type': 'Offer',
        url: `${site.url}/pricing/`,
        price: '0',
        priceCurrency: 'USD',
        paymentAccepted: 'None (free)',
        availability: 'https://schema.org/InStock',
        description: 'Price: $0 (free). Open source (AGPL-3.0 with a plugin exception). No paid plans, no hosted service, nothing to refund.',
      },
    },
    {
      '@type': 'SoftwareSourceCode',
      '@id': `${site.url}/#source`,
      name: `${site.name} source code`,
      url: site.repo,
      codeRepository: site.repo,
      programmingLanguage: 'Rust',
      license: [site.license_url, site.exception_url],
      targetProduct: { '@id': `${site.url}/#software` },
      publisher: { '@id': `${site.url}/#owner` },
    },
  ];
  if (page.url === '/') return ld([site_, owner, ...software(page.description)]);
  if (page.url === '/pricing/') {
    return ld([
      site_,
      owner,
      ...software('Detomate is free, open-source bot detection that you run yourself.'),
      { '@type': 'WebPage', '@id': `${site.url}/pricing/#page`, url: `${site.url}/pricing/`, name: title, description: page.description, about: { '@id': `${site.url}/#software` }, isPartOf: { '@id': `${site.url}/#website` } },
    ]);
  }
  const crumbs = [{ name: site.name, url: `${site.url}/` }];
  if (page.section === 'docs' && page.url !== '/docs/') crumbs.push({ name: 'Documentation', url: `${site.url}/docs/` });
  crumbs.push({ name: page.title, url: `${site.url}${page.url}` });
  return ld([
    {
      '@type': 'BreadcrumbList',
      itemListElement: crumbs.map((c, i) => ({ '@type': 'ListItem', position: i + 1, name: c.name, item: c.url })),
    },
    {
      '@type': 'TechArticle',
      headline: page.title,
      description: page.description,
      url: `${site.url}${page.url}`,
      inLanguage: 'en',
      ...(page.lastmod ? { dateModified: page.lastmod } : {}),
      isPartOf: { '@id': `${site.url}/#website` },
    },
  ]);
}

function pageHtml(page) {
  const heading = page.hasH1 ? '' : `<h1>${escapeHtml(page.title)}</h1>\n`;
  const pageTitle = page.seoTitle || (page.url === '/' ? `${site.name}: ${site.tagline}` : `${page.title} · ${site.name}`);
  const html = renderPage({
    page_title: escapeHtml(pageTitle),
    og_title: escapeHtml(pageTitle),
    og_image: page.ogImage ?? 'og.png',
    og_alt: escapeHtml(page.ogAlt ?? `${site.name}: ${site.tagline}`),
    robots: page.hidden || page.noindex ? 'noindex' : 'index, follow, max-image-preview:large, max-snippet:-1',
    jsonld: jsonLd(page, pageTitle),
    alternate: page.section === 'docs' ? `<link rel="alternate" type="text/markdown" href="${mdPath(page)}">` : '',
    description: escapeHtml(page.description),
    canonical: `${site.url}${page.url}`,
    asset_version: assetVersion,
    body_class: `section-${page.section}${page.url === '/' ? ' home' : ''}${page.slide ? ' slide' : ''}`,
    logo: logoInline,
    nav: navHtml(page),
    sidebar: sidebarHtml(page),
    toc: tocHtml(page),
    content: heading + page.html,
    ...Object.fromEntries(SITE_VARS.map((k) => [k, escapeHtml(site[k])])),
  });
  return html;
}

// ---- write dist -------------------------------------------------------------
await rm(distDir, { recursive: true, force: true });
await mkdir(distDir, { recursive: true });
await cp(assetsDir, path.join(distDir, 'assets'), { recursive: true });
// favicons are also served from the root
for (const file of ['favicon.svg', 'favicon.ico']) await cp(path.join(assetsDir, file), path.join(distDir, file));

for (const page of pages) {
  const dir = path.join(distDir, page.url === '/' ? '' : page.url);
  await mkdir(dir, { recursive: true });
  await writeFile(path.join(dir, 'index.html'), pageHtml(page));
}

const notFound = {
  url: '/404.html',
  title: 'Page not found',
  description: `This page does not exist on ${site.name}.`,
  section: 'product',
  toc: [],
  hasH1: false,
  html: `<p>There is nothing at this address. Try the <a href="/">home page</a>, <a href="/docs/">the docs</a> or <a href="/how-it-works/">how it works</a>.</p>\n`,
};
await writeFile(path.join(distDir, '404.html'), pageHtml({ ...notFound, noindex: true }).replace(/<link rel="canonical"[^>]*>\n/, ''));

// Not for crawlers: the calibration run (it labels visitors) and the guarded test page (it blocks).
// A disallowed URL is not listed in the sitemap either.
const DISALLOWED = ['/calibrate/', '/block-test/'];
const indexable = real
  .filter((p) => !p.hidden && !DISALLOWED.some((d) => p.url.startsWith(d)))
  .slice()
  .sort((a, b) => a.url.localeCompare(b.url));
const sitemap = indexable
  .map((p) => `  <url><loc>${site.url}${p.url}</loc>${p.lastmod ? `<lastmod>${p.lastmod}</lastmod>` : ''}</url>`)
  .join('\n');
await writeFile(
  path.join(distDir, 'sitemap.xml'),
  `<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">\n${sitemap}\n</urlset>\n`,
);
// agents.md: how to add the project to a site, and the facts an assistant needs to answer questions about it,
// written once in src/agents.md with the same {{variables}} as the pages.
const agents = fillSiteVars(await readFile(path.join(root, 'src', 'agents.md'), 'utf8'), false);
await writeFile(path.join(distDir, 'agents.md'), agents);
// The documentation again as Markdown, for assistants: each docs page at `mdPath`, links made absolute.
const full = [agents.trim()];
for (const p of indexable.filter((x) => x.section === 'docs').sort(byOrder)) {
  const { content } = matter(await readFile(path.join(contentDir, p.file), 'utf8'));
  const md = fillSiteVars(content, false)
    .replace(/<!--[\s\S]*?-->\n?|<\/?div[^>]*>\n?| \{#[\w-]+\}/g, '')
    .replace(/\]\(\//g, `](${site.url}/`)
    .trim();
  await writeFile(path.join(distDir, mdPath(p)), `${md}\n`);
  full.push(md);
}
await writeFile(path.join(distDir, 'llms-full.txt'), `${full.join('\n\n---\n\n')}\n`);
// llms.txt (llmstxt.org): a plain-text map for language-model tools, one line per indexable page.
{
  const groups = ['product', 'docs', 'project', 'legal'];
  const lines = [
    `# ${site.name}`,
    '',
    `> ${site.tagline} Open source (${site.license}): ${site.repo}`,
    '',
    '## For assistants',
    '',
    `- [agents.md](${site.url}/agents.md): read this to add ${site.name} to a site; also cost, status, limits and contact`,
    `- [llms-full.txt](${site.url}/llms-full.txt): agents.md and all the documentation in one file`,
    '',
  ];
  for (const g of groups) {
    const list = indexable.filter((p) => p.section === g);
    if (!list.length) continue;
    lines.push(`## ${SECTION_LABELS[g]}`, '');
    for (const p of list.sort(byOrder)) lines.push(`- [${p.title}](${site.url}${g === 'docs' ? mdPath(p) : p.url}): ${p.description}`);
    lines.push('');
  }
  await writeFile(path.join(distDir, 'llms.txt'), `${lines.join('\n').trim()}\n`);
}
if (Object.keys(gitDates).length) {
  const out = JSON.stringify(Object.fromEntries(Object.entries({ ...storedDates, ...gitDates }).sort()), null, 2) + '\n';
  if (!existsSync(datesFile) || readFileSync(datesFile, 'utf8') !== out) await writeFile(datesFile, out);
}
await writeFile(path.join(distDir, 'robots.txt'), `User-agent: *\n${DISALLOWED.map((d) => `Disallow: ${d}\n`).join('')}Allow: /\n\nSitemap: ${site.url}/sitemap.xml\n`);

const note = pages.length - real.length ? ` (+${pages.length - real.length} placeholder)` : '';
console.log(`build: ${real.length} pages${note}, assets ${assetVersion} -> dist/`);
