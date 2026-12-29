---
title: How it works
seo_title: "How Detomate works: scores, puzzles, thresholds"
description: "The three-stage funnel, bot, proxy and automation scores, thresholds, the price curve, gates, the pass note and what each check measures."
section: product
order: 2
---

# How it works

Detomate prices a page load by how automated it looks. This page covers the funnel, the scores, the thresholds, the gates, the price curve, the pass note and what is measured. For the settings themselves see [configuration](/docs/configuration/) and the [module reference](/docs/modules/).

<aside class="invite" data-calibrate-invite data-nosnippet hidden aria-label="Help tune Detomate">

**Help tune Detomate in about 40 seconds.** We need real visits from real people on all kinds of phones, computers and networks, and we have very few. Press one button and a short slide show runs by itself. It labels your visits as a person on your device, so the data has ground truth, and your IP address is never stored.

<a class="btn primary" href="/calibrate/">Take part</a> <button type="button" data-invite-dismiss>Not now</button>

</aside>

## The funnel

There are three stages. Each is cheap to the client compared with the next, and a client only moves up when its running score looks off. The score is checked against the owner's thresholds at the end of each stage.

**Stage 1, passive.** Only what the server sees for free: the address's network class (hosting, residential, mobile, VPN), the user agent and TLS fingerprint where available, headers, and how the page's other files are fetched. The client does nothing. A client we can see little about starts in the middle of the score range, so missing information means a quick probe rather than a free pass.

**Stage 2, probe and small puzzle.** In one round trip the browser script runs its checks and a small SHA-256 puzzle. Up to six round-trip pings come first (within a 1.2 second budget, but always a second one unless the first took over 3 seconds, so a slow path still gives the server a gap to time), then a short hardware probe (about 30 ms in headless Chromium, 60 ms hard stop) while a short-lived same-origin worker reports its own graphics renderer and browser values for comparison with the page's (0.4 second hard stop), then the hidden request and the clock checks. The puzzle is also a measurement: its solve rate is compared with the device the user agent claims.

**Stage 3, heavy.** For clients still above the pass line. A memory-hard puzzle of a different kind from stage 2, so a farm that solved the small puzzle cheaply gets no head start. Its difficulty is set from the measured hash rate. An upload test runs at the same time, sent in small chunks and time-boxed (1.5 seconds by default), and timed by the server's own clock. An owner can ask more bytes of a visit that looks proxied, since proxies charge by the byte; not sending them, or sending them from another network, adds to the score.

<!--fig:flow|The three stages. A client leaves as soon as its score is low enough and never moves backwards.-->

Visitors without JavaScript still get a stage-1 score. A no-script client's score is capped so it can never look as clean as a fully measured browser. Which gate it meets is the owner's choice.

## Scores

Every check returns three values from 0 to 1, each with the list of signals that moved it.

- **Bot:** how bot-like the client looks.
- **Proxy:** how proxy-like the connection looks. It is reported separately because they are different facts: plenty of humans use VPNs and plenty of bots connect from residential lines.
- **Automation:** the dial the funnel uses. It is the bot score adjusted by proxy context.

Under the hood each signal is a bounded amount of evidence in log-odds. Amounts are summed per score and squashed to 0 to 1. A client with no evidence scores 0.5.

Proxy evidence is context, not an addend. It only counts when it points to a proxy, and only in proportion to how elevated the bot evidence already is. A human on a VPN looks like a normal browser behind a different network, so it costs them little. Human-like proxy evidence never lowers the automation score. A datacenter address is expressed as direct bot evidence by the network module instead.

Each module's contribution is capped at 0.6 nats by default. A single finding at that cap scores 0.646, which is over `high` on the balanced and strict presets, so one strong finding is enough after the probe; refusing on the very first request still takes two modules. Scores are deterministic and every output carries a verdict version (now `2`), so tuning is traceable. Evidence for "this is a person" counts only from the hardware probes; other modules show it in their reasons with no effect on the score, because a client can supply those values itself.

## Presets and thresholds

One dial, two thresholds on the automation score. A preset sets both and only moves thresholds; it never switches modules on or off.

| Preset | Low | High |
| --- | --- | --- |
| relaxed | 0.45 | 0.75 |
| balanced (default) | 0.40 | 0.64 |
| strict | 0.35 | 0.57 |

Owners can give explicit numbers instead. With the default settings a first request never scores below 0.5, so in practice every visitor without a pass does the stage-2 check. Below **low** a client is let in. Between low and **high** it goes through the next stage. Above high it goes to a gate.

After the probe, a client that has paid passes when the evidence of automation against it is small: the sum of its positive bot-direction contributions is at most `probe_pass_bot_nats` (default 0.15 nats). That replaces an earlier "low plus a margin" pass line, which a clean human could miss and a bot with mild signals could clear. The passive stage uses plain `low`, and a score at or above `high` at the passive stage refuses only when at least two different modules contributed to it (a known command-line client counts as one by itself); otherwise the visitor is challenged. See [field notes](/field-notes/) for how the first rule came about.

**The score refuses, and `high` is the dial.** A script-capable visitor is turned away only at a score of `high` or more; under it, one that does not look clean pays the bigger puzzle and is then let in with low trust. An owner who also wants proof can set `refuse_needs_hard`, so that refusing needs at least one finding a real person's unmodified browser cannot produce. It is off by default.

These numbers are not final. They are set from data, and we are still collecting it.

## Gates

