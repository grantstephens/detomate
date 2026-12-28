# M4 native module rules (v1)

Normative for `crates/detomate-modules`. Each module is one file `src/<name>.rs` exporting `pub struct <CamelName>` with `pub fn new() -> Self`, implementing `detomate_core::Module`. Shared helpers: `src/util.rs` (evidence/decl builders, payload readers) and `src/ua.rs` (user-agent classification). Scoring semantics: `docs/contracts/scoring.md`.

**All thresholds and bands below are first guesses, held as named `const`s at the top of each file with a `// UNVERIFIED: recalibrate from record-mode data (M5)` comment.** Every module ships in Record mode (the core's default for modules absent from config), so a wrong guess costs nothing until measured.

## Conventions
- A module returns at most one `Evidence` per feed (`validate_output` rejects more). Where several sub-checks fire for one feed, return the **strongest** (highest `str`) and name it in `why`; if none fire but at least one check applied and passed, return the module's human-direction item; if nothing applied, `Neutral`.
- `NoOpinion::CouldNotAsk` = the input needed to even ask is absent. `NoAnswer` = we asked (script ran / hidden URL served) and got nothing. `Neutral` = asked, nothing notable.
- `val` carries the raw measured number(s) as a MessagePack map with short keys (shown below as `val`). `why` is short plain text, no numbers needed.
- `Evidence.hard` marks a finding that may refuse; `util::ev` leaves it `false`. The hard items are listed in `docs/contracts/scoring.md`, "Hard evidence"; add to that list whenever a rule sets it.
- Never panic on any input: wrong types, NaN, huge values, empty strings. Treat unparsable client payload fields as absent. Bound every loop and string scan by the input size (the core already caps input at 64 KiB).
- `ModuleDecl.v = PROTO_VERSION`, name as below, `ver = "1"`, `feeds[0]` is the primary feed (where silence lands).
- **Human-direction items are bot-only-scored (verdict version 2).** A module still returns its human-direction item (it is a datapoint), but the scorer counts it only for modules listed in `Config::human_credit_modules` (default `["hardware_probes"]`: an ARM CPU with a mobile GPU behind a phone user agent is costly to fake). For every other module the item stays in the reasons with `eff = 0` and `why` suffixed " (no credit: not a human-credit module)". Reason: a bot driving a real browser passes every check a person passes, so passing proves nothing. Modules therefore need not (and must not) rely on human evidence to cancel their own bot evidence.
- Client payload (`ModuleInput.cli`) is a MessagePack map. Keys marked **(svc)** are injected by the service from signed server-side state, not reported by the client.

| name | stage | needs | feeds | silence | w | cap |
|---|---|---|---|---|---|---|
| `asn_geo_rdns` | passive | none | proxy, bot | ignore | 0.6 | 0.6 |
| `tls_ua_coherence` | passive | none | bot | ignore | 0.4 | 0.5 |
| `resource_fetch_coherence` | probe | none | bot | ignore | 0.4 | 0.5 |
| `hash_rate_vs_device` | probe | client_script | bot | mild | 0.6 | 0.6 |
| `clock_tz_consistency` | probe | client_script | bot, proxy | mild | 0.5 | 0.5 |
| `hidden_url_timing` | probe | none | bot | mild | 0.6 | 0.6 |
| `heavy_rate_vs_device` | heavy | client_script | bot | ignore | 0.6 | 0.6 |

## `ua.rs` (provided)
`ua::parse(&str) -> Ua { family, major, os, device, headless }`. Families: `Chrome, Edge, Firefox, Safari, Library(&'static str), Other`. Use it; do not re-parse UA strings.

## 1. `asn_geo_rdns` (passive; inputs: `sig.asn_class`, `sig.asn`, `sig.ptr`)
Resolution of IP to ASN/class/PTR is done upstream by the service; this module only reads the resolved fields.
- Both `asn_class` and `asn` and `ptr` are `None` -> `NoOpinion::CouldNotAsk`.
- `asn_class == Hosting` -> **proxy** item: `dir=bot`, `str=0.8`, why "hosting network"; **bot** item: `dir=bot`, `str=0.6`, why "datacenter address" (a datacenter ASN is direct bot evidence, see scoring contract).
- `asn_class == Vpn` (a VPN or relay provider's range) -> **proxy** item only: `dir=bot`, `str=0.8`, why "VPN or relay network". No bot item: people use VPNs, and a VPN alone is not bot evidence.
- `ptr` ends with (case-insensitive, after stripping a trailing `.`) one of `.compute.amazonaws.com`, `.compute-1.amazonaws.com`, `.googleusercontent.com`, `.cloudapp.azure.com`, `.cloudapp.net`, `.linodeusercontent.com`, `.vultrusercontent.com`, `.ovh.net`, `.your-server.de`, `.contaboserver.net`: treated as `Hosting` evidence at `str=0.7` on proxy and `0.5` on bot when `asn_class` was not already `Hosting` (take the max per feed, never add).
- `asn_class` in `Residential`/`Mobile` and no hosting ptr -> **proxy** item `dir=human`, `str=0.2`, why "residential or mobile network". No bot item.
- `Business`/`Education`/`Unknown` -> `Neutral` (corporate VPNs live here; do not punish).

## 2. `tls_ua_coherence` (passive; inputs: `sig.ja4`, `sig.ua`)
JA4 format `<proto><ver><sni><nciphers><next><alpn>_<hash>_<hash>`, e.g. `t13d1516h2_8daaf6152771_02713d6af862`: char 0 `t`/`q`/`d`; chars 1-2 TLS version (`13`,`12`..); char 3 `d` (SNI present) or `i`; chars 4-5 cipher count; chars 6-7 extension count; chars 8-9 ALPN first/last char pair (`h2`, `h3`, `h1`, `00`). Parse defensively (`None` if shorter than 10 chars or not ASCII). **No static list of fingerprints, ever** (FCaptcha lesson); this module checks only internal coherence between what the UA claims and the handshake shape. JA4 only; do not use JA4H/T/L/S/X.
- The user agent alone can be damning, so JA4 is optional for the UA-only findings below (`Library`, `headless`). `sig.ja4` absent or unparsable and no UA-only finding -> `CouldNotAsk` (e.g. CDN without the header).
- Parse UA. `claims_browser = family in {Chrome, Edge, Firefox, Safari}` and not `headless`-irrelevant (headless still claims a browser).
- Candidate bot findings (take the strongest): 
  - `Library(_)` UA -> `str=0.6` "self-declared HTTP library" (needs no JA4).
  - `ua.headless` (`HeadlessChrome` in the UA) -> `str=0.6` "headless browser user agent" (needs no JA4). Measured in the M5 harness: every stock Playwright/Puppeteer run carries it; stealth stacks and a spoofed UA hide it.
  - `ua` absent while a parsable ja4 is present -> `str=0.4` "no user agent".
  - claims_browser and ALPN is `h1` or `00` -> `str=0.5` "browser user agent without h2/h3".
  - claims_browser and SNI flag is `i` -> `str=0.4` "browser user agent without SNI".
  - claims_browser, version `12` or lower, and (Chrome/Edge/Firefox major >= 100 or Safari major >= 15) -> `str=0.4` "modern browser on old TLS".
- No finding and `claims_browser` and ALPN in (`h2`,`h3`) and version `13` -> human item `str=0.2` "handshake matches claimed browser". Anything else -> `Neutral`.
- The `why` strings of the first two findings ("self-declared HTTP library", "headless browser user agent") are contractual: `detomate_core::TOOL_UA_REASONS` names them, and the funnel counts either as a corroborating module of its own at the passive stage (`docs/contracts/scoring.md`, "Corroboration at the passive stage"), so `curl` is refused on one request.
- `val`: `{ "ja4_ver": "13", "alpn": "h2", "fam": "chrome" }` (short, no raw UA/JA4 stored).

## 3. `resource_fetch_coherence` (probe; inputs: `sig.fetches`, `cli["html_age_ms"]` **(svc)** = ms since the HTML of this load was served)
This is the concrete rule for design open question 5. Fetches are those observed for this load's per-load-signed sub-resource requests; the service collects them. Observation window: only fetches with `dt_ms <= 10_000` count.
- `html_age_ms` absent -> `CouldNotAsk` (the service omits it for widget-mode loads, which have no per-load sub-resources to fetch). There is no minimum age: a browser requests the page's resources while parsing it, before a script on it can answer.
- Let `kinds` = distinct kinds among `Css, Script, Font, Image, Favicon` inside the window (`Other` ignored).
- Candidate bot findings (strongest wins):
  - `kinds` empty -> `str=0.4` "no sub-resources fetched" (deliberately mild: the links are unique to the load, so a cache cannot explain it, but it is one habit and not proof).
  - `kinds` non-empty, contains neither `Css` nor `Script`, but contains `Image` or `Font` -> `str=0.3` "images or fonts without CSS or script".
- No finding and (`Css` or `Script` present) and `kinds.len() >= 2` -> human `str=0.25` "browser-like fetch pattern". `Favicon` present adds nothing on its own. Otherwise `Neutral`.
- `val`: `{ "n": <kinds.len()>, "age": html_age_ms }`.
- Known limit (put it in the module doc comment): catches plain HTTP-library scrapers only; headless browsers fetch everything.

## 4. `hash_rate_vs_device` (probe; needs script; inputs: `sig.ua`, `cli["hps"]` **(svc)** = measured SHA-256 hashes/second of the stage-2 puzzle, single-threaded, computed upstream via `detomate_pow::hash_rate(work, nonces, elapsed_ms, rtt_ms)` = `Work::hashes(nonces)` (the hashes a solver scanning from 0 actually did) over the compute time, not the luck-dependent `expected_hashes`, absent if not computable; `cli["hashes"]` **(svc)** = that `Work::hashes(nonces)`, recorded in `val` only)
- `cli` absent or `hps` missing/not finite/<= 0 -> `NoAnswer`. `sig.ua` absent or `ua::parse` device `Unknown` and family not a browser -> `Neutral`.
- `hps >= IMPOSSIBLE (5.0e8)` -> bot `str=1.0` "faster than any browser can hash" regardless of device.
- Bands (hashes/second, wide on purpose; one write-up saw 10 ms vs 200-400 ms for the same puzzle, a 20-40x spread): `Desktop: 2.0e5..4.0e7`, `Phone|Tablet: 5.0e4..1.2e7` (desktop lower edge lowered from 1.0e6 after the M5 harness measured 0.7-1.4 MH/s on real hardware in the WASM solver). Device from `ua::parse(...).device`; `Unknown` -> `Neutral`.
- `hps > upper`: bot `str = min(1.0, 0.4 + 0.6 * log10(hps / upper))` why "hashes faster than claimed device" (phone claim above band is the key tell).
- `hps < lower`: `Neutral`. Slow is no evidence: the stage-2 solve is short and includes worker start-up, so real phones read 4x-14x below their true rate (heavy-stage data); only a rate above the band accuses. (Before 2026-12 this was bot `str = 0.3`.)
- inside band: human `str=0.15` why "hash rate fits claimed device" (earns no credit by default; it is the same as `Neutral` for scoring).
- `val`: `{ "hps": <f64>, "hashes": <f64 or Nil>, "dev": "phone" }`.

## 5. `clock_tz_consistency` (probe; needs script; inputs: `input.now_ms`, `sig.cc`, `cli` keys below)
Client reports (all numbers JSON-style ints/floats, ms): `ts0` = `Date.now()` at script start, `ts1` = `Date.now()` at report, `p0`/`p1` = `performance.now()` at the same two moments, `res` = smallest nonzero `performance.now()` delta observed across a tight loop (ms), `tz` = IANA zone name string. **(svc)** `srv_dt_ms` = server-measured ms between challenge issue and this report. Never trust the absolute client clock, only consistency.
- `cli` absent -> `NoAnswer`. Fields that are missing/wrong type are treated as absent; if *no* check below can run -> `NoAnswer`.
- **Bot feed** candidate findings (strongest wins), each only if its inputs exist:
  - Wall vs performance clock: interval `dp = p1 - p0 >= 200`; if `abs((ts1 - ts0) - dp) > 50` -> `str=0.6` "wall and performance clocks disagree".
  - Client clock vs server: `dc = ts1 - ts0`; if `srv_dt_ms` present and `dc > srv_dt_ms + 250` -> `str=0.6` "client clock ran faster than server". (Client clock *slower* is not flagged: the script may start late.) Also `dc < 0` -> `str=0.6` "client clock went backwards".
  - Timer granularity: `res` in `(0, 0.001)` ms, i.e. finer than any shipping browser coarsens to -> `str=0.5` "timer finer than browsers allow". `res == 0` is not evidence (fully frozen timers exist in hardened browsers).
  - If at least one check ran and none fired -> human `str=0.15` "clocks consistent".
- **Proxy feed** (also feeds bot per design: timezone mismatch feeds both): only if `tz` and `sig.cc` are both present and known. Compare continents: zone prefix (`Africa, America, Antarctica, Asia, Atlantic, Australia, Europe, Indian, Pacific`; unknown prefix e.g. `UTC`, `Etc/*` -> skip) against the country's continent set from an embedded ISO-3166 table (`cc` uppercase 2 letters; unknown -> skip). `Atlantic, Indian, Pacific, Antarctica` zones never mismatch. Transcontinental countries accept both of their continents (at least RU, TR, KZ, CY, GE, AM, AZ, EG, ID, PA, MX is America only). Mismatch -> proxy item `dir=bot`, `str=0.4` "timezone does not match IP country", **and** (this is the "feeds both") a bot-feed candidate `str=0.25` same why, competing with the findings above under the strongest-wins rule. Match -> proxy item `dir=human`, `str=0.2` "timezone matches IP country".
- `val`: `{ "dw": <ts-diff ms>, "res": <f64>, "tz": <continent prefix only, never the full zone> }`. Do not retain the raw zone name or `ts` values.

## 6. `hidden_url_timing` (probe; inputs: `sig.hidden`, `sig.caps.script`, `sig.tcp_rtt_us`)
Per-load unguessable URL. Script variant: the loader `fetch()`es it. No-script variant: a hidden `<img>`/stylesheet pointing at it. `Hidden.script_hdrs` is true when the request looked script-initiated (e.g. `Sec-Fetch-Dest: empty`/`Sec-Fetch-Mode: cors`), false for subresource-style (`Sec-Fetch-Dest: image`).
- `sig.hidden == None`: `NoAnswer` (the service only evaluates this module after the per-load window).
- Round-trip floor: `rtt_ms = tcp_rtt_us / 1000.0` if present. Candidate bot findings (strongest wins):
  - `dt_ms < 0.8 * rtt_ms` (rtt known and > 0) or `dt_ms < 2` (rtt unknown or 0; lowered from 5 after loopback fetches measured 4-5 ms) -> `str=0.8` "hidden request faster than a round trip".
  - `caps.script` and `!script_hdrs` -> `str=0.5` "hidden URL fetched without script headers" (an HTML scraper pulling the URL out of the page).
  - (removed v0.5.16) `dt_ms > 30_000` used to be `str=0.3` "hidden request very late" bot evidence. It is now **no opinion** (`Neutral`) unless one of the findings above applies: a backgrounded or throttled phone tab fires the request late, and one real phone was refused by the guard for it (36 s). In 586 probe lines, bots included, it fired exactly once, on that phone.
- No finding: `caps.script && script_hdrs` -> human `str=0.3` "script fired hidden request"; `!caps.script && !script_hdrs` -> human `str=0.2` "rendering browser fetched hidden image"; else `Neutral`.
- `val`: `{ "dt": dt_ms, "scr": script_hdrs }`.

## 7. (removed)
`heavy_rate_vs_probe` was removed in v0.2.0: a bot driving a real browser solves both stages on the same machine, so its heavy rate matches its probe rate and the module could not discriminate (it gave the largest single human item, 0.48 nats). The number is kept so the section references below stay valid. Config entries for it are unknown-module warnings; delete them.

## 8. `heavy_rate_vs_device` (heavy; needs script; inputs: `cli["heavy_hps"]` **(svc)** = the server-computed heavy-solve rate `Work::hashes(nonces) / compute_seconds`, injected under this module's name, never client-supplied; `sig.ua`)
Same shape as section 4 with the heavy rate and its own bands: desktop `[1.5e5, 1.0e7]`, phone/tablet `[3e4, 8e6]` (compressions per second; one desktop Chromium measured 1.8e6-3.1e6 over 40 loads, single-thread native about 2e7, no phone data yet).
- `heavy_hps` absent, not a number or `<= 0` -> `NoAnswer` (module silence is `ignore`).
- `heavy_hps >= 1e8` -> bot `str=1.0` "heavy solve faster than any browser tab can hash" (needs no UA claim: a multi-threaded scan shows up here).
- No UA, or UA neither a known device nor a claimed browser -> `Neutral`.
- Above the band -> bot `str = min(1, 0.4 + 0.6 * log10(hps / upper))` "heavy solve faster than claimed device". Below it -> bot `str=0.2` "heavy solve slower than claimed device". Inside -> human `str=0.15` "heavy solve rate fits claimed device".
- `val`: `{ "heavy_hps": <f64>, "dev": "desktop"|"phone"|"tablet"|"unknown" }`.
- Known limit (module doc comment): a bot that claims the device class its hardware really is, or that hashes slowly on purpose, passes.

## 9. `latency_probe` (probe; needs script; feeds `[Proxy, Bot]` (Bot for a gap far above the data centre's leg or a relayed connection, sections 4e and 4g of render-and-transport.md), weight 0.4, cap 0.4, silence `ignore`; inputs: `cli["latency_probe"]` with `rtts` = the client's own round-trip times in ms for its sequential pings, and `srv_rtts` **(svc)** = the gaps between the pings' arrival times on the server clock, injected at `P/api/answer`, never client-supplied; also `sig.client_rtt_us`, `sig.asn_class`). Contract: `docs/contracts/latency-upload.md`.
Data first: the module always measures, and one small rule (below) adds strength. Arrays are read as lists of numbers; anything else, and non-finite or negative entries, are dropped. `S` = `srv_rtts`, `C` = `rtts`.
- `cli` or `latency_probe` absent, or both arrays empty/absent after dropping -> `NoAnswer`.
- Otherwise one item: human, feed `Proxy`. `val`: `{ "srv_n", "srv_min", "srv_med", "srv_jit", "cli_n", "cli_min", "cli_med", "cli_jit", "net" (the `asn_class` as a lowercase word, "unknown" when none) }`: `_n` the count, `_min` the smallest, `_med` the median (mean of the two middle values for an even count), `_jit` the population standard deviation; each statistic is `Nil` when its array is empty.
- **Transport gap (v2, UNVERIFIED; contract `docs/contracts/render-and-transport.md` X3):** `val` gains `"client_rtt_ms"` (`sig.client_rtt_us / 1000`, Nil when absent or 0) and `"gap_ms"` = `srv_min - client_rtt_ms` (Nil when either is absent or `srv_n < 2`; the human rule below still needs 3, since the ping loop stops after 1.2 s and a 300 ms path only fits three pings). When `gap_ms` is present and `extra = gap_ms - origin_rtt_ms` is `>= 80` -> the item is **proxy direction** (`Direction::Bot` on the `Proxy` feed), `str 0.6`; `>= 40` -> `str 0.3`; why "round trip is N ms longer than the connection the edge sees: a hop the edge cannot see" (N = `extra` rounded). A module has one item per feed, so a fired gap rule REPLACES the human-direction item below (a load with a hop is not "an access line"). Whatever the address class. `origin_rtt_ms` (`[net] origin_rtt_ms`, default 0) is the CDN-to-origin round trip, which sits inside `srv_rtts` but not inside the client's own connection RTT. Why proxy and not bot: a real VPN or privacy relay shows the same gap, so it prices the visit and never refuses on its own. Ships in `record` mode on both prod instances; the strengths are read from the record before they carry weight.
- **Rule (v1, UNVERIFIED, from the first datapoints in `docs/plan.md`):** `str = 0.3` with why "round trip fits a residential or mobile line" when `sig.asn_class` is `residential` or `mobile`, `srv_n >= 3` and `15 <= srv_min <= 150` ms (both edges inclusive); otherwise `str = 0.0` with why "latency measured". Only the server-measured round trips count (the client's own never earn strength). Observed on real lines: wired home 33-34 ms, phone on home wifi 48-55, mobile 80-146; a VPN read 250-460 and a datacenter 25-28 (neither class is spoken for). With weight 0.4 this is 0.12 nats on the proxy feed.

## 10. `upload_vs_network` (heavy; needs script; feeds `[Proxy, Bot]`, weight 0.4, cap 0.4, silence `ignore`; inputs: `cli["upload_vs_network"]` **(svc)** `{bytes, ms, chunks, cli_ms}` plus optional `{ms_adj, rtt_ms, detail}` (below): `bytes` received by the upload test over all its chunk requests, `ms` = the sum of the chunks' own body transfer times on the server clock (first to last body chunk of each request, gaps between requests excluded), `chunks` = accepted chunk requests, `cli_ms` = the client's own `up_ms`, all injected at `P/api/heavy` and never client-supplied; `sig.asn_class`). Optional, also injected by the service from the chunk spacing on its own clock (contract section 2b): `ms_adj` (ms, body time plus the spacing beyond one round trip, so it stays meaningful behind a proxy that buffers request bodies, where `ms` reads about 0), `rtt_ms` (ms, smallest server-side ping round trip, omitted when unknown), `detail` (at most 16 rows `[bytes_k, body_ms_k, gap_k]`). A non-finite, negative or wrong-typed `ms_adj`/`rtt_ms` counts as absent; `detail` rows that are not three finite non-negative numbers are skipped; at most the first 16 rows are read. Contract: `docs/contracts/latency-upload.md`.
- `cli` or the key absent, `bytes` absent/not finite/`<= 0`, or `ms` absent/not finite/negative -> `NoAnswer`. `ms = 0` (the body arrived within one millisecond tick of the service clock, i.e. faster than it can be timed) is a datapoint with `mbps` Nil.
- **The asked-for upload (contract `latency-upload.md` section 5):** a second item, dir Bot, feed `Bot`, `val` Nil, emitted even when nothing arrived: `up_elsewhere` true -> `str 0.75` "the upload came from a different network than the visit"; else `up_asked`, `up_spent_ms` and `up_budget_ms` present, `bytes * 2 < up_asked` (absent `bytes` = 0) and `up_spent_ms * 2 < up_budget_ms` -> `str 0.5` "did not send the upload it was asked for".
- Otherwise one item: human, feed `Proxy`. `val`: `{ "bytes", "ms", "chunks" (Nil when absent), "mbps" = bytes*8/ms/1000 (Nil when `ms` is 0), "cli_ms" (Nil when absent), "cli_mbps" = bytes*8/cli_ms/1000 (Nil when `cli_ms` is absent or `<= 0`), "net" = the `asn_class` as a lowercase string, "unknown" when none }`. Added by the chunk-spacing change: `"ms_adj"` and `"rtt_ms"` (Nil when absent), `"mbps_adj"` = bytes*8/ms_eff/1000 (Nil when `ms_eff` is 0) where `ms_eff = ms_adj` when present and `>= ms`, else `ms`; `"buffered"` (bool: `ms_adj >= 100` and `ms <= 0.2*ms_adj`, false when `ms_adj` is absent); `"rate_first"`, `"rate_last"`, `"rate_min"`, `"rate_max"` from `detail`: rate_k = bytes_k*8/t_k/1000 Mbit/s with `t_k = body_ms_k + max(0, gap_k - rtt_ms)` (`rtt_ms` taken as 0 when absent), rows with `t_k <= 0` skipped, first/last = first/last usable row, Nil when no row is usable. `mbps` stays the raw server figure.
- **Rule (v1, UNVERIFIED):** `str = 0.3` with why "upload rate fits a residential or mobile line" when `sig.asn_class` is `residential` or `mobile`, `bytes >= 65536`, `ms_eff >= 25` and `0.3 <= mbps_adj <= 45` (edges inclusive; the rule is judged on the corrected figures, and with no `ms_adj` they equal `ms` and `mbps`, so behaviour is unchanged); otherwise `str = 0.0` with why "upload measured". The byte and time floors exist because a short body timed on a 1 ms clock is dominated by its first read. Server-timed rates seen: mobile 0.5-3.7 Mbit/s, home wifi and wired 16-37, a datacenter Worker 51-84. **The upper edge belongs to the deployment measured:** the 16-37 is the limit of the home line the demo server sits behind. A server in a datacenter must recalibrate it. **UNVERIFIED for corrected figures:** the band was read off unbuffered paths; recalibrate it on `mbps_adj` once data from buffered paths exists.

## 11. `hardware_probes` (probe; needs script; feeds `[Bot]`, weight 0.4, cap 0.5, silence `ignore`; inputs: `cli["hardware_probes"]` = the client's probe payload `{nan, gl, chase, cores, touch, mem, ms, wd}`; `sig.ua`). Contract: `docs/contracts/hardware-probes.md`.
Judges the claim (user agent) against the hardware, never a fixed speed. `nan` is the top byte of a computed `0/0` (255 on x86, 127 on ARM), `gl` is `{renderer, vendor}` or `null` (key present, no WebGL context; key absent = not attempted), `chase` is ns per dependent load by working-set KiB (`"16"`, `"64"`, `"256"`, `"1024"`). Numbers are read as finite numbers (`nan` must be an integer 0..=255, chase times non-negative); strings are matched on their first 200 characters, case-insensitively; anything else is ignored.
- `cli` absent, or none of `nan`, `gl` (null or a map with a string) and `chase` (a time) usable -> `NoAnswer`. `cores`, `touch`, `mem` and `ms` alone are not a measurement. `wd` is `true` only when `navigator.webdriver === true` (the client omits the key otherwise); it is a finding on its own.
- Facts: `chromium` = the UA is Chromium-family (`ua::parse(..).chromium`: Chrome, Edge, Opera, Samsung Internet; not Firefox, not Safari, not the WebKit-based iOS builds `CriOS`/`EdgiOS`); `x86 = chromium && nan == 255`, `arm = chromium && nan == 127` (Firefox canonicalizes the NaN bit pattern, so there the byte says nothing about the CPU; it is still recorded in `val`); renderer matches `software` (`swiftshader|llvmpipe|softpipe|software|basic render|microsoft basic`), `desktop_gpu` (`nvidia|geforce|quadro|radeon|amd |rtx|gtx|iris|uhd|intel(r)|arc `), `mobile_gpu` (`adreno|mali|powervr|apple gpu|apple a|apple m`); the UA's device class via `ua::parse` (phone/tablet = mobile, desktop).
- One item, feed `Bot`: the strongest applicable bot rule (equal strengths: the earlier in this list), else the human rule, else a zero-strength datapoint.
  0. `wd` is `true` -> bot `str=1.0` "automation flag", **hard** (`docs/contracts/scoring.md`, "Hard evidence"); it outranks every rule below, so it is the module's one item.
  - `mem` present (only Chromium has `deviceMemory`) behind an iOS, Firefox or Safari UA -> bot `str=1.0` "a browser engine the claimed device cannot run", **hard**.
  - `mem` present and `gl` null -> bot `str=0.5` "no graphics card" (the network is scored by `asn_geo_rdns`, not here).
  1. mobile UA, desktop GPU and not a mobile GPU -> bot `str=0.7` "mobile agent with a desktop GPU".
  2. mobile UA and `x86` -> bot `str=0.5` "mobile agent on x86 floating point" (an ARM phone reads 127).
  3. software renderer -> bot `str=0.5` "software-rendered GPU" (needs no UA claim).
  4. desktop UA, mobile GPU, not a desktop GPU, renderer does not contain `apple` -> bot `str=0.4` "desktop agent with a mobile GPU" (Apple GPUs appear on Macs whose UA says Intel).
  5. `gl` is `null` and the UA claims a browser -> bot `str=0.2` "no WebGL".
  6. human `str=0.2`: mobile UA, `arm` and mobile GPU -> "hardware matches the claimed mobile device"; desktop UA, `x86`, desktop GPU and not software -> "hardware matches the claimed desktop".
  7. otherwise `str=0.0`, human, "hardware measured".
- `val`: `{ "nan", "renderer", "vendor", "gl_null" (bool), "c16", "c64", "c256", "c1024" (ns per hop), "r1024_16" (`c1024 / c16`, Nil unless both usable and `c16 > 0`), "cores", "touch", "mem", "ms", "dev" (device class word), "wd" (bool) }`; missing fields are `Nil`. The timings, `cores`, `touch` and `mem` are datapoints for later and take part in no rule.
- With weight 0.4 the strongest item is 0.28 nats, under the 0.5 cap: one module cannot reach the strict `high` threshold alone.
- Known limit (module doc comment): a bot that claims the hardware it really runs on passes. Service: `ms` is also a server-only key of `upload_vs_network`; the reserved-key check lets `hardware_probes.ms` (its own wall time) through, and nothing else.

## 12. `render_consistency` (probe; needs script; feeds `[Bot]`, weight 0.2, cap 0.2, silence `ignore`; NOT a human-credit module; inputs: `cli["render_consistency"]` = the client's payload `{page, worker, leak, ms}`). Contract: `docs/contracts/render-and-transport.md`, slice W.
Compares what the page and a dedicated same-origin Worker report about the WebGL stack and the browser. Stealth plugins rewrite the page's globals (the WebGL renderer string, `navigator`) and nothing else; a Worker is a fresh realm and reports the truth, while a real browser agrees with itself. `page` and `worker` are each `{renderer, vendor, plat, hc, lang, ua}` (any field may be absent; `renderer` and `vendor` are the WebGL strings, `plat` is `navigator.platform`, `hc` is `hardwareConcurrency`, `lang` is `navigator.language`, `ua` is `navigator.userAgent`); `worker` is `null` when the Worker or its WebGL was unavailable, failed or did not answer within 400 ms, and the key is absent when it was not attempted; `leak` is true when `WebGLRenderingContext.prototype.getParameter.call({}, 1)` throws an error whose first stack frame matches `/eval at|\[as \w+\]|Proxy|<computed>/` (Firefox and Safari stacks have no such frames and never match). Strings are compared on their first 200 characters, trimmed and case-insensitively, and only when both sides hold a non-empty string; numbers only when both are finite; anything else is absent.
- `cli` absent or not a map -> `NoAnswer`.
- One item, feed `Bot`: the strongest applicable rule (`str` in brackets):
  1. `renderer` differs (0.9) "WebGL renderer differs between the page and a worker".
  2. `vendor` differs (0.6) "WebGL vendor differs between the page and a worker".
  3. `plat` differs (0.7) "navigator.platform differs between the page and a worker".
  4. `leak` is `true` (0.5) "WebGL function is wrapped" (needs no worker).
  5. `hc`, `lang` or `ua` differs (0.3) "navigator values differ between the page and a worker".
  6. The worker is present, at least one field is comparable, and nothing above fired: human `str 0.0` "page and worker agree" (a datapoint only: the module is not in `human_credit_modules`, since agreement is what every honest browser shows).
  7. Otherwise (`worker` null, absent or with nothing comparable, and no leak) -> `NoAnswer`.
- `val`: `{ "page_renderer", "worker_renderer", "page_plat", "worker_plat", "page_hc", "worker_hc", "leak" (bool), "worker" (bool: the worker answered), "mismatch" (the rule that fired: `renderer`, `vendor`, `plat`, `leak` or `navigator`; Nil when none) }`; absent values are `Nil`. The other fields and `ms` are not copied into `val`.
- Weight and cap (0.2, 0.2, UNVERIFIED) are chosen against the guard's post-probe pass line (0.15 nats of bot evidence, `docs/contracts/scoring.md`): for a client that is otherwise clean but carries the faint `hardware_probes` item (+0.08), rules 1 (0.18), 2 (0.12), 3 (0.14) and 4 (0.10) each push the total past the line and so stop the pass, rule 5 (0.06) alone does not. Proven by `crates/detomate-modules/tests/engine.rs`. One module's strongest item (0.18 nats) cannot reach any `high` threshold alone.
- Known false-positive risk (module doc comment; not suppressed by guessing): privacy modes that spoof `navigator` values in only some realms (Firefox `resistFingerprinting`, Brave farbling). That is why rule 5 is weak and rules 1-3 compare the WebGL strings and the platform string, which those modes leave consistent. Known limit: a tool that also patches the Worker realm, or a patched browser build, passes. Every rule is UNVERIFIED on real hardware (the evidence is from a software-only machine); the prod instance records it (`record`), the guard scores it (`on`).
- Service: the payload keeps `page`, `worker`, `leak`, `ms`; inside `page` and `worker` only the six fields above (`crates/detomate-service/src/payload.rs`). `render_consistency.ms` (its own wall time) is let through the reserved-key check like `hardware_probes.ms`.

## 13. `gl_signature` (probe; needs script; feeds `[Bot]`, weight 0.4, cap 0.6, silence `ignore`; NOT a human-credit module; inputs: `cli["gl_signature"]` = `{r, page, worker, asked}`). Contract: `docs/contracts/randomness.md`, sections 5 and 6.
Per-visit randomness: the server asks each visit for 8 of 25 WebGL parameters and 2 of 64 shader scenes (`asked`, injected by the service); the client answers on the page and in a Worker. Default mode `record`.
- `cli` absent, not a map, or no asked `g` reading answered by the page -> `NoAnswer`.
- One item, feed `Bot`, the strongest applicable rule:
  1. An asked index read by both realms with different values (0.5) "WebGL readings differ between the page and a worker".
  2. At least 5 answered eligible readings (the SwiftShader table, contract 4b, in code and checked against the document by a test) ALL equal to the table: `r` names a software renderer -> human `str 0.0` "software renderer, as it says"; `r` empty or absent (0.5) "its WebGL limits are a software renderer's and it gave no renderer"; otherwise (0.6) "claims a hardware GPU but its WebGL limits are a software renderer's".
  3. Otherwise human `str 0.0` "WebGL readings measured" (a datapoint, no credit).
- `val`: `{r, n, m, mm, asked_g, asked_s, g, s, ws}` (page parameters, page scene hashes, worker scene hashes: the record keeps them to build references later).
- UNVERIFIED on real GPUs; hence the 5-reading minimum and `record`.

## Tests every module must have (real failure modes only)
A module-level table test per rule above (each finding fires at its stated strength; boundary values on both sides), `Neutral`/`CouldNotAsk`/`NoAnswer` cases, human-direction case, all output passes `validate_output` against its own `decl()` (and `validate_decl`), and a no-panic test over hostile input (NaN, inf, i64::MIN/MAX, empty and 64 KiB strings, wrong-typed `cli` fields, `cli` not a map).
