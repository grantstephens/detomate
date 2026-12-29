---
title: Modules
seo_title: "Detomate modules: the thirteen bot-detection checks"
description: "The thirteen built-in Detomate modules, what each measures and concludes, and its default weight and cap."
section: docs
order: 40
---

# Modules

A module looks at one kind of evidence and returns at most one finding per score it feeds. The thresholds and weights here are first guesses, marked as unverified in the code, and every module is `on` unless you configure it otherwise, except `upload_vs_network`, which only records. Set `mode = "record"` to see what a module would say before it counts. See [Configuration](/docs/configuration/) for the settings and [How it works](/how-it-works/) for the funnel.

## How a finding becomes a score

Evidence is measured in nats of log-odds. Since version 2 of the verdict, evidence that points to a person counts only from the modules listed in `human_credit_modules` (by default only `hardware_probes`: a mobile graphics chip or an ARM processor is costly to fake). Every other module's human-direction findings stay in the reason list with a contribution of zero and a note, because a client can supply those values itself. For each finding the contribution is `min(strength x weight, cap)`, positive if it points to automation and negative if it points to a person. In `record` mode the contribution is recorded as zero and the finding is only listed. The `cap` is also clamped to 1.5, and every default cap is 0.6 or less, so a single module at its cap scores at most 0.646: over `high` on the `balanced` and `strict` presets, under it on `relaxed`.

Each module feeds the **bot** score, the **proxy** score, or both. The automation score combines them: proxy evidence counts only when it looks proxy-like, and only in proportion to how elevated the bot evidence already is. Human-looking proxy evidence never lowers the automation score.

When a module was expected to answer and did not, its **silence** setting decides: `ignore` (nothing), or `mild` (half of `min(weight, cap)` toward bot, in `on` mode only). Where a module could not even ask, because an input is missing, that is always ignored.

## Summary

| Module | Stage | Feeds | Weight | Cap | Silence |
|---|---|---|---|---|---|
| `asn_geo_rdns` | passive | proxy, bot | 0.6 | 0.6 | ignore |
| `tls_ua_coherence` | passive | bot | 1.0 | 0.6 | ignore |
| `widget_frame` | passive | bot | 0.4 | 0.4 | ignore |
| `resource_fetch_coherence` | probe | bot | 0.4 | 0.5 | ignore |
| `hash_rate_vs_device` | probe | bot | 0.6 | 0.6 | mild |
| `clock_tz_consistency` | probe | bot, proxy | 0.5 | 0.5 | mild |
| `hidden_url_timing` | probe | bot | 0.6 | 0.6 | mild |
| `hardware_probes` | probe | bot | 0.6 | 0.6 | ignore |
| `render_consistency` | probe | bot | 1.0 | 0.6 | ignore |
| `gl_signature` | probe | bot | 0.4 | 0.6 | ignore |
| `latency_probe` | probe | proxy, bot | 0.4 | 0.4 | ignore |
| `heavy_rate_vs_device` | heavy | bot | 0.6 | 0.6 | ignore |
| `upload_vs_network` | heavy | proxy, bot | 0.4 | 0.4 | ignore |

Status: all thirteen are built and tested. All but `upload_vs_network` and `widget_frame` are `on` by default, and the strengths below are unverified first guesses pending calibration on real traffic. The strengths quoted are the raw confidence between 0 and 1, before the weight.

A note on stages: the passive stage sees only the request. The probe stage adds what the browser reports and the small puzzle. The heavy stage adds the memory-hard puzzle and the upload test.

## `asn_geo_rdns` (passive)

**Measures** the network the request comes from: its ASN class (hosting, VPN, residential, mobile, business, education), from the network data layers. **Reverse DNS is not built**, so the hostname check never fires today.

**Concludes:**

- A hosting network: proxy evidence at 0.8 and bot evidence at 0.6 ("datacenter address").
- A VPN or relay range: proxy evidence at 0.8 only. People use VPNs, so a VPN alone is not bot evidence.
- A hostname from a known cloud provider (when one is supplied): treated as hosting at 0.7 for proxy and 0.5 for bot.
- A residential or mobile network: a small human-direction proxy finding at 0.2.
- Business, education or unknown networks: no opinion, so corporate VPNs are not punished.

