# Hardware probes contract (v2)

Normative for `client/src/loader.js` (+ tests), `crates/detomate-modules`, `crates/detomate-service` (payload handling only), `demo/detomate.toml`, `demo/harness/report.mjs` and the module docs. Design: `docs/design.md` "Hardware probes" ("judge the claim, never a fixed threshold; probes cross-check each other; about 50 ms"). Ships **record-first**: the module is `record` mode in the demo like the others, and its rules are small and about *mismatches between the claim (user agent) and the hardware*, never fixed speed thresholds.

## 1. Client probes (stage 2, before the hidden request and before the solve)
Run once per page load, after the latency pings and before `s0` is built, on the main thread, total budget about 50 ms (`HW_BUDGET_MS = 60` hard stop: skip the remaining probes). Every probe is wrapped so an exception or a missing API only omits its field; the module key is always present when the script ran. Result goes into `s0` as `hardware_probes` (so it is covered by the signals hash):
```json
{"hardware_probes": {
  "nan": 255,                       // top byte (0..255) of the bit pattern of a runtime-computed NaN
  "gl": {"renderer": "ANGLE (...)", "vendor": "Google Inc. (...)"},   // or null when no WebGL context; key absent = not attempted
  "chase": {"16": 1.6, "64": 2.7, "256": 3.05, "1024": 8.85},          // ns per dependent load by working-set KiB
  "cores": 6, "touch": 0, "mem": 8,                                    // hardwareConcurrency, maxTouchPoints, deviceMemory (omit when absent)
  "ms": 31.5,                                                          // wall time the probes took
  "wd": true                                                           // only when navigator.webdriver === true; else absent
}}
```
- **nan:** write `zero / zero` into a `Float64Array(1)` (where `zero = Number(String(0))` so the engine cannot constant-fold) and read the sign/exponent byte through a `Uint8Array` view (index 7, little-endian). x86 hardware gives `0xff`; ARM gives `0x7f`. (Measured: headless Chromium on x86 reads 255 for `0/0` and 127 for the literal `NaN`, which is why the computed form is used.)
- **gl:** create a `canvas` WebGL context (`webgl`, falling back to `experimental-webgl`); `null` when none. Renderer/vendor from `WEBGL_debug_renderer_info` (`UNMASKED_RENDERER_WEBGL` / `UNMASKED_VENDOR_WEBGL`), else `gl.getParameter(gl.RENDERER)`; each string truncated to 200 chars. Release the context (`WEBGL_lose_context`) when done. No shader timing in v1 (datapoint first).
- **chase:** pointer chase over an `Int32Array` forming one random cycle (Sattolo shuffle; build the array without `Array.from`) for working sets of 16, 64, 256 and 1024 KiB. Warm up 20 000 hops, then time batches of hops with `performance.now()` until at least `max(2 ms, 20 x timer resolution)` has elapsed or 400 000 hops were done; report ns per hop rounded to 2 decimals. Stop early (omit larger sizes) when `HW_BUDGET_MS` is reached.
- **cores / touch / mem:** the three navigator values when they are finite numbers.
- When `window`/`document`/`navigator` pieces are missing (worker-less tests) the corresponding fields are omitted.

## 2. Service
No new endpoint. The payload arrives in `s0`/`s1` like any module payload; the service's existing validation (size, reserved keys) applies and unknown module names are dropped. Add `hardware_probes` to the modules the service knows if it keeps a list; nothing is injected server-side.

