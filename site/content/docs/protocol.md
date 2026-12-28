---
title: Protocol
seo_title: "Detomate service protocol: HTTP API reference"
description: "The HTTP protocol of the Detomate service: endpoints, the Next objects, error codes, headers and limits."
section: docs
order: 50
---

# Protocol

This page describes the HTTP interface of the service as built. `P` is the URL prefix, `/__detomate` by default (`service.prefix`). Times are Unix milliseconds unless a name ends in `_s` or is `exp` (seconds). Every JSON body carries `"v": 1`; a `v` above 1 is rejected as `unsupported`.

The protocol is same-origin only. The service sends no CORS headers and handles no `OPTIONS`, so the widget and the check page must be served from the site's own origin, with `P/` proxied to the service.

## The flow

1. The proxy asks `P/check` about a page request, forwarding the original request's headers.
2. If the visitor is clean, the answer is `200`. If a check is needed, it is `401` with an HTML page that carries a challenge.
3. The browser loads the page's sub-resources, runs the probe and a small puzzle in a worker, and posts the answer to `P/api/answer`.
4. The service answers with a `Next` object: `pass`, `heavy` (a second, bigger puzzle plus an upload test), `gate` or `refuse`. On `pass` in the interstitial flow it also sets the `detomate_pass` cookie, and the browser returns to the page.
5. Later requests with a valid cookie get `200` from `P/check` at once.

The widget flow is the same, except the page calls `P/api/start` to get its challenge and receives the pass note in JSON instead of a cookie.

## Endpoints

| Method and path | Purpose |
|---|---|
| `ANY P/check` | Forward-auth. Described below. Keep it private. |
| `POST P/api/start` | Widget entry: the passive stage, then a challenge. Never sets cookies. |
| `POST P/api/answer` | Submit the probe puzzle's solution and the client's measurements. |
| `POST P/api/heavy` | Submit the heavy puzzle's solution. |
| `POST P/api/verify` | Your backend checks a pass note. Keep it private. |
| `GET P/api/pass` | `{"v":1,"ok":bool}`: whether the request carries a valid `detomate_pass` cookie. The check page asks before it reloads. Records nothing. |
| `GET P/turnstile/v0/api.js`, `frame`; `POST P/turnstile/v0/siteverify`, `outcome` | The [Turnstile-compatible API](/docs/turnstile/). Only with `[turnstile]` sites configured. |
| `POST P/api/up/<load>` | One chunk of the upload test. `204`, no body. |
| `GET P/h/<load>` | Script-variant hidden URL. `204`, no body. |
| `GET P/hi/<load>` | Image-variant hidden URL. `200`, a 1x1 transparent GIF. |
| `GET P/ping/<load>` | Latency ping. `204`, `Cache-Control: no-store`; `404` for an unknown load. |
| `GET P/r/<load>/s.css`, `b.js`, `i.gif`, `f.ico` | Per-visit sub-resources, `no-store`. |
| `GET P/continue?l=<load>&r=<path>` | No-script continuation (a meta-refresh target). |
| `GET P/a/<file>` | Client files: `loader.js`, `widget.js`, `worker.js`, `glpool.js`, `client.js`, `client_bg.wasm`. `Cache-Control: public, max-age=300`. `client/build.sh` writes Brotli, Zstandard and gzip copies beside them, and a browser gets the smallest it accepts, so the proxy need not compress. Anything else is `404`. |
| `GET P/admin/mix` | Stage-mix counts as JSON. Needs `Authorization: Bearer <admin_token>`; `404` if no token is set, `401` if wrong. Keep it private. |
| `GET P/healthz` | `200 ok`. |

Any other path under `P` is `404`; other methods on listed paths are `405`. A load is the identifier of one visit's check; it is 22 characters of base64url. An unknown load still gets the normal answer on the hidden and sub-resource URLs, and nothing is recorded.

The paths your proxy must expose to browsers are `P/a/*`, `P/api/start`, `P/api/answer`, `P/api/heavy`, `P/api/pass`, `P/api/up/*`, `P/h/*`, `P/hi/*`, `P/ping/*`, `P/r/*` and `P/continue`, plus the four `P/turnstile/v0/` paths if you use them. Do not expose `P/check`, `P/api/verify` or `P/admin/*`. See [Deployment](/docs/deployment/).

## `P/check`

The request headers describe the original request. They are believed only when the peer is in `trusted_proxies`; otherwise the peer itself is the client and these headers are ignored.

| Header | Meaning |
|---|---|
| `X-Forwarded-For` | Client address: the rightmost entry not in `trusted_proxies`. |
| `X-Forwarded-Uri` | Original path and query. A path inside `P/` is answered `200` immediately. |
| `Cookie` | Carries `detomate_pass`. |
| `X-Detomate-Label` | The visitor's signed label (from the `dlabel` cookie), written on the record line. |
| `X-Detomate-Render` | `1` on the proxy's second fetch of the same check page: it is not recorded again. |
| `X-Detomate-No-Record` | `1` for an opted-out visitor: evaluate, but write no record line. |