At the top of the funnel sits a gate. A gate is told the score and reasons and either lets the client in, sends it somewhere (an email check, a second factor, another captcha, any URL) or refuses it. Refusing is the default when none is supplied. Each gate declares what it costs, so cheap gates can be reached early and expensive ones only after the heavy stage. A block should need strong evidence on its own, such as no answer at all, because a high score alone should not lock out a real person.

Two levers are independent: the price curve, and an optional block line above it. A bot that happily pays simply pays. The block line is for bots that do not care about price, and it can be switched off.

Today the heavy stage is built and the service's gate is the cheapest one. Choosing a gate by proxy score is not built; see the [roadmap](/roadmap/).

## The price curve

Stage 2 difficulty rises linearly with the automation score, from 12 leading zero bits at the low end to 20 at the high end by default. Each extra bit doubles the expected work.

Stage 3 difficulty is sized to a target time (3 seconds by default). It is set from the larger of the stage-2 hash rate (counted as at most 5 million per second) and a device-class floor, because the short stage-2 solve under-reads on real phones. A fast reading still gets a harder puzzle.

**The proxy-scaled heavy puzzle.** On top of that, a client that looks like a proxy gets extra bits: 3 per nat of proxy log-odds by default, at most 4 extra, all within the configured maximum. A hosting address adds one bit, which doubles the work. A neutral or human-looking connection adds none.

We measured this once with a temporary service and real Chromium: about 1.5 seconds on average for a home address, about 3.0 seconds for a hosting one, three loads each. A small sample. It also costs a human on a VPN the same as a bot on a hosting address, because the score cannot tell them apart. The price is a reason to charge more, not a verdict.

<!--fig:price|The stage-2 puzzle: 12 bits up to a score of 0.3, rising to 20 bits at 0.9. With the default settings a visit nothing is known about starts at 0.5, so every visitor without a pass solves one of about 15 bits or more.-->

## The pass note

When a client passes, the service issues a signed note with an expiry. It says only "this client passed before": a score band, issue time, expiry, a hash of coarse hardware features and a hash of the client's network. It carries no identifier of the visitor. It is accepted only from the same kind of browser on the same network it was issued to, and only for a limited number of requests (300 by default); after that the visitor is challenged again. Your backend can also verify it with one call.

Challenges are signed blobs with a five-minute life. The only server-side memory is a set of hashes of challenges already answered, deleted at expiry. The signing secret is created at first start and stored by the deployment. Rotating it invalidates every note at once.

Starting a returning client at its previous band, instead of passing it outright, is not built; see the [roadmap](/roadmap/).

## What is measured

Each signal is a module with the same shape. A module is off, record-only (runs, appears in the reasons, carries zero weight) or on. Details are in the [module reference](/docs/modules/).

- **Network class, location and reverse DNS:** whether the address is in hosting, VPN, residential or mobile ranges, from public lists.
- **TLS fingerprint against user agent:** whether the handshake looks like the browser the client claims. Modest weight, because capable scrapers copy it.
- **Resource-fetch coherence:** whether the page's CSS, scripts and favicon arrive in a browser-like pattern. Works without JavaScript.
- **Hash rate against the claimed device:** the stage-2 puzzle solve rate against the device class in the user agent.
- **Clock and timezone consistency:** the client's own clocks against each other and the timezone against the network's country. Never trusts the client clock, only its consistency.
- **Hidden-URL timing:** a request to an unguessable per-load address, checked for timing and script-initiated headers.
- **Heavy rate against the claimed device:** how fast the heavy puzzle was solved.
- **Latency and upload:** round trips and upload speed, timed by the server, against the network class; whether the browser's own connection took longer to open than to encrypt, the mark of a relay; and whether the upload asked for was actually sent.
- **Render consistency:** the graphics renderer, platform name and a few browser values as the page reports them, against the same values as a short-lived same-origin worker reports them. A browser agrees with itself; tools that rewrite what the page sees usually do not reach the worker.
- **Graphics signature:** the server picks, for each visit, 8 of 25 graphics limits (three from a set where real graphics cards differ from software renderers, five at random) and 2 of 64 small test drawings at random, and the browser reports them from the page and from a worker. Limits that match a software renderer (a graphics card made of CPU code) while the browser claims a real GPU are bot evidence. The random choice is the point: a tool that fakes one device cannot know which questions it will be asked, so it has to fake all of them. The drawing hashes are only recorded for now, to learn what real devices produce. Record-only on this site.
- **Hardware probes:** the user agent's claim against runtime floating-point behaviour, the graphics renderer and memory access timing. These judge mismatches with the claim, never a fixed speed.

<!--fig:signals|Every check, by the stage it runs in. All thirteen are on or record-only according to the owner's configuration.-->

<!--fig:random|The graphics check asks different questions every visit: 8 of 25 limits and 2 of 64 drawings, chosen by the server.-->

Behavioural signals such as mouse movement are out of scope.

## The record-first workflow

Nothing ships scored until it has been counted on real traffic.

1. Run traffic through a demo in record mode. Every signal is logged with its raw value and carries no weight. Simulated bots from public automation suites give the bot side its ground truth.
2. Derive default weights from the data, from humans as well as bots.
3. Run a live site in record mode, where false positives show up.
4. Turn signals on one at a time, weakest evidence last.

A rule change can be tried before it ships. The record keeps what each check was given, not only what it concluded, so `detomate-service replay` runs the engine again over past visits with the new weights or threshold and lists who would now be refused or let in, and why. It can only judge what was recorded: a visitor who was let through early has no later measurements.

We are between steps 1 and 3. This website is the live site: see [help tune Detomate](/calibrate/). The honest limits of this approach are in [field notes](/field-notes/).
