# Render consistency and transport gap (v0.3.0)

Two new detections, aimed at what the bot matrix (`docs/plan.md`, "Bot matrix") showed: on a residential address the stealth plugins (`puppeteer-stealth`, `playwright-extra-stealth`) pass, because they rewrite the page's WebGL renderer string and nothing else we measure tells them from a person.

Normative for the two slices below. One owner per file. Do not edit another slice's files. Shared registries (`crates/detomate-modules/src/lib.rs`, `crates/detomate-service/src/payload.rs`, `deploy/*.toml`, `docs/contracts/modules.md`) take small anchored edits only: re-read the file right before each edit, change only your own lines.

## Evidence (measured 21 Dec, Chromium 1243, `/tmp` experiment, same page run under every stack)
| Stack | page WebGL renderer | **Worker** WebGL renderer | `navigator.platform` page / worker | `hardwareConcurrency` page / worker | stack of an illegal `getParameter.call({}, 1)` |
|---|---|---|---|---|---|
| plain headless, `rebrowser`, spoofed-UA stacks | SwiftShader | SwiftShader | Linux / Linux | 6 / 6 | `at main (page.js)`: first frame is the page |
| both stealth plugins | **Intel Iris OpenGL Engine** | **SwiftShader** | **Win32 / Linux x86_64** | **4 / 6** | first frame `newHandler.<computed> [as apply] (eval at ...)` |

The plugins patch the page's globals only; a dedicated Worker is a fresh realm and reports the truth. Real browsers agree with themselves. Not measured: any real GPU (the machine is software-only), Safari, Firefox, Brave. Every rule below is UNVERIFIED on real hardware until a calibration run from a phone and a desktop with a GPU is in the record.

## Slice W: render consistency (owner: client + modules)
Files: `client/src/*`, `client/test/*`, `crates/detomate-modules/src/render_consistency.rs` (new) and its line in `lib.rs`, `crates/detomate-service/src/payload.rs` (allowlist only), `docs/contracts/modules.md` (new section 12), `deploy/detomate.prod.toml` (record) and `deploy/detomate.guard.toml` (on), `demo/detomate.toml` if it lists modules, `demo/harness/report.mjs` (module table), the public docs page that lists the modules if one exists.

### W1. Client payload
Module name `render_consistency`, stage 2 (same place as `hardware_probes`, run concurrently with it; the Worker round trip is awaited with a hard stop of 400 ms, then the key is `worker: null`):
```json
{"render_consistency": {
  "page":   {"renderer": "...", "vendor": "...", "plat": "Win32", "hc": 4, "lang": "en-US", "ua": "..."},
  "worker": {"renderer": "...", "vendor": "...", "plat": "Linux x86_64", "hc": 6, "lang": "en-US", "ua": "..."},
  "leak": false,
  "ms": 12.5
}}
```
- `page`: main thread. Renderer/vendor from `WEBGL_debug_renderer_info` (`UNMASKED_*`), else `RENDERER`/`VENDOR`; `webgl`, falling back to `experimental-webgl`. Omit a field that cannot be read; `renderer` absent when there is no WebGL context.
- `worker`: a dedicated same-origin Worker (CSP is `worker-src 'self'`; **no `blob:` URLs**). Prefer adding a message mode to the existing `client/src/worker.js` over a new asset; the build (`client/build.sh`) and the `dist` file list stay consistent. The worker creates an `OffscreenCanvas(1,1)` WebGL context and reports the same fields from `self.navigator`. `worker: null` = the Worker or OffscreenCanvas WebGL is unavailable, errored, or timed out; the key absent = not attempted.
- `leak`: `true` when `WebGLRenderingContext.prototype.getParameter.call({}, 1)` throws an error whose stack's FIRST frame line (the line after the message) matches `/eval at|\[as \w+\]|Proxy|<computed>/`. Formats without `at ` frames (Firefox, Safari) never match: `false`. Never throws; wrapped like every other probe.
- Strings are capped at 200 chars. Nothing is stored beyond this payload; no fingerprint hash is built.
- Same opt-out rules as the rest of the widget (nothing runs when the visitor opted out).

