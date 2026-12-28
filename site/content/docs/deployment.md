---
title: Deployment
seo_title: "Deploy Detomate behind nginx, Caddy or Cloudflare"
description: "Direct and CDN mode, running behind a reverse proxy and Cloudflare, the upload-test buffering caveat, storage, and upgrade notes."
section: docs
order: 60
---

# Deployment

This page covers what changes between a laptop test and a real site: which mode to run in, how the service learns the real client address, what to keep private, where the service writes files, and what to remember when you upgrade. For the settings themselves see [Configuration](/docs/configuration/).

## The shape of a deployment

The service is one process listening on one port (default `127.0.0.1:8787`). Your reverse proxy sends two kinds of request to it:

- **Questions** about page requests, on the private `P/check` endpoint (`P` is the prefix, `/__detomate` by default).
- **The browser's own requests**, on the public allow-list of paths listed in [Protocol](/docs/protocol/): the client files, the API, the hidden and ping URLs and the sub-resources of the check page.

Never expose `P/check`, `P/api/verify` or `P/admin/*` to the internet. `P/healthz` is harmless but has no reason to be public either. The service itself does not distinguish public from private callers, so the proxy has to.

The service does not terminate TLS. Keep it on a private network or loopback, and publish only the proxy.

## Direct mode and CDN mode

**Direct mode** (`net.mode = "direct"`, the default) is for a proxy you control. The proxy tells the service the client address in `X-Forwarded-For`. If the service's connection comes straight from the visitor (no proxy), the TCP round-trip time of that connection is available as extra evidence. Behind a proxy it is not used, because it would measure the proxy.

**CDN mode** (`net.mode = "cdn"`) is for a CDN or edge that can sign a header carrying facts the origin cannot see itself, such as the TLS fingerprint (`ja4`), the client's address, ASN and country. The edge sends `X-Detomate-Edge` and `X-Detomate-Edge-Sig`; the service checks the signature with the key in `net.edge_key_file` and the timestamp against `edge_max_skew_ms`. A request without a valid signature is treated as direct from the peer. The header format is in [Protocol](/docs/protocol/). Building the edge side (a Cloudflare Worker or similar) is your job; this repository does not ship one.

**Visitor round trip without the signed header.** For the transport-gap rule of `latency_probe`, a CDN can instead pass the visitor's round trip in two plain headers (`net.client_rtt_header`, `net.client_quic_rtt_header`). They are read from a trusted proxy only and are not signed, so they are believable only if the CDN overwrites them on every request and the origin accepts nothing but the CDN. `deploy/cloudflare-transform-rule.md` in the repository has the exact Cloudflare rule and the trust conditions.

Without a source of TLS fingerprints, the `tls_ua_coherence` module can use only the user agent, and most visitors get no opinion from the passive stage. That is why a first visit usually leads to the probe.

## Behind a reverse proxy

Set `net.trusted_proxies` to the addresses of the proxies in front of the service, as CIDR ranges. The service then reads the forwarding headers from those peers only, and takes the client address as the rightmost `X-Forwarded-For` entry that is not itself a trusted proxy. Two mistakes are common:

- **Proxy not listed.** The service ignores the forwarding headers and every visitor looks like the proxy: one address, one network, and no way to tell visitors apart.
- **Proxy appended twice.** Each hop should add exactly one entry. With `proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;` that happens automatically. If an inner proxy sets the header to the client address it received from the outer one, make sure it does not add its own address on top of a value that is already complete.

The client address is used for the network lookups only (ASN, country, hosting and VPN ranges). It is never written to disk by record mode.

### Behind Cloudflare and another proxy

A common chain is the visitor, then Cloudflare, then a reverse proxy such as Nginx Proxy Manager, then your web server, then the service. The service should see the visitor's address as the last `X-Forwarded-For` entry that is not a trusted proxy. Arrange for the outermost proxy that you control to set `X-Forwarded-For` from `CF-Connecting-IP` (Cloudflare's header for the visitor's address), and list every address between there and the service in `trusted_proxies`, including the proxy host and the container network. If you cannot tell what the service sees, send one request through the chain and look at the `asn` and `cc` of the first record line: they should describe you, not Cloudflare.

