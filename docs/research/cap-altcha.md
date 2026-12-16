# Research: Cap and ALTCHA (scout report, 2026-12-16)

Unverified items marked [UNVERIFIED]. Re-check licence and stats before relying on them.

## Cap (tiagozip/cap)

Self-hosted CAPTCHA: PoW + client instrumentation + behaviour capture; server issues signed token. JS only (core, widget, server). Apache-2.0 per README (GitHub API says NOASSERTION; verify). ~8.7k stars, created 2025-01, last push 2026-12-14. Packages: `capjs-core`, `@cap.js/widget`, `capd` (dashboard/rate-limit; not read).

| Planned item | Cap | Notes |
|---|---|---|
| Hash rate vs claimed device | Partial | HashWX flattens GPU advantage; no device-claim cross-check |
| Clock/timezone | Partial | timezone source, `clockRes` flag; cross-check logic [UNVERIFIED] |
| Hidden-URL timing | No | |
| Resource-fetch coherence | No | |
| TLS/JA4+H2 vs UA | No | headers + Web Bot Auth only |
| Hardware probes | Partial | NaN sign byte; no shader/cache probes seen |
| Automation tells | Yes | webdriver, Selenium/Puppeteer/Playwright/Phantom markers, HeadlessChrome UA |
| Throughput/upload | No | |
| GPU render timing | Partial | webglRenderer source only |
| Proxy signals (RTT, ASN, UDP, TTL) | No | |
| Pluggable modules, off/record/on | Partial | per-feature options only |
| Score + reasons | Yes | `bh_*` reason codes with weights; verdict thresholds 0.4 / 0.75 |
| Signed stateless challenge + pass | Yes | JWT HS256 challenge; redeem returns `id:verToken` |
| C-ABI / forward-auth | No | |
| Widget + interstitial | Partial | widget only |

Copy / avoid:
- **HashWX idea:** per-block generated hash functions in WASM reduce GPU advantage (benchmarks unverified). Candidate for stage-3 memory-hard puzzle.
- **Behaviour scorer shape:** validate trace first with bounded sizes; named reasons with weights; a `STRONG` set that forces fail; `traceDigest` for replay detection. Maps to our reasons list and "block needs strong evidence".
- **Token split:** store `id:sha256(secret)`, not the bearer secret.
- **Avoid:** no replay check means a solved challenge redeems repeatedly until expiry. Non-atomic KV replay stores race (Workers KV `consumeNonce`); use an atomic insert.
- **Avoid:** heavy obfuscation (levels 8-10) blocks the event loop ~190-330 ms; do generation off the hot path.
- Difficulty adaptation is static per key in core; adaptive only in `capd`.

Sources: github.com/tiagozip/cap; docs/guide/{workings,hashwx,capjs-core,instrumentation}.md; core/src/{index,crypto,hashwx,behavior (1-300),instrumentation (1-300)}.js; widget/src/src/worker.js (1-300).

## ALTCHA (altcha-org)

Privacy-first CAPTCHA alternative; PoW via SHA / PBKDF2 / Argon2 / scrypt. Core MIT (`altcha`, `altcha-lib`), TypeScript, official server libs in many languages (incl. Rust, Go, Python). Adaptive/risk scoring (Sentinel) is paid. ~3k stars.

| Planned item | ALTCHA | Notes |
|---|---|---|
| Any bot/proxy signal | No (core) | paid tier only [UNVERIFIED] |
| Score + reasons | No (core) | Sentinel only |
| Signed stateless challenge | Yes | HMAC-signed; `verifySolution` checks expiry, signature, solution |
| Replay protection | Yes | `store` with atomic `setIfAbsent` |
| Pass note | Partial | Sentinel signed payloads only |
| Pluggable KDF | Yes | `deriveKey` per algorithm |
| C-ABI / forward-auth | No | |
| Widget + interstitial | Partial | widget only |

Copy / avoid:
- **Replay order:** record the ID only after successful verification via `setIfAbsent`; failures cannot fill the store or burn another client's challenge. Get-then-set races.
- **Prefix guards:** reject empty prefixes (match everything); prefix length < derived key length; signed deterministic key.
- **Validate unsigned fields:** `algorithm` is not covered by the signature and must be checked before use. Apply to every unsigned challenge field.
- **Gap we fill:** open core is PoW only, cost fixed per challenge, not tied to evidence.

Sources: altcha.org/open-source-captcha, /faq; altcha-lib README, docs/{configuration-options,store}.md; altcha src/pow.ts (1-300). Not read: MIGRATION-v2, releases, altcha-lib-rs, Sentinel docs.