### W2. Module `render_consistency` (stage `Probe`, needs `ClientScript`, feeds `[Bot]`, silence `Ignore`)
Inputs: `cli` = the payload above. Strings are compared trimmed and case-insensitively; only when both sides are non-empty strings. One evidence item, the strongest applicable rule:
1. page and worker `renderer` both present and different -> bot `str 0.9`, why "WebGL renderer differs between the page and a worker".
2. page and worker `vendor` both present and different -> bot `str 0.6`, why "WebGL vendor differs between the page and a worker".
3. `plat` differs -> bot `str 0.7`, why "navigator.platform differs between the page and a worker". Exception (v0.5.7): page `MacIntel` with worker `iPad` is NOT a difference. iPadOS Safari in its default desktop-class mode (Macintosh user agent) reports exactly that pair on a real iPad Pro; no other pair is excused, and the reverse direction still counts.
4. `leak` is true -> bot `str 0.5`, why "WebGL function is wrapped".
5. `hc`, `lang` or `ua` differ -> bot `str 0.3`, why "navigator values differ between the page and a worker".
6. worker present and every comparable field equal -> `str 0.0`, dir Human, why "page and worker agree". **No human credit**: this module is NOT in `human_credit_modules`; agreement is what every honest browser shows.
7. `worker` null, absent, or nothing comparable and no leak -> `NoAnswer`.
`val` always: `{ "page_renderer", "worker_renderer", "page_plat", "worker_plat", "page_hc", "worker_hc", "leak" (Bool), "worker" (Bool: answered), "mismatch" (string naming the rule that fired, Nil when none) }`.
Weight and cap: choose them so that rule 1 ALONE moves a client that is otherwise clean (passive 0.50, probe-stage `hardware_probes` +0.08) past the guard's post-probe pass line (total bot evidence 0.15 nats; read `docs/contracts/scoring.md`), and rules 3 and 4 alone do too, while rule 5 alone does not. Prove it with engine tests, not by assertion. Default mode in the library config is `on`; the prod record config sets `record`, the guard `on`.
Known false-positive risk to document in the module (do not suppress by guessing): privacy modes that spoof `navigator` values only in some realms (Firefox resistFingerprinting, Brave farbling). That is why rule 5 is weak and rules 1-4 compare WebGL strings and the platform string, which those modes leave consistent.

### W3. Acceptance
- Client tests with fakes: payload shape, the 400 ms stop, a thrown WebGL error only omits its half, `worker: null` when the Worker errors, `leak` true for a stack whose first frame is `newHandler.<computed> [as apply]` and false for `at main (...)`, nothing runs when opted out.
- Module tests: every rule at its boundary, the Firefox/Safari-shaped inputs (no `leak`, worker present and equal -> Human 0.0), absent/null -> `NoAnswer`, strings of 200 chars, case/space differences are not mismatches.
- Engine test per W2 (weight/cap proof).
- Lead (not W) runs the real-Chromium matrix check afterwards.

## Slice X: transport gap (owner: signals + latency module + nginx)
Files: `crates/detomate-proto/src/signals.rs` (new field only), `crates/detomate-service/src/signals.rs` and `config.rs` (new `[net]` keys), `crates/detomate-service/src/flow.rs` (record the field only), `crates/detomate-modules/src/latency_probe.rs`, `site/nginx/*`, `site/test/nginx.test.mjs`, `demo/harness/lan/delay-proxy.mjs` (new), `deploy/cloudflare-transform-rule.md` (new), `docs/contracts/latency-upload.md` and `docs/contracts/service-protocol.md` (edits for your part), `docs/contracts/modules.md` section 9 only.

