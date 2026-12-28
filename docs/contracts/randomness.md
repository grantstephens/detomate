# Per-visit randomness (contract, v0.4.0)

Normative for `crates/detomate-service` (profile, payload schema, injection), `crates/detomate-modules` (`gl_signature`), `client/src` (`glpool.js`, `loader.js`, `worker.js`), `site/src/assets` (`physics.js`, `glpool.js` copy) and `deploy/*.toml`, `demo/detomate.toml`.

## 1. Why, and what this is not
The code is public, so every fixed check is a patch spec: the two bots that patch the page and the Worker in the same way beat `render_consistency` 10/10. Randomness only helps when the visitor cannot know in advance WHAT will be looked at, and when answering everything coherently is expensive. Two levers, both chosen per visit by the server:
1. **Parameter pool.** 25 WebGL readings; each visit is asked 8 of them. A bot must present every one coherently with the device it claims, not just the renderer string.
2. **Scene bank.** 64 seeded shader scenes; each visit renders 2 of them and reports a pixel hash. A bot cannot pre-compute the output of a GPU it does not have. The server holds no reference yet: the hashes are recorded so a reference per (renderer, scene) can be learned from real visitors (population data, not a hard-coded table). They are NOT scored in v0.4.0.

**Retry hazard (read this before changing anything).** If the set of checks that run were random, a bot with an incomplete patch would simply retry with a fresh browser until it drew a subset that misses its gap. So: every module always runs; only the details of two probes vary; and nothing here lowers a bar. Randomness raises the cost of one attempt; it does not remember failures (that needs a privacy decision, not built).

Not built, on purpose: random worker URLs and random extra realms (a bot that intercepts worker script requests covers them at no cost: measured).

## 2. Profile (service)
Chosen when a **probe** (stage 2) challenge is issued (`/check` probe and `/api/start`), with the OS CSPRNG already used for load ids:
- `g`: 8 distinct integers from `0..=24`, ascending, STRATIFIED (v0.4.2): 3 drawn from the anchors `{2, 3, 4, 10, 11, 12, 21, 22}` (the readings both real GPUs recorded on 22 Dec, a Mali-G715 phone and a Radeon 780M desktop, report differently from SwiftShader), the other 5 from everything left. Without this a real phone was about 1.2% likely, and the desktop two limits from, drawing eight readings that all matched SwiftShader and being taken for a spoofed software renderer. The anchors come from two devices: add to them when more real GPUs are recorded, never remove one a recorded GPU matches SwiftShader on. The draw stays random enough that a bot cannot skip any one anchor (each is asked in about 3 of 8 visits).
- `s`: 2 distinct integers from `0..=63`, ascending.
It is stored with the load (the `Load` record), is NOT part of the signed challenge token, and is not issued for the heavy stage. A load without a profile (older state) simply has none.

The `probe` `Next` object and the interstitial's embedded JSON gain one field: `"p": {"g":[..8..],"s":[..2..]}`. Absent `p` means "ask nothing"; a client that gets none sends no `gl_signature`.

## 3. Client payload
Module name `gl_signature`, inside `s0` (hashed with the other signals), collected next to `render_consistency`:
```json
{"gl_signature": {"r": "<page UNMASKED_RENDERER or RENDERER, 200 chars>",
  "page":   {"g": {"0": "8192", "5": "31"}, "s": {"7": "d88c0103", "40": "0cc6c156"}},
  "worker": {"g": {"0": "8192", "5": "31"}, "s": {"7": "d88c0103", "40": "0cc6c156"}}}}
```
- Keys of `g` and `s` are the decimal indices as strings; only the asked ones, a reading that cannot be made is left out. `worker` is omitted when no Worker or no `OffscreenCanvas` WebGL is available.
- Values: `g` values are strings of at most 32 characters; `s` values are 8 lowercase hex characters.
- The readings come from `client/src/glpool.js` (`readPool(create, idx)` and `renderScene(create, id)`), the same code on the page (a `canvas`) and in the Worker (an `OffscreenCanvas(48,48)`). The pool order is fixed forever: append only.
- Timing: it runs concurrently with the hardware probes, inside the existing hardware/render time budget; it must not delay the solve noticeably (a few ms on hardware, tens on software rendering). Any failure omits the field; never throws.