The proxy must overwrite or remove the `X-Detomate-*` request headers on every request, so a client cannot send them. `X-Forwarded-Host`, `-Proto` and `-Method` are not read.

Answers, in order:

1. The original path is inside `P/`: `200`.
2. A valid `detomate_pass` cookie: `200` with `X-Detomate-Pass: 1` and `X-Detomate-Band: 0..3`.
3. Otherwise the passive stage is evaluated:
   - clean: `200` with score headers;
   - a check is needed: `401`, `text/html`, `Cache-Control: no-store`, an HTML page with the challenge embedded;
   - a redirect gate: `302` with `Location`; refused or blocked: `403` with a small HTML page; an `allow` gate: `200`.

Score headers on `200`: `X-Detomate-Auto`, `X-Detomate-Bot`, `X-Detomate-Proxy` (three decimals), `X-Detomate-Trust` (`full` or `low`), `X-Detomate-Verdict` (the scoring version) and `X-Detomate-Reasons` (for example `module:+0.48,other:-0.15`, signed contributions, up to 16, only non-zero ones).

## The `Next` object

```json
{"v":1,"next":"pass","pass":"<note>","exp":1767225600,"trust":"full"}

{"v":1,"next":"probe","load":"<id>","chal":"<token>","prefix":"<base64url, 16 bytes>",
 "bits":14,"count":8,"ttl_s":300,
 "h":"P/h/<load>","hi":"P/hi/<load>","ping":"P/ping/<load>","api":"P/api/answer"}

{"v":1,"next":"heavy","load":"<id>","chal":"<token>","prefix":"<base64url, 16 bytes>",
 "bits":3,"count":4,"mem":16,"ttl_s":300,"api":"P/api/heavy",
 "up":{"api":"P/api/up/<load>","bytes":524288,"budget_ms":1500}}

{"v":1,"next":"gate","url":"https://gate.example/?detomate_token=<note>"}

{"v":1,"next":"refuse"}
```

`prefix`, `bits` and `count` are conveniences copied from the signed `chal`; the server only trusts the token. `h`, `hi`, `ping` and `up.api` are paths, never absolute URLs. `up` is present only when `heavy.upload_bytes` is above zero.

## `P/api/answer`

The request body is at most 16 KiB:

```json
{"v":1,"mode":"widget","load":"<id>","chal":"<token>","nonces":[123,4567],
 "s0":"<base64url of a UTF-8 JSON object>","s1":{"clock_tz_consistency":{"ts1":1,"p1":2.5}}}
```

- `mode` is `widget` or `interstitial`.
- `nonces` are the puzzle solutions, each below 2^53.
- `s0` holds the client's measurements taken before solving, as base64url (no padding) of a JSON object keyed by module name. The puzzle is bound to the SHA-256 of those exact bytes, so the measurements cannot be changed after solving.
- `s1` holds end-of-run values, as plain JSON of the same shape. It is not hashed. A key present in both `s0` and `s1` for the same module is `bad_request`.
- Keys the server injects itself (`hps`, `hashes`, `srv_dt_ms`, `html_age_ms`, `probe_hps`, `heavy_hps`, `srv_rtts`, `bytes`, `ms`, `cli_ms`, `chunks`) are `bad_request` if the client sends them, anywhere in the payload. The one exception is `ms` at the top of `hardware_probes` and of `render_consistency`, the wall time of those probes. Unknown module names are dropped. The client's own `latency_probe.rtts` must be an array of at most 16 numbers in 0 to 600000.

The service injects the hash rate it measured (from issuing the challenge to receiving the answer, so it reads low rather than high), the server-side elapsed time, the page's age and the gaps between ping arrivals. If the funnel then decides on the heavy stage, and the heavy stage is enabled, the reply is `heavy`; otherwise it is `pass`, `gate` or `refuse`. In `interstitial` mode, a `pass` also sets:

```
Set-Cookie: detomate_pass=<note>; Path=/; Max-Age=<pass_ttl_secs>; HttpOnly; SameSite=Lax[; Secure]
```

`Secure` is added when `service.cookie_secure` is true (the default). A wrong solution (`bad_solution`) leaves the challenge redeemable until it expires; a correct one is spent and cannot be replayed.

## Latency pings and the hidden URL

Before it starts solving, the client makes up to six sequential `GET P/ping/<load>` requests, stopping once 1200 ms have passed, except that a second ping is always sent unless the first took 3000 ms or more (the server times the gap between two arrivals, so a slow path needs two). The service records each arrival (at most 16 per load); the gaps between arrivals become `srv_rtts` at the answer, measured on the server clock so the client cannot make them smaller than the path allows. Then the client fetches `P/h/<load>` with an `X-Detomate: <load>` header; the service notes whether the request carried script-style headers (`Sec-Fetch-Dest` absent or `empty`).