### X1. Signal
New `Signals.client_rtt_us: Option<u32>` = the round trip between the CLIENT and whatever terminates its TCP/QUIC connection, which is the only RTT that reaches a proxy exit. Sources, first that applies:
1. direct mode, peer not in `trusted_proxies`: the existing `tcp_rtt_us` of the client's own socket.
2. CDN mode with a valid signed edge header: the edge JSON's `rtt_us` (existing).
3. NEW, any mode, peer IS in `trusted_proxies`, config `[net] client_rtt_header = "X-Edge-Tcp-Rtt"` and optional `client_quic_rtt_header = "X-Edge-Quic-Rtt"` (both default unset = feature off): decimal integer milliseconds, valid range 1..=5000. Use the TCP header when it is valid; else (Cloudflare reports 0 on QUIC) the QUIC header when valid; else `None`. `client_rtt_us = ms * 1000`. A header from an untrusted peer is ignored.
Record it: `sig.client_rtt_us` in the record line. Never echo it to the client.
Trust note (write it in `deploy/cloudflare-transform-rule.md` and the config doc comment): this header is not signed. It is believed because the connection comes from a trusted proxy chain AND the CDN rule overwrites any client-supplied copy on EVERY request (the rule's expression is `true`, operation Set). Where the origin can be reached without the CDN, use the signed edge header instead.

### X2. `deploy/cloudflare-transform-rule.md`
The exact Request Header Transform Rule for Cloudflare (dashboard fields and the API `rules` JSON): expression `true`, Set dynamic `X-Edge-Tcp-Rtt` = `to_string(cf.timings.client_tcp_rtt_msec)` and `X-Edge-Quic-Rtt` = `to_string(cf.timings.client_quic_rtt_msec)`. Say that the header names are configurable and what to do if `to_string` is not allowed on the plan.

### X3. Module `latency_probe` gains the gap rule
It already has `srv_rtts` (full browser-to-origin round trips measured on the server clock, one per ping) and now `sig.client_rtt_us`. New `val` keys: `"client_rtt_ms"` (Nil when absent) and `"gap_ms"` = `srv_min - client_rtt_ms` (Nil when either is absent or `srv_n < 2`).
New rule, feeds `[Proxy]` in the PROXY direction (the existing "fits a residential or mobile line" item stays, human direction): when `gap_ms` is present, `gap_ms - origin_rtt_ms >= 80` -> proxy `str 0.6`, why "round trip is N ms longer than the connection the edge sees: a hop the edge cannot see"; `>= 40` -> `str 0.3`; otherwise no new item. `origin_rtt_ms` is a new engine parameter (default 0; behind a CDN it is the CDN-to-origin round trip, which sits inside `srv_rtts` but not inside the client's own TCP RTT; this deployment measures it). **As built:** a module has one evidence item per feed, so a fired gap rule is the module's one item and replaces the human-direction item (which is still produced when the gap rule does not fire). There was no per-module parameter mechanism, so `origin_rtt_ms` is the service key `[net] origin_rtt_ms` (whole ms, `0..=5000`, default 0), handed to the module when the engine is built (`detomate_modules::all_with`). Existing rule and `val` keys stay unchanged. Strength numbers are UNVERIFIED: the module ships in RECORD mode on both prod instances (`deploy/*.toml`), and the evidence is read from the record before it carries weight.
Why proxy and not bot: a real VPN or privacy relay produces the same gap. This detects "a hop exists", which prices the visit (puzzle bits already scale with proxy evidence) and never refuses on its own.

### X4. nginx and tests
- `site/nginx`: the two headers reach the service on every route that already forwards to a Detomate instance (`/__detomate/*`, the mirror, the guard's auth subrequest); nginx does not try to tell a client-supplied copy from the CDN's: that the CDN rule overwrites it on every request, and that the WAN only accepts the CDN's addresses, is documented in `deploy/cloudflare-transform-rule.md`, not enforced in nginx. `site/test/nginx.test.mjs`: the headers arrive at the stub upstream on each of those routes.
- `delay-proxy.mjs`: a tiny HTTP CONNECT proxy for the harness (`node delay-proxy.mjs --port N --delay-ms D`): D ms of added latency per chunk in each direction of every tunnel, listening on 127.0.0.1 only. `matrix.mjs --proxy http://127.0.0.1:N` already routes browser stacks through it. It simulates a distant bot: the CDN sees the proxy exit's short RTT, the browser measures the long one.
- Signals tests: all three sources, precedence, untrusted peer ignored, out-of-range / non-numeric / `0` / negative / huge values, QUIC fallback, feature off by default, `Signals` JSON compatibility (the new field is optional in the record).
- Module tests: each threshold boundary, `origin_rtt_ms` shifting them, absent inputs unchanged from today, `srv_n < 3`.

## Lead (not a slice)
Workspace tests, client build, nginx suite, release v0.3.0, the Cloudflare rule on the zone, redeploy, then the live matrix: home direct (stealth refused?), home through `delay-proxy` at 0/60/150 ms (does `gap_ms` track the delay?).

## 4c. Per data centre and one slow sample (v0.5.1)
Measured 22 Dec through three real residential exits (Sky UK, Comcast US, a South African ISP) with the bot at home in the UK: the gap fired at 90 to 99 ms on the UK exit; the US and ZA exits gave one server-timed round trip of 444 to 599 ms (the 1.2 s ping budget fits no more), against edge round trips of 12 to 120 ms. And a real visitor on a South African mobile network showed a 118 ms gap with no proxy at all: the Cloudflare-edge-to-origin leg grows with the visitor's distance from the origin, so a flat 80 ms is not a proxy test on a CDN. Two changes:
1. `Signals.colo` records the data centre (service-protocol.md, `net.colo_header`), so the normal gap per data centre can be learned from real visitors and only gaps above it flagged. NOT built: the per data centre calibration itself.
2. `latency_probe`: with exactly one server-timed round trip the gap is judged only when it is at least 300 ms beyond `origin_rtt_ms` (`GAP_SINGLE_MS`), at the strong strength; with two or more the thresholds are as before. Without an edge round trip, or below 300 ms, one sample still gives no gap.
3. (v0.5.2) `latency_probe`: with NO server-timed round trip, the smallest browser-measured round trip (`rtts`) minus the edge round trip is judged at `GAP_CLIENT_MS` = 300 extra ms (beyond `origin_rtt_ms`), Bot direction, Feed Proxy, strength `GAP_CLIENT_STR` = 0.3, reason "the browser reports a round trip N ms longer than the connection the edge sees (client-reported: weaker)", and `val.cli_gap_ms` (nil otherwise). Never when any server-timed sample exists (that one speaks), never without an edge round trip. `val.gap_ms` stays the server-timed gap only. Why weaker: a bot controls what the browser reports, so a low report hides this one item; it can never raise it, and the item is Proxy-feed, record-only.

## 4d. Per data centre baseline (v0.5.3)
`[net.origin_rtt_by_colo]` (table of `LHR = 18`; keys `^[A-Z]{3,4}$`, values 0..=5000, validated at load) overrides `net.origin_rtt_ms` for a visit whose `sig.colo` is listed; any other visit, and a visit without a data centre, uses `net.origin_rtt_ms`. `detomate_modules::OriginRtt { default_ms, by_colo }` carries both into `latency_probe` (`all_with(OriginRtt)`, `LatencyProbe::with_origin`); the single-sample (300 ms) and browser-reported (300 ms) rules subtract the same per-visit leg. `val` gains `origin_rtt_ms` (the leg used) and `origin_src` (`colo` or `default`). Nothing is learned inside the service: no state across visits is added; the table is the owner's. `demo/harness/colo-baseline.mjs <record-dir>` derives candidates (the 25th percentile of server-timed gap per data centre, at least `--min` 8 visits each) and prints a snippet; a data centre with fewer visits gets no suggestion. NOT built: learning inside the service, or a per-request measurement of the leg (nginx `$tcpinfo_rtt` at the edge-facing proxy would give it, but a header the owner's proxy sets can be forged by a visitor unless that proxy overwrites it on EVERY request or signs it).

## 4e. The gap as bot evidence (v0.5.4)
`latency_probe` now declares `feeds [Proxy, Bot]`. In addition to the proxy item it emits one second item, `Feed::Bot`, `Direction::Bot`, strength `GAP_BOT_STR` = 0.5 (`val` Nil), reason "round trip is N ms beyond the leg from the visitor's data centre to the origin: far more than a hop through a home line", when the SERVER-TIMED gap (two or more samples, or the single 300 ms sample) minus the leg is at least `GAP_BOT_MS` = 150 and the leg came from `origin_rtt_by_colo` (`origin_src == "colo"`), or at least `GAP_BOT_UNKNOWN_MS` = 400 when it is the default. Never from the browser-reported gap; never without an edge round trip. At weight 0.4 it is 0.2 nats: past `probe_pass_bot_nats` (0.15) and, alone, an auto score of 0.55, so a guard with `high` 0.52 refuses it; the library presets (`high` 0.70 to 0.90) never refuse on it alone (scoring.md). `engine.modules.latency_probe.mode = "on"` is what makes it count; `deploy/detomate.guard.toml` is the only config that sets it. `[net.origin_rtt_by_colo]` there and in prod is a DISTANCE MODEL (`colo-baseline.mjs --model`: 18 ms + 1.2 ms per 100 km), not measured; the measured anchors are 18 ms next to the origin and 118 ms for one real visitor through Johannesburg (model 130). Against the 97 residential-proxy visits of 22 Dec the model puts 12 of 67 server-timed gaps at 150 ms or more (the far exits: US, HK, ZA, one PT, one GR); the European exits sit 60 to 130 ms above, proxy evidence only; real visitors recorded so far sit at or under 30 ms above. Tests: `latency_probe` unit tests (the 150 and 400 lines, inclusive; the single sample; browser-reported never) and `tests/hardening.rs` (a far real visitor passes with and without a table, a proxied far exit is refused, a nearby proxy is only priced, an unknown data centre needs 400).

## 4f. A second ping on slow paths, and the single-sample line (v0.5.5)
The first guard run with the gap on (22 Dec, 8 visits through HK, ZA, US and DE exits) showed the bot item almost never fired where it matters: through a distant proxy the first ping alone takes 1.4 to 1.6 s, the 1.2 s budget stops the loop, and the server has no gap to time (0 samples; the browser-reported fallback is proxy-only). Two changes. Client (`loader.js` `pingRtts`): the second ping is sent unless the first took 3000 ms or more (`PING_SECOND_MAX_MS`), even past the 1.2 s budget; later pings still obey the budget. Module: `GAP_SINGLE_MS` (one server-timed sample, judged beyond the data centre's leg) 300 to 200, because with a per data centre leg subtracted 300 left a 404 ms sample through Johannesburg (274 above its leg) unjudged. One sample can only be jitter-high or jitter-low by a few tens of ms on such a path; the bot item still needs 150 above a known leg (400 above an unknown one).

## 4g. The browser's own connection timing, recorded only (v0.5.12)
Experiment, 23 Dec: `demo/harness/restiming-probe.mjs` loaded one cached page per fresh browser, direct (9 loads from one UK home line) and through 35 residential exits in 15 countries. Navigation timing split the connection into `tcp = secureConnectionStart - connectStart`, `tls = connectEnd - secureConnectionStart`, `req = responseStart - requestStart`. Direct: tcp 7 to 10 ms, tls 13 to 20, `tls/tcp` 1.41 to 2.08. Proxied: tcp 188 to 1669 ms (the connect phase includes the proxy's own connection onward), `tls/tcp` below 1 in 34 of 35 loads (0.10 to 1.12). The browser needs no extra request and no packet access, so it works behind a CDN. UNVERIFIED on real visitors: one direct vantage, one browser (Chromium); Firefox and Safari report these fields differently, and a corporate HTTP proxy or a VPN will look like whatever it is.

Record only, no rule, no strength:
1. Client (`loader.js`): `sig.latency_probe.nav = [tcp, tls, req]` (ms, one decimal) from the page's own navigation entry, and `navp` = its `nextHopProtocol`. Both are left out when the page reused a connection (`secureConnectionStart` 0, `tls` or `req` not positive), when the entry is missing, or on any error.
2. Service payload: `latency_probe` may carry `nav` (exactly 3 finite numbers in `0..=MAX_CLIENT_MS`) and `navp` (a string of at most 12 characters, `[A-Za-z0-9/.-]`); anything else is `BadRequest`, like `rtts`.
3. `latency_probe` copies them into `val` as `nav_tcp_ms`, `nav_tls_ms`, `nav_req_ms`, `nav_ratio` (`tls / tcp`, Nil when tcp is 0) and `nav_proto`, and now answers when only `nav` is present. The decision, strengths and reasons are unchanged.
4. A rule is allowed only after real visitors show the direct range (calibration labels, the BrowserStack matrix, the proxy matrix): decide it in a later release.