## 4. Service handling
- `SCHEMA` (payload.rs): `gl_signature` client keys `r` `page` `worker`; server key `asked`. Inside `page` and `worker` only `g` and `s` survive; inside those only keys that were ASKED (`g` keys in `profile.g`, `s` keys in `profile.s`), values truncated/validated (`g`: at most 32 chars, `s`: exactly 8 lowercase hex, else dropped). `r` is cut to 200 characters. Over 4096 bytes: dropped whole (existing rule).
- Server key `asked` injected before evaluation: `{"g":[..],"s":[..]}` (the load's profile; absent when the load has none).
- Nothing new in the record line: the module's `val` and the trimmed `cli` carry the readings and `asked`. The record is the research data.
- The `rel` hash covers the new module's config like any other.

## 4b. SwiftShader signature (measured 21 Dec, Chrome 159 headless, SwiftShader Vulkan, both realms identical, the stealth plugin changes none of them)
| idx | value | idx | value | idx | value |
|---|---|---|---|---|---|
| 0 | `8192` | 8 | `32` | 16 | `15,15,10` |
| 1 | `16384` | 9 | `64` | 17 | `31,30,0` |
| 2 | `8192` | 10 | `1,1` | 20 | `16` |
| 3 | `4096` | 11 | `1,1023` | 21 | `2048` |
| 4 | `4096` | 12 | `8192,8192` | 22 | `2048` |
| 5 | `31` | 13 | `4` | 23 | `8` |
| 6 | `16` | 14 | `127,127,23` | 24 | `65536` |
| 7 | `32` | 15 | `127,127,23` | | |
Indices 18 (extension count) and 19 (extension-name hash) are recorded but NOT part of the signature: they change with every Chrome version. **UNVERIFIED on real GPUs**: ANGLE on Vulkan reports some of these same limits on real hardware (4096 uniform vectors, 31 varyings are Vulkan-derived), so a real Vulkan-backed GPU may match several; the rule below needs 5 or more answered readings to ALL match, and ships `record` until real-GPU values (the hidden `/physics/` page now dumps the whole pool) show it does not misfire.

## 5. Module `gl_signature` (crates/detomate-modules/src/gl_signature.rs)
Stage `Probe`, needs `ClientScript`, feeds `[Bot]`, weight 0.4, cap 0.6 (the scoring contract's no-single-signal-crossing rule: every default cap is at most 0.6, so no module can refuse a visitor alone), silence `Ignore`, NOT a human-credit module (no human-direction item is ever emitted, except the zero-strength datapoint). Input: `cli` (its own payload, including the injected `asked`). Read defensively. Rules, one evidence item, the strongest applicable:
1. **Realms differ** (parameters only; scene hashes are recorded, never scored): for any asked index in `g` present in BOTH `page` and `worker` with different values -> bot `str 0.5` "WebGL readings differ between the page and a worker".
2. **Software signature**: let `E` = the eligible indices (the 23 in the table in 4b: 0 to 17 and 20 to 24) that are asked and answered by `page`, `n = |E|`, `m` = how many equal the table. When `n >= 5` and `m == n`: if `r` (lowercase) matches `swiftshader|llvmpipe|softpipe|software|basic render|microsoft basic` -> `str 0.0` datapoint "software renderer, as it says" (the hardware module already speaks); if `r` is empty or absent -> bot `str 0.5` "its WebGL limits are a software renderer's and it gave no renderer"; otherwise bot `str 0.6` "claims a hardware GPU but its WebGL limits are a software renderer's".
3. Otherwise `str 0.0`, direction Human, why "WebGL readings measured" (a datapoint, no credit).
`NoAnswer` when the payload is absent or no `g` reading is usable. `val` always carries: `r`, `n`, `m`, `mm` (number of mismatching indices between realms, scenes included), `asked_g`, `asked_s`, `g` (page readings), `s` (page scene hashes), `ws` (worker scene hashes) so the record keeps everything for later reference building.

## 6. Config
`crates/detomate-modules` registers `gl_signature` (default mode `record`). `deploy/detomate.prod.toml` and `demo/detomate.toml`: `[engine.modules.gl_signature] mode = "record"`. `deploy/detomate.guard.toml`: `mode = "on"` since v0.4.3 (after the stratified draw and real-GPU data from two devices); the main site stays `record`. A module that is not mentioned must still load (existing defaults rule).

## 7. Physics page
`/physics/` output gains `pool` (all 25 readings from the page, `readPool(create, [0..24])`) and `scenes` (an array of 64 hashes, scene 0..63, from the page) next to the existing fields, so real devices give the reference values. `site/src/assets/glpool.js` is a byte-identical copy of `client/src/glpool.js` (a client test asserts equality); `physics.js` loads it as an ES module (`<script type="module">`), nothing is sent anywhere.

## 8. Tests that must exist
- service: the profile has 8 and 2 distinct in-range values, differs between loads, rides on the `probe` object and the interstitial JSON, is absent for heavy; the payload is trimmed to asked keys and bad values; `asked` is injected; no profile -> no `asked`.
- modules: each rule with a table-driven test, NoAnswer, hostile input never panics, the table in the code equals section 4b.
- client: `readPool` and `renderScene` against fake contexts (never throws, out-of-range ignored, 'none' for missing webgl2), the loader sends `gl_signature` only when `p` is present and only the asked keys, the glpool copy is identical.
