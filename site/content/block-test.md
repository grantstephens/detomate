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
| "Access denied" (a `403` page) | Your address and request alone already looked automated (a datacenter address, a command-line client), so you are refused on the first request, before any check. No JavaScript is needed to see it. |
| "Access not granted" | You were checked first and then still looked too automated, so you never see this page. |
| "Not checked" | Your browser asks not to be measured (Global Privacy Control or Do Not Track) or you opted out here. The guard is not asked, and you come straight in. |

## Try to be refused

```sh
curl -i https://detomate.hub13.xyz/block-test/
```

`curl` is refused at once with `403` and the "Access denied" page: a command-line client is obviously not a person's browser. So is a browser run from a datacenter, which is what Google's Lighthouse and PageSpeed do: they get the same page on their first request. A headless browser on a home connection is **not** caught by these checks; it looks like a person to them. That is the honest limit of what is built so far.

## What the guard checks

The same checks as the rest of the site, but this time their evidence counts. These modules are on: [network type and country](/docs/modules/), TLS against the claimed browser, resource fetching, hash rate against the claimed device, clock and time zone, the hidden request, the hardware probes, and and the heavy puzzle's rate against the claimed device. Three checks only record: latency and upload, because their limits are not verified yet, and the heavy puzzle's rate against the probe's, because a real browser run by a bot matches itself and so it would only ever help bots in. A visitor scoring 0.52 or more at any step (the first request, or after the first check) is refused straight away, without being offered the bigger puzzle: this page blocks, it does not charge. One under 0.47 after the first check passes; one in between gets the bigger puzzle as a last chance. Every weight is a first guess, so some real people will be refused. That is part of the experiment, and it is why this is a test page. The [configuration reference](/docs/configuration/) explains what each setting does.

## What is stored

The guard writes one record line for each visit it evaluates, to its own file, with the same fields as [the rest of the site](/data/) and never your address. A visitor who is challenged first is evaluated twice (the request, then the check page), so you can show up as two or three lines. The guard also sets one cookie, `detomate_pass`, only when you pass a check, for an hour. Nothing is set when you are refused or opted out. The [privacy notice](/privacy/) has the details, your rights and the opt-out.
