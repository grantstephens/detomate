---
title: Calibrating
seo_title: "Help tune Detomate in 40 seconds"
description: "A 40-second slide show that starts by itself after a three-second countdown and helps tune Detomate. Stop any time; it is skipped if you opted out."
og_image: og-calibrate.png
og_alt: "Help tune Detomate in 40 seconds: one button, one short slide show, real phones and laptops wanted."
section: project
order: 6
slug: calibrate/start
hidden: true
---

# Thanks for helping

This page calibrates {{name}} using your browser. It plays six short slides by itself, about 40 seconds in all, explaining what is being measured while it is measured, so that we can see what a real browser on a real network looks like. You do not need to click anything. It starts after a three-second countdown, and a bar at the bottom of every slide shows progress and has a "Stop calibration" button.

<div data-calibrate-auto role="status" aria-live="polite">Calibration needs JavaScript. Without it, nothing here runs. You can read what is measured on <a href="/calibrate/">Help tune Detomate</a> instead.</div>

## What happens

- Calibration shows six slides in this tab, waits on the first one for the background measurement to finish, and ends on a thank-you page. That page offers one last step: after a five-second countdown (with "Go now" and "Skip" buttons) the tab goes to the [block test](/block-test/), where a second Detomate instance, the guard, checks this device under the same label and can refuse it. A refusal is useful data, not a fault in you. The slides are only reachable this way.
- It uses the same checks as any visit to this site, described in [how it works](/how-it-works/): round-trip pings, a few hardware probes, a comparison of what the page and a short-lived background worker report about the graphics renderer and the browser, a small puzzle, a heavy puzzle and an upload test of up to 512 KiB. You see nothing of them.
- **Do Not Track is ignored here.** If your browser sends only Do Not Track, calibration starts after its usual countdown, which tells you that it is ignoring that signal for this one run. Stop cancels it, and the pause ends with the run (or after three minutes at the latest). The rest of the site still treats Do Not Track as an opt-out.
- **If your browser asks not to be measured** (Global Privacy Control, or the opt-out button on this site), nothing starts by itself: opening a link is not agreement. You get a notice and a "Start anyway" button. Only if you press it does the three-second countdown run, and then calibration pauses your opt-out for this one run; "Stop" keeps your opt-out. Your opt-out itself is not changed, the pause ends with the run (or after three minutes at the latest), and the site's visitor statistics stay off for you throughout.
- [What is stored](/data/) lists every field, and the [privacy notice](/privacy/) has your rights.

## How your visits are labelled

For 24 hours calibration labels your visits in this browser. The service signs the label, but it is still only a statement: anyone can ask for one, so the data treats `human-…` as "claimed to be a person", not as proof. If the label cannot be set the run still works, with your visits left unlabelled. The label starts as `calibrate-` followed by your device type (phone, tablet or desktop): it says you followed this link, and does not claim you are a person. Slide 1 asks you to tap the screen once for exactly this reason. If your device then sees a real tap, click, key press or scroll wheel while calibration runs, the label becomes `human-` followed by the device type. You can clear it on [Help tune Detomate](/calibrate/).
