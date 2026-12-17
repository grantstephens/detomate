---
title: Block test
description: The one page on this site where Detomate enforces. A second Detomate instance checks every visit to it and can refuse you. Try it, and see what it decided.
section: project
order: 5
---

# Block test

Everywhere else on this site {{name}} only records and never blocks. This page is the exception: it is **guarded**. Before the page is sent, nginx asks a second {{name}} instance, the *guard*, whether to let you in. The guard can let you straight in, make you pass a short check first, or refuse you with a plain `403` page. Nothing else on the site is guarded, so a wrong refusal costs you this page and nothing more.

<p data-guard-result role="status" aria-live="polite">Reading your result…</p>

If you can read the box above, the guard let you in. The result tells you which way.

## What can happen

| You see | What it means |
|---|---|
| "Cleared at the first look" | Your connection and request already looked like a person's, so there was no check. The scores and the reasons that moved them are shown. This is rare: a visitor the guard knows nothing about starts in the middle and is asked to prove itself. |
| "Passed" | You were shown "Checking your browser…" for a moment, solved a small puzzle and, if you looked automated enough, a bigger one with an upload test. The guard then set a pass cookie for an hour. |
| "Access was not granted for this request." (or a bare `403` page) | Your visit still looked too automated after the checks, so you are not let in, and you never see this page. There is no way round it. |
| "Not checked" | Your browser asks not to be measured (Global Privacy Control or Do Not Track) or you opted out here. The guard is not asked, and you come straight in. |

## Try to be refused

A plain HTTP client never runs the check, so it stays outside:

```sh
curl -i https://detomate.hub13.xyz/block-test/
```

You get `401` and the "Checking your browser" page, which a program that does not run JavaScript can never finish. A headless browser from a datacenter does run it, and is refused about a second later, with the heading "Access not granted": its network gives it away. (Google's Lighthouse and PageSpeed run from Google's datacenters, so they land here too.) We tried that, and it works. A headless browser on a home connection is **not** caught by these checks; it looks like a person to them. That is the honest limit of what is built so far.

## What the guard checks

The same checks as the rest of the site, but this time their evidence counts. These modules are on: [network type and country](/docs/modules/), TLS against the claimed browser, resource fetching, hash rate against the claimed device, clock and time zone, the hidden request, the hardware probes, and and the heavy puzzle's rate against the claimed device. Three checks only record: latency and upload, because their limits are not verified yet, and the heavy puzzle's rate against the probe's, because a real browser run by a bot matches itself and so it would only ever help bots in. A visitor scoring under 0.47 after the first check passes; one at 0.52 or more is refused straight away without being offered the bigger puzzle (this page blocks, it does not charge); one in between gets the bigger puzzle as a last chance. Every weight is a first guess, so some real people will be refused. That is part of the experiment, and it is why this is a test page. The [configuration reference](/docs/configuration/) explains what each setting does.

## What is stored

The guard writes one record line for each visit it evaluates, to its own file, with the same fields as [the rest of the site](/data/) and never your address. A visitor who is challenged first is evaluated twice (the request, then the check page), so you can show up as two or three lines. The guard also sets one cookie, `detomate_pass`, only when you pass a check, for an hour. Nothing is set when you are refused or opted out. The [privacy notice](/privacy/) has the details, your rights and the opt-out.
