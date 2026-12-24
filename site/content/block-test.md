---
title: Block test
seo_title: "Try Detomate's bot blocking on a live test page"
description: "The one page on this site where Detomate enforces. A second Detomate instance checks every visit to it and can refuse you. Try it."
section: project
order: 5
---

# Block test

Everywhere else on this site {{name}} only records and never blocks. This page is the exception: it is **guarded**. Before the page is sent, nginx asks a second {{name}} instance, the *guard*, whether to let you in. The guard can let you straight in, make you pass a short check first, or refuse you with a plain `403` page. Nothing else on the site is guarded, so a wrong refusal costs you this page and nothing more.

<p data-guard-result role="status" aria-live="polite">Reading your result…</p>

If you can read the box above, the guard let you in. The result tells you which way.

## If you came here from calibration

The last step of [calibration](/calibrate/) sends you to this page. The guard then checks your browser under your calibration label, and the result box says so. If it refused you, you saw "Access not granted" instead of this page; that is useful data, not a fault in you or your device. A pause of your opt-out for the run ends once the result is shown.

## What can happen

| You see | What it means |
|---|---|
| "Cleared at the first look" | Your connection and request already looked like a person's, so there was no check. The scores and the reasons that moved them are shown. This is rare: a visitor the guard knows nothing about starts in the middle and is asked to prove itself. |
| "Passed" | You were shown "Checking your browser…" for a moment, solved a small puzzle and, if you looked automated enough, a bigger one with an upload test. The guard then set a pass cookie for an hour. That cookie only works from the same kind of browser and the same network it was issued to, and for a limited number of requests (300), so a pass cannot be copied to a fleet of machines. |
| "Access denied" (a `403` page) | The request itself says it is not a person's browser (a command-line client, a headless browser's own user agent), so you are refused before any check. No JavaScript is needed to see it. |
| "Access not granted" | The check found something a real person's unmodified browser cannot produce, so you never see this page. |
| "…You opted out, so this visit was checked but nothing about it was recorded." | Added to the result when your browser asks not to be measured (Global Privacy Control or Do Not Track) or you opted out here. The guard checks you all the same. See the note on opting out below. |
| "A browser with JavaScript is required" (a `403` page) | The check page has a no-script path, and the guard does not issue a pass through it: without JavaScript nothing can be proven, so it says so instead of letting you in. |

## Try to be refused

```sh
curl -i https://detomate.hub13.xyz/block-test/
```

`curl` is refused at once with `403` and the "Access denied" page: a command-line client is obviously not a person's browser. A browser run from a datacenter is **not** refused for its address alone (it takes a second fact, such as having no graphics card), and an automated browser that hides both its headless name and its automation flag can get through: in our last run five of fourteen automated browsers did. That is the price of the rule below.

## Only hard evidence refuses

{{name}} cannot yet measure how often it would turn a real stranger away: too few people have tried it. So refusing does not depend on that figure. A visitor is refused only when at least one finding is something a real person's unmodified browser cannot produce:

- the user agent names a command-line library or a headless browser;
- the browser has a feature the device in its user agent cannot have (an "iPhone" that is really a desktop Chromium);
- the browser has no graphics card **and** comes from a datacentre;
- the browser says it is being driven by automation (`navigator.webdriver`);
- the page and a background worker of the same browser contradict each other about the graphics hardware, or a graphics function has been wrapped;
- a puzzle was solved faster than the hardware could possibly do it.

Everything else (a datacenter or VPN address, latency, clock or time zone, software graphics, timing) can make the check longer and harder, and never refuses on its own. The [scoring contract]({{repo}}/blob/main/docs/contracts/scoring.md) lists every hard item.

## What the guard checks

The same checks as the rest of the site, but this time their evidence counts. These modules are on: [network type and country](/docs/modules/), TLS against the claimed browser, resource fetching, hash rate against the claimed device, clock and time zone, the hidden request, the hardware probes, the page's graphics and browser values against a background worker's, a random set of graphics limits against a software renderer's (a browser that claims a real graphics card but reports a software renderer's limits), the heavy puzzle's rate against the claimed device, and the transport gap (the browser's round trip to us against the connection Cloudflare sees, which exposes a hop through a proxy). The gap counts as evidence of a bot only when it is far above the normal leg from the visitor's Cloudflare data centre to our server (150 ms or more for a data centre we have a figure for, 400 ms for any other); a smaller gap only marks the visit as proxied, which never refuses anyone. One check only records, the upload test, because its limits are not verified yet. (A third, the heavy puzzle's rate against the probe's, was removed: a real browser run by a bot matches itself, so it could not tell the two apart.)

Only evidence that points to automation moves a visitor toward a bigger puzzle, and only hard evidence toward a refusal. Evidence that points to a person counts only from the hardware probes (a phone's graphics chip and ARM processor are costly to fake); everything the client reports about itself in other ways could be supplied by a bot, so it is shown with its numbers but does not count as a credit. A visitor scoring 0.52 or more after the first check is refused straight away, without being offered the bigger puzzle: this page blocks, it does not charge. At the very first request a score that high refuses only if at least two separate checks contributed to it (a command-line client is a check of its own, so `curl` is still refused at once); otherwise the visitor is shown the check page. After the first check, a visitor whose total evidence of automation is small passes; one in between gets the bigger puzzle as a last chance. Every weight is a first guess, so some real people will be refused. That is part of the experiment, and it is why this is a test page. The [configuration reference](/docs/configuration/) explains what each setting does.

## Opting out

On this page, opting out (the cookie, Global Privacy Control or Do Not Track) means **checked, but not recorded**. A page that enforces cannot let a visitor through because their browser asked not to be measured: a bot would only have to send the header. So the guard evaluates you like anyone, can refuse you, and is told to write nothing down about the visit, not even a line for a refusal. Everything under `/block-test/` is guarded the same way, whatever name it is requested under. If that is not acceptable to you, do not open this page: no other page here can refuse you.

## What is stored

The guard writes one record line for each visit it evaluates, to its own file, with the same fields as [the rest of the site](/data/) and never your address. A visitor who is challenged first is evaluated for the request, then the check page's answers, so you can show up as up to three lines, and a challenge you never answered leaves an `expired` line. The second fetch of the check page, used only to show it, is not recorded again. Raw lines are kept 90 days and deleted by hand. The guard also sets one cookie, `detomate_pass`, only when you pass a check, for an hour; it is tied to the kind of browser and network it was issued to. Nothing is set when you are refused. If you opted out, the guard writes no line at all for your visit. The [privacy notice](/privacy/) has the details, your rights and the opt-out.
