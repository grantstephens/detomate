---
title: Research and prior art
seo_title: "Bot detection research and prior art · Detomate"
description: "The projects and papers Detomate learned from, what each covers, and what Detomate does differently."
section: project
order: 2
---

# Research and prior art

We read the closest open-source projects before building. This page summarises what we found, what we borrowed, and what we chose to do differently. The reading was a scouting pass over each project's documentation and source, not a full audit, and some items are unverified.

## The short version

Nothing we found combines these signals as inputs to an adaptive proof-of-work price. The research shows the pieces separately, mostly as proxy detection, and the open-source projects mostly run plain or lightly adaptive proof of work. Overlap with Detomate is limited to JA4 fingerprints, datacenter ranges, headless-browser tells and a signed token. Network, timing and hardware signals, and the pluggable module architecture, are open ground.

## Projects

**[FCaptcha](https://github.com/WebDecoy/FCaptcha)** (MIT; Go, Node and Python). Self-hosted and invisible: proof of work plus behavioural signals, with every scored reason exposed. Its main signals are behavioural, which Detomate excludes. We took four ideas: price in server-measured elapsed time, not hash count; bind the puzzle to the signals so a solution cannot be reused with other signals; keep the gate separate from the score; and a block needs strong evidence on its own. We avoided shipping a static JA4 bot list.

**[Cap](https://github.com/tiagozip/cap)** (Apache-2.0 per its README; JavaScript). Proof of work plus client instrumentation, with reason codes and weights. It has automation tells (webdriver and framework markers, headless user agents) that are worth borrowing as zero-weight first. We noted its HashWX idea, per-block generated hash functions to reduce GPU advantage, as a candidate for a future heavy puzzle, and its lack of replay protection as something to avoid.

**[ALTCHA](https://altcha.org/open-source-captcha/)** (MIT core). A privacy-first captcha with signed stateless challenges and replay protection. Its open core is proof of work only, with a cost fixed per challenge and not tied to evidence. Its adaptive scoring is a paid tier. We took the replay-set order: record a challenge only after a successful verification, with an atomic insert.

**[Anubis](https://github.com/TecharoHQ/anubis)** (MIT; Go). A reverse-proxy proof-of-work wall with declarative rules and weights. It is a policy engine rather than a classifier. A security advisory (GHSA-6wcg-mqvh-fcvg) showed it honouring a client-supplied header to bypass path rules, so Detomate believes forwarding headers only from a trusted-proxy list. We also share one signing secret per deployment rather than one per process.

Also in the design as context: mCaptcha (variable-difficulty proof of work), Prosopo (edge and TLS signals with a commercial scoring layer), Private Captcha, Friendly Captcha and Cloudflare Turnstile.

## Papers and write-ups

- [CalcuLatency](https://www.usenix.org/system/files/usenixsecurity24-ramesh.pdf) (USENIX Security 2024): cross-layer latency to detect proxy-enabled abuse.
- [Cross-layer RTT differences](https://www.ndss-symposium.org/ndss-paper/the-discriminative-power-of-cross-layer-rtts-in-fingerprinting-proxy-traffic/) (NDSS 2025): weak per connection, much stronger across a visit's several requests.
- [Beyond RTT](https://www.ndss-symposium.org/wp-content/uploads/2026-f2086-paper.pdf) (NDSS 2026): shows an RTT classifier can be defeated by scheduling the handshake, dropping recall from 99% to 8%. We read only the abstract and introduction. So round trip stays modest evidence.
- [botstop on timing side channels](https://incolumitas.com/2026/11/10/the-machine-behind-the-browser/): the source of the hardware probes, and of the lessons that first-version probes flagged 29% of paying customers' views and that new signals should ship at zero weight.
- [GPU render timing](https://arxiv.org/abs/2607.23389): a pilot on 26 human, 273 software-bot and 20 hard-negative sessions on one GPU architecture. A hypothesis, not validated, so we keep it record-only and low priority.
- [SNITCH](https://ndss-symposium.org/wp-content/uploads/madweb25-8.pdf) and [active geolocation of VPN servers](https://www.cs.umd.edu/class/fall2022/cmsc614/papers/proxies-lie.pdf): VPN detection by geolocation and delay.
- [OWASP bot management cheat sheet](https://cheatsheetseries.owasp.org/cheatsheets/Bot_Management_and_Anti-Automation_Cheat_Sheet): proof of work raises the cost of automation but does not establish that a client is human.

The Picasso paper (a device-class fingerprint with a hardware-bound proof of work) is not read yet.

## What Detomate does differently

- It prices the work by evidence rather than charging a fixed cost.
- It leans on signals that measure the machine and the line rather than asking the browser about itself.
- Every signal is a module that is off, record-only or on, and a new one ships record-only until measured.
- Scores come with reasons; the site owner decides what a band does.
- It stores nothing about a visitor once the check is done, apart from record mode, the tuning tool that this site uses and tells you about.

The design says plainly that proof-of-work economics are disputed: critics argue a well-funded attacker barely notices the cost, and one report says many AI scraper bots learned to solve Anubis challenges. Detomate's answer is to scale the price with evidence and pair proof of work with signals that are costly to fake together. Whether that holds up is what the [field notes](/field-notes/) track.

See also [how it works](/how-it-works/).
