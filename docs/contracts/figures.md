# Site figures (contract, v0.5.0)

Normative for `site/src/figures/*.svg`, `site/build.mjs` (figure expansion), `site/src/assets/style.css` (classes). Page text, `index.md`, `how-it-works.md` and the other content pages are owned by the integrator, not the figure authors.

## 1. How a figure reaches a page
A page contains `<!--fig:name|Caption text-->` on its own line; `build.mjs` replaces it with `<figure class="fig fig-name"><svg>…</svg><figcaption>Caption text</figcaption></figure>`, the file `site/src/figures/name.svg` inlined. Inlined so the figure follows the page's light and dark colours and the reader's text size. A bad figure fails the build.

## 2. Rules for every SVG (the build enforces the first five)
1. One `<svg viewBox="0 0 W H">`, NO `width`/`height` attributes (CSS sizes it: full column width, at most 46rem).
2. A `<title>` and a `<desc>` (the desc is a full sentence or two a screen-reader user can use instead of the picture: say what the figure shows, with the real numbers). Add `role="img"` and `aria-labelledby` pointing at both ids; ids MUST be unique per figure, prefix them with the figure name (`flow-t`, `flow-d`).
3. NO `<style>`, NO `style="…"` attributes (the site's CSP is `style-src 'self'` and would block them), NO scripts, `foreignObject`, event handlers, external links or images. `href` only to `#id` inside the figure (markers, `<use>`).
4. Colour ONLY through classes, never colour attributes (the theme flips in dark mode): fill `f-text f-muted f-accent f-soft f-bg f-line f-ok f-bad f-warn f-none`, stroke `s-text s-muted s-accent s-line s-ok s-bad s-warn s-none`. A shape takes both: `class="f-soft s-line"`. Text on a solid accent fill: `class="on-accent"`. Everything else (`stroke-width`, `rx`, `stroke-dasharray`, `font-size`, `font-weight`, `text-anchor`, `opacity`) is a plain presentation attribute. Text inherits the page font: do not set `font-family`.
5. Arrowheads: a `<marker>` whose `<path>` carries a stroke/fill class.
6. Readable on a phone: the figure is scaled to the column width, a 360 px screen shows a `viewBox` 640 wide at 0.56. So: `viewBox` width 640 (height as needed, aim 280 to 460), body text `font-size` 16 or more, labels 14 at the very least (never smaller), short labels (about 28 characters per line at 16), generous gaps. If it needs more words than that, cut words, not size.
7. Honest numbers only: use exactly the figures given in section 4. No decoration that implies data (no fake axes ticks, no invented percentages). A schematic says "schematic" in its desc.
8. Style: calm and flat. Rounded rectangles (`rx` 8), 1.5 to 2 px strokes, `f-soft` panels, one accent colour for emphasis, `f-ok` and `f-bad` only where they mean "let in" and "refused". No gradients, no shadows, no emoji. Simple geometric icons built from rects, circles and paths are welcome (a person: circle + rounded shoulders; a script: `</>` as text; a server: stacked rects).

## 3. Preview and check
`node site/preview-figure.mjs <name>` writes `/tmp/fig-<name>.html` (the real stylesheet, one figure). Open it with the browser tool at 1000 px and at 360 px wide, in light and in dark (`page.emulateMediaFeatures([{name:'prefers-color-scheme',value:'dark'}])`), screenshot, look. `cd site && npm run build` must pass once a page uses the figure (the integrator wires the pages; to test the build rules without a page, copy the SVG through the preview only). Do not run the nginx or docker tests, do not edit any file other than your figures.

## 4. The figures and their facts
Real products facts. Detomate prices a page load by how automated it looks; a clean browser pays almost nothing, an automated client pays more. Colours: accent for Detomate itself.

### `hero` (home page, first graphic; schematic)
Left: a cluster of three visitors (a person at a laptop or phone, a phone, a script shown as `</>` or a robot-like box). Middle: a gate or shield labelled "Detomate" (the logo is a dot and the word; a plain shield or gate shape is fine) with a small price tag/scale between visitors and gate. Right: "Your site" (stacked-rect server or a browser window). Arrows: the person passes through with almost no cost ("a fraction of a second"), the script is stopped or made to pay ("pays more, or is refused"). Title: "Detomate sits between visitors and your site". No numbers other than the words above.

### `flow` (home and how-it-works; the three stages; schematic)
Vertical funnel, top to bottom: "Visit" then three stage boxes then outcomes.
1. "1. Passive" — "What the server sees for free: network, headers, TLS, how files are fetched". Side note: "Most visits end here".
2. "2. Probe + small puzzle" — "A script runs cheap checks; a tiny puzzle that is itself a measurement". Side note: "A fraction of a second".
3. "3. Heavy puzzle + upload" — "Only if it still looks off: a bigger memory-hard puzzle and a short upload test". Side note: "Price follows the evidence".
Between boxes an arrow labelled "still looks off". From each stage a side arrow "let in" (ok colour) to the right. Bottom: "Refused or sent to a gate" (bad colour). A client leaves the funnel as soon as its score is low enough and never moves backwards.

### `price` (how-it-works; real defaults)
A line chart. x: automation score 0 to 1 (axis labels 0, 0.4, 0.8, 1 only). y: leading zero bits of the stage-2 puzzle, labels 12 and 20 only. Default preset "balanced": `low` 0.40, `high` 0.80. Below 0.40 the visitor passes with no puzzle (label "let in"); from 0.40 to 0.80 the difficulty rises in a straight line from 12 bits to 20 bits (draw it); at 0.80 and above the visitor goes to a gate (label "gate or refuse"). Annotate "each extra bit doubles the work" and "12 to 20 bits is 256 times the work". Mark the two thresholds with dashed vertical lines labelled `low 0.40` and `high 0.80`. Title: "The price rises with the automation score".

### `signals` (how-it-works; real module list; schematic)
Three rows (stages) of chips, one chip per module, human wording, in this grouping:
- Passive (the request itself): "Network and ISP type" (asn_geo_rdns), "TLS fingerprint vs claimed browser" (tls_ua_coherence).
- Probe (a script in the browser): "How page files are fetched" (resource_fetch_coherence), "Hash rate vs claimed device" (hash_rate_vs_device), "Clock and time zone" (clock_tz_consistency), "Hidden request timing" (hidden_url_timing), "Hardware: GPU, cores, ARM" (hardware_probes), "Page vs worker graphics" (render_consistency), "Random WebGL limits" (gl_signature), "Round-trip latency" (latency_probe).
- Heavy (only if it still looks off): "Heavy puzzle rate vs device" (heavy_rate_vs_device), "Upload speed vs network" (upload_vs_network).
Each row has a label on the left ("Passive", "Probe", "Heavy") and a small caption ("what the server sees", "what the browser reports", "extra work, extra measurement"). Chips may wrap into two columns on a 640 wide viewBox. Title: "Twelve checks across three stages".

### `random` (how-it-works; real numbers)
Two grids. Left: 25 small tiles (5 by 5), labelled "25 graphics limits"; this visit asks 8 of them (filled accent), of which 3 are outlined/marked as "always 3 from a set where real GPUs differ from software renderers". Right: 64 small tiles (8 by 8), labelled "64 test drawings"; this visit draws 2 (filled accent). A caption line under each: "8 asked per visit" and "2 drawn per visit". Below, one line: "The server picks fresh each visit, so a bot cannot know what it will be asked". Pick the highlighted tiles by hand to look random (not a pattern). Title: "Every visit gets different questions".

### `scores` (home; REAL measured data, handle with care)
A dot strip (beeswarm by rows) of the automation scores that real visits got on the test page, with the refuse line. x axis 0.44 to 0.62 (labels 0.45, 0.50, 0.55, 0.60). A vertical dashed line at 0.52 labelled "refused from 0.52". Rows (label on the left, then dots, one dot per visit, dots of equal values stacked/jittered vertically inside the row so they stay visible; ok colour for let-in rows, bad colour for refused rows, accent for the neutral):
- "Real phone and desktop browser": 2 dots at 0.48 (let in, ok colour).
- "Google PageSpeed (Lighthouse)": 2 dots at 0.55 (refused).
- "curl": 1 dot at 0.56 (refused).
- "Plain headless Chromium": 4 dots at 0.56 (refused).
- "Stealth-patched browsers": 16 dots: 4 at 0.54, 4 at 0.565, 8 at 0.584 (refused).
Caption text is added by the page; the desc must say: "scores from one test run on the block-test page, a handful of visits each". The figure itself carries the note "one run, a handful of visits per row" as small text under the axis (14 px). Title: "Where real visits landed on the test page".

## 5. Ownership
Three authors, each owns only their two files: author 1 `hero.svg`, `flow.svg`; author 2 `price.svg`, `scores.svg`; author 3 `signals.svg`, `random.svg`. The integrator owns `index.md`, `how-it-works.md`, `style.css` and `build.mjs`. If a needed class is missing, say so in the final report instead of adding a style.
