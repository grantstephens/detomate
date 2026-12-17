# detomate site

Static documentation and marketing site. A small Node script renders Markdown to HTML; nginx serves it and mirrors visits to the Detomate service for data collection (see `../docs/contracts/site.md` and `../deploy/README.md`).

## Build and preview

```
cd site
npm ci
npm run build        # content/*.md -> dist/
npm run check        # every internal link and #anchor resolves; every page has a title and description
npx http-server dist # quick look, no mirror or widget
```

The page-loading widget and the mirror only exist behind the nginx in the image. To try the whole thing:

```
docker build -f site/Dockerfile site/ -t detomate-site
docker build -t detomate .
```

then run the stack from `../deploy/compose.example.yml` locally.

## Writing a page

Add `content/<name>.md` (or `content/docs/<name>.md`) with front matter:

```
---
title: Page title
description: One sentence, used for search results and the sitemap.
section: product        # product | docs | project | legal
order: 20               # position within its section
---
```

Use `##` and `###` for headings (they become the page's table of contents). `{{name}}`, `{{tagline}}`, `{{url}}`, `{{contact}}` and `{{version}}` come from `site.json`. The builder fails on a broken link, so a broken page never becomes an image.

## Keep these accurate

`content/data.md` and `content/privacy.md` state exactly what is recorded per visit and what is not. Any change to what the service records (`crates/detomate-service/src/record.rs`, `crates/detomate-proto/src/signals.rs`, module `val`s), to the cookies the site sets, or to retention must update both pages in the same change. Claims on every page are either true of what is built today or labelled as planned.
