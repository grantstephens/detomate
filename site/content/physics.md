---
title: "Physics check"
description: "A hidden page that times your GPU and your processor cores inside your own browser, shows the numbers and, when you press Run, keeps them in our log."
section: project
order: 12
slug: physics
hidden: true
---

# Physics check

This page times two things in your browser, to see whether they are hard to fake: how long a heavy graphics job takes compared with a trivial one, and how many processor cores really run work at the same time. It also records 25 graphics limits that your browser reports (texture sizes, shader precision and similar) and 64 small test renders, each reduced to a short code, so real devices give reference values. Detomate is looking for numbers that real hardware produces and a program pretending to be a person does not.

The measuring runs on your device. **Pressing Run sends the result to us and we keep it in the log**, together with what we record about any visit (your browser's user-agent string, your network's number and country, never your IP address; see [what we record](/privacy/)). Nothing is sent until you press Run. If you opted out, or your browser sends Global Privacy Control or Do Not Track, nothing is sent or kept and the page says so; you can still copy the numbers below. Opening the page is measured like any other page on this site.

<div data-physics>
<p><button type="button" data-physics-run>Run the check</button> <button type="button" data-physics-copy hidden>Copy the result</button></p>
<p data-physics-note aria-live="polite"></p>
<pre data-physics-out aria-live="polite">Not run yet. Takes about five seconds; keep this tab in front while it runs.</pre>
</div>

<script type="module" src="/assets/physics.js"></script>