Cloudflare itself caches and proxies as it pleases. Do not let it cache the `P/` paths or the `401` check page (the service sets `no-store` on the pages that matter and `max-age=300` on the client files).

### The upload test and request buffering

The upload test measures how fast chunks arrive at the service, by timing the request body as it streams in. A proxy that reads the whole body first and then forwards it hides the client's upload speed, and the measurement then reads as an instant, perfect link. On the path `P/api/up/` turn buffering off in the proxy that talks to the service: in nginx, `proxy_request_buffering off;` with `proxy_http_version 1.1;` (the [Quickstart](/docs/quickstart/) snippet does this). Caddy does not buffer request bodies by default.

Proxies in front of that one may buffer as well. Nginx Proxy Manager and Cloudflare each sit in front of your web server and each may buffer uploads. The effect is on the quality of one measurement, which feeds a record-only module by default; it does not break the check. If you do not need the test at all, set `heavy.upload_bytes = 0`.

With the module `on`, a chunk that never reaches the service counts against the visitor, and so does one that arrives with a different client address than the rest of the visit: make sure the proxy passes uploads through and forwards the same client address for them.

Request bodies are small. A 300 KiB limit (`client_max_body_size 300k` in nginx) covers the largest, a 256 KiB upload chunk.

## Storage

The service writes to two places, both configurable:

| Path | Contents |
|---|---|
| `service.secret_file` | The deployment secret, created on first start with mode `0600`. It signs challenges and pass notes. |
| `record.dir` | Record files, only if record mode is on: `record-YYYYMMDD.jsonl`, one JSON line per evaluated visit, mode `0600`. |

Everything else is in memory: the table of in-flight checks (at most `max_loads`, each living about five minutes), the set of spent challenges, and the stage-mix counters. A restart therefore forgets in-flight checks, which makes visitors in the middle of one start again, and forgets which challenges were spent. Challenges expire after 300 seconds, so the replay window that a restart opens is short. Pass cookies survive a restart because the secret is on disk.

In the container image, `/data` is a volume that holds both. Mount a volume there, or the secret and the records vanish with the container. The image runs as a non-root user and needs no other writable path; it works with a read-only root filesystem and a temporary `/tmp`.

### The record set and the replay set

If you use record mode, the files in `record.dir` are your **replay set**: the raw measurements of real visits, which you can feed back through a candidate configuration to see what it would have decided. [What is stored](/data/) lists every field. Treat these files as personal data under your own jurisdiction's rules: they carry the user agent, the network and country, and timings. They carry no address. Nothing deletes them automatically; plan a retention policy, for example compressing files after some days and deleting after your chosen period.

## The container image

The repository has a `Dockerfile` that builds the browser client, builds the service, downloads the free network data (except the lists whose licence does not allow redistribution), and produces a small non-root image. Its default configuration, `/app/detomate.toml`, is **this site's configuration: record mode on, every module `record`, an `allow` gate**. Mount your own file over it for any other use. The image has a health check using the service binary's own `healthcheck` subcommand, because it has no shell.

Released versions are published as `ghcr.io/grantstephens/detomate` and `ghcr.io/grantstephens/detomate-site`; see the [roadmap](/roadmap/) for what is in them.

## Upgrade notes

Detomate is early software and makes no compatibility promise between releases. What the code does today:

- **Configuration is strict.** Unknown keys are errors. After an upgrade, run `detomate-service --print-default-config` and compare, then start the service once to validate your file.
- **Scores carry a version.** Every score has a verdict version (`X-Detomate-Verdict`, `scores.ver` in record lines). It changes when a scoring constant or the formula changes. Compare records only within one version.
- **Weights and thresholds will change** as calibration data accumulates. Check the [roadmap](/roadmap/) and the [field notes](/field-notes/) before relying on a preset.
- **Changing the secret** invalidates every pass cookie and every in-flight challenge. Visitors simply pass the check again.
- **Changing `service.prefix`** changes every URL the proxy and the pages reference. Change both together.
- **Record lines may gain fields** as modules are added. Read them as JSON and tolerate unknown keys.
