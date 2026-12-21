---
title: Detomate
description: Detomate prices each page load by how automated it looks, so a clean browser pays almost nothing and an automated client pays more. Early, open about its status, and tuned on real visits.
section: product
order: 1
---

# {{name}}

{{tagline}}

Detomate decides how much work a client must do before a request is accepted. A flat proof of work charges everyone the same, so a scraper with plenty of resources pays once and walks through. Detomate makes the cost follow suspicion instead: a clean-looking browser pays very little, and a client that looks automated pays more.

It is for people who run a website, a form or an API and want to raise the cost of automated traffic without handing visitors to a third party. It reports scores with reasons. The site owner decides what each band does.

## How a visit flows

1. **Passive.** The server looks at what it sees for free: the network the address belongs to, headers, how the page's other files are fetched. No work for the visitor. Most people stop here.
2. **Probe and a small puzzle.** A script runs a few cheap checks (clocks, a hidden request, round-trip pings, hardware claims, the page's graphics and browser values against a worker's) alongside a small proof-of-work puzzle that is itself a measurement. It takes a fraction of a second.
3. **Heavy puzzle and upload test.** Only for clients that still look off. A larger, memory-hard puzzle, sized from what the earlier stages measured, with a short upload test. The price is higher for clients that look more like proxies.

A client leaves the funnel as soon as its score is low enough, and never moves backwards. The details are on [how it works](/how-it-works/).

## What is different

- **Cost-based.** The price of the work follows the evidence. Solving the puzzle is allowed; it just costs more the more automated the client looks.
- **Measured, not guessed.** Every signal starts in record mode with zero weight and is counted on real traffic before it is given any. Several signals measure the machine rather than asking it.
- **Privacy by design.** Decisions are per page load, with no cross-request history and no visitor identifier. The signed pass note carries no identifier.
- **No third parties.** The service runs on your own server. This site loads nothing from anyone else: no CDN scripts or fonts. Its visitor statistics come from the owner's own Umami server on a `hub13.xyz` address, not from an analytics company.

## Status

Detomate is early. The Rust core, the small and heavy puzzles, the standalone service, the browser client and a set of signal modules are built and tested. Thresholds and weights are not final. Every module on this site runs in record mode, which means it measures and never blocks. Humans are under-represented in the data so far, and field notes say where that limits what we can claim. The licence is to be announced; the [repository](https://github.com/grantstephens/detomate) is public. See the [roadmap](/roadmap/) and [field notes](/field-notes/).

No signal is foolproof and a determined attacker can get round any of them. Detomate aims to make each request cost more, and the cheapest route past it as expensive as possible. It does not prove a client is human.

## Help us tune it

This site runs Detomate in record mode on its own visitors, to collect the data used to set the parameters. It never blocks, delays or changes what you see. You can opt out from the footer at any time.

- [Help tune Detomate](/calibrate/): tell us what kind of device you are on, or opt out.
- [What is stored](/data/): every field of a record line.
- [Privacy notice](/privacy/): purposes, lawful basis, your rights.
- To run it yourself, start with the [quickstart](/docs/quickstart/).
