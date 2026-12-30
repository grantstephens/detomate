# Detomate implementation plan

Source of truth for *what* and *why*: `docs/design.md`. This file is *how* and *in what order*.
Scope of the first build (per design): Rust core, passive stage, small PoW, record mode, a handful of cheap native modules, widget + service form. Heavy stage, throughput, UDP, WASM custom modules, FFI wrappers come later.

## Working rules (context/token aware)

1. **Contracts first.** Every milestone starts with a written contract (types, wire format, fixtures) in `docs/contracts/` or as compiled `proto` crate types. Implementers get the contract, not the whole design.
2. **Small slices, own files.** One subagent = one crate or one directory. No two agents edit the same file.
3. **Agents get slices of the design, not all 35 KB.** Cite `docs/design.md` section names in the task; they read only those.
4. **Research -> `docs/research/*.md`** (compact, ≤600 words each). Nobody re-researches; they read the file.
5. **Cheap models for mechanical work** (scaffolding, fixtures, boilerplate wrappers, docs tables). Strongest model for: scorer maths, funnel state machine, token/pass-note crypto, security review.
6. **Verify per slice** with `cargo check -p <crate>` / `cargo test -p <crate>`. Full workspace build/test only at milestone joins.
7. **Reviewer pass** (reviewer agent) on anything touching crypto, token verification, or the C ABI before the milestone closes.
8. Commit per milestone slice via the `commit` helper; never `git add -A`.

## Workspace layout

```
crates/
  detomate-proto     MessagePack types: ModuleDecl, ModuleInput, ModuleResult, Signals, Scores. Versioned. no_std-friendly.
  detomate-core      Scorer, module registry, funnel/state machine, config, reasons, stage-mix counters
  detomate-token     Challenge blob + pass note (HMAC/EdDSA, expiry, replay set), secret mgmt, Storage trait
  detomate-pow       Puzzle gen/verify (shared with browser WASM)
  detomate-modules   Native signal modules (feature-gated each)
  detomate-client    Browser half compiled to WASM (pow solver + probes)
  detomate-service   Standalone axum service: /check (forward-auth), /challenge, /verify, widget assets
  detomate-ffi       C ABI cdylib (handle + msgpack in/out)          [later]
  detomate-wasmhost  Custom WASM component host (wasmtime)            [later]
client/              Tiny JS loader + widget (<script>+<div>), interstitial page
conformance/         Fixed input -> expected output fixtures (msgpack + JSON mirror) + runner
demo/                Demo site with record mode                        [M5]
docs/                design, plan, contracts, research
```

## Milestones

### M0 – Foundation (now)
- Name check (2026-12-16): `detomate` is free on npm, crates.io, PyPI, GitHub (user/org/repos), Docker Hub, pkg.go.dev, and registry RDAP shows .com/.net/.org/.dev/.app/.io unregistered. Not yet claimed; premium/reserved pricing unchecked. Sounds like "detonate" aloud.
- Repo, workspace skeleton, CI-less `cargo check` clean, licence placeholder (AGPL + exception text marked TODO-lawyer), name availability check (`npm view`, `cargo search`, PyPI, GitHub, domain).
- Research reports done: FCaptcha, Cap, ALTCHA, Anubis + papers (`docs/research/`). Remaining unread: Picasso.
- **Finding (Q7):** none cover our network/timing/hardware/proxy signals or the module architecture. Overlap is only JA4, datacenter ranges, headless tells, signed token. Cap's automation tells and FCaptcha's noisy-OR + dispositive-floor scoring are worth borrowing. Proceed; no rebuild risk.

### M1 – Contracts (done: proto crate, conformance crate, scoring contract)
- `detomate-proto`: MessagePack schema (short fixed field names, `v` field), `ModuleDecl` (name, version, needs, feeds, silence, default strength, cap), `ModuleResult` (value, direction, feed, strength, reason | NoOpinion), `Signals` (each field present/absent), `Scores` (bot, proxy, automation + reasons + verdict-version).
- Silence semantics encoded as enum: `Ignore | Mild | Strong`, plus distinct `CouldNotAsk`.
- Conformance fixture format + runner skeleton.
- **Decided (open Q1):** proxy is gated context, `L_auto = L_bot + k*max(0,L_proxy)*sigma(L_bot - b0)`, k=0.5, b0=0.5. Full contract and invariants in `docs/contracts/scoring.md`; pinned by `conformance/score/`. Constants tuned in M5.
- **Decision (open Q4):** Scorer is a trait from day one (cheap), default weighted-evidence; Storage trait with in-memory impl.

### M2 – Core engine (done: detomate-core, 13/13 fixtures)
- Registry + modes (Off/Record/On), requirement gating (module self-disables with reason), bounded strength, log-odds sum + squash, silence handling, reasons list.
- Funnel: thresholds + presets (relaxed/balanced/strict move only thresholds), entry rule (unknown -> middle start), no-backwards, no-script score cap, running stage-mix counters (atomic, no per-client state).
- Gate trait (let-in / redirect / refuse, declared cost, optional non-visual flag) + startup report.
- Verdict versioning stamped on every output.

### M3 – Tokens and PoW (done: detomate-pow, detomate-token; reviewed, lows fixed)
- Challenge blob (signed, 5 min TTL, carries stage + difficulty + nonce), replay set of hashed challenges deleted at expiry, pass note (band, iat, exp, hardware-class hash; no visitor ID), per-deployment secret via Storage, rotation.
- PoW: stage-2 small puzzle (SHA-256 leading-zeros baseline; measure hash rate), difficulty from score; verify cost O(1). Stage-3 memory-hard (argon2/scrypt-style) deferred.
- Algorithms: research in `docs/research/`. Signing key comes from Storage and is shared, never per-process (Anubis pitfall). CDN mode strips/ignores client-supplied forwarding headers unless from the trusted-proxy list (Anubis GHSA-6wcg-mqvh-fcvg).
- From research: replay set is an atomic insert-if-absent, recorded only after successful verify; every unsigned challenge field validated before use; bind answer to signals (`prefix:signalsHash:nonce`) so a solution can't be reused with other signals; price stage 2/3 in server-measured elapsed time (min-age floor) not just hash count; stage 3 candidate: HashWX-style per-block generated hash in WASM.
- Licence guard: ship JA4 (BSD-3) only; JA4H/T/L/S/X are FoxIO non-commercial, do not bundle. No static JA4 bot list; populate from observed traffic only.

### M4 – Cheap modules + client (modules done: six native modules, rules in docs/contracts/modules.md; client script and widget done)
Native modules, each default `Record` until M5 data:
1. `asn_geo_rdns` (passive; needs MaxMind/ip-to-asn db path config)
2. `tls_ua_coherence` (JA4 header or direct; modest weight)
3. `resource_fetch_coherence` (needs concrete rule: open Q5, propose window 0–10 s after HTML, expect CSS+JS+favicon pattern)
4. `hash_rate_vs_device` (needs UA -> device-class table, wide bands)
5. `clock_tz_consistency`
6. `hidden_url_timing`
Client: tiny loader (<5 KB) + WASM (pow + clock probes), widget + interstitial, signed pass note in hidden field / cookie, one-call verify.

### M5 – Service, demo, record mode (service + client + record mode done, `client/e2e.mjs` smoke passes; demo site in record mode done (`demo/run.sh`); bot-suite harness done (`demo/harness`: 8 browser stacks + 9 HTTP bots, `node run.mjs`, `node report.mjs`); first findings recorded below, human baseline and weights still to do)
- `detomate-service` forward-auth endpoint (allow / challenge / block) + CDN mode (trusted-proxy list + signed headers).
- Demo site, record mode (dev-only dump of raw signals + label), bot suites harness (browsers benchmark, rebrowser detector, WSC stealth benchmark).
- Output: default weights toward 1/100 humans to heavy, 1/10,000 to gate.

### M5 findings from the first harness run (282 record lines, 17 scenarios x 6, loopback only)
- Stock and stealth automation (playwright, puppeteer, +stealth, rebrowser, patchright) is indistinguishable from the machine's own browser on every current module: clocks consistent, hidden request script-initiated, hash rate fits. No module reads the `HeadlessChrome` UA (`ua.headless` exists but is unused).
- `hash_rate_vs_device` desktop band is wrong: real hardware measured 0.7-1.4 MH/s in the WASM solver against a guessed 1.0 MH/s lower edge, so it fires "slower than claimed" on genuine runs (17-67% per stack). Recalibrate to ~2e5 lower edge.
- The 5 ms unknown-RTT floor in `hidden_url_timing` fires on loopback image fetches (4-5 ms); harmless over a real network but worth a floor tied to measured RTT.
- With all modules ON at default weights nothing reaches `high` under any preset; every bot lands in the probe band. The cost layer (PoW) is what bites, as the design says. Native solvers that pay the puzzle pass.
- Needs real human traffic before any weight is trusted; the harness gives only the bot side.

### M5 follow-ups done
- Calibration fixes from the first harness run (commit 5e30ffc): UA-only findings no longer need a JA4, `HeadlessChrome` is flagged (0.6), desktop hash-rate lower edge 2e5, unknown-RTT floor 2 ms. After the fix stock Playwright/Puppeteer headless is flagged; stealth stacks and a spoofed UA still look human on every module.
- ASN database wired into the demo (`demo/data/ip2asn-combined.tsv`, gitignored, free iptoasn.com data). `X-Demo-Ip` lets the harness pose as another address; Google/Amazon/Cloudflare read as hosting. The description heuristics are crude (Fastly reads as neutral, residential ISPs mostly read as Unknown).
- Human baseline tooling: `/__demo/human` (desktop/phone/tablet labels), `HOST=0.0.0.0` for LAN devices, per-client label memory so cookie-less widget calls are labelled. Real human sessions still have to be collected by people.

### First human sessions (4 loads: desktop Linux Chrome, Android Firefox; public demo over a tunnel)
- All four human loads read human on every module that had an opinion (hash rate fits, clocks consistent, timezone matches, hidden request script-initiated). Projected at balanced/strict thresholds all sit in the probe band, none at `high`; at relaxed one desktop load and both phone loads fall below `low`.
- Bug found: one desktop load got `hidden_url_timing` "no answer" (a Mild silence, 0.3 nats toward bot). The hidden hit and the answer travel on different connections and can arrive in either order over a tunnel. Fixed: the answer endpoint waits up to `service.hidden_grace_ms` (default 1000) for the hit, and the hash-rate bracket uses the arrival time of the answer.
- ASN classifier misses: a UK residential ISP read `business` ("Ltd"). The phone's address is announced by a mobile virtual operator's AS (PeeringDB lists it under an Austrian operator). The user is on that operator (an MVNO, UK service running on a UK radio network, hence "EE as far as I know"), and RIPE agrees the address is British: the /21 `198.18.48.0/21` is registered as `MASSRESPONSE-GB`, country GB, geolocated GB. So the address is a UK range of an Austrian-registered ASN. The iptoasn `cc` column is the ASN's registration country (AT), not the address's, so `Signals.cc` was wrong here. The tunnel was not distorting anything (`/__demo/whoami` showed a public Funnel request with the real client address). Both "GmbH" (business) and the ISP's "Ltd" rows read `business`, so `asn_geo_rdns` stayed silent. Needed: (1) per-prefix country from RIR delegation data (or a geo database) instead of the ASN country, (2) ASN type from PeeringDB `info_type`, (3) per-prefix datacenter/VPN lists. My earlier guesses (VPN exit, then Austrian mobile carrier) were both wrong.
- Sample is far too small for any rate (4 loads). Need dozens, across devices and networks.

