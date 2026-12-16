# Scoring contract (v1)

Normative for `detomate-core` (M2) and every wrapper. Pinned by `conformance/score/*.json`. Resolves design open question 1 (proxy context) as a **proposal**; constants are tunable in M5 but the shape is fixed.

## Inputs to the scorer
Per module: its `ModuleDecl`, its owner config (`mode`, optional `weight`, optional `cap`), and its validated `ModuleOutput` (see `detomate-proto`). Modules that are `off` or self-disabled (unmet needs) never reach the scorer.

## Units
Evidence is measured in **nats of log-odds**. `sigma(x) = 1 / (1 + e^-x)`. The prior is 0 (score 0.5, "unknown = middle"), so missing information starts a client at the middle of the funnel.

## Per-evidence contribution
For each `Evidence` item `e` of a module with weight `w` and cap `cap` (config override, else decl):

```
mag = min(clamp(e.str, 0, 1) * w, cap)
c   = +mag if e.dir == bot, -mag if e.dir == human
eff = 0 if mode == record else c
```
`eff` is added to the log-odds of `e.feed` (bot or proxy). The reason always lists the item, with `eff` (0 in record mode) and the raw `str`.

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
Defaults: `k = 0.5`, `b0 = 0.5`. Unknown bot evidence (`L_bot = 0`) gives `gate = 0.38`; a human on a VPN (`L_bot = -1.2`) gives `gate = 0.15`, so a VPN costs about `0.5 * 1.0 * 0.15 = 0.08` nats; two corroborating bot items (`L_bot = 1.2`) give `gate = 0.67`. A datacenter ASN is expressed as direct bot-feed evidence by its module, not through `k`. Human-like proxy evidence never lowers the automation score.

## Invariants (core tests must enforce)
1. **Bounded:** `|eff| <= cap` per item, and a module returns at most one item per feed (validation rejects duplicates, `MAX_EVIDENCE = 2`), so `cap` bounds a module's total contribution to each score; `cap` is further clamped to a global `MAX_CAP` (default 1.5) so a custom module cannot declare itself unbounded.
2. **No single-signal crossing:** every default cap `<= 0.6`, and `0.6 < logit(high)` for the *strict* preset's high threshold, so one module at its cap cannot reach the high threshold from the middle.
3. Record mode changes no score.
4. Scores are deterministic: same inputs, same bytes out, across platforms (compute in `f64`, round only at the API boundary).
5. Every output carries the verdict version string; any change to a constant above bumps it.

## Reasons
Ordered by module declaration order, then evidence index. Each reason: module, feed, direction, raw `str`, `eff`, text, mode, optional raw value (record mode only; never persisted by the library).

## Pass line after the probe
Clean-looking evidence is small by design, so a client that paid the probe and looks entirely clean still projects at about 0.415 and could never get under `low` (0.35-0.45). From `Stage::Probe` on the funnel passes a client below `low + probe_margin` (`Config::probe_margin`, default 0.07: 0.42 strict, 0.47 balanced, 0.52 relaxed); the passive stage keeps `low`. Validation requires `probe_margin` finite, not negative, and `low + probe_margin < high`. Thresholds on the `Scores` themselves are unchanged. Clients that stay above the line go to the heavy stage, or to a gate where heavy is not built.

## Not decided here
Funnel thresholds and presets (M2), default weights and caps per module (M5, from data).
