# Scoring contract (v2)

Normative for `detomate-core` (M2) and every wrapper. Pinned by `conformance/score/*.json`. Resolves design open question 1 (proxy context) as a **proposal**; constants are tunable in M5 but the shape is fixed.

## Inputs to the scorer
Per module: its `ModuleDecl`, its owner config (`mode`, optional `weight`, optional `cap`), whether the owner lists it in `human_credit_modules`, and its validated `ModuleOutput` (see `detomate-proto`). Modules that are `off` or self-disabled (unmet needs) never reach the scorer.

## Units
Evidence is measured in **nats of log-odds**. `sigma(x) = 1 / (1 + e^-x)`. The prior is 0 (score 0.5, "unknown = middle"), so missing information starts a client at the middle of the funnel.

## Per-evidence contribution
For each `Evidence` item `e` of a module with weight `w` and cap `cap` (config override, else decl):

```
mag = min(clamp(e.str, 0, 1) * w, cap)
c   = +mag if e.dir == bot, -mag if e.dir == human
eff = 0 if mode == record else c
eff = 0 if e.dir == human and the module is not in human_credit_modules
```
`eff` is added to the log-odds of `e.feed` (bot or proxy). The reason always lists the item, with `eff` (0 in record mode, or for an uncredited human-direction item) and the raw `str`; an uncredited human-direction item's `why` carries the suffix " (no credit: not a human-credit module)".

**Bot-only scoring (v2).** Human-direction evidence lowers a score only when its module is named in `Config::human_credit_modules` (default `["hardware_probes"]`). A bot that drives a real browser passes every check a person passes, so passing earns no credit, and several of those checks are one fact ("our script ran in a browser") counted again and again; only facts that are costly to fake (an ARM CPU and a mobile GPU behind a phone user agent) are allowed to move a score toward human. This applies to both feeds.

## Silence (`ModuleOutput.no`)
| no | effect |
|---|---|
| `could_not_ask` | ignored, always |
| `neutral` | ignored ("no opinion" is not "looks human") |
| `no_answer` | by `decl.silence`: `ignore` 0, `mild` 0.5, `strong` 1.0, times `min(w, cap)`, toward bot, on `decl.feeds[0]`; 0 in record mode |
A `no_answer` yields one reason with `why = "no answer"`.

## Totals
```
L_bot   = sum of eff over feed == bot
L_proxy = sum of eff over feed == proxy
bot     = sigma(L_bot)
proxy   = sigma(L_proxy)
```

## Proxy context (open question 1)
Proxy evidence is context, not an addend. It only counts when proxy-like (`L_proxy > 0`), and only in proportion to how elevated the bot evidence already is:

```
gate    = sigma(L_bot - b0)
L_auto  = L_bot + k * max(0, L_proxy) * gate
auto    = sigma(L_auto)
```
Defaults: `k = 0.5`, `b0 = 0.5`. Unknown bot evidence (`L_bot = 0`) gives `gate = 0.38`; with credited human evidence (`L_bot = -1.2`, only possible from a human-credit module) `gate = 0.15`; two corroborating bot items (`L_bot = 1.2`) give `gate = 0.67`. A datacenter ASN is expressed as direct bot-feed evidence by its module, not through `k`. Human-like proxy evidence never lowers the automation score.

A VPN or relay alone (`vpn` class: proxy item `0.8 * 0.6 = 0.48`, `L_bot = 0`) scores `sigma(0.5 * 0.48 * 0.378) = 0.5227`: under every preset's `high` (0.70 to 0.90), but above an explicit `high` of 0.52 such as the guard's. A VPN is not bot evidence, so it must never be refused on that score: at the passive stage no bot module corroborates it (so it is challenged), and after the probe `L_bot_pos = 0` passes it. Pinned for every preset and the guard's thresholds by `crates/detomate-modules/tests/hardening.rs`.

## Invariants (core tests must enforce)
1. **Bounded:** `|eff| <= cap` per item, and a module returns at most one item per feed (validation rejects duplicates, `MAX_EVIDENCE = 2`), so `cap` bounds a module's total contribution to each score; `cap` is further clamped to a global `MAX_CAP` (default 1.5) so a custom module cannot declare itself unbounded.
2. **No single-signal crossing:** every default cap `<= 0.6`, and `0.6 < logit(high)` for the *strict* preset's high threshold, so one module at its cap cannot reach the high threshold from the middle.
3. Record mode changes no score.
4. Scores are deterministic: same inputs, same bytes out, across platforms (compute in `f64`, round only at the API boundary).
5. Every output carries the verdict version string (`"2"`: bot-only scoring); any change to a constant above bumps it. Score fixtures pin it (`expect.ver`).
6. **No human credit without being named:** a module outside `human_credit_modules` never changes `L_bot` or `L_proxy` through a human-direction item, in any mode.

## Reasons
Ordered by module declaration order, then evidence index. Each reason: module, feed, direction, raw `str`, `eff`, text, mode, optional raw value (record mode only; never persisted by the library).