### Network data layers (done)
- `Vpn` network class (proxy evidence only, no bot item) plus three optional layers composed in `asn::LayeredDb`: `geo` (DB-IP Lite country CSV, RIR delegation files as fallback), `asn_types` (PeeringDB `info_type`), `prefixes` (cloud/datacenter and VPN CIDR lists). First match wins: hosting prefix, VPN prefix, PeeringDB class, keyword guess. Country comes only from `geo`; the iptoasn country is never used.
- RIR delegation files alone were not enough: they list each LIR's allocation, so the operator's UK range still read AT. DB-IP Lite (assignment-level) reads GB. Both ship in `demo/data/geo`.
- Checked live: the mobile range reads residential/GB, the home ISP residential/GB, AWS/Google/Cloudflare hosting. Amazon is `Enterprise` in PeeringDB and is only caught by its published prefixes, which is why the layers are combined.
- Opt-in real-data test: `cargo test -p detomate-service --test realdata` (skips without `demo/data`; run `demo/data/fetch.sh` first). X4BNet lists have no licence: fetched with `--with-x4bnet` for private testing only, never bundled. DB-IP Lite is CC BY 4.0: credit it wherever it ships.
- Still open: PeeringDB covers ~36k ASNs, so small ISPs still fall through to the keyword guess; the timezone check still compares continents, not countries (now that `cc` is trustworthy a country-level check is possible but must tolerate roaming and MVNOs); X4BNet's datacenter list marks Google Public DNS (8.8.8.0/24) as hosting, which is harmless for visitors but shows lists are not curated.

### M6+ (deferred)
Stage 3 heavy + throughput, hardware probes, UDP, FFI + Go wrapper, WASM custom modules, pluggable storage (Redis), pass-note head start.

## Open questions -> owner/phase

| # | Question | Resolve in |
|---|---|---|
| 1 | proxy->bot formula | M1 prototype, M5 tune |
| 2 | default weights | M5 |
| 3 | shared client/core WASM code | M3 (pow crate shared) |
| 4 | scorer plug / storage | M1 (decided: traits) |
| 5 | resource-fetch rule | M4 |
| 6 | GPU/Picasso papers | GPU paper read: pilot only, keep record-only. Picasso still unread, low priority |
| 7 | FCaptcha / Cap overlap | done: no rebuild risk, see docs/research |
| 8 | stage time budgets | M4 |
| 9 | pass-note hash features | M6 |
| 10 | stage-1 skip-to-gate default | M2 (default: require stage-2 evidence) |

## Delegation map

| Work | Agent | Notes |
|---|---|---|
| Prior-art research | scout (small model) | done in parallel, writes nothing; I save reports |
| Workspace scaffold, Cargo.toml, boilerplate | sonic / small | mechanical |
| proto + scorer + funnel | task (strong) | math-heavy; property tests |
| tokens/pow | task (strong) + reviewer | crypto |
| native modules | one task per module, small/medium | each owns one file |
| client JS/WASM | task | owns `client/` + `detomate-client` |
| conformance fixtures | sonic | generated from the proto types |
| review | reviewer | per milestone, tokens/FFI |

### Threshold analysis (25 human probe loads, 84 bot probe loads from a fresh 17-scenario x2 run; `node report.mjs --home-asn 64501,64500`)
- Reframe: "no human gets under `low` at balanced/strict" is by design, not a calibration bug. Nobody skips the probe on weak evidence; the human cost is one light PoW.
- UK mobile humans (9 loads) project at exactly 0.415. So do spoofed-UA Playwright, puppeteer-stealth, playwright-extra-stealth and the fast/hidden-header/throttled native solvers (they run real Chrome on real hardware, so hash rate, clocks and hidden request all read human). Moving `low` cannot separate them: at 0.42-0.45, 91% of home humans skip the probe and so do 43-48% of bots.
- Scaling human evidence x2 or x3 does the same only worse: 90% of bots drop below 0.40. The human-direction items are cheap for a competent bot to produce, so they must stay small and must not alone clear a client past stage 1.
- The only things moving a bot off 0.415 today are the headless UA (0.474), a missing hidden request (0.574) and a slow hash (0.600). The bot run was from loopback, so no ASN/hosting evidence; from a datacenter every bot picks up +0.8/+0.6 on the proxy feed. That comparison still needs a run through the tailnet path with `X-Demo-Ip` set to hosting addresses.
- 13 of 22 phone loads and 1 of 3 desktop loads were off the home networks. 12 of those 14 reported `Africa/Johannesburg` as their timezone, matching the VPN exit's country, so the timezone check stays silent for them. Only the two loads on the Fastly exit with London time tripped it. A ZA "mobile" ASN (327991) gave human credit to a VPN exit.
- Decision: keep presets as they are; do not raise human weights or `low`. The calibration work that matters is new bot-side signals (M4 modules against real TLS/JA4 on a real path), not the human thresholds.

### Bot suite from a hosting address (Amazon 3.5.140.2, 44 probe loads; `DEMO_FORCE_IP=3.5.140.2 DEMO_LABEL_SUFFIX=-dc PORT=8081 node demo/proxy.mjs`, then `node run.mjs --base http://127.0.0.1:8081`)
- The hosting address adds about +0.11 to the auto score of every bot (stealth 0.415 -> 0.527, headless 0.474 -> 0.589, no-hidden-request 0.574 -> 0.688, naive solver 0.600 -> 0.764). By design the proxy feed only leaks into `auto` through `K * proxy * sigma(L_bot - B0)`; the proxy score itself is the separate output.
- Nothing reaches `high` at balanced or relaxed; only the naive solver reaches strict's 0.7. The stealth stacks sit at 0.527.
- A human on a VPN or hosting exit (human-phone-away, median 0.522) is indistinguishable from a stealth bot on AWS (0.527) at this layer. The score cannot separate them; the PoW cost and gate choice have to. A hosting address is a reason to raise the cost, not a verdict.
- Tooling: `report.mjs --ends -dc` / `--not-ends -dc` splits the two runs.

### Correction to the threshold analysis (the "by design" conclusion above is wrong)
- Probe-stage lines are scores *after* the client paid the probe. "Below `low`" there means let in after paying, not "skip the probe" (the report text said the latter; fixed). Passive-stage scores never fall below `low` for anyone (only the ASN module speaks), so nobody skips the probe at any threshold tried.
- `Funnel::decide` applies the same `low` at every stage, and the service has no heavy stage: `Heavy` goes to the cheapest gate (`flow.rs` `resolve`). A clean human after the probe projects at 0.415 against balanced `low` 0.40, so with modules On every human would go Heavy -> gate, and the default gate refuses. Presets and weights are therefore NOT fine as they stand: the human floor sits above `low`.
- The design says "a bot that happily pays simply pays", so letting a clean-looking client in after the probe is consistent with it. Price (difficulty from auto) is the lever for stealth bots, and the stealth bots and UK home humans being identical at 0.415 is acceptable on that reading.
- Open: how to bring the post-probe human floor under `low` (scale human evidence, raise `low` for the Probe stage, or a per-stage `low`), then gate selection for the proxy-looking clients that stay above it.

### Post-probe pass line (fix for the above; commit follows this note)
- `Config::probe_margin` (default 0.07, `engine.probe_margin` in the service config): from the probe stage on a client passes below `low + margin`; passive still uses `low`. Contract: `docs/contracts/scoring.md`.
- Projected effect on the recorded loads (`report.mjs`, section 4 now uses the new line): UK home phone 100% let in after the probe at every preset; home desktop 50% (the rest is the 0.522 load); away phone 31-46%; bots from loopback: stealth browsers, spoofed UA and native solvers get in (they paid; price is their lever), headless UA and the naive solver do not at balanced/strict; every bot from a hosting address goes to heavy/gate at every preset.
- Cost to know about: VPN or hosting-exit humans mostly do not clear it (62% of away loads at balanced) and reach heavy/gate. That is the proxy-looking group the next step has to treat gently.
- Not built: gate choice by proxy score and a stronger price for proxy-looking clients. Difficulty already follows `auto` (hosting adds about +1 bit); a real step up needs the heavy stage (stage 3), which is not built, so today those clients hit the cheapest gate.

### Heavy stage built (contract: `docs/contracts/heavy-stage.md`)
- `sha256-romix` memory-hard puzzle (2^mem_log2 x 32 B, default 2 MiB, count 4, difficulty from the stage-2 hash rate and `target_ms`), heavy challenge tokens, `POST P/api/heavy`, `[heavy]` config, evidence module `heavy_rate_vs_probe`, wasm `solve_heavy` plus loader/widget handling, demo solvers that speak it. Native cost: ~7 ms per eval at mem 16, so a heavy answer costs the server at most ~30 ms.
- Real Chromium through the demo: passive -> probe -> heavy -> in, recorded as a `heavy` line.
- Stage-2 hash rate is the noisy side: across 40 browser loads the heavy rate was steady at 1.8-3.1 MH/s while the probe read 0.6-1.7 MH/s, so `heavy/probe` ran 1.3-3.8 and three honest loads would have been flagged at the first threshold of 3.0. Band widened to 5.0. A better use of the heavy rate is against the claimed device class (as `hash_rate_vs_device` does); not done.
- Bots that only implement stage 2 (the four HTTP solvers) were stopped at heavy until the harness solvers learned it; that is the intended price effect. The 3 s target is not yet measured on a real phone.
- Still deferred: upload/throughput test (the design pairs it with heavy), hardware probes, heavy-rate vs device class.

### `heavy_rate_vs_device` (heavy rate against the claimed device class)
- New heavy-stage module, bands desktop `[1.5e5, 1e7]`, phone/tablet `[3e4, 8e6]` compressions/s, impossible at `>= 1e8` (catches a multi-threaded scan with no UA claim). Rate is injected by the service under the module's own name; contract in `docs/contracts/modules.md` section 8.
- It is wired and records, but on today's bots it separates nothing: real Chromium (stealth, spoofed UA, patchright) reads 1.8-2.8e6 and the Node `node:crypto` solvers read 2.7-3.6e5 (slower than WASM, per-call overhead), all inside the desktop band. Only an optimised native or multi-threaded solver (about 2e7 on this machine) lands above it. No phone data yet, so the phone band is a guess; first real phone readings should set it.

### First phone readings of the heavy stage (4 Android loads: Chrome 159 and Firefox 162, home wifi, mobile data, a CDN-hosted VPN exit)
- Heavy solve rate on phones: 1.3-2.1e6 compressions/s, the same range as the desktop Chromium. The phone band (`[3e4, 8e6]`) holds; nobody was flagged by `heavy_rate_vs_device`.
- The stage-2 rate on the same loads: 4.4e4 to 3.3e5, i.e. 4.6x, 6.9x and 14.3x below the heavy rate (and `hash_rate_vs_device` called two of them "slower than claimed device"). The stage-2 solve is short and includes worker start-up, so it under-reads. Two of the four loads were flagged bot by `heavy_rate_vs_probe` at the old 5.0 cutoff, one at full strength. That module is now human-evidence only (band 0.3-20, neutral outside).
- Consequence for price: heavy difficulty is sized from the stage-2 rate, so these phones got the minimum 1 bit (about 8 evals, under a second) instead of the 3 s target. Fix to try: size from `max(stage-2 rate, a per-device-class floor)`, so a slow-reading phone is not under-priced and a fast reader still gets more.
- One Chrome load (21:40, hps 4.4e4) recorded a probe line and no heavy line: the client either abandoned or failed at heavy. Not reproduced.
- Open: `hash_rate_vs_device` (stage 2) has the same noise and should probably stop accusing "slower than claimed".