## `P/api/heavy` and `P/api/up/<load>`

The heavy puzzle is memory-hard: it fills `2^mem` blocks of 32 bytes with a hash chain, then mixes them, once per attempt. A load that went through the probe keeps its measurements until the heavy answer, or for 300 seconds after the heavy challenge was issued.

`P/api/heavy` takes at most 4 KiB: `{"v":1,"mode":"widget|interstitial","load":"…","chal":"…","nonces":[1,5],"up_ms":812.4}`, with at most 8 nonces, each below 2^53. `up_ms` is optional: the client's own timing of its upload, a finite number from 0 to 600000. The reply is a `Next`. A wrong answer burns nothing and keeps the load. A probe challenge cannot be answered here, nor the reverse.

`P/api/up/<load>` is called once per chunk, sequentially, while the client solves. The client ramps chunk sizes from 32 KiB to 256 KiB, stops when `budget_ms` is spent, and never sends more than `up.bytes` or 16 chunks. The service reads each body as a stream and times it on its own clock, then discards it. A chunk whose `Content-Length` exceeds 262144 bytes, or the bytes still allowed, is `too_large`. The 17th request is `replayed`. A load without a heavy challenge, or any load when `upload_bytes` is `0`, is `unknown_load`. The test never fails the heavy stage: the answer is accepted whether or not the upload finished. Because the service times the body as it arrives, a proxy that buffers the whole request before forwarding it hides the client's speed; turn request buffering off on this path (see [Deployment](/docs/deployment/)).

## `P/continue` (no script)

`GET P/continue?l=<load>&r=<path>`. The check page includes a `<noscript>` meta refresh to this URL after five seconds. For an unknown or expired load the answer is `410` with a short HTML page. Otherwise the visitor, who cannot run puzzles, is judged on the passive signals plus which sub-resources were fetched. A pass gets the cookie and a `302` to `r` (unless `[guard] noscript = "refuse"`: then it never issues a pass and answers with a `403` page saying a browser with JavaScript is required); a gate redirect is a `302`; a refusal is a `403` page. `r` must be a single-slash path (no `//`, no backslash, no scheme, at most 2048 bytes), otherwise it becomes `/`.

## Pass notes

A pass note is a signed, expiring proof of admission. It carries a band from 0 to 3 (0 below `low`, 1 up to the middle of `low` to `high`, 2 up to `high`, 3 above), an expiry from `pass_ttl_secs`, and a coarse hash of the device and operating system classes and a hash of the client's network. `P/check` accepts a note only from a request whose device class and network match, and for at most `pass_max_uses` (default 300) requests. `POST P/api/verify` with `{"v":1,"pass":"<note>"}` returns `{"v":1,"ok":true,"band":1,"exp":1767225600}` or `{"v":1,"ok":false}`, and never says why. A note proves admission only to the site that issued it. A gate token is a different kind of token, with a 300 second lifetime, appended to a redirect gate's URL as `detomate_token`. It is not a pass: `P/check` and the cookie reject it, and `P/api/verify` answers `{"v":1,"ok":false,"gate":true,"band":1,"exp":1767225600}` for a genuine, unexpired one.

## Errors

API errors are `{"v":1,"error":"<code>"}` with these statuses:

| Code | Status | Meaning |
|---|---|---|
| `bad_request` | 400 | Malformed body, a reserved key, a stage mismatch, a challenge not bound to this load. |
| `unsupported` | 400 | `v` above 1. |
| `too_large` | 413 | Body over its limit (16 KiB answer, 4 KiB heavy answer, 1 KiB others, 256 KiB per upload chunk). |
| `expired` | 410 | The challenge has expired (300 seconds). |
| `replayed` | 409 | The challenge was already answered, or too many upload chunks. |
| `bad_solution` | 422 | The puzzle was not solved. |
| `unknown_load` | 404 | No such load, or it expired. |

## Edge headers (CDN mode)

With `net.mode = "cdn"`, a peer in `trusted_proxies` may send `X-Detomate-Edge` (base64url JSON) and `X-Detomate-Edge-Sig` (base64url HMAC-SHA256 of those exact JSON bytes under `edge_key`), checked in constant time. The JSON is `{"ts":ms,"ip":"…","rtt_us":n,"ttl":n,"ja4":"…","h2":"…","asn":n,"cc":"GB"}`; every field except `ts` is optional. A bad signature, a missing key or a timestamp more than `edge_max_skew_ms` away means the header is ignored. In CDN mode the TCP round trip and TTL of the origin link are never used. In direct mode, edge headers are never read.
