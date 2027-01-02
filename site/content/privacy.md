---
title: Privacy notice
seo_title: "Detomate privacy notice and opt-out"
description: "Plain-language privacy notice for this site: what the measurement is for, the legal basis, your opt-out, cookies, and your rights."
section: legal
order: 20
---

# Privacy notice

Last updated: 28 December 2026.

This site is a documentation and demonstration site for {{name}}, a bot-detection system. It also runs that system on its own visitors, to collect the data needed to tune it. This notice explains that in plain language. [What is stored](/data/) gives the technical detail, field by field.

## Who is responsible

Grant Stephens, a sole trader trading as hub13, runs this site and is the controller of the data described here. Contact: [{{contact}}](mailto:{{contact}}). The general privacy notice for hub13 projects is at [hub13.xyz/privacy](https://hub13.xyz/privacy/).

## What this is for

One purpose: calibrating a bot-detection system. To set its thresholds, the system needs to see what real people's browsers look like next to automated ones. This site is where that is measured.

It is not used for advertising or profiling, and nothing is built to follow you from one visit to the next (see the honest limits below). It does not block, slow down or change anything you see. There are no third-party scripts, fonts or trackers on this site. The one other script it loads comes from the owner's own visitor-statistics server (see [Visitor statistics](#visitor-statistics-umami)).

## What is collected, briefly

For each page view, and for a short background check that runs once per browser per 12 hours, one line is stored (pages your browser or Cloudflare fetches in advance in case you click them are not page views and are not counted): your browser's user agent, the network and country of your address, which versions of HTTP and TLS your connection used, some timings and hardware facts your browser reports (such as your processor type, graphics renderer and time zone), a second reading of your graphics renderer, platform name, core count, language setting and user agent taken by a short-lived background worker so that it can be compared with the page's (a browser agrees with itself; a tool that rewrites what the page sees usually does not reach the worker), and the scores the system gave. **Your IP address is not stored.** Nor is the page you looked at or anything you typed. A random number for the visit ties together the lines of that one visit. The full list is on [What is stored](/data/), and the honest limits of "not stored" are under "Why this is allowed" below.

One more case: the hidden page `/physics/` keeps a line only when you press its Run button, holding the same kind of hardware readings (graphics limits and test renders) plus the usual user agent and network fields. It sends nothing if you opted out or your browser sends Global Privacy Control or Do Not Track. [The data page](/data/#the-physics-page) lists it.

## Why this is allowed

There are two separate rules, and they ask different questions. Neither of the answers below is legal advice, and this notice is not legal advice either.

**1. Data protection (UK GDPR and GDPR): legitimate interests.** This governs what is done with personal data. The legal basis relied on is legitimate interests. In plain terms:

- **The interest.** The owner needs real-world measurements to build and tune bot detection that works and that does not wrongly challenge people. Test data from the owner's own machines is not enough, because real visitors' browsers, networks and phones differ.
- **Why it is necessary.** The measurement has to come from real browsers on real networks. The data kept is the minimum that lets the owner tune the system. The address is dropped, nothing identifies a visitor, and the page content is not read.
- **The balance.** On every page except one, a visit is not changed, delayed or blocked by this, and no decision is made about you. (The exception is the [block test](/block-test/) page, which does decide, and says so.) You are told on every page, in the footer, and you can stop it at any time with one click. Browser signals that mean "do not track me" are honoured automatically.
- **The honest limits.** The lines are **not** unlinkable, and the data is **not** anonymous. The time of a visit, your user agent, your network, your full time zone name, your graphics renderer, your processor count and the graphics limits and test-drawing hashes (a different random selection on each visit) together can tie one device's lines to each other, and a random per-visit number ties the lines of one visit together. A self-label carries the number of its run for 24 hours, so the lines of a labelled browser share it. The site's [Umami statistics](#visitor-statistics-umami), on the same server, hold the page address and the time of each page view, so the page a given line was for could be found by comparing times. Nothing is built to link lines on purpose, and the files are private, but a request to find your lines (below) is itself a way of linking them. That is why the address is dropped, the files are kept private, they are deleted after a stated time, and you can opt out.

If you disagree with this balance, you can object (see below) or opt out.

Legitimate interests is also the legal basis for the other things done with data here:

- **Visitor statistics:** knowing which pages are read.
- **The block test:** running the check you asked to see when you open that page, and keeping its record so it can be tuned.
- **Calibration and labels:** knowing which lines came from someone who says they are a person.
- **Delivery, security and logs:** keeping the site running and protecting it from abuse.
- **Your opt-out:** remembering and respecting your choice.
- **Email you send:** reading and answering it.

**2. Access to your device: UK PECR regulation 6 and ePrivacy Article 5(3).** This is a different rule. It covers storing information on, or reading information from, a visitor's device (cookies, `localStorage`, and scripts that ask your browser for hardware or timing details), **whether or not the information is personal data**. Legitimate interests is not an exception to it: the rule asks for consent unless an exception applies. The background check on this site does read such details (processor count, graphics renderer, time zone, timers) and keeps two small values in your browser's `localStorage` (see Cookies below).

What the owner relies on: the exception for statistical purposes for the page-view lines and the background check, and the exception for what is strictly necessary for the [block test](/block-test/) page, where the check is the service being demonstrated. **A lawyer has not confirmed either.** They may not fit: the statistical exception expects aggregated data, and this site keeps raw lines and gives every visit a score. If they do not fit, the lawful route would be consent, and the owner would change the site, for instance by running the background check only when someone presses a button. The owner relies on these exceptions now, knowing that, and honours opt-out signals for everything except two cases described below: the calibration link, and the block test page.

## Opting out {#opt-out}

Stop the measurement for this browser with one click. It sets a cookie called `detomate_optout`, which lasts a year. While it is set, the copy of the page request is not sent to the measurement service and the background check does not run.

<p>
<button type="button" data-optout="on">Don't measure me</button>
<button type="button" data-optout="off">Measure me again</button>
<span data-status role="status"></span>
</p>

If the buttons do not work (for instance, with scripts off), these links do the same: [opt out](/opt-out/on) and [opt back in](/opt-out/off). Each sets or clears the cookie and brings you back here.

Opting out costs you nothing and changes nothing on the site. You can also opt out without a cookie: browsers that send **Global Privacy Control** (`Sec-GPC: 1`) or **Do Not Track** (`DNT: 1`), or report them to the page through `navigator.globalPrivacyControl` or `navigator.doNotTrack`, are treated as opted out automatically. In that case the copy of the page request is not sent to the measurement service either. This is done on the server, so it works even with scripts off.

**One exception, and it needs a click.** The [calibration link](/calibrate/start/) does **not** start by itself when you have opted out (the opt-out cookie or Global Privacy Control): opening the link is not agreement. The page shows a notice and a "Start anyway" button, and nothing happens until you press it. Pressing it pauses your opt-out for that one calibration run, after a three-second countdown with a "Stop" button that keeps your opt-out in force. While the run lasts the page request copies and the background check go ahead; your opt-out cookie or browser signal is not changed, the pause ends with the run (or after three minutes at the latest), and the Umami statistics stay off for you throughout.

**The calibration button is a press.** Pressing "Start calibration" on [the calibration page](/calibrate/) is a clear request, so with Global Privacy Control or Do Not Track (browsers such as Tor Browser may send them by default) it runs with that signal paused for the run, and the page banner says "Your opt-out is paused". Only the opt-out cookie you set on this site stops that button.

**Do Not Track is ignored for calibration.** Do Not Track has no agreed meaning and many browsers send it by default, so on the calibration link and the calibration button it does not count as an opt-out: if it is all your browser sends, calibration starts after its three-second countdown (which says it is ignoring the signal) and Stop cancels it. The same pause as above applies for that run only. Everywhere else on the site, Do Not Track is still treated as an opt-out.

**The last step of calibration is the block test.** After the slides and the thank-you page, calibration offers to take your tab to [the block test](/block-test/) after a five-second countdown ("Go now" or "Skip"). If you let it, the guard checks the same browser under the calibration label (the label cookie's signature is checked by both the site and the guard, which share one key for labels only) and writes the usual fields, plus the label, to its own record, so we can see whether a labelled person was refused. A calibration pause of an opt-out (the `detomate_calibrating` cookie) lasts through this step and ends when the result is shown or after three minutes. Skipping stops everything.

**The block test page.** [One page](/block-test/) enforces instead of only recording. A second Detomate service, the guard, checks every visit to that page and can refuse it. The guard evaluates your visit with the same checks and writes the same fields as everywhere else (see [what is stored](/data/)), to its own record file; a visit that is challenged first can leave two or three lines. **On this page, opting out means "checked, but not recorded".** A page that enforces cannot let a visitor in because their browser sent Do Not Track or Global Privacy Control, or because they opted out here: a bot would only have to send the header. So the guard evaluates your visit anyway and can refuse it, and your visit is not written down: nothing about it is recorded, not even a refusal. The evaluation uses the same signals as everywhere else (your user agent, your network, the browser and hardware measurements, timings), held in memory for the few minutes the check takes, and never your address. This is the one other exception to opting out, besides the calibration link below, and it applies only to this page. If you do not want to be checked, do not open it: nothing else on the site can refuse you.

Opting out does not remove lines already stored. For that, see "Your rights" below.

## Other websites that run {{name}} in watch mode

Three other sites we look after send visits to a separate {{name}} instance that only watches: [perthshire.events](https://perthshire.events/), the sign-up form of [pkcycleforum.org.uk](https://pkcycleforum.org.uk/) and the blog [rexfuzzle.com](https://rexfuzzle.com/). Nothing there is ever blocked, slowed on purpose or changed by it. It records the same kind of line as this site: the browser's user agent, the network and country looked up from the address (the address itself is not kept), timings and the results of the browser checks. It does not record which page you read, your cookies or anything you type. Their invisible check runs in a small frame, which also carries a signed note of when it was sent and to which network and address (the address only as a keyed hash). The note comes back when the check starts; the line records how old it was and whether the network and address matched, and the note itself is not kept. On perthshire.events a visitor with the opt-out cookie, Do Not Track or Global Privacy Control is skipped. On the forum's form, Do Not Track or Global Privacy Control means checked but not recorded. On rexfuzzle.com the check starts only once a page is actually shown, and a visitor with Do Not Track or Global Privacy Control is not checked at all. No cookie is set. If the forum's mailing list confirms your sign-up, it tells the instance that this run turned out to be a real person, without your name or address.

## Visitor statistics (Umami)

Separately from the measurement lines above, the site counts ordinary visits with [Umami](https://umami.is), software the owner runs on their own server at `a7s.hub13.xyz`. It is not a third-party service: nothing is sent to a company that analyses you. Per page view it records the page address and title, the referrer, your screen size, your browser language, and your browser, operating system, device type and approximate location (country level or so, worked out from your IP address). It sets no cookies. Your IP address is used to work out location and, together with your user agent and a salt that changes monthly, to derive an anonymous session identifier; Umami's documentation says the address itself is not stored as a field. By default the tracker sends page views only, and this site does not turn on its error or performance reporting.

It follows the same opt-out as everything else on this site: it is not loaded if you opted out, if your browser sends Global Privacy Control, or if it sends Do Not Track, and pressing "Don't measure me" also sets Umami's own off switch in your browser so it stops at once. A page view already counted on the page where you press the button cannot be recalled. The owner can delete the statistics on request, as with the measurement lines.

## Cookies

This site sets at most four cookies, each only when you ask for it, when you let the [calibration link](/calibrate/start/) run, or when you pass the check on the [block test](/block-test/) page, and nothing else:

| Cookie | Set when | Contents | Lasts |
|---|---|---|---|
| `detomate_optout` | You press "Don't measure me". | `1` | One year |
| `detomate_calibrating` | You press "Start anyway" on the [calibration link](/calibrate/start/) or "Start calibration" on the [calibration page](/calibrate/) while your browser asks not to be measured, or calibration runs while your browser sends only Do Not Track. | `1` | Three minutes, or until the run ends |
| `detomate_pass` | You pass the check on the [block test](/block-test/) page. Set by that page's guard, not by the rest of the site. | An opaque signed note (no personal data). It is only accepted from the same kind of browser and the same network it was issued to, and for a limited number of requests (300) | One hour. `HttpOnly` |
| `dlabel` | You press one of the "I'm a person on a …" buttons or the calibration button on [Help tune Detomate](/calibrate/), or the [calibration link](/calibrate/start/) starts calibration (by itself after its three-second countdown if you have not opted out, or after you press "Start anyway"). | `<kind>-<device>.<run>.<code>`: `human-` (you pressed a button, or calibration saw a real tap, click, key press or scroll-wheel turn) or `calibrate-` (you followed the calibration link; this does not claim you are a person), then `desktop`, `phone` or `tablet`, then a random run number and a signature the service adds | One day, or until you press "Clear my label" |

All four are small text values, limited to this site and sent over HTTPS only. `detomate_optout` is the only way to remember your opt-out. `detomate_calibrating` only exists while a calibration run is pausing that opt-out (see above). `dlabel` is issued by the measurement service when you press a label button or calibration asks for one: it says what kind of device made the visit, and whether a person asked for it (`human-…`) or the visit only followed the calibration link (`calibrate-…`), so that your lines carry that label. The service signs it so the data can tell a label it issued from a made-up one. **A label is still only your own statement.** Anyone, including a bot, can ask the service for one, so the data treats `human-…` as "claimed to be a person", never as proof. The calibration link starts calibration by itself after a three-second countdown with a Stop button, and not at all if you opted out or your browser sends Global Privacy Control: then it waits for you to press "Start anyway". There are no tracking or advertising cookies, and the site does not use `localStorage` to identify you. The one thing it remembers there for the invitation to calibrate is a date: pressing "Not now" hides the invitation for 14 days (`detomate-invite-until`). The invitation is not shown at all if you opted out or your browser sends Global Privacy Control. Umami uses no cookies. When you press "Don't measure me", the site also sets one `localStorage` value, `umami.disabled`, which is Umami's own off switch (it is removed if you remove the opt-out). Calibration on [Help tune Detomate](/calibrate/) keeps its progress in `sessionStorage` (`detomate-calibration`), for that one tab only; it is removed when calibration ends or the tab closes. The same tab-only storage holds the label the service last accepted (`detomate-label`), a note that this tab has already run calibration (`detomate-calibration-done`), and two notes about the calibration step on the block test page: that the tab was sent there (`detomate-guard-pending`) and that it has already been offered that step (`detomate-guard-done`). All of them go when the tab closes. The background check keeps two small values in your browser's `localStorage`: `detomate-measured`, the time a check last finished, so that a finished check runs at most once every 12 hours; and `detomate-tries`, how many times a check started in the current hour, so that a check cut short (for example because you moved on to another page) is retried at most three times an hour. Neither identifies you, neither is sent anywhere, and clearing your site data removes them.

## Who else is involved

- **Cloudflare** sits in front of this site and delivers pages. It necessarily sees your IP address and requests, under its own terms. It also forwards email sent to the address above.
- **The hosting** is the owner's own server, which also runs the Umami statistics server. No data is sent to advertisers, analytics companies or other third parties.
- The owner's web server and proxy may also write ordinary operational logs, which can contain IP addresses. These are not used for the measurement and are not joined to the stored lines.

**Outside the UK.** Cloudflare is a US company with servers around the world, so what passes through it may be processed outside the UK. It relies on the safeguards in its data processing terms, such as the UK extension to the EU-US Data Privacy Framework and standard contractual clauses.

## How long it is kept

Raw measurement lines are kept for **90 days**. Older files are deleted automatically, once a day. What may be kept longer is summary numbers (counts, medians) that carry no individual line. The owner also deletes lines on a valid request or if the project ends.

Umami statistics are deleted automatically after 24 months, and sooner on a valid request or if the project ends. Server logs are kept only as long as needed to run and secure the server. Emails are kept as long as needed to deal with them.

## Your rights

You can ask the owner to:

- **tell you** what is held about you and give you a copy (access);
- **correct** it, if it is wrong (rectification);
- **delete** it (erasure);
- **limit** how it is used (restriction);
- **stop** using it, for this or future visits (objection). Opting out above does this for future visits;
- **give it to you in a portable form** (portability), where the law gives that right. It applies to data used with consent or under a contract, so it is unlikely to apply here.

If you are not satisfied with the answer you can complain to the Information Commissioner's Office at [ico.org.uk/make-a-complaint](https://ico.org.uk/make-a-complaint/), or, outside the UK, to your own data protection authority.

**How to ask:** write to [{{contact}}](mailto:{{contact}}).

**The honest note about finding your lines.** The stored lines carry no name, address, account or other identifier. That protects you, and it makes them hard to find. To locate yours, the owner needs the approximate time of your visit (a day and the hour are enough) and your browser's user agent string. A line can then be matched on those two, and the lines of one device can then be matched to each other by their other details (network, time zone, hardware readings): that is the linking described above. This will find lines that match, not proof that they are yours: another visitor with the same browser may have the same user agent, and the owner will not hand over lines that could be someone else's. If you cannot give those details, the owner cannot reliably find your lines, and cannot honestly claim to have deleted them. The reliable way to avoid being measured is to opt out before visiting.

## Changes to this notice

This notice and [What is stored](/data/) are kept in step with what the code records. If the data changes, they change with it.