## 3. Module `hardware_probes` (stage `Probe`, needs `ClientScript`, feeds `[Bot]`, weight 0.6, cap 0.6, silence `Ignore`)
Inputs: `cli` = the payload above (the module's own payload, not nested), `sig.ua` via `ua::parse` (device class Phone/Tablet/Desktop/Unknown and OS family; extend `ua.rs` only as needed, with tests). Numbers and strings are read defensively (wrong types, NaN, huge strings are ignored; strings are matched on their first 200 characters, case-insensitively).
- `cli` absent or no usable field (`nan`, `gl`, `chase` all unusable) -> `NoAnswer`.
- Facts: `chromium` = the UA is Chromium-family (`ua::parse(..).chromium`: Chrome, Edge, Opera, Samsung Internet; not Firefox, not Safari, not the WebKit-based iOS builds `CriOS`/`EdgiOS`); `x86 = chromium && nan == 255`, `arm = chromium && nan == 127` (Firefox and Safari canonicalize the NaN bit pattern, so the byte says nothing about their CPU; it is still recorded in `val`); `renderer` = `gl.renderer`; `software = renderer matches swiftshader|llvmpipe|softpipe|software|basic render|microsoft basic`; `desktop_gpu = renderer matches nvidia|geforce|quadro|radeon|amd |rtx|gtx|iris|uhd|intel(r)|intel\(r\)|arc ` ; `mobile_gpu = renderer matches adreno|mali|powervr|tegra|apple gpu|apple a|apple m` (`NVIDIA Tegra` is an Android GPU); `mobile_ua = device in {Phone, Tablet}`; `desktop_ua = device == Desktop`.
- Rules, one evidence item (the strongest applicable bot rule; else the human rule; else a zero-strength datapoint), all feed `Bot`:
  0. `wd == true` -> bot `str 1.0` "automation flag", hard (`docs/contracts/scoring.md`, "Hard evidence"); enough on its own, even with no usable hardware field. `val` also carries `wd` (bool).
  - `mem` present (only Chromium has `deviceMemory`) and the UA is iOS, Firefox or Safari -> bot `str 1.0` "a browser engine the claimed device cannot run", hard.
  - `mem` present and `gl == null` -> bot `str 0.5` "no graphics card" (Chromium draws in software when it has no card, so no WebGL at all is as telling; the network is scored by `asn_geo_rdns`, not here).
  1. `mobile_ua && desktop_gpu && !mobile_gpu` -> bot `str 0.7` "mobile agent with a desktop GPU".
  2. `mobile_ua && x86 (nan present)` -> bot `str 0.5` "mobile agent on x86 floating point". (Android-x86 emulators and desktops spoofing a mobile UA; an ARM phone reads 127.)
  3. `software` -> bot `str 0.5` "software-rendered GPU".
  4. `desktop_ua && mobile_gpu && !desktop_gpu && renderer does not match apple` -> bot `str 0.0` "desktop agent with a mobile GPU": a datapoint only, because Snapdragon Windows laptops, ARM Chromebooks and Android "desktop site" mode are real devices that do this. (Apple GPUs appear on Macs with an Intel UA, so Apple strings are excluded.)
  5. `gl == null` (context creation failed, key present) and the UA claims a browser -> bot `str 0.2` "no WebGL".
  7. (v0.5.13) `mobile_ua && touch == 0` (`cli.touch` present and exactly 0; an absent or other value is nothing) -> bot `str 0.4` "mobile agent with no touch points". A second line behind the graphics rules: it fires when they do not (a bot on a real GPU that only fakes the UA). Measured 23 Dec: 31 of 31 hits on a desktop Chromium with an iPhone UA, 0 hits in 40 real phone loads (all reported 1 to 5). Playwright's own phone emulation reports 1, so it is the first thing a careful bot fixes; real Android devices also report 1 (6 of 33 loads), so 1 is never judged. Desktop agents are never judged on touch, and an iPad in desktop mode (a Mac UA with 5 points) is a desktop agent. UNVERIFIED on real visitors beyond those loads. The rule sits last in the list: the strongest applicable rule still wins, and a bot item beats rule 6's human credit.
  6. Human (the only human-direction item that lowers the score by default: `hardware_probes` is the one module in `human_credit_modules`, since an ARM CPU with a mobile GPU behind a phone user agent is costly to fake; it needs a Chromium UA, so Firefox and Safari phones earn no credit): `mobile_ua && arm && mobile_gpu` -> human `str 0.2` "hardware matches the claimed mobile device"; `desktop_ua && x86 && desktop_gpu && !software` -> human `str 0.2` "hardware matches the claimed desktop".
  7. Otherwise `str 0.0`, dir Human, why "hardware measured".
- `val` always: `{ "nan", "renderer", "vendor", "gl_null" (bool, true when the key is present and null), "c16", "c64", "c256", "c1024" (ns per hop, Nil when absent), "r1024_16" (c1024 / c16 when both usable and c16 > 0, else Nil), "cores", "touch", "mem", "ms", "dev" (device class word), "net" is not used }`; missing fields are Nil.
- No rule uses the chase timings or `cores`; `mem` counts only by being present, and `touch` only in rule 7: they are datapoints for later. Never a fixed speed threshold.

## 4. Report, docs, tests
- `demo/harness/report.mjs`: add the module to its module table and a small table per label of the median `nan`, share with `gl_null`, the renderer (most common) and `c16`/`c1024`/`r1024_16`.
- `docs/contracts/modules.md`: new section 11 in the existing style; `demo/detomate.toml`: record mode.
- Module tests: each rule at its boundary (including a Mac Intel UA with an Apple GPU and either NaN byte producing no accusation, an Android phone with Adreno + 127 producing the human item, an Android UA with `ANGLE (NVIDIA ...)` the strongest bot item, rule precedence when several fire), no-answer cases, hostile input never panics (wrong types, NaN, inf, 64 KiB strings, huge arrays), every output passes `validate_output`.
- Engine test: in `on` mode a clean phone payload on a mobile UA does not move `auto` above where the same load scores without the module; a mismatching payload raises `bot` by exactly `0.5 * 0.4`-ish per the scorer (assert it rises and that one module at its cap cannot cross the strict `high`).
- Client tests (`client/test`): with injected fakes for `window`, `document`, `navigator` and `performance`: payload shape; budget stop; a thrown WebGL error only omits `gl`; `gl: null` when no context; the NaN byte read from the computed form; sizes omitted after the budget; the probe result is part of `s0` (and so of the signals hash). Size budget: raise `js_budget` in `client/build.sh` to `24576` (the probes need about 2 KB) and keep the wasm budget.
- Browser check (lead): real Chromium and the phone record the payload; no probe takes more than 60 ms.