## `tls_ua_coherence` (passive)

**Measures** whether the handshake matches the browser the user agent claims, using a JA4 fingerprint. It has no list of known fingerprints and never will: it checks only internal coherence. JA4 needs a CDN or edge that supplies it; in plain direct mode it is usually absent.

**Concludes** (the strongest finding applies):

- A user agent that names an HTTP library: bot 0.6. This needs no fingerprint.
- A `HeadlessChrome` user agent: bot 0.6. This needs no fingerprint.
- No user agent at all but a fingerprint: 0.4.
- A browser claim without HTTP/2 or HTTP/3: 0.5.
- A browser claim without SNI: 0.4.
- A current browser on old TLS: 0.4.
- A browser claim, HTTP/2 or 3 and TLS 1.3: human 0.2.

## `widget_frame` (passive)

**Measures** whether a [widget](/docs/turnstile/) check started from the frame it claims to run in. The service signs a note into every frame it serves (when, to which network, to which address as a keyed hash) and compares it with the request that starts the check. It says nothing about any other kind of visit. Automation that loads the frame normally, over the address it then calls from, passes.

**Concludes** (the strongest finding applies): a note this service did not issue, bot 0.6; no note at all, 0.5; a frame fetched over a different network than the start, 0.5; a frame more than 60 s old, 0.4. A different address on the same network is recorded and not held against anyone. Record-only by default.

## `resource_fetch_coherence` (probe)

**Measures** which of the check page's per-visit sub-resources (stylesheet, script, images, favicon) the client fetched, within ten seconds. It is judged when the puzzle is answered, however quickly: a browser asks for these files while reading the page, before it can start solving.

**Concludes:** nothing fetched at all, bot 0.4 (deliberately mild: the links are new on every visit, so a cache cannot explain it, but one habit is not proof); images but no stylesheet or script, bot 0.3; a stylesheet or script and at least two kinds in all, human 0.25. It catches scripts that solve the puzzle without loading the page. Headless browsers fetch everything, so they pass this.

## `hash_rate_vs_device` (probe)

**Measures** how fast the client solved the small stage-2 puzzle, in SHA-256 hashes per second, timed by the server from issuing the puzzle to receiving the answer (so it reads low rather than high), and compares it with the device class the user agent claims.

**Concludes:** faster than any browser can hash (5e8 per second): bot 1.0. Above the plausible band for the claimed device (desktop 2e5 to 4e7, phone or tablet 5e4 to 1.2e7): bot, starting at 0.4 and rising with how far above, to at most 1.0. Inside the band: human 0.15. Below the band is no evidence at all, because the short solve includes worker start-up and real phones read several times slower than they are. A missing rate is silence (`mild`).

## `clock_tz_consistency` (probe)

**Measures** the browser's clocks against each other and the server, its timer resolution, and its time zone against the country of the address.

**Concludes** on the bot side (strongest wins): the wall clock and the performance clock disagree by more than 50 ms over an interval of at least 200 ms, 0.6; the client's clock ran more than 250 ms faster than the server's, or went backwards, 0.6; a timer finer than any shipping browser allows, 0.5; all checks run and none fired, human 0.15. On the proxy side: a time zone on another continent from the address's country, 0.4 (and, more weakly, 0.25 on the bot side); a match, human 0.2. Zones that cannot contradict a country (`UTC`, `Etc/*`, ocean zones) are skipped. A browser that reports nothing is silence (`mild`).

## `hidden_url_timing` (probe)

**Measures** when and how the client fetched a per-visit address that nothing links to visibly: the script fetches it, and the no-script page has a hidden image pointing to it.

**Concludes:** fetched faster than a network round trip, bot 0.8; fetched as a subresource when script was running (so a scraper pulled it out of the HTML), 0.5; a script that fetched it with script headers, human 0.3; a browser that fetched the hidden image, human 0.2. A fetch over 30 s late is ignored (a phone tab in the background fires it late). No fetch at all is silence (`mild`).

## `hardware_probes` (probe)

**Measures**, in about 50 ms in the browser, a few facts about the hardware: how a computed `0/0` is represented (x86 and ARM differ), the WebGL renderer and vendor, the time of dependent memory loads at four working-set sizes, and the core count, touch points and device memory. It judges the claim against the hardware, never a fixed speed.