### Device-floor sizing and the stage-2 "slower" check demoted
- Heavy difficulty is sized from `max(stage-2 rate, floor)`; floors `[heavy] floor_hps_desktop = 1.0e6`, `floor_hps_mobile = 6.0e5` by the UA's device class (none for an unknown claim; 0 disables). A fast stage-2 reading still gets a harder puzzle. Real Chromium on this machine (heavy rate 2.6-3.0e6, demo `target_ms` 1500) took 0.75-1.0 s from probe to heavy answer.
- `hash_rate_vs_device` no longer accuses below the band (neutral); only a rate above the band accuses. Heavy-rate `heavy_rate_vs_device` keeps its below-band 0.2 because the heavy rate is measured over seconds and is stable.
- Not measured: how long heavy takes on the phones with the floor. Floors are below the slowest loads seen (desktop 1.8e6, phones 1.3e6), so a phone should take roughly `target_ms * (its rate / floor)^-1`, i.e. faster than target, not slower.

### Heavy stage, phone loads and bots from a hosting address (report now reads heavy-stage lines)
- Phones (Chrome, Firefox; home wifi and VPN exit): probe-to-heavy 0.6-1.1 s, heavy rate 1.4-2.5e6, heavy/probe ratio 2.5-13.3 (all human credit under the 0-20 band), no refusals logged. At the demo's `target_ms = 1500` the phone floor (6e5) sizes to the 1-bit minimum, so the floor changes nothing in the demo; it matters at the default 3000 ms.
- Bots from a hosting address (Amazon 3.5.140.2, n=2 per scenario, 4 loads for browsers): after heavy, stealth and spoofed-UA browsers are under the pass line at every preset, headless browsers at relaxed and balanced; the native solvers stay in the probe band and go to the gate. The heavy stage gives human credit to anyone who solves it, and it costs about a second, so a hosting address no longer costs a stealth browser anything beyond that second.
- Not yet done: scale the heavy price with the proxy score (hosting or VPN gets a bigger puzzle). That was the chosen treatment for proxy-looking clients; it needs the proxy score passed from `answer` into `issue_heavy`.

### Proxy-scaled heavy puzzle
- Heavy bits = base (from `max(stage-2 rate, device floor)`) + `round(proxy_bits_per_nat * max(0, logit(proxy)))`, capped by `proxy_max_extra_bits` (default 3.0 per nat, at most 4) and `max_bits`. Each bit doubles the work. Contract: `docs/contracts/heavy-stage.md`; test `a_proxy_looking_client_gets_a_bigger_heavy_puzzle`.
- Only has an effect where the network module is on: record mode scores nothing, so the public demo (all record) does not show it. Checked separately with a temporary service (asn_geo_rdns on, 3000 ms target) and two loopback proxies posing as 198.18.48.x and 3.5.140.2, real Chromium, 3 loads each: probe-to-heavy answer 1.1/2.3/1.2 s (mean 1.5) for the home address, 1.8/5.4/1.9 s (mean 3.0) for the hosting one. Hosting reads proxy 0.618 = 0.48 nats = +1 bit = 2x work; the spread is the geometric variance of a count-4 puzzle.
- Tuning: the default doubles a hosting address's price. 6 per nat makes it 8x, but a VPN human is indistinguishable from a hosting bot here and would pay the same (about 10 s on a 3 s target).

### Upload probe spike (demo proxy `/__demo/up`, 15 loads: phone wifi/mobile/mobile+VPN, laptop wifi/wifi+VPN)
- Wifi (phone and laptop, with and without VPN): every run plateaus at 19-23 Mbit/s at 512 KB and 1 MB, parallel 4 x 256 KB the same. Server-side body timing agrees (26-27 Mbit/s). A fixed ceiling across devices and VPN means the path to this machine (the tunnel, home uplink) is the limit, so this setup cannot see a client line above about 22 Mbit/s and cannot test "datacenter upload is symmetric and fast".
- Mobile: 0.3-3.2 Mbit/s, very uneven between sizes, jitter 36-147 ms, RTT 94-123 ms. Mobile + Fastly VPN: 0.2-1.6 Mbit/s, jitter 75-156 ms, RTT 540-660 ms.
- Laptop with VPN: RTT 111-113 ms against 36-48 ms direct, same throughput plateau.
- So it separates a network class (wifi vs mobile) and an RTT shift for VPNs, not bots from humans: ASN class already says mobile/residential/hosting, and a residential-proxy bot is limited by the exit line, so it reads like that line. Value left: bandwidth cost per pass, and the RTT/jitter that comes free with it.
- The probe in demo/proxy.mjs is throwaway; nothing in the funnel uses it.

### Latency pings and upload test built (contract: `docs/contracts/latency-upload.md`)
- Stage 2: up to 6 sequential pings (1200 ms budget) before the hidden request; the server records ping arrival times and derives `srv_rtts` (gaps between arrivals, on the service clock, which the client cannot shrink); module `latency_probe` carries client and server RTT min/median/jitter.
- Heavy stage: `up` in the heavy `Next`, a `POST P/api/up/<load>` that streams and times the body on the service clock (default 512 KiB, `[heavy] upload_bytes`, 0 disables), uploaded concurrently with the worker solve; module `upload_vs_network` carries bytes, server ms/Mbit/s, client ms/Mbit/s and the ASN class.
- Both modules emit `str = 0.0` evidence with the measurement in `val`: every load is a datapoint, no score moves until a rule is added from data. `ms = 0` (body inside one 1 ms tick) is kept as a datapoint with no rate. Report prints both per label.
- Caught on the real browser run, not by the module unit tests: both modules first read `cli["<module>"]["..."]` although the engine already hands a module its own payload, so every load recorded "no answer". Route-level tests now assert the reason carries a real `val`.
- Public demo caveat unchanged: the upload measures the path to this machine, which capped at about 22 Mbit/s in the spike.

### Time-boxed upload
- Was: one 512 KiB body, heavy waited for all of it (0.7 Mbit/s VPN: 6.3 s of upload, about 9 s probe-to-heavy). Now: chunks of 32, 64, 128, 256, 256 KiB sent one after another, each shrunk to fit `budget_ms` (default 1500, `[heavy] upload_budget_ms`) at the rate measured on the previous chunk; stops under 16 KiB left; at most 16 chunks and `upload_bytes` in total. The server times each chunk from its headers to its last body byte and sums them, so idle gaps and per-request round trips are not counted.
- Timing from the first body byte (first version) counted a small body's first read for free and overstated the rate; starting at the headers fixes the bias.
- Real Chromium with CDP throttling (latency 100 ms): 0.7 Mbit/s ceiling sent 96 KB in 1.35 s (server rate 1.05 Mbit/s); 2.4 Mbit/s sent about 320 KB in 1.5 s (server 2.95); 24 Mbit/s sent the full 512 KiB in 0.73 s (server 28). The emulation is not exact on the wire, so the server rate reads 1.2-1.5x the ceiling; the order is right. Client-side rates read much lower (5.7 vs 24 Mbit/s) because each chunk pays a round trip: use the server rate.

