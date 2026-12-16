# Research: FCaptcha (scout report, 2026-12-16)

Unverified items marked [UNVERIFIED].

## Project
github.com/WebDecoy/FCaptcha. MIT. Go server, Node and Python ports in lockstep, JS widget. Created 2025-12-29, last push 2026-12-14, ~314 stars, v1.55.0. Self-hosted, invisible, PoW plus behavioural signals; bench corpus and false-positive budget enforced in CI. Wiki not read.

## Coverage vs Detomate plan

| Detomate signal | Status | FCaptcha |
|---|---|---|
| Hash rate vs claimed device | Partial | server-measured PoW elapsed-time floor only, no rate-vs-device |
| Clock/timezone | No | tz collected, no server check found |
| Hidden-URL timing | No | |
| Resource-fetch coherence | No | |
| TLS JA4 + H2 vs UA | Partial | native JA4 from ClientHello; no H2 fingerprint, no UA cross-check; JA3 is client-supplied |
| Hardware probes | No | only JS micro-timing (`mathOps`, `arrayOps`) and RAF variance |
| DevTools / headless tells | Partial | CDP console-attach probe, Playwright globals, headless UA; no favicon check |
| Throughput / jitter / upload | No | |
| GPU render timing | No | WebGL renderer string only (SwiftShader/llvmpipe) |
| Cross-layer RTT gap | No | `navigator.connection.rtt` collected, not scored |
| ASN / geo / rDNS | Partial | hardcoded datacenter CIDR list; rDNS deliberately skipped |
| UDP vs TCP | No | |
| TTL vs OS | No | |
| Pluggable modules (Rust + WASM) | No | fixed ports |
| Per-module off/record/on | [UNVERIFIED] | |
| Score + reasons | Yes | category scores, `Reason` strings |
| Signed stateless challenge + pass | Yes | HMAC challenge; v2 HMAC token, 300 s |
| C-ABI + forward-auth service | [UNVERIFIED] | standalone HTTP server only |
| Widget + interstitial | Partial | widget confirmed |

Net: its differentiators are behavioural (pointer/input), which we exclude. Overlap with our plan is JA4, datacenter ranges, headless tells and the signed token. Network/timing/hardware/proxy signals and the module architecture are open ground.

## Copy / avoid
1. **Wall-clock as the cost knob.** Server-measured `minAgeMs` floor (1.5 s rising to 15 s) with difficulty capped at 5. Their README argues hash cost is weak (GPU/ASIC beat SHA-256; memory-hard costs phones seconds). Informs stage 2/3 design: price in elapsed time, not hash count.
2. **Bind PoW to signals.** Hash the signals into the PoW input (`prefix:signalsHash:nonce`) so a solution cannot be reused with different signals. Adopt for the challenge/answer format in M3.
3. **Cheap cross-context check.** Widget runs an inline Worker and compares `hardwareConcurrency`, UA and timezone with the page.
4. **Gate separate from score.** Missing PoW withholds the token but is not dispositive. Noisy-OR per category; dispositive floors only for `navigator.webdriver` and CDP injected globals. Matches our "a block needs strong evidence on its own".
5. **Avoid a static JA4 bot list.** They ship it empty; a placeholder copied from the JA4 spec example was actually Chrome's fingerprint. Populate only from observed abuse.
6. **Licence trap.** Only JA4 (TLS) is BSD-3. JA4H/T/L/S/X are FoxIO non-commercial; do not ship them. Our AGPL-plus-exception plan must not bundle them.

Sources: repo README; server-go/{scoring,suspicion,detection (1-420, 780-830),ja4,poppy (1-300)}.go; client/fcaptcha.js (ranges); GitHub API repo + tree. Not read: inputforensics.go, pointer_provenance.go, hidden_page_input.go, input_timing.go, packages/*, open issues, wiki.
