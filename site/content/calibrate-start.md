---
title: Calibrating
description: A one-minute automatic slide show that helps calibrate Detomate while explaining what is being measured. It starts by itself, and you can stop it at any time.
section: project
order: 6
slug: calibrate/start
hidden: true
---

# Thanks for helping

This page calibrates {{name}} using your browser. It plays six short slides by itself, about 40 seconds in all, explaining what is being measured while it is measured, so that we can see what a real browser on a real network looks like. You do not need to click anything. It starts after a short countdown, and a bar at the bottom of every slide shows progress and has a "Stop calibration" button.

<div data-calibrate-auto role="status" aria-live="polite">Calibration needs JavaScript. Without it, nothing here runs. You can read what is measured on <a href="/calibrate/">Help tune Detomate</a> instead.</div>

## What happens

- Calibration shows six slides in this tab, waits on the first one for the background measurement to finish, and ends on a thank-you page. The slides are only reachable this way.
- It uses the same checks as any visit to this site, described in [how it works](/how-it-works/): round-trip pings, a few hardware probes, a small puzzle, a heavy puzzle and an upload test of up to 512 KiB. You see nothing of them.
- **If your browser asks not to be measured** (Global Privacy Control, Do Not Track, or the opt-out button on this site), this link pauses that for this one run, because you opened a link made for calibrating. You get a longer countdown and a notice saying so, and "Stop" keeps your opt-out. Your opt-out itself is not changed, the pause ends with the run (or after three minutes at the latest), and the site's visitor statistics stay off for you throughout.
- [What is stored](/data/) lists every field, and the [privacy notice](/privacy/) has your rights.

## How your visits are labelled

For 24 hours calibration labels your visits in this browser, so that the data has some ground truth. The label starts as `calibrate-` followed by your device type (phone, tablet or desktop): it says you followed this link, and does not claim you are a person. Slide 1 asks you to tap the screen once for exactly this reason. If your device then sees a real tap, click, key press or scroll wheel while calibration runs, the label becomes `human-` followed by the device type. You can clear it on [Help tune Detomate](/calibrate/).
