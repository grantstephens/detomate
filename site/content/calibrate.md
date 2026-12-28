---
title: Help tune Detomate
seo_title: "Help tune Detomate in 40 seconds"
description: "Real people on real phones and laptops are what Detomate is short of. Press one button, watch a short slide show, and your visit is labelled. No IP stored."
og_image: og-calibrate.png
og_alt: "Help tune Detomate in 40 seconds: one button, one short slide show, real phones and laptops wanted."
section: project
order: 4
toc: false
---

# Help tune Detomate

{{name}} sets its thresholds and weights from measurements. Most of the data so far comes from bots we ran ourselves and a handful of human sessions. What we most need is real visits from real people on a range of devices and networks.

**One press, about 40 seconds.** A short slide show runs by itself and labels this visit as a person on your device. Your IP address is never stored, and nothing starts if you opted out.

<p>
<button type="button" class="calibrate-start" data-calibrate="start">Start calibration</button>
<span data-status role="status"></span>
</p>

## Calibrate in one press

One press, and it does the rest. Calibration asks the service for a label that says you are a person (the device type is detected and shown on the button; the label is your own statement, see below), then plays six short slides by itself, about 40 seconds in all, explaining what is being measured while it is measured, and ends back here with a thank-you. After that comes one last step, the [block test](/block-test/): after a five-second countdown (with "Go now" and "Skip" buttons) your tab goes to the one page here where Detomate enforces. A second Detomate instance, the guard, checks this device under the same label and **can refuse it**. If it does, that is useful data and not a fault in you or your device. Skip it and nothing is lost. (During the slides, the first one waits for the background measurement to finish, because leaving early would cut it short.) A bar at the bottom of every slide shows progress and has a "Stop calibration" button.

Opening this page on its own does not label you, on purpose: a `human-…` label means "a person pressed or touched something", so a crawler that follows the link is not recorded as one. (Crawlers are also asked to stay away from this page and the calibration pages in `robots.txt`.) The label lasts 24 hours and you can clear it below.

To send this to someone without asking them to click anything, give them [the calibration link](/calibrate/start/). It starts the same calibration by itself after a three-second countdown with a Stop button, and labels their visits `calibrate-…` (they followed the link; no claim that they are a person), changing to `human-…` if their device sees a real tap, click or key press. **If their browser has opted out** (Global Privacy Control or the opt-out button), the link does not start by itself: it shows a notice and a "Start anyway" button, and only a click starts calibration, with the same three-second countdown. Do Not Track alone does not count: calibration ignores it, and says so in its countdown.

## What happens when you visit

This site runs Detomate in record mode. It never blocks, delays or changes what you see.

- Each page view is passively logged by the server, including from crawlers and visitors without JavaScript. Raw lines are kept for 90 days; older ones are then deleted automatically.
- If you have JavaScript on, a script loads in the background after the page has finished loading, once per browser per 12 hours (a check that is cut short, for example because you click to another page quickly, is retried, at most three times an hour). It runs the checks described in [how it works](/how-it-works/): round-trip pings, a few hardware probes, a comparison of what the page and a short-lived background worker report about the graphics renderer and the browser, a small puzzle, a heavy puzzle and an upload test of up to 512 KiB. You see nothing, and its outcome is ignored.
- The site also keeps ordinary visitor statistics (which pages are viewed, the referrer, browser, device type, country) in an [Umami](https://umami.is) server the owner runs on a `hub13.xyz` address. It uses no cookies. See the [privacy notice](/privacy/#visitor-statistics-umami).
- Nothing is measured, and no statistics are collected, if you have opted out, or if your browser sends Global Privacy Control or Do Not Track. There are two exceptions, both for a calibration run only. A run you start by pressing "Start anyway" on [the calibration link](/calibrate/start/) pauses your opt-out or Global Privacy Control for that run, tells you so first, and "Stop" keeps it; nothing starts without that press. The pause covers the run and its last step (the block test) and lapses by itself after three minutes. The button on this page counts as that press: if your browser sends Global Privacy Control or Do Not Track (some privacy browsers, such as Tor Browser, may send them by default), pressing "Start calibration" runs calibration with that signal paused for the run, and the banner says so. Only the opt-out cookie from this site stops the button. And calibration ignores Do Not Track on its own: if that is all your browser sends, the link runs as usual, the countdown says it is ignoring the signal, and Stop cancels it. The visitor statistics stay off for you either way.

[What is stored](/data/) lists every field, and the [privacy notice](/privacy/) explains purposes and your rights. Your IP address is used for network lookups and is never written to disk.

## What we do with it

The data is used to calibrate a bot-detection system: to see how real browsers, phones and networks behave, so that default weights and thresholds do not wrongly accuse people. It is not used to follow or profile individuals. So far the measurements have led to the fixes described in [field notes](/field-notes/).

## Tell us what you are

If you are a person using this device, a label tells the data so. Pick the one that fits. The service signs it and sets a cookie called `dlabel` for 24 hours, and it is attached to records made while it is set. It is only used for this. A label is your own statement, not proof: anyone, including a program, can ask for one, so the data treats it as "claimed to be a person" and never as verified.

<p>
<button type="button" data-dlabel="human-desktop">I'm a person on a desktop or laptop</button>
<button type="button" data-dlabel="human-phone">I'm a person on a phone</button>
<button type="button" data-dlabel="human-tablet">I'm a person on a tablet</button>
<button type="button" data-dlabel="clear">Clear my label</button>
<span data-status role="status"></span>
</p>

Visit a few more pages, from different networks if you can (home wifi, mobile data, a VPN). Labels need JavaScript to be set. The service issues at most six labels per address per hour; past that, the buttons tell you the label could not be set.

## Opt out

You can stop all measurement at any time. This sets a cookie called `detomate_optout` for a year. The server and your browser both honour it.

<p>
<button type="button" data-optout="on">Don't measure me</button>
<button type="button" data-optout="off">Measure me again</button>
<span data-status role="status"></span>
</p>

The same choice is in the footer of every page, and at [the privacy notice](/privacy/#opt-out). Records already collected stay until deleted; the [privacy notice](/privacy/) says how to ask.