### First phone readings of the time-boxed upload (4 Android loads) and the overshoot fix
- Wifi (Firefox): RTT 51/55 ms, jitter 4, full 512 KiB in 5 chunks, server rate 30.8 Mbit/s, probe-to-heavy 0.5 s. VPN (Fastly, hosting): RTT 251/260, jitter 5, 167 KB in 3 chunks, 3.8 Mbit/s, 1.7 s. Mobile Firefox: RTT 105/203, jitter 182, 244 KB in 4 chunks, 1.9 Mbit/s, 1.8 s. Mobile Chrome: RTT 83/122, jitter 35, 208 KB in 3 chunks, 0.5 Mbit/s.
- The Chrome mobile load overran: upload 3.75 s against a 1.5 s budget, probe-to-heavy 3.9 s (a chunk sized from the previous chunk's rate met a slower link). Fixed in the loader: later chunks use half the time left at the measured rate, and each chunk fetch aborts at `left + 400 ms`; an aborted chunk ends the loop and never fails the stage. The demo proxy now closes the upstream request when the client aborts mid-body, so the service records what arrived.
- Throttled Chromium (CDP) after the fix: 0.16 Mbit/s with 300 ms latency: probe-to-heavy 2.2-2.3 s (first chunk aborted, 32 KB recorded); 0.7 Mbit/s with 150 ms: 1.2 s; 24 Mbit/s with 20 ms: 0.5 s, full size.

### Bot suite from a hosting address: latency and upload datapoints (3 runs per scenario, same machine as the service)
- Browser bots (8 stacks, 6 lines each): server RTT min 3-4 ms, jitter 1-2.5 ms, full 512 KiB in 5 chunks at the 1 ms clock floor (about 4.2 Gbit/s). Humans on the phone: RTT 51 ms (wifi), 80-105 ms (mobile), 250-460 ms (VPN); upload at most 31 Mbit/s and as little as 32-250 KB sent on slow links.
- The HTTP solvers and the no-script bots record neither datapoint: they implement stage 2 and heavy but no pings and no upload. A client that answers the probe with a script-capable solution and sends no pings is a cheap tell today, and trivial to remove (the loader's ping loop is a few lines).
- Not a fair human-vs-bot comparison: the bots run on the machine that serves them, so RTT and upload reflect loopback, not a datacenter. A real remote hosting vantage point is needed before any rule on RTT or upload is written.

### Bot from a real datacenter address (Cloudflare Worker, 7 runs; `demo/harness/worker/{vantage,drive}.mjs`)
- A Worker on the free plan may use about 10 ms of CPU, so it cannot solve the puzzles (error 1102 on the first attempt). The bot is split: the Worker does every request from Cloudflare's network (assets, hidden hit, 6 pings, answers, time-boxed upload), and `drive.mjs` on this machine solves the stage-2 and heavy puzzles natively and hands the nonces back. The hash-rate and heavy-rate readings for these loads include the round trips through the driver and are not usable; the latency and upload readings are.
- The service saw ASN 13335 (Cloudflare, class hosting). Server RTT min 25-28 ms (median 26-28), jitter 0.5-4 ms (one 47 ms outlier from a 120-136 ms ping spike that hit 2 of the 7 runs), full 512 KiB in 5 chunks, server-timed 50-82 ms = 51-84 Mbit/s.
- Against the phone loads: wifi RTT 48-55 ms and 19-31 Mbit/s; mobile 80-105 ms and 0.5-4; VPN 250-460 ms and 0.7-4. The datacenter bot is faster on both, but a fixed-line human on the home network could read similar RTT; we have no such human data and only wifi/mobile/VPN ones.
- Deleted the throwaway Worker afterwards (Personal account, name `detomate-vantage`, workers.dev). Deploy notes are in the header of `vantage.mjs`; the Worker was deployed through the Cloudflare API with the target and a random key as plain-text bindings.

### Wired fixed-line client (a wired machine on the LAN, 4 runs; `demo/harness/lan/run.mjs`)
- The container has no Node and no reason to get one, so a temporary Node 22 tarball was unpacked into its /tmp (no packages installed), the bot (`lan/run.mjs`, the Worker bot made runnable anywhere) was pushed over `pct exec`, run against the public funnel URL, and /tmp/dtm removed afterwards.
- Server view: a residential ASN, RTT min 33-34 ms, jitter 0.4-3.4 ms, full 512 KiB in 5 chunks at 16-37 Mbit/s (server-timed).
- Three vantages side by side: wired home line 33-34 ms and 16-37 Mbit/s; phone on home wifi 48-55 ms and 19-31 Mbit/s; Cloudflare Worker (datacenter, Manchester) 25-28 ms and 51-84 Mbit/s. Wifi adds about 15-20 ms of RTT and nothing to upload (the home line is the limit, about 30 Mbit/s up); the datacenter is only about 7 ms closer than the wired home line but 2-3x faster on upload.
- So far upload separates the datacenter from this residential line and RTT does not; both are single-site observations (one home line, one Worker colo) and neither says anything about other residential lines or farther datacenters.

### First rules for latency and upload (small, human-direction, residential/mobile classes only)
- `latency_probe`: `str 0.3` when the address is residential or mobile, at least 3 server-measured round trips, and the minimum is 15-150 ms. `upload_vs_network`: `str 0.3` when residential or mobile, at least 64 KiB over at least 25 ms, and the server-timed rate is 0.3-45 Mbit/s. Weight 0.4 each, so 0.12 nats each on the proxy feed. Everything else keeps `str 0.0` and still carries its measurement.
- Replayed over every recorded load (circular: the bands were read off these same loads): phones on residential/mobile addresses 10/10 latency and 9/10 upload (the miss sent only 51 KB); wired home 4/4 and 4/4; the Worker, the VPN loads (hosting class) and all harness bots 0.
- By the scoring contract human-like evidence on the proxy feed cannot lower `auto`: these rules only lower the reported proxy score. They do not change who is let in, and the proxy-scaled heavy price is already zero below a proxy score of 0.5. To affect `auto` the evidence would have to sit on the bot feed, which these measurements do not justify.
- The upload upper edge (45) is the home line this demo's server sits behind, not a general fact; a server in a datacenter must recalibrate it from its own clients.

### Hardware probes (contract: `docs/contracts/hardware-probes.md`)
- Client: after the latency pings and before `s0`, about 30 ms in headless Chromium (60 ms hard stop): runtime-computed NaN sign byte, WebGL renderer/vendor (context released), pointer chase over 16/64/256/1024 KiB, `hardwareConcurrency`/`maxTouchPoints`/`deviceMemory`. Module `hardware_probes` (record in the demo; weight 0.4, cap 0.5) judges claim-vs-hardware mismatches only: mobile UA with a desktop GPU 0.7, mobile UA on x86 floating point 0.5, software renderer 0.5, desktop UA with a mobile GPU 0.4, no WebGL 0.2, and 0.2 human when the hardware agrees with the claim. No timing or fixed-speed rule.
- Real-browser check found two things the unit tests could not: the chase reported nanoseconds 100x too small (a `Math.round(x)/100` where `Math.round(x*100)/100` was meant; now pinned by a test), and the service rejected every real load because `ms`, a server-only key of the upload module, is also a top-level key of the payload; only `hardware_probes.ms` is allowed through now.
- First readings, headless Chromium stacks (x86, 5 stacks): 4 of 5 read a SwiftShader renderer (`software-rendered GPU`); `puppeteer-stealth` reports `Intel Iris OpenGL Engine` (the stealth plugin overrides the WebGL strings) and so earns the human "hardware matches" item. NaN byte 255 everywhere (x86). Chase 2.2-5 ns at 16-256 KiB and 9-11 ns at 1 MiB. `puppeteer-stealth` reports 4 cores on a 6-core machine (spoofed `hardwareConcurrency`).
- Follow-ups visible in this data, not built: a macOS-style renderer string next to a Windows user agent (ANGLE strings are expected there); `cores` against measured parallelism; ARM/Android readings from the phone.
- Also made the upload-chunk shrink test tolerate timer slack (it failed once in four runs by 80 bytes).

### Live site (detomate.hub13.xyz, record mode on its own visitors) - first findings, 2026-12-17
- Deployed as two ghcr images behind NPM and Cloudflare (v0.1.0 to v0.1.3). Reading its data: `node demo/harness/live.mjs <record dir> [--drop-ua <your test traffic>] [--list]`; buckets lines into human, bot-ish, browser and infrastructure.
- Cloudflare infrastructure shows up as visitors: its Early Hints fetcher (`requestSource earlyHintsCache`/`edgeWorkerFetch`) requests pages with no user agent from AS13335/AS132892, and each is a "hosting, no UA" line. The zone setting cannot be turned off here, so these are excluded at analysis time (no UA AND one of those ASNs); a UA-less client from any other network stays in as a bot-ish visitor.
- Four bugs found by watching real loads, all fixed: the stack network was a 192.168 range outside the trusted list so `trusted_proxies` (172.16/12) never matched and no visitor address was believed (now all private ranges, pinned by a test that loads the shipped config); the 12-hour measured stamp was written when the widget started, so a visitor who clicked on within a couple of seconds lost the measurement (now written on completion, 3 starts/hour); Cloudflare Speed Brain prefetches were recorded as page views (the mirror now skips `Sec-Purpose: prefetch|prerender`); and the image's wasm was broken by Debian's binaryen 111 (pinned binaryen 132).
- Firefox on Android is skipped as opted out (Sec-GPC or DNT is sent by default there), by design: the site never measures those, so Firefox mobile is absent from the live data.
- Real address chain confirmed: a phone on mobile data reads residential GB, a home line reads residential GB, an AWS crawler reads AS14618 hosting US.
- Data so far is tiny and mostly our own test traffic: 1 passive-only human phone session, 1 AWS "Mozilla/5.0 (compatible)" crawler. No probe or heavy lines from a real visitor yet.
- **Upload timing is lost behind NPM (found 2026-12-17).** A 128 KiB body dribbled out over about 1.2 s read 1192 ms at the service when sent straight to the site container, but 1 ms through NPM (with and without Cloudflare in front). NPM buffers request bodies unless its host has the `/__detomate/api/up/` Advanced block (`deploy/README.md`). Every server-side `upload_vs_network` reading from the live site until that is fixed is meaningless (ms about 0, mbps absurd); the client-side figure is the only usable one. A real phone line shows it: `ms 0.0, mbps null, cli_ms 1315`. Probe: `demo/harness/lan/upload-path.mjs` (3 runs: site, NPM via `--npm-ip`, Cloudflare). After adding the Advanced block in NPM: site 1194 ms, NPM 1192 ms (fixed), Cloudflare 19 ms. **Cloudflare buffers request bodies.** Behind it the server-side upload `ms` is not the visitor's upload speed, whatever else is fixed; only `cli_ms` (client-reported, unverified) reflects the line. **Fixed in v0.1.4 by chunk spacing** (`docs/contracts/latency-upload.md` 2b): the service records each chunk's start and end on its own clock and adds `ms_adj = sum(body_ms + max(0, gap - rtt))`, with `rtt` the smallest server-measured ping gap, plus the raw `detail` rows `[bytes, body_ms, gap_ms]` and a `buffered` flag. Checked end to end with `demo/harness/lan/buffer-proxy.mjs` (a request-buffering proxy standing in for Cloudflare) and real Chromium, five chunks per run: direct at 2 Mbit/s `ms` 921, `ms_adj` 1270 (1.97 Mbit/s, truth 1248 ms); behind the buffering proxy `ms` 1, `ms_adj` 1313 (1.90 Mbit/s, `buffered` true; the proxy's 3 ms per-request cost is not corrected). One 128 KiB body dribbled over 1.2 s: direct `ms` 1193 / `ms_adj` 1195; buffered `ms` 0 / `ms_adj` 1198. The per-chunk series (`rate_first`, `rate_last`, `rate_min`, `rate_max`) is new data in its own right: the ramp and stability of a link through the test. Known inflation (not corrected): the client's turnaround between chunks and a proxy's per-request forwarding time. `RATE_BAND` in the module was read off unbuffered paths and is still UNVERIFIED on corrected figures.
- **First automated visitor with a full record (2026-12-17 13:12 UTC): Google PageSpeed/Lighthouse-style Chrome 136 from AS15169**, once as `moto g power (2022)` Android and once as a Mac. Passive: hosting network (bot 0.8 + 0.6). Probe/heavy: `hardware_probes` caught it ("mobile agent on x86 floating point", bot 0.5; SwiftShader renderer under an Android UA); `resource_fetch_coherence` "no sub-resources fetched" (bot 0.4). NOT caught: stage-2 hash rate 97k hps fits a phone (Lighthouse throttles the CPU to look like one), clocks and timezone consistent, hidden URL fetched by script, heavy/probe ratio 8.3 is inside the human band. So CPU-throttled emulation passes the hash-rate checks; the hardware probe is what carries detection here.
- Chunk-spacing on that run (through Cloudflare): `ms` 113 vs `ms_adj` 642 (`buffered`, rtt 44) = 6.5 Mbit/s corrected (client reported 4.4). Per-chunk rates of the small early chunks are noisy (`rate_max` 52, `rate_min` 2.3: a 32-65 KB chunk's gap minus rtt is a few ms on a 1 ms clock); use `rate_last` and `mbps_adj`, not the extremes.
- Testing gotcha, twice: a Chrome profile that ran the pre-v0.1.2 widget carries a `detomate-measured` stamp written at start-up, honoured for 12 h, so that browser never starts the widget again until site data is cleared or incognito is used (verified from Cloudflare: zero `/__detomate/` requests from it).
- **One-press calibration and Umami (v0.1.5).** `/calibrate/` now has one "Start calibration" button: it sets the `dlabel` from the detected device class and walks the tab through six pages and back by itself, waiting on the first page for the widget to finish (the abort-on-navigation loss). Opening the page alone never labels anyone, so a crawler following the link is not recorded as a person. The site also loads the owner's own Umami (`a7s.hub13.xyz`) from `measure.js`, under the same opt-out as the measurement (cookie, GPC, DNT; the opt-out button also sets Umami's `umami.disabled` switch); CSP allows that one origin and the nginx test pins it. Umami's tracker only sends pageviews with this tag (error and performance capture are opt-in attributes and off). Verified in real Chromium against a stub widget with the real Umami host blocked: phone-emulated tour 7 pages in 24 s, Stop, wandering off, opted-out and opt-out-mid-session cases.
- **Hands-free calibration (`/calibrate/start/`, v0.1.7; v0.1.6 shipped it under the name "tour", renamed before deployment).** A hidden page (not in the menu or sitemap, `noindex`) that counts down 5 s with a Stop button and then runs the tour with no press, for sharing a link. Labels are two-tier because opening a link is not evidence of a person: the cookie starts as `calibrate-<device>` and is upgraded to `human-<device>` on the first trusted tap, click, key press or wheel turn (scripted events do not count; a real-browser bot can still fake one, so a label is only ever a self-declaration). Analysis: `human-*` = labelled humans, `calibrate-*` = presumed human, unverified (`live.mjs` has its own bucket). Not started when opted out / GPC / DNT, nor a second time in the same tab. Verified in real Chromium (phone emulation): no-touch stays `calibrate-phone` for all 7 pages, a real tap upgrades to `human-phone` and sticks, synthetic events do not, Stop in the countdown starts and labels nothing, opted out gets a message.
- **Calibration as a slide show (v0.1.8).** The run no longer walks the site's real pages: six hidden slide pages (`/calibrate/slides/1/` to `6/`, `slide: true` layout, about 10 s each) explain what is measured, in the order it happens (what the server sees, what the browser is asked to do, the heavy puzzle and upload, what is written down, your choices). Slide 1 shows the live state of the checks and does not advance until the widget has finished; the bar has a progress strip and Stop. About a minute in all.
- **Calibration pauses the opt-out for its own run (v0.1.9).** `/calibrate/start/` no longer refuses opted-out browsers (cookie, GPC, DNT): it shows a notice, counts down 8 s instead of 5, and Stop keeps the opt-out. Starting sets `detomate_calibrating=1` (180 s); the client's `optOutReason()` and nginx's `$dt_skip` both treat it as pausing the opt-out, so passive lines, the widget and the heavy stage are all recorded for that run; it is cleared at the end, at Stop, on leaving the slides, and on pressing the opt-out button, and the opt-out itself is never touched. Umami is never overridden (it keeps its own DNT/`umami.disabled` rules). Speculative prefetches are still always skipped. Verified in real Chromium (cookie opt-out full run: widget once, Umami never, override gone and opt-out respected afterwards; GPC; Stop; leaving the slides) and in the nginx suite (122 checks). This is a policy exception to the "opt-out stops everything" promise and is stated on the privacy, data, calibrate and slide pages.
- **Faster calibration, and labelled probe/heavy lines (v0.1.10).** Countdown 3 s (5 s when it pauses an opt-out), 6 s per slide (7 s on slide 5), about 40 s in all. Live data before this release (record file of 166 lines, own test traffic dropped): 37 `human-phone` + 13 `calibrate-*` lines were ALL passive; the matching probe/heavy lines (e.g. the Firefox 162 phone run) had `label: null`. Cause: widget-mode API calls use `credentials: 'omit'`, so the `dlabel` cookie never reached nginx on `/__detomate/api/*`. Fix: the widget takes an opt-in `data-credentials="same-origin"` (`measure.js` sets it), and nginx now strips `Cookie` before the service (it forwarded the whole header before; the service never recorded it). Probe/heavy lines from before v0.1.10 cannot be joined to labels exactly; match by UA and time against labelled passive lines if needed.
- **Block test page (v0.1.11).** `/block-test/` is the one page that enforces, via a second service instance (the "guard": same image, `deploy/detomate.guard.toml`, prefix `/__guard`, own volume), nginx `auth_request`, opt-outs served unchecked, prefetches refused. First finding when building it: with the default modules all on, a headless Chromium on a datacenter address was NOT refused. It paid the heavy puzzle and `heavy_rate_vs_probe` (-0.48, "heavy solve matches the probe rate") pulled its score under the pass line: price, not block. With that one module record-only, the same browser from AWS is refused (after the heavy stage) while a residential address passes. Known limit, stated on the page: a headless browser on a home connection is not caught. The guard's margin for a real phone is thin (probe score 0.464 against a 0.47 pass line in a local emulation), so watch `/data/record` of the guard for refused real people before trusting it. Contract: `docs/contracts/site.md` "The guarded test page".
- **Guard thresholds and refusal page (v0.1.12).** A PageSpeed/Lighthouse run (Google AS15169: a "moto g power" phone and a Mac, probe scores 0.55 and 0.58) left before the heavy stage ended and screenshotted "Checking your browser". The guard now uses explicit thresholds `low 0.4, high 0.52`, so those scores are refused right after the probe (0.6 s in local runs), and the interstitial loader swaps its heading to "Access not granted" on refusal. A real phone from a residential address still passed (probe 0.46). The band between 0.47 and 0.52 still gets the heavy stage.
- **First-request refusal (v0.1.13).** PageSpeed still showed "Checking your browser" after v0.1.12: it screenshots before the post-probe refusal (and a stale cached loader.js, up to 4 h at Cloudflare, lacked the new heading). The guard now sets `min_stage_to_skip_to_gate = "passive"`, so a visitor at 0.52+ on passive evidence (hosting ASN 0.616, `curl` 0.56) gets the service's server-rendered 403 "Access denied" page on the first request. A residential phone (passive 0.50) is still challenged. Cost: a real person on a VPN or datacenter address is refused with no chance to prove themselves, and the margin between 0.50 (unknown) and 0.52 is thin.
- **Three fixes from the South African phone run (v0.1.14).** (1) `resource_fetch_coherence` read "no sub-resources fetched" (bot, 0.4) on a real phone: the widget page has no per-load sub-resource links, so the module could never see a fetch, and it only stayed quiet for visitors faster than its 3 s floor. The service now sends `html_age_ms` for interstitial loads only. (2) The heavy `up.budget_ms` is now `upload_budget_ms + 4 * fastest client RTT`, capped at 6 s: that phone (RTT 515 ms) got a 1.9 s hard wall for its first chunk and produced no upload data. Constants UNVERIFIED (one phone). (3) Slide 1 asks for one tap, so hands-free runs reach `human-*` more often. Not yet seen live: a slow-link upload actually completing.

## v0.2.0: the review batch (three Opus reviews of v0.1.14)
Contract: `docs/contracts/hardening.md`. Method and next experiments: `docs/methodology.md`.
- **Scoring (verdict version 2).** Human-direction evidence counts only from `human_credit_modules` (default `hardware_probes`); everything else keeps its reason line at `eff = 0`. `heavy_rate_vs_probe` and `probe_margin` are gone; after the probe a client passes iff its positive bot evidence is at most `probe_pass_bot_nats` (0.15). A passive refusal needs `passive_refuse_min_modules` modules (default 2; a tool UA is its own signal). NaN rule only for Chromium. Stage-2 rate uses actual hashes. Replayed live lines: every Lighthouse probe line is still refused (0.67-0.70, was 0.55-0.58); a SwiftShader browser on a residential address is no longer let in; the home phone passes; the South African Firefox phone gated on the old `resource_fetch_coherence` false positive (fixed in v0.1.14).
- **Guard deliberately overrides the default**: `passive_refuse_min_modules = 1`, so PageSpeed/Lighthouse are refused on the first request (the user asked for a visible blocked page). Safe only because CDN networks are now `Unknown`, not `Hosting`, and Apple Private Relay ranges are `Vpn`. A real deployment keeps 2.
- **Service.** Pass notes bind to UA class and ASN and carry a 300-use budget; heavy loads drop after 2 wrong answers, verification is bounded (`spawn_blocking` + 2 permits, 429 when busy); payloads keep declared keys only (4 KiB per module); `max_loads` 20000; record cap 50 MB/day; `[guard] noscript = "refuse"` (the plain-HTTP-client pass the review found is closed). New record fields `run`, `src`, `rel`, `dec`, `price`, `label_ok`, and `expired` lines; the guard's duplicate evaluation is no longer recorded.
- **Labels are now signed** (`POST /__detomate/api/label`, HMAC cookie). Still self-declared: a bot can call the endpoint. `human-*` means "claimed human", not ground truth.
- **Site.** `/block-test/` guarded by prefix (the `index.html` bypass is closed), `limit_req` on the real client IP, `robots.txt` disallows `/calibrate/` and `/block-test/`, no container resource limits (`mem_limit` and `pids_limit` were tried: the LXC Docker host has no memory or pids cgroup controller, the containers failed to create and the site was down about 8 minutes right after the v0.2.0 release; the first redeploy after the release must be watched), an opted-out visitor on `/calibrate/start/` must click "Start anyway", public pages corrected (device-access rule named, retention 90 days by hand, "lines are not linked" removed).
- **Not built, on purpose** (each needs infrastructure or an experiment first; triggers in `methodology.md`): edge cross-layer RTT, Privacy Pass / Web Bot Auth, WebGL consistency, bandwidth-priced uploads, an asymmetric puzzle.
- **Left open:** private infrastructure details are scrubbed at HEAD but still in git history of the public repo (a rewrite and force-push is the owner's call). `/opt-out/off` is still a GET. Operational lesson: never put cargo `target` dirs in `/tmp` here (tmpfs, 4.8 GB, shared with RAM); the box OOM-killed an omp session at 08:47 on 19 Dec.

## Bot matrix, first free cells (20 Dec)

8 browser stacks + 2 no-JavaScript clients, 3 visits each, against the live guard (`/block-test/`, v0.2.0 + `passive_refuse_min_modules = 1`). Egress: the home connection (AS13037, residential) and a GitHub runner (AS8075, Microsoft, classed `unknown`).

| Stack | Result (identical on both egress points) |
|---|---|
| `puppeteer-stealth`, `playwright-extra-stealth` | **in 3/3**: passive 0.50 (nothing seen), probe adds only `hardware_probes` +0.08, pass |
| `playwright-spoofed-ua` | refused after the probe (hardware tell, 0.55) |
| `playwright-headless-shell`, `playwright-new-headless`, `puppeteer-headless`, `patchright`, `rebrowser-playwright`, `http-curl` | refused on the first request, 403 (0.56, `tls_ua_coherence` +0.24 alone) |
| `http-chrome-ua` | stays on "Checking your browser" (no JavaScript, no pass; the guard issues none) |

- **What the refusals rest on**: the `HeadlessChrome`/`curl` user agent (passive) and the software-rendered GPU (probe). The stealth plugins fix both, and nothing else we measure distinguishes them from a person. `patchright` and `rebrowser` are refused only because they leave the stock headless UA; with a UA override they would very likely pass [INFERENCE; the second run below shows this was WRONG: the hardware probe still refuses them].
- **Egress did not matter in these cells**: AS8075 is `unknown`, so the datacenter cell was an unclassified address. An earlier HTTP-only CI run landed on AS16509 (Amazon, `hosting`) and was refused for it. GitHub runners are not one network. **Azure (AS8075) is not in the hosting data**: a follow-up.
- Runner: `demo/harness/matrix.mjs`, `matrix-report.mjs`; the manual `Bot matrix` workflow gives the datacenter egress. Records are joined by time window (production signs no bot labels). Residential-proxy cells are excluded by `docs/methodology.md` 4.3.

### Matrix, second run (v0.2.1, 21 Dec): UA overrides and datacenter egress

Added `patchright-spoofed-ua` and `rebrowser-spoofed-ua` (UA + viewport override, nothing else); 3 visits per cell.

- **Home (AS13037, residential)**: identical to the first run for the original stacks (the two stealth-plugin stacks in 3/3). Both UA-override forks are **refused after the probe** (0.55, the same as `playwright-spoofed-ua`): the software-rendered GPU still gives them away. The forks patch the CDP and automation flags, not the WebGL renderer string, so the UA string was not the only thing holding them back. Only the stealth plugins hide the renderer, and only they get in.
- **GitHub runner (this time AS16509, Amazon, `hosting`)**: **every stack refused on the first request, stealth plugins included** (0.62-0.67 from the hosting address). A datacenter address closes the hole the stealth plugins open on a residential one. The runner is not a fixed network: the first run landed on AS8075 (Microsoft, then unclassified), this one on Amazon.
- **Hosting data (v0.2.1)**: `fetch.sh` now also pulls Azure (`AzureCloud` service tag), Oracle Cloud, DigitalOcean, Linode and GitHub Actions ranges (8 feeds, all present in the published image); `realdata.rs` fails if any feed is missing or fails to classify its own addresses as hosting. The Azure fix itself was **not** exercised by this CI run (the runner was on Amazon): it is covered by that test, not by a live Azure visit.
- **Release build**: `fetch.sh` now retries every download (a transient `curl: (18)` failed one release; downloads to a pipe are buffered so a retry cannot corrupt the stream).
- **What is left holding the line**: on a residential address, only the software-GPU tell, and a stealth plugin removes it. Everything below that is the address, which is cheap for a bot to change.

## v0.3.0: render consistency and transport gap (21 Dec)

Contract: `docs/contracts/render-and-transport.md`. Built after the matrix showed the stealth plugins pass on a residential address.

- **Evidence first** (experiment, same page under every stack): both stealth plugins report `Intel Iris OpenGL Engine` on the page but `SwiftShader` from a Worker; `navigator.platform` reads `Win32` on the page and `Linux x86_64` in the Worker, `hardwareConcurrency` 4 vs 6, and the plugin's Proxy leaks into error stacks (`newHandler.<computed> [as apply]`). Plain headless stacks agree with themselves. Not measured on any real GPU, Safari, Firefox or Brave.
- **`render_consistency`** (client Worker probe + module; guard `on`, main site `record`): renderer mismatch page vs Worker is the strongest rule and alone stops a pass; platform and vendor mismatches and the wrapped-function leak are weaker; `hardwareConcurrency`/`lang`/`ua` differences alone do not. No human credit. UNVERIFIED on real hardware: the next phone and GPU-desktop calibration runs are the test.
- **Transport gap** (`Signals.client_rtt_us`, `latency_probe` gap rule, `[net] client_rtt_header`/`origin_rtt_ms`, `delay-proxy.mjs`): the client-to-edge RTT from a Cloudflare Request Header Transform Rule, compared with the browser-to-origin round trip. It detects that a hop exists (proxy or VPN), feeds the Proxy axis (prices, never refuses), and ships in record mode. It cannot separate a bot's residential proxy from a person's VPN. It would not have caught the matrix's stealth bots at all: those ran direct.

### v0.3.0/0.3.1 verified live (21 Dec)

- **Matrix on 0.3.1, 12 stacks x 3 visits, home (residential) and a GitHub runner (Amazon, hosting): 0/36 get in on either.** The two stealth plugins, which got in 3/3 before, are now refused at the probe stage on `render_consistency` ("WebGL renderer differs between the page and a worker", +0.18). Everything else is refused as before.
- **Transport gap, live through Cloudflare** (header from the `Detomate client RTT` Request Header Transform Rule; `to_string` is allowed on the Free plan): Cloudflare reports the client leg at 10-18 ms. Direct from home the browser-to-origin minimum is 17-24 ms above it (median 19): that is the Cloudflare-to-origin leg, so `origin_rtt_ms` for this deployment is about 20. Through the delay proxy at 60 ms per direction the gap is about 138 ms (120 + 19, as predicted); at 150 ms it is 318-338 ms.
- **A bug the live run found**: the ping loop stops after 1.2 s, so a 330 ms path fits three pings and gives two server-side gaps, and the gap rule required three. It went silent on exactly the distant clients it is for. Now it needs two (0.3.1); the residential-line human rule still needs three.
- **Still unverified, and the thing that matters next:** `render_consistency` has never seen a real GPU. It is on in the guard, so a real person whose browser reports different WebGL or platform strings on the page and in a Worker would be refused. Only a phone and a GPU desktop run (`/calibrate/start/`, then the guard page) can show it. Firefox with resistFingerprinting and Brave are the likely edge cases. `latency_probe` stays record-only; `origin_rtt_ms` is not yet set in the deploy configs (it would take a release; direct loads read 19 ms against the 40 ms line, so it only widens the margin).
- **What these two do and do not do**: render consistency catches a browser whose page-level values are rewritten. A stealth bot that also patches the Worker realm (or runs a real GPU) would pass it. The transport gap says a hop exists and prices it; a VPN produces the same gap, so it never refuses by itself.

### v0.3.2: the block test enforces whatever the browser asks (21 Dec)

`/block-test/` no longer waves through visitors who opted out (cookie, `Sec-GPC`, `DNT`): an enforcing page that a bot can open by sending `Sec-GPC: 1` is not an enforcement demo. Every visitor is now asked. An opted-out visitor is **checked but not recorded**: nginx sets `X-Detomate-No-Record: 1` and the service evaluates and decides as usual but writes no line at any stage and does not count the visit. The privacy, block-test and site-contract pages say so and call it the second exception to opt-out, after the calibration link. Side effect: the guard now sees fewer research lines (opted-out visitors leave none).

### Realm-patching bots beat the guard (21 Dec, v0.3.2)

Two new matrix stacks fake the GPU and `navigator` in the Worker as well as the page, by intercepting the Worker script request and prepending the patch (Playwright init scripts never reach Workers): `stealth-plus-worker-patch` (the stealth plugin's page identity, copied into the Worker) and `patchright-both-realms` (a hand-written patch, same identity in both realms). Local check first: page and Worker report identical strings. Live, 5 visits each from home against `/block-test/`: **10 of 10 got in**.

- `render_consistency`: 0.0 for the hand-written patch ("page and worker agree"); 0.1 for the stealth plugin ("WebGL function is wrapped", its Proxy shows in the stack), not enough on its own.
- `hardware_probes` **gave both a 0.08 human credit** ("hardware matches the claimed desktop"). A fake Intel renderer string on a 6-core software box passes the timing and renderer-name checks.
- Final scores 0.480 and 0.505 against the 0.52 refusal line. Nothing else fired: residential address, clocks, latency gap 0.
- So the WebGL consistency check only stops bots that patch one realm. The two stealth plugins lost because they stopped at the page, not because the check is deep.
- What may still separate them (UNVERIFIED, no real-GPU reference here): the rest of the WebGL parameters. Software rendering reports `MAX_VERTEX_UNIFORM_VECTORS` 4096, `MAX_FRAGMENT_UNIFORM_VECTORS` 4096, `MAX_VARYING_VECTORS` 31, `MAX_TEXTURE_IMAGE_UNITS` 32, `MAX_TEXTURE_SIZE` 8192, 35 extensions on this machine. A bot would have to fake those too and keep them coherent with the claimed renderer. Needs the same readings from real devices (Windows/Mac/Android Chrome, Safari) to say whether it is a usable signal.

### Outside the box: physics and population (21 Dec, v0.3.3)

The review of v0.3.2 found that every check we add is a claim the bot can fake once it reads the (public) code: two bots that patch the page and the Worker beat `render_consistency` 10/10. Two ideas that do not depend on a string were tried.

**1. Physics probe** (`site/src/assets/physics.js` + `physics-worker.js`, page `/physics/`, harness `demo/harness/physics/run.mjs`). Times a heavy full-screen fragment shader against a trivial draw on the same WebGL context, and runs k = 1..16 workers on the same integer loop to estimate the physical parallelism (`eff = max k * t1 / wall(k)`). Software stacks here (6 threads, SwiftShader): heavy shader 120-165 ms for 8 draws (ratio to a trivial draw 25-40), `eff` 4.4-5.4 for every stack including the spoofed ones. Two findings:
- **Cores claim against measured parallelism is a real tell for containers.** Under a 1-core cgroup CPU quota the browser still reports `hardwareConcurrency` 6 (it reads the host), but `eff` was 1.11-1.17 and the shader took 700 ms. A farm of quota-limited containers on a big host claims many cores and has about one. A small lie (the stealth plugin claims 4 on a 6-thread box, measures 4.7) is invisible; only a large one is.
- **GL fill time against the claimed GPU is UNMEASURED on real hardware.** Software numbers exist; real-GPU numbers do not. The hidden page `/physics/` runs the probe in the visitor's browser and shows the result to copy; nothing is sent. Needed: a phone and a GPU desktop (then Windows, macOS, Safari) before deciding whether `fill_ms` and the `ratio` separate software from real GPUs, or whether a fast CPU running software GL overlaps a weak phone GPU (not known).

**2. Population view** (`demo/harness/population.mjs`; needs the main site's record, the guard's `on` mode strips the evidence). A simulated farm of 5 stacks (30 visits, one network) against the main site, joined with the existing record:
- **Tight measured numbers inside a template identity: REFUTED.** One fake identity (`Intel Iris OpenGL Engine | Win32 | 4 cores`) ran hash rates from 785 to 2151 kH/s (CV 0.28) and 1 MiB chase times from 8.8 to 39 ns. Browser timing noise is bigger than the difference between machines, so the CV does not fingerprint a machine.
- **Identity reuse works, and is confounded.** The farm identity appeared 28 times from one network; no real device in the record has more than 4 visits. Flagging identities with at least 5 visits caught 35 of 35 farm visits and flagged 0 real devices. That proves little: the record holds about 20 real visits, and a person who visits often from one device, or a popular identity (every iPhone of a model shares one), would be flagged by count alone. Adding `--min-asns 3` makes the flag need a spread of networks, which suits a proxy farm and not one home user, but the farm here came from one network so that case is untested.
- Not done: a farm spread over many networks (needs residential or mobile egress), and any false-positive rate (needs a real population).

### v0.4.0: per-visit randomness (22 Dec; contract `docs/contracts/randomness.md`)

Ask: randomness that differs between visits of one site, so a bot cannot fix its answers in advance. What was built, and what was deliberately not:
- **The hazard that shaped it.** If the set of checks were random, a bot with an incomplete patch retries with a fresh browser until it draws a lucky subset: randomness would favour the attacker unless failures are remembered. So every module always runs; only the details of two probes vary, and nothing lowers a bar. Failure memory (raising the price for a network after refusals) is the missing half; it needs a privacy decision (an in-memory counter keyed on the address) and is NOT built.
- **Cut after measuring:** random worker URLs and random extra realms. The page-and-Worker bot intercepts worker script requests, so it covers any URL or realm at no cost.
- **Parameter pool.** 25 WebGL readings (`client/src/glpool.js`); the server asks each visit for 8 of them, chosen by its CSPRNG and stored with the load (`p` on the probe object). On SwiftShader the stealth plugin changes none of the 25 in either realm, so cross-realm agreement alone proves nothing; the power is coherence with the claimed GPU. The new record-only module `gl_signature` flags a visit whose answered limits all equal SwiftShader's (at least 5 of 23 table entries) while claiming a hardware renderer (strength 0.6, cap 0.6: no module may refuse alone). UNVERIFIED on real GPUs: ANGLE on Vulkan reports some of the same limits (4096 uniform vectors, 31 varyings), so it stays `record` in the guard until `/physics/` dumps from real devices show it does not misfire.
- **Scene bank.** 64 seeded shader scenes; each visit renders 2 in the page and in a Worker and reports a pixel hash. Deterministic on SwiftShader across realms and runs. Not scored: the server holds no reference. They are recorded so a reference per (renderer, scene) can be learned from real visitors, the idea of the Picasso paper (open question 6, still unread). A bot cannot pre-compute a GPU it does not have.
- **Data to collect:** `/physics/` now also dumps the 25 readings and all 64 hashes, so one desktop and one phone run is a reference corpus.
- JS budget 28672 -> 39936 bytes (`glpool.js` is 10 KB). The client e2e script was already stale (it never handled the heavy stage; not in CI): it now takes `DETOMATE_SERVICE_BIN` and solves heavy puzzles, but still ends in a refusal in this Node mock because `performance.now` is finer than a browser's and `clock_tz_consistency` adds 0.25.

- **Stratified limit draw (v0.4.2).** `/physics/` dumps from a Mali-G715 phone (Chrome 159) and a Radeon 780M desktop (Chromium 159) matched SwiftShader on 14 and 13 of the 23 compared limits; the desktop's own probe had 6 of 8 asked limits matching. That meant a real phone would be taken for a spoofed software renderer in about 1.2% of visits (all 8 asked limits matching: C(16,8)/C(25,8)). Both differ on the same 8 limits (2, 3, 4, 10, 11, 12, 21, 22); every profile now asks 3 of them (`Profile::G_ANCHORS`), the other 5 random. Anchors rest on two devices. Scene hashes: the two GPUs share 0 of 64, so a per-(renderer, scene) reference is learnable; not built. A bot with a captured table of all 64 for its claimed renderer could replay it (per-deployment scene seeds would stop that; not built).

- **Check page progress (v0.4.4).** The interstitial now lists what it is doing (look, solve, send, larger puzzle) with a bar, ticks, and a 450 ms all-done beat before the redirect; a refusal marks the running step and drops the reassuring lead. A small removable "Protected by Detomate" credit (`service.credit = false` removes it). JS budget 39936 -> 45056 bytes (the step UI is ~3 KB and ships in the same loader file the site's widget uses). Previewed in headless Chromium: light desktop, dark phone, refusal.

- **Site: figures, SEO, open-source (v0.5.0).** Six inline-SVG figures (`hero`, `flow`, `price`, `signals`, `random`, `scores`; `scores` is the real block-test run), home page restructured with an Open source section, LICENSE (AGPL-3.0) and a root README (the repo had neither; the roadmap page said the licence was undecided, the manifest already said AGPL-3.0-only: the owner should confirm AGPL and decide on the written plugin exception). SEO round: descriptive titles under 60 characters, descriptions 70 to 160, canonical, Open Graph and Twitter cards with a 1200x630 card, JSON-LD, sitemap with lastmod, visible /sitemap/ page, llms.txt, lints in `check.mjs`. `docs/modules.md` now documents `gl_signature` (it listed eleven modules). Check-page credit link now points at detomate.hub13.xyz. Not done and needs the owner: submit the sitemap in Google Search Console and Bing Webmaster Tools (needs their accounts and a verification step).

- **Residential proxy test (22 Dec, v0.5.1).** Decodo trial (100 MB, 3 days; key in `~/.config/detomate-proxy.env`, mode 600, outside the repo; sub-user capped at 90 MB). Three sticky residential exits (Sky UK AS5607, Comcast US AS7922, ZA AS328029), two stealth stacks, 2 visits each against the main site (record mode keeps full values), the bot's browser at home in the UK. All 12 scored 0.50 (bot 0.5, proxy 0.5, auto 0.5): residential class gives nothing and the gap is record-only. UK exit: gap 90, 90, 97, 99 ms (srv_min 99-108 vs edge rtt 9-10). US and ZA exits: pings 450-1560 ms, so 0 or 1 server-timed samples and no gap. Real humans in the same record: phone 7 ms, desktop 20, Firefox 21, Google PageSpeed 43-57, a real South African mobile visitor 118 (!). So a flat 80 ms flags far-away real people on a CDN; the gap must be judged per data centre. Built: `sig.colo` (from CF-Ray, letters only) and the one-slow-sample rule (>= 300 ms extra). Not built: per-colo calibration; counting a gap toward bot evidence (policy: proxy evidence never refuses on its own, scoring.md).

- **Browser-reported round trip as weak evidence (v0.5.2).** The re-run on 22 Dec showed 3 of 4 proxied visits with zero server-timed samples (US AT&T exit, both ZA visits: pings slower than the 1.2 s budget). `latency_probe` now falls back to the browser's own smallest round trip when there is no server sample at all: >= 300 extra ms, Bot/Proxy, strength 0.3, `val.cli_gap_ms`. Record-only like the rest of the module.

- **Per data centre baseline (v0.5.3).** `[net.origin_rtt_by_colo]` (owner-provided, validated) overrides `origin_rtt_ms` per `sig.colo`; `latency_probe` records `origin_rtt_ms` and `origin_src`. `demo/harness/colo-baseline.mjs` derives candidates from the record (p25 of the server-timed gap, at least 8 visits per data centre, selftest). Run on today's record: no data centre has a single usable visit yet (colo only recorded since v0.5.1, and the proxied visits had too few server-timed samples), so the table ships EMPTY. It needs a week or two of ordinary visitors from different places, so the calibration link matters. Considered and rejected for now: learning the baseline inside the service (state across visits, and a bot farm behind one data centre could teach it), and a per-request origin RTT from nginx `$tcpinfo_rtt` set by the edge-facing proxy (a visitor could forge the header unless that proxy overwrites it on every request).

- **Residential proxy run (22 Dec, v0.5.3 record).** 16 countries, 2 sticky exits each, 3 stealth stacks (`patchright-both-realms`, `stealth-plus-worker-patch`, `playwright-extra-stealth`), 1 visit each, bot browser at home in the UK, against the main site (record mode): 97 probe lines. Network class of the exits: residential 66, unknown 26, business 3, mobile 2, so about a third of genuinely residential-proxy exits are NOT classed residential (DE 5 of 8 unknown, PT 6 of 6 unknown, AT&T business). `latency_probe` found a hop on 97 of 97: 67 by the server-timed gap or the single-sample rule, 30 by the browser-reported fallback (zero server-timed samples: KR, IN, JP, AR and parts of US/PT). Server-timed gaps (median): BE 99, DE 90, NL 113, ES 126, SE 130, PT 137, GR 174, GB 114, IT 117 ms (European exits, UK origin); US 396, HK 474, ZA 418 (far exits). Edge round trips 7-101 ms. Data centres seen: BRU, DUS, AMS, LHR, CDG, MAD, BOS, CMH, LAX, ARN, ATH, SOF, HKG, NRT, DEL, SIN, GRU, JNB, MXP; the data centre is NOT always near the exit (KR exits entered at HKG and LAX, PT at AMS, NL at LHR). All 97 scored auto 0.50 (record-only, proxy evidence is price-only). `gl_signature` also fired on all 97 and `render_consistency` on 66. Guard (`/block-test/`): 12 of 12 refused (3 stacks x UK, US, DE, JP), because of the graphics checks, not the network. CAUTION: do NOT feed these visits to `colo-baseline.mjs`: they are all proxied, so the baseline it derives would be wrong. Trial traffic used: 0.02 GB of 0.1.

- **Gap as bot evidence on the guard (v0.5.4).** `latency_probe` on in `detomate.guard.toml` (main site stays record). Bot item only for a server-timed gap >= 150 ms above a modelled data centre leg (>= 400 above the default for an unlisted data centre). The per data centre table is a DISTANCE MODEL (`colo-baseline.mjs --model`), not data: no real visit is recorded for most colos. Checked offline against the 22 Dec residential visits: 12 of 67 server-timed gaps would count as bot evidence, all far exits; EU proxies stay proxy-only. Weak spots: a real visitor whose path to a data centre is much longer than the model (a bad route) could exceed 150 ms above it; the model must be replaced with measured p25 values as data arrives; a bot co-located near the exit evades it; the browser-reported fallback never counts as bot evidence.

- **First guard run with the gap on (22 Dec, v0.5.4).** 8 visits (US, HK, ZA, DE exits, 2 stealth stacks): all refused, but by the graphics checks; the transport gap contributed only a browser-reported proxy item on 5 and nothing on 3, and NO bot item anywhere. Cause: far exits have 1.4-1.6 s ping round trips, the 1.2 s budget ends the loop after one ping, so the server has no gap to time. Fixed in v0.5.5: a second ping is always sent unless the first took >= 3 s, and the single-sample line drops from 300 to 200 ms above the leg.

- **First real-device run (22 Dec, BrowserStack Automate, v0.5.6; `demo/harness/browserstack.mjs`).** 16 scripted sessions on BrowserStack hosts, no label, nothing pressed: they are NOT people, and the network checks see a hosting network. Guard verdicts: all 3 Mac Safari/Chrome/Firefox, iPhone 16 (iOS 18), iPhone 15 (iOS 26), iPad Pro 13 (iPadOS 26), Pixel 8/9, Galaxy S23/S24 **passed**; all 4 Windows desktops (Win 10 Chrome, Win 11 Chrome/Edge/Firefox) were **refused**, and only because `hardware_probes` saw a software-rendered GPU (BrowserStack's Windows hosts are VMs with no GPU; bot 0.55). That is correct for those hosts but is a real false-positive risk for real people on GPU-less Windows (VDI, remote desktop, some VMs): unmeasured. One Mac Safari session was a real iPad (desktop-class UA): `render_consistency` added +0.14 because the page reports `MacIntel` and the worker `iPad`; excused in v0.5.7. One session (Mac Tahoe Safari) failed to start on BrowserStack's side. Heavy stage not exercised (probe-stage pass policy). Also seen in the same window: 10 guard hits from a `Firefox/30.0` Mac UA with a passive stage only (not ours; an old-UA scraper).

- **Licence exception written (v0.5.10).** `LICENSE-EXCEPTION.md`: a section 7 additional permission for plugins, wrappers and separate modules that talk to Detomate only through its interface (the HTTP protocol, the documented config and record formats, a published C or WASM interface, the unmodified client). Detomate and modified versions stay AGPL-3.0 only, including section 13. Named wherever the licence is: README, site pages, `agents.md`, JSON-LD, `Cargo.toml` (`AGPL-3.0-only WITH AdditionRef-Detomate-Plugin-Exception`). Still not reviewed by a lawyer, as `docs/design.md` said it must be; the og cards say "AGPL-3.0 + plugin exception".

- **Browser connection timing (23 Dec, v0.5.12; contract render-and-transport.md 4g).** From the literature round (FP-Inconsistent, CalcuLatency, BADPASS, Beyond RTT): BADPASS compares TLS RTT with TCP RTT on one connection but needs raw packets at the server. The browser has the same split in its navigation timing. `demo/harness/restiming-probe.mjs`: 9 direct loads (one UK line) and 35 loads through residential exits in 15 countries (Decodo trial, a few MB). Direct: tcp 7 to 10 ms, `tls/tcp` 1.41 to 2.08. Proxied: tcp 188 to 1669 ms, `tls/tcp` below 1 in 34 of 35 (0.10 to 1.12), because Chromium's connect phase includes the proxy's own onward connection. Shipped as record-only (`latency_probe.nav`, `navp` in the payload; `nav_*` in `val`). No rule until real visitors show the direct range: one vantage and one browser is not a false-positive bound. Firefox and Safari report these fields differently; VPNs do not show (the browser sees one ordinary connection); a corporate HTTP proxy will. JS budget left: 294 bytes.

- **Live check of the timing record, and offline mining (23 Dec).** v0.5.12 live: 2 direct and 8 proxied matrix visits each wrote `nav`. Direct tcp 1.6 and 7.4 ms (`tls/tcp` 9.2 and 2.3); proxied tcp 193 to 978 ms, `tls/tcp` below 1 in 7 of 8 (one 1.16). With the probe script: 41 of 43 proxied loads below 1, 0 of 11 direct. Offline mining of the 271 main-site probes and 402 BrowserStack probes for FP-Inconsistent-style rules (touch, cores, screen vs the claimed device) found the data too thin to validate any rule: we hold no real Windows human, no bot that claims a mobile UA, and our bot stacks all run on one 4 to 6 core host with no touch, so "fewer than 8 cores" would only fit our own machine. Two things the data does show: every real phone (40 loads, Android and iPhone) reports touch 1 to 5, and iPads in desktop mode report a Macintosh UA with touch 5 (BrowserStack iPad Pro), so any "desktop UA with touch is a bot" rule must exclude Macintosh with 5 points. Next data needed: a harness stack that claims a phone UA on desktop Chromium, and real Windows and Mac people.

- **More proxied visits and two phone-claiming stacks (23 Dec, v0.5.12; Decodo trial about 0.04 of 0.1 GB used).** New harness stacks: `playwright-phone-ua` (desktop Chromium with an iPhone UA and a phone viewport, nothing else) and `playwright-phone-emulated` (Playwright's own Pixel 7 descriptor, which sets touch, mobile and the scale factor). 15 countries, 2 sticky exits each, 4 stacks (those two, `patchright-both-realms`, `stealth-plus-worker-patch`) on the main site: 124 proxied loads, every one with `nav`. `tls/tcp` below 1 in 118 of 124 (deciles 0.62 to 0.97); the six above are 1.00 to 1.19 (GB, CA x3, AU, AR); tcp 144 ms at the least, median 325 ms. Combined with the probe script that is about 152 of 159 proxied loads below 1, all with tcp of 144 ms or more, against direct tcp of 10 ms or less (11 loads, one UK line). The ratio is the proxy tell, the absolute tcp is only the latency again: a far-away direct human (satellite, bad mobile) also has a big tcp, and the open question is whether theirs is still above 1 (TLS 1.3 adds crypto after the connect). No direct high-latency visitor is recorded yet. Phone claims: the iPhone-UA stack reports touch 0 (31 of 31) where every real phone load, 40 of 40, reports 1 to 5, so "mobile UA, no touch" would have no false positive in our data; the Pixel 7 stack reports touch 1 (32 of 32), which real Android devices also do (4 of 24 BrowserStack Android loads, 2 of 9 labelled human Android loads), so only emulation-free bots are caught. Both phone stacks report the host's 6 cores and a SwiftShader renderer: `hardware_probes` flagged 63 of 63 (software renderer), `latency_probe` flagged most, `gl_signature` and `render_consistency` flagged none (nothing is patched, the realms agree). The touch and UA rule is therefore a second line for a bot with a real GPU, not a first one. Not written: no rule yet.

- **Rule 7 on `hardware_probes` (v0.5.13).** A phone or tablet user agent whose `touch` reads exactly 0 is bot, strength 0.4, "mobile agent with no touch points" (contract hardware-probes.md, rule 7). Absent or other readings, desktop agents and an iPad in desktop mode (Mac UA, 5 points) are not judged; Playwright's phone emulation (1) passes it, as do real Android devices that report 1. It only adds anything when no stronger rule fires, i.e. a bot with a real graphics chip that fakes just the UA.

- **v0.5.16: a very late hidden request is no longer bot evidence (2026-12-23).** The owner's own phone (Firefox on Android, UK home line) was refused by the guard at `/block-test/`: its hidden-URL request came 36 374 ms after the page (the tab was in the background or throttled; the same visit's hardware probe took 528 ms against 66 ms on a Tor run), `hidden_url_timing` reported "very late" bot 0.3 (effective 0.18), and 0.5 + 0.18 crossed the guard's `high` 0.52. The same phone had passed at 17:31 (bot 0.5). In 586 probe lines (bots included) `dt_ms > 30 000` happened once: on that phone. Now no opinion. **Fragility worth remembering:** every other module is "no credit: not a human-credit module" in the guard config, so a visitor sits at the 0.5 prior, 0.02 under the refusal line, and any one small bot item refuses them.
- **Tor Browser calibration data (2026-12-23):** Android Tor via a DE exit: `latency_probe` proxy 0.6 (gap 126 ms, below the 150 ms bot line), renderer/vendor `Mozilla`, empty scene renders, empty timing probes, UTC-like timezone, no refusal at the probe stage. Tor sends an opt-out signal by default (inferred: no record lines from it); the calibrate button now ignores GPC (v0.5.15). A separate block seen the same evening: NPM's CrowdSec openresty bouncer serves a 403 ban page (5 410 bytes, never reaches Detomate) to Tor exit addresses in the community blocklist (`http:scan`, many `185.220.101.*` and `2a0b:f4c2::*`). That is a homelab setting, not Detomate.


## Moving on without a test panel (23 Dec)
We will not recruit enough strangers to measure false refusals, so the plan is:
1. **Only hard evidence refuses** (`refuse_needs_hard`), so safety does not rest on that figure. The cost: automated browsers that hide it (stealth patches, datacenter address only) now pass the heavy puzzle.
2. **Turnstile-compatible API and outcome feedback**, so an adopter measures its own false-refusal rate (`docs/contracts/shadow.md`).
3. **Watch-only on real traffic:** a `shadow` instance behind perthshire.events (page views mirrored by its proxy, one invisible check per page load) and next to the real Turnstile on the cycle forum's sign-up form (Parley reports `real` on confirmation).
   Guard matrix after the rule (24 Dec, home connection, 16 cells): 9 of 14 browser bots and curl refused (headless
   UA, `navigator.webdriver`, page/worker WebGL contradiction); rebrowser and patchright with a normal UA, a phone
   UA and emulation, and patchright-both-realms passed; the no-JS fake Chrome stayed on the check page.
4. Threshold tuning on the seven calibration runs stops. Launch after a few weeks of shadow data: `node demo/harness/live.mjs <record> ` prints a per-site summary.

## Hard evidence from what the browser does (0.6.2, 24 Dec)
Declared crawlers and datacentre visitors passed because a network address alone is soft. Two measured findings are now
hard (`docs/contracts/scoring.md`): `deviceMemory` behind an iOS, Firefox or Safari user agent, and a Chromium with no
graphics card on a datacentre network. A rule on the bot's own name was rejected: trivial to avoid. Tencent, Alibaba,
Huawei and one China Telecom data centre ASN are classed as hosting (PeeringDB calls them content networks).
PageSpeed and Lighthouse are now refused where enforcing. Still passes: a disguised bot with a real GPU on a home line.

## The score refuses (0.6.3, 26 Dec)
Hard-only refusal and lists of cloud ASNs were both dropped: one let obvious datacentre bots through, the other was
endless upkeep. Every finding now adds up and `high` is the dial (0.64 on guard and shadow); `refuse_needs_hard` is
opt-in. PeeringDB "Content" networks count as hosting. Replaying the shadow records at 0.64 refuses all 362 Meta probes
and 87 of 104 datacentre probes, and nobody at home, on mobile or at work except our own automated tests. No longer
refused on their own: a leaked wrapper and a `gl_signature` realm mismatch.

Also in 0.6.3: the connect/TLS timing rule (a relayed connection, proxy and a little bot evidence) and the upload as a
price: a proxied-looking visit on guard is asked for 3 MiB, and not sending it, or sending it from another network, adds
to the score. A "no bytes, no pass" toll was rejected: everything is a score contributor. Neither is verified on real
visitors.

Matrix on 0.6.3 (26 Dec, 16 cells x 3): home, only `rebrowser-spoofed-ua`, `patchright-spoofed-ua` (software GPU alone,
0.57) and `patchright-both-realms` (limit quiz alone, 0.53) get in, 3/3 each; GitHub runner (AS8075, now classed
hosting), 0/48. **Harness bug, fixed:** puppeteer-extra's stealth plugin pushed `--disable-blink-features=
AutomationControlled` into the launch args array every stack shared, so every browser launched after a stealth one had
`navigator.webdriver` hidden. Earlier matrix results for stacks that came later in the order (phone claims above all)
were too good for the bot. The first 0.6.3 run, still contaminated, also had `patchright-both-realms` (unaffected by the
bug) in from the runner once in three, when the random limit profile missed it: datacentre alone is 0.585.

## Replay, and a night of looking for an edge (27 Dec)
**Built: `detomate-service replay`** (`service-protocol.md`, "Replay"). Record lines keep `sig` and `cli`, so the whole
engine runs again over past visits under another configuration. On the three live records, the current release's lines
replayed to the same score on every one (10,767 lines). First answers: tripling `gl_signature` (w 1.2, cap 1.8) newly
refuses 6 datacentre-like business visits on shadow and 27 visits on guard, and no labelled person; `high` 0.55 refuses
every datacentre visit but also 22 residential guard visits that passed and one labelled person.

**Rejected: a download toll.** Residential proxy providers bill both directions, so downloaded bytes cost an attacker no
more than uploaded ones, while they cost us egress on every challenge. The upload toll stays.

**Untested ideas, strongest first.**
- Rate ratio: a relaying home device sends everything twice over its uplink, so through a residential proxy download
  should be about as slow as upload, against several times faster on an asymmetric home line. Cloudflare has the
  download side (`cf.edge.l4.delivery_rate`, one Transform Rule header, recorded via `net.header_allowlist`); the upload
  side is already timed. Symmetric fibre and VPNs look the same as proxies, so proxy feed at most.
- Coalesced pointer events: input injected over the DevTools protocol has none, real mice do. Behavioural signals are
  out of scope today, so this needs that decision revisited, then record-only data from the calibration page.

Replaying the public site's records under the guard rules refuses 285 of 2364 visits: scripted HTTP clients, headless
Chrome, our own harness runs and the 23 Dec proxy test posing as iPhones, as far as their user agents, networks and
dates show. No labelled person is among them, but only 27 of 340 labelled visits went past the first stage, so this
says little about false refusals yet. Calibration runs that finish the heavy puzzle would.
- CSS `ActiveText` as an operating-system claim check: red on headless Chromium on Linux (measured). The value on a
  real Windows desktop is not measured; without it there is no rule.

## Residential proxies in the widget checks (29 Dec)
Matching the shadow record against the proxy's access log: of 88 home and mobile widget checks, 16 came from addresses
that only ever called the API and never fetched a page or the widget. Seven of those passed (timezone against IP
country, mostly with no graphics card, is 0.60: just under 0.64), eight started and never finished, one was challenged.
The 72 that had loaded the page passed, except two that left within seconds. So "home network" counts need that join.

**Built: `widget_frame`** (record only): the frame carries a signed stamp that `start` sends back; missing, forged,
stale or from another network is bot evidence. Unknown until recorded: how these clients get the frame (a local cache
is a guess), and how often a real visitor trips it.

## First day of the frame stamp (30 Dec)
About 28 hours of `shadow`. Home and mobile checks that answered: 265 without a stamp, all claiming Chrome 118 to 121
or Firefox 120 or 121 (197 passed); 82 with a good stamp, 80 of them current browsers, all passed. Meta replays a saved
frame hours later from other addresses in its network (1169 stale). Replaying the same lines with the module `on`:
passes 376 to 96, residential 274 to 83; the difference is asked for the heavy puzzle, which the record cannot answer.
So it is `on` on `shadow` only (0.7.2). Small sample of real visitors, none labelled.

Cached client files: the service sends `max-age=300`, the live site serves 4 hours (probably a Cloudflare setting), so
"missing" after a release can last that long.