## Pass line after the probe
Evidence that a client looks human is small by design, and since v2 almost none of it counts, so the question after the probe is whether anything accuses the client. From `Stage::Probe` on the funnel passes a client iff

```
L_bot_pos = sum of eff over reasons with feed == bot and eff > 0
pass iff L_bot_pos <= probe_pass_bot_nats          (Config, default 0.15)
```
The score itself is not consulted for the pass: a client that paid the probe and carries no more than 0.15 nats of bot evidence passes, whatever its proxy evidence or credited human evidence says (a VPN alone has `L_bot_pos = 0`; credited human evidence never cancels an accusation). 0.15 nats leaves room for one faint tell and stays below a lone known-tool user agent (0.24). `probe_pass_bot_nats` must be finite and not negative; `0` means any bot evidence blocks the pass. The passive stage keeps `low`: it passes below `low`. A client above the line goes on as before: probe to heavy to gate, and a score at or above `high` refuses (to the cheapest reachable gate) exactly as in v1, so no refusal above `high` changes except at the passive stage (next section). `probe_margin` is gone.

## Corroboration at the passive stage
At `Stage::Passive` a score at or above `high` leaves the funnel (a gate or, with none configured, a refusal) only when at least `passive_refuse_min_modules` (default 2) **distinct modules** contributed positive `eff` on the bot feed. Otherwise the visitor is challenged (probe) as if it had scored below `high`; the refusal can still come after the probe. A bot-direction item whose `why` is one of `detomate_core::TOOL_UA_REASONS` ("self-declared HTTP library", "headless browser user agent", both from `tls_ua_coherence`) counts as one extra module of its own, so `curl` and its kin are refused on a single request. `0` and `1` disable the rule. Proxy-feed evidence, items with `eff = 0` and a second item of the same module do not count. `min_stage_to_skip_to_gate` keeps its meaning (which stage may reach a gate at all), and clients that cannot run script are not held to corroboration.

## Hard evidence
**Soft evidence may raise the price; only hard evidence may refuse.** The product cannot measure its false-refusal rate on strangers, so refusing must not depend on it.

`Evidence.hard` (default `false`, omitted on the wire when false) is copied to `Reason.hard`; it changes no score. Hard means a real person's unmodified browser cannot produce the finding; anything an honest unusual setup can produce is soft, and in doubt it is soft.

With `refuse_needs_hard` (Config, default `true`) the funnel returns `Gate` or `Block` for a script-capable client only if some reason has `hard`, `feed = bot` and `eff > 0` (a hard item of a record-mode module has `eff = 0` and does not count). Without one, a client that does not pass goes on up the funnel (passive to probe, probe to heavy) and after the heavy stage passes with `Trust::Low`. With one, everything above applies unchanged. A client that cannot run script is unaffected: the no-script policy is the owner's explicit choice.

The complete list of hard items:

| module | `why` | justification |
|---|---|---|
| `tls_ua_coherence` | self-declared HTTP library | No browser names itself `curl` or `python-requests`. |
| `tls_ua_coherence` | headless browser user agent | Only a headless build says `HeadlessChrome`; nobody browses with one. |
| `hardware_probes` | a browser engine the claimed device cannot run | Only Chromium has `deviceMemory`; a user agent for iOS, Firefox or Safari that has it is lying. |
| `hardware_probes` | no graphics card on a datacentre network | Two independent facts. Not certain: a Linux cloud desktop without a GPU produces it too. |
| `hardware_probes` | automation flag | `navigator.webdriver` is `true` only when the browser is under remote control. |
| `render_consistency` | WebGL renderer differs between the page and a worker | One browser has one graphics stack; only rewriting the page's globals splits it. |
| `render_consistency` | WebGL vendor differs between the page and a worker | As above. |
| `render_consistency` | navigator.platform differs between the page and a worker | One browser has one platform (the one real iPadOS pair is excused by the module). |
| `render_consistency` | WebGL function is wrapped | A native function does not show a script wrapper in its stack. |
| `gl_signature` | WebGL readings differ between the page and a worker (a context parameter) | A driver limit read twice is the same number unless one reading was faked. |
| `heavy_rate_vs_device` | heavy solve faster than any browser tab can hash | A rate no tab reaches, timed by the server over a solve of seconds; a stall only lowers it. |

Soft on purpose, though they look damning: a software or virtual renderer away from a datacentre and every other `hardware_probes` rule (virtual machines, remote desktops); `hash_rate_vs_device` even above its impossible line (the stage-2 solve is so short that a late hidden-URL fetch can shrink its measured time to almost nothing); every clock check (clock steps, suspend, custom timer settings); hidden-URL, latency and resource-fetch timing; a difference in `hardwareConcurrency`, language or user agent between page and worker, and a difference in shader scene hashes alone (privacy modes spoof or add noise in one realm); silence.

The `render_consistency` and `gl_signature` items can also come from a fingerprint-spoofing extension, which modifies the browser; they are unverified on real hardware.

## Not decided here
Funnel thresholds and presets (M2), default weights and caps per module (M5, from data).
