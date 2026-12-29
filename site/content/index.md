---
title: Detomate
seo_title: "Detomate: open-source bot detection that prices each visit"
description: "Detomate is open-source bot detection that prices each page load by how automated it looks. Clean browsers pay almost nothing; bots pay more."
section: product
order: 1
---

# {{name}}

**{{tagline}}** Open source, self-hosted, and tuned on real visits.

<p class="cta"><a class="btn primary" href="{{repo}}" rel="noopener">View the source on GitHub</a> <a class="btn" href="/how-it-works/">How it works</a> <a class="btn" href="/block-test/">Try the blocking</a></p>

**Add it with your coding agent.** Paste this into it ([what it will read](/agents.md)):

<div class="agent-line">

```text
Add Detomate bot protection to my site. Read {{url}}/agents.md and follow it.
```

</div>

<!--fig:hero|Detomate sits between visitors and your site. A person pays a fraction of a second; a script pays more, or is refused.-->

Detomate decides how much work a client must do before a request is accepted. A flat proof of work charges everyone the same, so a scraper with plenty of resources pays once and walks through. Detomate makes the cost follow suspicion instead: a clean-looking browser pays very little, and a client that looks automated pays more.

It is for people who run a website, a form or an API and want to raise the cost of automated traffic without handing visitors to a third party. It reports scores with reasons. The site owner decides what each band does.

**The name.** *Detomate* is *de-automate* run together: it takes the advantage out of automating requests by making automation cost more.

<aside class="invite" data-calibrate-invite data-nosnippet hidden aria-label="Help tune Detomate">

**Help tune Detomate in about 40 seconds.** We need real visits from real people on all kinds of phones, computers and networks, and we have very few. Press one button and a short slide show runs by itself. It labels your visits as a person on your device, so the data has ground truth, and your IP address is never stored.

<a class="btn primary" href="/calibrate/">Take part</a> <button type="button" data-invite-dismiss>Not now</button>

</aside>

<aside class="oss" aria-labelledby="oss-h">

## Open source {#oss-h}

Everything is in one public repository: the Rust service and scoring, the browser client, this site and the test data. Read it, run it, change it. The licence is **{{license}}** ([AGPL text]({{license_url}}), [the exception]({{exception_url}})).

- **Free.** Price: $0 (free). It costs nothing: no paid plans, no hosted service, no licence keys. Delivery: source on GitHub and a `ghcr.io` image, with a [quickstart](/docs/quickstart/). See [pricing](/pricing/). (The "price" in the tagline is work asked of a visitor's browser, not money.)
- **Self-hosted.** No account, no API key, no call home. It runs on your own server, next to your site.
- **Auditable.** Every score comes with its reasons, and every field this site records about its own visitors is listed on the [data page](/data/).
- **Copyleft.** You can run it unmodified without publishing anything. If you modify it and let other people use that version over a network, the AGPL asks you to share your changes.
- **A plugin exception.** Plugins, wrappers and separate modules that talk to Detomate only through its published interface can be under any licence, closed ones included. Read [the exception]({{exception_url}}) (not yet reviewed by a lawyer). This is a summary, not legal advice.

<a class="btn primary" href="{{repo}}" rel="noopener">Source and issues on GitHub</a>

</aside>

## How a visit flows

<!--fig:flow|Three stages. A client leaves the funnel as soon as its score is low enough and never moves backwards.-->

1. **Passive.** The server looks at what it sees for free: the network the address belongs to, headers, how the page's other files are fetched. No work for the visitor. It can refuse the obvious cases, but with the default settings it clears nobody new: every visitor without a pass goes on to the short check.
2. **Probe and a small puzzle.** A script runs a few cheap checks (clocks, a hidden request, round-trip pings, hardware claims, the page's graphics and browser values against a worker's) alongside a small proof-of-work puzzle that is itself a measurement. It takes a fraction of a second.
3. **Heavy puzzle and upload test.** Only for clients that still look off. A larger, memory-hard puzzle, sized from what the earlier stages measured, with a short upload test. The price is higher for clients that look more like proxies.

The details are on [how it works](/how-it-works/).

## The price follows the evidence

<!--fig:price|Each extra bit of difficulty doubles the work, so the top of the range (20 bits) costs 256 times the bottom (12).-->

Solving the puzzle is allowed; it just costs more the more automated the client looks. The owner picks the thresholds, and a block line above them is optional.

## What it has caught so far

On the [test page](/block-test/), where {{name}} enforces, 16 automated clients each tried three times (26 December 2026, version 0.6.3). From a home connection, `curl`, plain headless browsers, a driven browser with its user agent disguised, faked phones and the common stealth plugins were **refused**. Three clients **got in** every time: the patched drivers `patchright` and `rebrowser` wearing a normal user agent. A script with a borrowed browser name and no JavaScript never got past the check page. From a data centre none of the 16 got in, though one did once in an earlier run that day.

This is a small test, not a benchmark. The [field notes](/field-notes/) keep the dated record, including what did not work and a mistake we made in earlier figures.

## What it looks at

<!--fig:signals|Thirteen checks across three stages. A check can be off, record-only (measured, no weight) or on.-->

- **Cost-based.** The price of the work follows the evidence rather than being flat.
- **Measured, not guessed.** A new signal starts in record mode with zero weight and is counted on real traffic before it is given any. A rule change can be replayed over that traffic before it ships, to see who it would have refused. Several signals measure the machine rather than asking it.
- **Different every visit.** The server asks each visit a different set of graphics questions, so a bot cannot rehearse them.
- **Privacy by design.** Decisions are per page load, with no cross-request history and no visitor identifier. The signed pass note carries no identifier.
- **No third parties.** The service runs on your own server. This site loads nothing from anyone else: no CDN scripts or fonts. Its visitor statistics come from the owner's own Umami server on a `hub13.xyz` address, not from an analytics company.

## Status

Detomate is early. The Rust core, the small and heavy puzzles, the standalone service, the browser client and thirteen signal modules are built and tested. Thresholds and weights are not final. Every module on this site runs in record mode, which means it measures and never blocks, except on the one test page. Humans are under-represented in the data so far, and field notes say where that limits what we can claim. See the [roadmap](/roadmap/) and [field notes](/field-notes/).

No signal is foolproof and a determined attacker can get round any of them. Detomate aims to make each request cost more, and the cheapest route past it as expensive as possible. It does not prove a client is human.

## Help us tune it

This site runs Detomate in record mode on its own visitors, to collect the data used to set the parameters. It never blocks, delays or changes what you see (the test page is the one exception, and it says so). You can opt out from the footer at any time.

- [Help tune Detomate](/calibrate/): tell us what kind of device you are on, or opt out.
- [What is stored](/data/): every field of a record line.
- [Privacy notice](/privacy/): purposes, lawful basis, your rights.
- To run it yourself, start with the [quickstart](/docs/quickstart/), or read the [source]({{repo}}).