**Concludes** (the strongest applies): the browser says it is driven by automation (`navigator.webdriver`), bot 1.0, hard evidence; a feature the claimed browser cannot have (`deviceMemory` behind an iOS, Firefox or Safari user agent), bot 1.0, hard evidence; no graphics card (no WebGL at all) in a Chromium browser, bot 0.5; a mobile user agent with a desktop GPU, bot 0.7; a mobile user agent on x86 floating point, 0.5; a software-rendered GPU, 0.5; a desktop user agent with a mobile GPU is named but not scored (real laptops and phones in "desktop site" mode do this); no WebGL where the user agent claims a browser, 0.2; a phone or tablet user agent that reports no touch points at all, 0.4 (a second line for a bot that fakes only the user agent and has a real graphics chip; browsers that emulate a phone usually report one touch point, which is not judged); hardware that matches the claim, human 0.2. The memory timings, cores and memory figures are recorded as data for later and take part in no rule. A bot that claims the hardware it really runs on passes. At its weight, the strongest finding is 0.6 nats.

## `render_consistency` (probe)

**Measures** what the page and a short-lived same-origin worker each report about the graphics stack and the browser: the WebGL renderer and vendor, the platform name, the core count, the language setting and the user agent. It also checks whether a WebGL function on the page looks wrapped by a script. A real browser agrees with itself. Stealth plugins rewrite what the page sees and leave a worker, which starts with fresh globals, telling the truth. The worker has 0.4 seconds to answer; if it cannot (no worker, no WebGL in it, an error or a timeout), the module is silent.

**Concludes** (the strongest applies): the renderer differs, bot 0.9; the platform name differs, 0.7 (except `MacIntel` on the page with `iPad` or `iPhone` in the worker, which is Safari asking for the desktop site); the vendor differs, 0.6; a WebGL function looks wrapped, 0.5; the core count, language or user agent differs, 0.1; everything comparable agrees, human 0.0 (agreement is what every honest browser shows, so it is not a human-credit module and earns nothing). At weight 1.0 and cap 0.6 the strongest finding is 0.6 nats: alone it is enough to stop a client that is otherwise clean from passing the probe (the pass line is 0.15 nats of bot evidence), and the weakest (0.1) is not. The numbers come from one software-only machine and are unverified on real GPUs, Safari, Firefox and Brave. Privacy modes that spoof only some browser values in some contexts (Firefox's resist-fingerprinting, Brave's farbling) can cause a false finding, which is why the core count, language and user agent weigh least. A tool that also patches the worker passes.

## `gl_signature` (probe)

**Measures** a random set of the graphics driver's limits, so that a client cannot know in advance what it will be asked. For each visit the server picks 8 of 25 limits (the largest texture size, the number of shader inputs, shader precision, the supported extensions and similar; three of the eight always come from a set where real graphics cards differ from software renderers) and 2 of 64 small test drawings. The browser reports the limits from the page and from a worker, and a hash of each drawing.

**Concludes** (the strongest applies): a limit differs between the page and the worker, bot 0.5; every limit it was asked equals what a software renderer (SwiftShader) reports, with at least five answered, and the browser claims a real graphics card, bot 0.6; the same but it names no renderer at all, 0.5; a browser that says it is a software renderer and is one, or anything else, human 0.0 (a datapoint, no credit, because a client can supply these values itself). At weight 0.4 and cap 0.6 it cannot refuse a visitor alone. The drawing hashes are recorded but not scored: there is no reference table yet, and two real devices checked so far (a phone and a desktop graphics card) shared none of them.

**Why it exists.** Stealth plugins and patched browsers rewrite the renderer string in the page and in the worker, but they run on whatever graphics stack the machine has, and a cloud machine without a GPU renders in software. Claiming a hardware card while reporting a software renderer's limits is hard to hide across all 25 readings.

**Limits.** The software table comes from one Chrome version on one software renderer. A bot with a real GPU is not caught by this. A visitor on a virtual machine whose browser masks the renderer could be flagged. It is `on` by default.

## `latency_probe` (probe)

**Measures** the round-trip time of up to six sequential pings, timed by the server (gaps between arrivals) and by the client. It also reads how long your browser's own connection to the site took to connect, to finish the secure handshake and to start answering, from the page's own navigation timing.

