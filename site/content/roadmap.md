---
title: Roadmap
seo_title: "Detomate roadmap, status and licence"
description: "What is built, in progress and planned for Detomate, with the open-source licence and release status stated plainly."
section: project
order: 3
---

# Roadmap

Detomate is early. This page separates what exists from what is planned. Planned items are not promises or dates.

## Status of release and licence

- **Version:** {{version}}, published as container images at `ghcr.io/grantstephens/detomate` and `ghcr.io/grantstephens/detomate-site`.
- **Licence:** open source under the [AGPL-3.0]({{license_url}}) (`LICENSE` in the repository) with a written [plugin, wrapper and separate-module exception]({{exception_url}}) (`LICENSE-EXCEPTION.md`): components that talk to Detomate only through its published interface can use any licence. The exception text is the author's own and has not been reviewed by a lawyer.
- **Repository:** [github.com/grantstephens/detomate]({{repo}}), public. Issues and pull requests are welcome.
- **Contact:** [{{contact}}](mailto:{{contact}}).

## Built

- The scoring core: modules with off, record-only and on modes, bounded evidence, bot, proxy and automation scores with reasons, and versioned verdicts.
- The funnel, with presets (relaxed, balanced, strict), the post-probe pass line, entry rules and running stage counters.
- Signed challenges, the pass note and a replay set, and the small and memory-hard heavy puzzles.
- A standalone service for forward-auth (nginx `auth_request`, Caddy `forward_auth`), a CDN mode with a trusted-proxy list, and a browser client with a widget and interstitial. See the [quickstart](/docs/quickstart/).
- Signal modules: network class and location, TLS against user agent, resource fetch coherence, hash rate against device, clock and timezone, hidden-URL timing, heavy rate checks, latency, upload and hardware probes, and page-against-worker render consistency. See [modules](/docs/modules/).
- Network data layers: country, PeeringDB types and cloud and VPN prefix lists.
- Latency pings and a time-boxed upload test; the proxy-scaled heavy puzzle.
- Record mode, and a test harness that runs eight browser stacks and nine HTTP bots against a demo.
- This site, running Detomate in record mode on its own visitors.

## In progress

- Collecting human data. Few humans are in the data so far; [help tune Detomate](/calibrate/).
- Setting default weights and thresholds from that data. Everything is record-only until then.
- Measuring how long the heavy puzzle takes on real phones at the default target.

## Planned

From the project plan, beyond the first build:

- UDP and WebRTC path checks (off by default; no published evaluation found).
- Pass-note head start: starting a returning client at its previous band, without skipping a stage.
- Pluggable storage, such as Redis, for multi-server setups.
- A C interface and language wrappers, starting with Go.
- Custom WASM modules, loaded and sandboxed by the core.

Known gaps in what is built:

- Choosing a gate by proxy score; today the heavy stage is the lever.
- A country-level timezone check that tolerates roaming and MVNOs.
- Heavy puzzle sizing and bands for more phones and networks.
- Rules based on bot data from real remote vantage points.
- The GPU render timing and Picasso papers: GPU timing stays record-only and low priority, and Picasso is unread.

See [field notes](/field-notes/) for the measurements behind these.
