---
title: "Physics check"
description: "A hidden page that times your GPU and your processor cores inside your own browser and shows the numbers. It sends nothing."
section: project
order: 12
slug: physics
hidden: true
---

# Physics check

This page times two things in your browser, to see whether they are hard to fake: how long a heavy graphics job takes compared with a trivial one, and how many processor cores really run work at the same time. It also records 25 graphics limits that your browser reports (texture sizes, shader precision and similar) and 64 small test renders, each reduced to a short code, so real devices give reference values. Detomate is looking for numbers that real hardware produces and a program pretending to be a person does not.

Everything runs on your device. **Nothing is sent to us** and nothing is stored: the numbers appear below, and you can copy them and paste them to whoever asked you to run this. Opening the page is measured like any other page on this site (see [what we record](/privacy/)).

<div data-physics>
<p><button type="button" data-physics-run>Run the check</button> <button type="button" data-physics-copy hidden>Copy the result</button></p>
<pre data-physics-out aria-live="polite">Not run yet. Takes about five seconds; keep this tab in front while it runs.</pre>
</div>

<script type="module" src="/assets/physics.js"></script>