**Concludes:** three small rules, on the proxy score (the second can add one bot item). First, a residential or mobile address with at least three server-timed round trips whose smallest is between 15 and 150 ms, human 0.3 ("round trip fits a residential or mobile line"). Second, the transport gap: the smallest server-timed round trip (browser to origin) minus the round trip of the visitor's own connection to whatever terminates it (`client_rtt_us`, from your own socket, the signed edge header, or a CDN header, see [Configuration](/docs/configuration/)), minus the CDN-to-origin round trip: the data centre's entry in `net.origin_rtt_by_colo` if there is one, else `net.origin_rtt_ms`. The record shows which was used (`origin_rtt_ms`, `origin_src`). When that gap is 80 ms or more, proxy 0.6; 40 ms or more, proxy 0.3 ("a hop the edge cannot see"). The gap rule replaces the first one when it fires, applies to every address class, and needs at least two server-timed round trips (a distant path fits few pings); a single round trip counts only when it is 200 ms or more beyond the edge's and the data centre's leg (measured through residential exits in the US and South Africa at 445 to 600 ms against edge round trips of 12 to 120 ms). When no round trip was timed by the server at all (the path is slower than the ping budget), the browser's own smallest round trip is used instead if it is 300 ms or more beyond the edge's, as weak proxy evidence (0.3), because the browser reports it and a bot could report less. It says a hop exists, which a VPN or relay also produces, so it prices a visit and is, on its own, never bot evidence. The exception is a server-timed gap far above the normal leg from the visitor's data centre to the origin: 150 ms or more above the data centre's entry in `net.origin_rtt_by_colo`, or 400 ms or more above `net.origin_rtt_ms` for a data centre not in the table (a real visitor on the far side of the world legitimately sits hundreds of milliseconds above a guessed default). That adds a second item, bot evidence at strength 0.5 (0.2 nats at its weight), only when the module is `on`. The browser's own report and a gap under those lines never produce it. Otherwise it records the measurement with strength zero. At its weight, a proxy finding is worth at most 0.24 nats and the bot item 0.2. The gap strengths are unverified.

Third, a relayed connection: when the connect took 100 ms or more and longer than the secure handshake, the browser's first hop is not the end of the line (a proxy answers the connect only after making its own). That is proxy evidence at 0.6 only, never bot evidence: a slow or lossy direct line can do the same. The browser reports these timings, so a bot can hide them; it cannot make an honest visit look relayed. Its thresholds come from one set of residential proxy tests and are not verified on real visitors.

## `heavy_rate_vs_device` (heavy)

**Measures** the heavy puzzle's hash rate and compares it with the claimed device class.

**Concludes:** 1e8 per second or faster, bot 1.0 (no claim needed; a multi-threaded scan shows up here); above the band for the claimed device (desktop 1.5e5 to 1e7, phone or tablet 3e4 to 8e6), bot from 0.4 rising with the excess; below the band, no finding (a busy or throttled device is slow too); inside, human 0.15. A bot that claims the device class its hardware really is, or that hashes slowly on purpose, passes.

## `upload_vs_network` (heavy)

**Measures** how fast a short, time-boxed upload arrived at the server, next to the heavy solve. It also works behind a proxy that holds each request until it has arrived in full, by using the time between consecutive chunk requests on the server's clock, and it records the rate of each chunk.

**Concludes:** first, what was asked for and not paid, as bot evidence: less than half of the bytes, with the browser done in under half of the time it had, 0.5; any chunk sent from a different network than the visit's, 0.75. Neither refuses by itself. A slow line normally uses its whole time and is not charged, but one so slow or stalled that no chunk lands can be. Second, one small rule on the proxy score: a residential or mobile address, at least 64 KiB received over at least 25 ms, at a rate between 0.3 and 45 Mbit/s, human 0.3. The time used is the corrected one when it is longer than the raw one. Otherwise the measurement is recorded with strength zero. The upper edge of 45 Mbit/s reflects the line of the machine used for the first measurements; a server in a datacentre must recalibrate it.

## Writing your own

The modules are Rust types implementing the `Module` trait in `detomate-core`. The service runs exactly the thirteen built-in modules above; running a custom one means changing the service's source. A loadable plugin interface is not built.
