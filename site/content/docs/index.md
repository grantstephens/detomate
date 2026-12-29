---
title: Documentation
seo_title: "Detomate documentation: setup, config, modules"
description: "A map of the Detomate documentation, with the status of what is built and what is still planned."
section: docs
order: 10
---

# Documentation

Detomate is early software. It is built and tested, but the module weights and the thresholds are first guesses that have not been tuned on enough real traffic, and it is open source under the {{license}} ([licence and release status](/roadmap/)). These pages describe what the code does today. Where something is planned rather than built, the page says so.

## Where to start

Using a coding agent? Paste this into it ([what it will read](/agents.md)):

<div class="agent-line">

```text
Add Detomate bot protection to my site. Read {{url}}/agents.md and follow it.
```

</div>

- **[Quickstart](/docs/quickstart/)** runs the service, puts it behind nginx or Caddy, adds the widget to a form and shows what to check first.
- **[Configuration](/docs/configuration/)** lists every key of the service's TOML file with its default and its limits, plus a complete example.
- **[Modules](/docs/modules/)** explains each built-in signal: what it measures, what it concludes, and its default weight and cap.
- **[Protocol](/docs/protocol/)** is the HTTP interface between the browser, your reverse proxy and the service.
- **[Deployment](/docs/deployment/)** covers direct and CDN mode, reverse proxies and Cloudflare, where the data is stored, and upgrading.

## Background

- [How it works](/how-it-works/) explains the three stages, the scores and the gates in plain language.
- [Field notes](/field-notes/) records what the measurements have shown so far, with the caveats.
- [Research](/research/) places Detomate next to prior work.
- [Roadmap](/roadmap/) separates what is built from what is planned.

## This site is a test bed

This site runs Detomate in record mode on its own visitors, to collect the data used to tune the parameters. It never blocks or delays a visit. [What is stored](/data/) and the [privacy notice](/privacy/) say exactly what is kept, and [how to opt out](/privacy/#opt-out) is on the privacy page. If you would like to help, see [Help tune Detomate](/calibrate/).

## Status in one table

| Part | Status |
|---|---|
| Service (`detomate-service`), thirteen built-in modules, three stages, pass cookie, widget | Built and tested |
| Record mode, used to collect calibration data | Built; running on this site |
| Weights, caps and thresholds | First guesses, not final |
| Hardware and latency measurements | Built; on by default |
| Upload measurement | Built; record-only so far |
| Gates other than `allow` and `redirect` (SMS, email, CAPTCHA) | Not built; custom gates need an embedding program |
| Return trip from an external gate | Not built |
| Reverse-DNS lookups | Not built (`ptr` is always empty) |
| Published releases and a licence | Container images are published; open source under {{license}} ([the exception]({{exception_url}})) |
