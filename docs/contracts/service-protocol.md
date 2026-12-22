# Service and client wire protocol (v1)

Normative for `crates/detomate-service` (server), `crates/detomate-client` + `client/` (browser). Uses `detomate-core` (Engine, Funnel, Gate), `detomate-token` (challenges, pass notes), `detomate-pow`, `detomate-modules`. Module payload keys: `docs/contracts/modules.md`. Design background: `docs/design.md` sections "Funnel and gates", "Deployment", "Client script...", "Pass note...".

`P` = URL prefix, default `/__detomate` (config `service.prefix`). All times unix **milliseconds** unless a name ends `_s`/`exp`. JSON everywhere except the server-internal tokens. Every JSON body carries `"v": 1`; servers reject `v > 1`.

## Scope of v1 (deliberate cuts, stated so nobody builds them by accident)
- Stages 1, 2 and 3 (heavy: `docs/contracts/heavy-stage.md`). A `Decision::Heavy` that cannot run the heavy stage (`heavy.enabled = false`, or the probe answer yielded no hash rate) is handled as a gate decision (cheapest gate, else refuse).
- Gates: `Allow`, `Redirect(url)`, `Refuse`. The return trip from an external gate (client comes back "having passed") is NOT built; a redirect gate's token is handed over (below) and that is all.
- Same-origin only: the service sends no CORS headers and handles no `OPTIONS`, so the widget's `data-api` and the loader's assets must be served from the site's own origin (reverse-proxy `P/` to the service). Cross-origin widgets are not supported in v1.
- No reverse-DNS lookups (`ptr` stays `None`), no UDP, no hardware probes, no TTL.
- Pass notes act as **admission cookies** for `pass_ttl_secs` (default 3600), bound to the browser class and the network they were issued to and limited to `pass_max_uses` uses (below). They are not a head start: a valid note skips every stage. Do not implement head-start logic.

## Flow overview

```mermaid
sequenceDiagram
  participant B as Browser
  participant P as Proxy
  participant S as Service
  B->>P: GET /page
  P->>S: GET P/check (forward-auth, original headers)
  Note over S: stage 1 passive
  alt clean
    S-->>P: 200 + X-Detomate-* score headers
  else needs probe
    S-->>P: 401 interstitial HTML (load + challenge embedded)
    B->>S: GET P/r/<load>/{s.css,b.js,i.gif,f.ico}, P/hi/<load>, P/a/loader.js
    B->>S: GET P/h/<load> (script)
    B->>S: POST P/api/answer
    S-->>B: {"next":"pass"} + Set-Cookie
    B->>P: GET /page (cookie)
    P->>S: GET P/check (valid cookie) -> 200
  end
```
Widget form: same API, but the page calls `POST P/api/start` (instead of receiving the challenge embedded) and gets the note back in JSON for a hidden form field, verified later with `POST P/api/verify`.

## Endpoints (all under `P`)

| Method + path | Purpose |
|---|---|
| `ANY  P/check` | Forward-auth. Original request described by headers (below). |
| `POST P/api/start` | Widget entry: stage 1 then challenge. |
| `POST P/api/answer` | Submit proof of work + client probe results. |
| `POST P/api/heavy` | Submit the heavy-stage proof of work. |
| `POST P/api/verify` | Backend verifies a pass note. |
| `POST P/api/physics` | The physics page's dump (record mode only, else `404`): one `physics` record line. See "Physics lines". |
| `POST P/api/label` | Development labels (record mode only, else `404`): sets a signed `dlabel` cookie. See "Signed labels". |
| `POST P/api/up/<load>` | One chunk of the upload test of a load with a heavy attachment; called repeatedly (below). `204`, no body. |
| `GET  P/h/<load>` | Script-variant hidden URL. `204`, no body. |
| `GET  P/ping/<load>` | Latency ping (below). `204`, no body, `Cache-Control: no-store`; `404` for an unknown load. |
| `GET  P/hi/<load>` | Image-variant hidden URL. `200 image/gif`, 1x1 transparent. |
| `GET  P/r/<load>/s.css` `b.js` `i.gif` `f.ico` | Per-load sub-resources for resource-fetch coherence. All `Cache-Control: no-store`. |
| `GET  P/continue?l=<load>&r=<path>` | No-script continuation (meta refresh target). |
| `GET  P/a/<file>` | Static client assets from `assets_dir`, whitelist: `loader.js widget.js worker.js glpool.js client.js client_bg.wasm`; correct `Content-Type`; `Cache-Control: public, max-age=300`. Anything else 404. |
| `GET  P/admin/mix` | Stage-mix readout JSON; requires `Authorization: Bearer <admin_token>`; 404 if `admin_token` unset. |
| `GET  P/healthz` | `200 ok`. Always `200`; once the day's record limit has stopped further lines the body is `ok` plus a second line `record_capped: true`. |

Unknown `P/...` path: 404. Methods other than listed: 405.

### `P/check` (forward-auth)
Request headers describe the original request (only believed when the peer is in `trusted_proxies`, else the peer itself is the client and these are ignored): `X-Forwarded-For`, `X-Forwarded-Uri` (path+query), `X-Forwarded-Host`, `X-Forwarded-Proto`, `X-Forwarded-Method`. Client IP = rightmost entry of `X-Forwarded-For` not inside `trusted_proxies`.
1. If the original path starts with `P/`, `200` immediately (assets and API must always load).
2. If a `detomate_pass` cookie holds a valid pass note that was issued to this client's device class and network (its `hw` and `asn` hashes equal those of the current request) and still has uses left (`service.pass_max_uses`): `200` with `X-Detomate-Pass: 1` and `X-Detomate-Band: <0..3>`. A note that fails any of these is ignored, as if absent, and the visitor is evaluated from the passive stage.
3. Otherwise evaluate `Stage::Passive` (modules with `stage = passive`) and `Funnel::decide(Passive, ..., script_capable = true)`:
   - `Pass{Full}` -> `200` + score headers. (`Pass{Low}` cannot occur here.)
   - `Probe` -> `401`, `Content-Type: text/html; charset=utf-8`, `Cache-Control: no-store`, body = interstitial page (below), score headers omitted.
   - `Gate` -> `Redirect(url)`: `302 Location: url`; `Refuse` (or `Block`): `403` with a small HTML page; `Allow` from a gate: `200`.
   - `Heavy` cannot occur at Passive.
Score headers on `200`: `X-Detomate-Auto`, `X-Detomate-Bot`, `X-Detomate-Proxy` (3 decimals), `X-Detomate-Trust: full|low`, `X-Detomate-Verdict: <VERDICT_VERSION>`, `X-Detomate-Reasons: module:+0.48,other:-0.15` (signed `eff`, max 16 entries, only reasons with `eff != 0`).
Every decision updates `StageMix`, except for the render call below.
**Render call.** The proxy may ask a second time to fetch the body of its own `401` (nginx `auth_request` drops the body). It marks that call with `X-Detomate-Render: 1` (believed only from a trusted proxy; the proxy must clear any client-sent value everywhere else). The service evaluates it as usual but writes no record line, counts nothing in the stage mix, and, if the same client address and user agent was handed a challenge page in the last 30 s, gives that same load a new challenge instead of creating another: the page the visitor sees belongs to the load the first call recorded.

### `P/api/start` (widget)
Request `{"v":1}`. Same evaluation as `P/check` steps 3 (no cookie/path logic). Response JSON `Next` (below). Cookies are never set by this endpoint.

### `Next` response object
```json
{"v":1,"next":"pass","pass":"<note>","exp":1767225600,"trust":"full"}
{"v":1,"next":"probe","load":"<22 chars>","chal":"<token>","prefix":"<base64url 16 bytes>","bits":14,"count":8,"ttl_s":300,
 "h":"P/h/<load>","hi":"P/hi/<load>","ping":"P/ping/<load>","api":"P/api/answer",
 "p":{"g":[0,3,5,8,11,14,19,22],"s":[7,40]}}
{"v":1,"next":"heavy","load":"<22 chars>","chal":"<token>","prefix":"<base64url 16 bytes>","bits":3,"count":4,"mem":16,"ttl_s":300,
 "api":"P/api/heavy","up":{"api":"P/api/up/<load>","bytes":524288,"budget_ms":1500}}
{"v":1,"next":"gate","url":"https://gate.example/?detomate_token=<note>"}
{"v":1,"next":"refuse"}
```
`prefix`, `bits`, `count` are conveniences duplicated from the signed `chal`; the server only ever trusts the token. `h`, `hi`, `ping` and `up.api` are paths, never absolute URLs. `up` is present only when `heavy.upload_bytes > 0`; `bytes` is the most the client may send in total and `budget_ms` (`heavy.upload_budget_ms`) the time after which it stops sending chunks.
Errors: HTTP 4xx with `{"v":1,"error":"<code>"}`; codes: `bad_request`, `too_large`, `expired`, `replayed`, `bad_solution`, `unknown_load`, `unsupported`, and `429` `busy` (every heavy verification slot taken) or `rate_limited` (labels). A `bad_solution` leaves the challenge redeemable until its expiry.

### Challenge issue (shared by `/check` probe and `/api/start`)
1. `load = LoadStore::create(now_ms)`.
2. `bits = detomate_pow::difficulty(scores.auto, range)`; `count = stage2.count`; range from config (default 12..=20, count 8).
3. `chal = tokens.issue_challenge(Stage::Probe, bits, count, Some(&SHA256(load string bytes)), now_ms)`; the 32-byte ctx binds the challenge to the load.
4. Response/embedded JSON as the `probe` object above.

### `P/api/answer`
Request (<= 16 KiB, else `too_large`):
```json
{"v":1,"mode":"widget|interstitial","load":"...","chal":"<token>","nonces":[123,4567],
 "s0":"<base64url of UTF-8 JSON object>","s1":{"clock_tz_consistency":{"ts1":1,"p1":2.5}}}
```
- `nonces`: JSON integers, each `< 2^53` (the solver counts up from 0, so they always are).
- `s0`: base64url (no padding) of the UTF-8 bytes of a JSON object `{"<module name>": {payload...}, ...}` collected **before** solving. `signals_hash = SHA256(raw decoded s0 bytes)` and is the `signals_hash` of the puzzle (binds the solution to those signals; no canonicalisation needed because hashing is over the exact bytes).
- `s1`: plain JSON object of the same shape, collected **after** solving (end-of-run values such as `ts1`, `p1`); not hashed. Per module, `s0[name]` and `s1[name]` are merged; a key present in both -> `bad_request`.
- Reserved server-injected keys `hps`, `hashes`, `srv_dt_ms`, `html_age_ms`, `heavy_hps`, `srv_rtts`, `bytes`, `ms`, `cli_ms`, `chunks`, `ms_adj`, `rtt_ms`, `detail` appearing anywhere in `s0`/`s1` -> `bad_request` (`hardware_probes.ms`, its own wall time, is let through). Unknown module names are dropped. Only the keys listed under "Payload schema" are kept of each module; the rest of a payload is dropped without an error, and a module whose kept payload is over 4096 bytes as JSON is dropped whole.
- There is no client-reported work count: the work done (`hashes`) is derived from the solved nonces (`Work::hashes`, the last nonce plus one) and injected next to `hps`.
Server steps, in this order (each failure aborts with the stated error and changes nothing unless noted):
1. Parse, size, `v`. 2. `loads.get(load)` else `unknown_load`. 3. `open_challenge`; `ctx != SHA256(load)` -> `bad_request`. 4. Decode `s0`, compute `signals_hash`. 5. `tokens.redeem(chal, signals_hash, nonces, now_ms)`: map `Expired -> expired`, `Replayed -> replayed`, PoW errors -> `bad_solution`, others -> `bad_request`. 6. Build `cli` (name -> MessagePack `Value` converted from JSON) and inject server keys:
   - `hash_rate_vs_device.hps = detomate_pow::hash_rate(work, nonces, solve_ms, rtt_ms)` (the work actually done, `Work::hashes(nonces)`, over the compute time) and `hash_rate_vs_device.hashes = Work::hashes(nonces)`. The loader fires the hidden request right before the solve starts, so when a script-variant hidden hit exists the solve is bracketed between that hit and the answer (`solve_ms = now_ms - (created_ms + hidden.dt_ms)`, `rtt_ms = 0` because each leg crosses the network once). Without a hit: `solve_ms = redeemed.elapsed_ms(now_ms)` (includes page and script load) and `rtt_ms = sig.tcp_rtt_us / 1000` if known else `0`. Omit the key if `hash_rate` is `None`. Known limit: at stage-2 difficulty the solve is tens of milliseconds and worker start-up is inside the bracket, so the rate is noisy; recalibrate in M5 (raise `count` if needed).
   - `clock_tz_consistency.srv_dt_ms = redeemed.elapsed_ms(now_ms)`.
   - `resource_fetch_coherence.html_age_ms = now_ms - obs.created_ms`, **only when the answer's `mode` is `interstitial`**: only that page carries the per-load sub-resource links (`P/r/<load>/..`); a widget page has none, so without the key the module says `CouldNotAsk` instead of reading "no sub-resources fetched" on every visitor slower than its 3 s floor (a real phone on a slow mobile link was flagged that way).
   - `latency_probe.srv_rtts` = the gaps in ms between consecutive recorded ping arrivals (see `P/ping/<load>`; an array, empty with fewer than two pings). The client's own `latency_probe.rtts`, when present, must be an array of at most 16 numbers in `0..=600000`, else `bad_request` (checked before the challenge is redeemed).
7. `Signals` = request extract + `caps.script = true` + `fetches = obs.fetches` + `hidden = obs.hidden_script`. 8. `engine.evaluate(Stage::Probe, now_ms, &sig, &cli)`; `Funnel::decide(Probe, ..., script_capable = true)`. 9. `Decision::Heavy` with `heavy.enabled` and a measured `hps`: issue the heavy challenge and keep the load (below); otherwise `loads.remove(load)`. 10. Respond with a `Next`: `Pass` -> issue note (below); `Heavy` (issued) -> `heavy`; `Heavy` (not runnable)/`Gate` -> gate path; `Refuse`/`Block` -> `refuse`.
The challenge must be a stage-2 one (`stage != Probe` -> `bad_request`): a heavy challenge cannot be answered here.
If `mode == "interstitial"` and the result is `pass`, also `Set-Cookie: detomate_pass=<note>; Path=/; Max-Age=<pass_ttl_secs>; HttpOnly; SameSite=Lax` (+ `Secure` when `service.cookie_secure`, default true).

### `P/ping/<load>` (latency)
`GET`, valid load id and a known, unexpired load, else `404`. Records the arrival time (service clock, ms) in the load, at most `PING_KEEP = 16` (extras are ignored, still `204`), and responds `204` with `Cache-Control: no-store` and no body. The loader pings sequentially before the hidden request (contract: `docs/contracts/latency-upload.md`); the gaps between arrivals become `srv_rtts` at `P/api/answer`.

### `P/api/heavy`
Request (<= 4 KiB, else `too_large`): `{"v":1,"mode":"widget|interstitial","load":"...","chal":"<token>","nonces":[1,5],"up_ms":812.4}`; at most 8 nonces, each `< 2^53`. `up_ms` is optional: the client's own timing of its upload, a finite number in `0..=600000`, anything else `bad_request`.
Issue (in `P/api/answer`, step 9): `bits = heavy_difficulty(hps, heavy.target_ms, heavy.mem_log2, heavy.count, {min_bits, max_bits})`; `chal = tokens.issue_heavy_challenge(bits, count, mem_log2, Some(&SHA256(load)), now_ms)`. The load stays in the store with a heavy attachment: the probe's `Signals` (without `ip`), its merged payload with the injected server keys and the issue time. The load is removed only by the heavy answer (any evaluated outcome) or when it expires, which for a load with an attachment is `TTL_MS` after the heavy challenge was issued (not after its creation).
Server steps, in this order (each failure aborts with the stated error and changes nothing):
1. Parse, size, `v`; more than 8 nonces, a nonce `>= 2^53` or a bad `up_ms` -> `bad_request`. 2. `loads.get(load)` with a heavy attachment, else `unknown_load` (`replayed` when the load is gone but `chal` is a still-valid heavy challenge bound to it: it was spent). 3. `open_challenge`; `stage != Heavy` or `ctx != SHA256(load)` -> `bad_request`; a stage-2 challenge cannot be used here. 4. `tokens.redeem(chal, [0; 32], nonces, now_ms)`, errors mapped as for `P/api/answer`; a wrong answer burns nothing and keeps the load, but the load is dropped after `heavy.max_wrong_answers` (default 2) wrong answers (later answers get `replayed` while the challenge is still valid, else `unknown_load`). 5. `heavy_hps = detomate_pow::hash_rate(work, nonces, ..)` = `Work::hashes(nonces) / compute_seconds`, `compute_seconds = (now_ms - iat_ms - rtt_ms) / 1000`, `rtt_ms = sig.tcp_rtt_us / 1000` if known else 0; omitted when `compute_seconds <= 0`. 6. Inject `heavy_rate_vs_device.heavy_hps`; inject `upload_vs_network = {bytes, ms, chunks, cli_ms}` from the attachment's upload (`bytes` received over all chunks, `ms` the sum of per-chunk body transfer times, `chunks` accepted requests) and the request's `up_ms` (`cli_ms`), each key omitted when unknown and the whole object when empty. 7. `engine.evaluate(Stage::Heavy, now_ms, &sig, &cli)` (every module due at or before heavy runs again on the stored signals and payload); `Funnel::decide(Heavy, ..., script_capable = true)`. 8. `loads.remove(load)`. 9. Respond with a `Next`: `pass` (note issued as for the probe), `gate` or `refuse`; never `probe` or `heavy`.
Verification is the expensive step, so the HTTP layer runs the whole handler on a blocking thread (`tokio::task::spawn_blocking`) behind a semaphore of `heavy.verify_parallelism` permits (default 2). A request that finds no free permit is answered at once with `429 {"v":1,"error":"busy"}` and `Retry-After: 1`; it changes nothing and never queues.
In `interstitial` mode a `pass` also sets the cookie exactly as `P/api/answer` does. `Stage::Heavy` exits are recorded in the stage mix (`passed_heavy`, `gated`, `blocked`); a record-mode line is written with `stage = "heavy"`.

### `P/continue` (no-script)
With `[guard] noscript = "refuse"` (default `allow`) this endpoint never issues a pass: the visit is scored and recorded as usual (`dec: refuse`) and the answer is a `403` page saying that a browser with JavaScript is required; no cookie, no redirect, not even for a gate. The guard instance of the test site sets `refuse`. Under `allow`:
`GET P/continue?l=<load>&r=<path>`: `loads.get(l)` (else `410` HTML "expired, reload"). Signals: `caps.script = false`, `fetches = obs.fetches`, `hidden = obs.hidden_image`; `cli` has only `resource_fetch_coherence.html_age_ms`. Evaluate `Stage::Probe`, `Funnel::decide(Probe, ..., script_capable = false)`. `Pass{Low}` -> issue note, `Set-Cookie` as above, `302` to `r`; gate redirect -> `302`; refuse -> `403` page. `loads.remove(l)`. `r` must match `^/[^/\\]` (single leading slash, no `//`, no backslash, no scheme, <= 2048 bytes) else it becomes `/`.

### Pass note issue and verify
Band from the final auto score with funnel thresholds `low, high`: `0` if `< low`; `1` if `< low + (high-low)/2`; `2` if `< high`; else `3`. `exp` from `pass_ttl_secs`. The note is bound to the client it was issued to by two keyed hashes inside the signed payload: `hw` = `tokens.hw_class_hash(b"v1|" + device + "|" + os)` over the `ua::parse` classes only (coarse), and `asn` = `tokens.asn_hash(asn)` of the client's ASN (`0` when unknown). `P/check` rejects a note whose `hw` or `asn` differs from the current request's; moving between networks therefore means a new check. Each note also has a use budget: `P/check` counts every acceptance in `Storage::count_use` under `SHA256(note)` until the note expires, and beyond `service.pass_max_uses` (default 300) the note is ignored and the visitor is challenged again (a fresh pass starts a fresh budget). Notes issued before this binding existed do not decode and are re-challenged. `P/api/verify` checks signature and expiry only (the backend calling it does not see the visitor's browser or network) and does not spend uses.
`POST P/api/verify` `{"v":1,"pass":"<note>"}` -> `200 {"v":1,"ok":true,"band":1,"exp":1767225600}` or `200 {"v":1,"ok":false}` (never leaks why). The note is only an admission proof for the site that issued it.
Gate token (`GateRequest.token`): a pass note with the client's band and `ttl = 300`; the `url` handed to the client for `Redirect` gets `detomate_token=<note>` appended as a query parameter.

### Interstitial page
Rendered by the service from `crates/detomate-service/templates/interstitial.html` (plain `{{placeholder}}` replacement, HTML-escaped values). Required content, in head: viewport meta; `<title>`; `<link rel="stylesheet" href="P/r/<load>/s.css">`; `<link rel="icon" href="P/r/<load>/f.ico">`; `<noscript><meta http-equiv="refresh" content="5;url=P/continue?l=<load>&r=<urlencoded return path>"></noscript>`. In body: `<main aria-live="polite">` with the heading, a one-sentence lead (`<p class="lead">`: a real browser, not a script, is being checked; a few seconds; nothing is asked of the visitor), the status line `<p role="status">` ("Checking your browser...") and a noscript explanation, then `{{{credit}}}`: when `service.credit` is true (default) `<p class="dt-credit">Protected by <a href="https://github.com/grantstephens/detomate" rel="noopener">Detomate</a></p>`, else nothing. The loader (interstitial mode only, never the widget) adds a progress list after the status line: a `.dt-box` holding a bar and an `<ol class="dt-steps">` with one `li` per stage (`data-state` todo/active/done/stopped), "Looking at your browser" (pings, hardware, graphics and clock readings), "Solving a small puzzle" (the hash puzzle), "Sending the answer" and, only when the server asks for it, "A larger puzzle" (the heavy stage and its upload); `data-p` 0 to 4 drives the bar (4 = done) and `data-outcome` is `refused` or `failed` when it stopped. A pass shows every step ticked for 450 ms before the redirect; a refusal removes the lead. All styling is in `s.css` (reduced motion and dark scheme respected), never inline; `<img src="P/r/<load>/i.gif" width="1" height="1" alt="">`; `<img src="P/hi/<load>" width="1" height="1" alt="" style="display:none">`; `<script src="P/r/<load>/b.js"></script>`; `<script type="application/json" id="detomate-challenge">{probe object}</script>`; `<script type="module" src="P/a/loader.js" data-mode="interstitial" data-return="<return path>"></script>` (`loader.js` is an ES module; `.wasm` is served as `application/wasm`). No inline executable script (CSP friendly). `b.js` body is `window.__detomate_load="<load>";`. `s.css` is a few lines of base styling. `f.ico` is a valid 1x1 ICO; `i.gif` a valid 1x1 GIF.
Fetch recording: each `P/r/<load>/X` request records a `FetchKind` (`s.css` Css, `b.js` Script, `i.gif` Image, `f.ico` Favicon) with `dt_ms` implied by `now - created`. Unknown load -> still serve the asset (200), record nothing.

### Hidden URLs
`GET P/h/<load>`: `script_hdrs = (header X-Detomate == load) && (Sec-Fetch-Dest absent or "empty")`. `GET P/hi/<load>`: `script_hdrs = false` always. Both record via `record_hidden`; response as in the table; unknown load still gets its normal response, nothing recorded.

## Edge (ServiceEdge)

### `signals::extract`
Direct mode (`mode = direct`): `net = Direct`; `ip` = XFF rule above if the peer is trusted, else the peer; `tcp_rtt_us` only if the connection is the client's own (peer not in `trusted_proxies`); `caps.direct = tcp_rtt_us.is_some()`. Edge headers are never read.
CDN mode (`mode = cdn`): `net = Cdn`; peer must be in `trusted_proxies` or the edge headers are ignored with a warning and the request is treated as direct from that peer. Edge headers: `X-Detomate-Edge: base64url(JSON)` and `X-Detomate-Edge-Sig: base64url(HMAC-SHA256(edge_key, the JSON bytes))`, verified in constant time. JSON: `{"ts":ms,"ip":"..","rtt_us":n,"ttl":n,"ja4":"..","h2":"..","asn":n,"cc":"GB"}`, every field but `ts` optional. Reject (warning, signals stay absent) if the signature fails, `edge_key` unset, or `abs(now_ms - ts) > edge_max_skew_ms` (default 30000). Valid -> fields fill `Signals` and `caps.edge = true`. In CDN mode the TCP RTT/TTL of the origin link are never used. Absent fields stay `None` (absence follows each module's silence rule, never suspicion).
Both modes: `ua` from `User-Agent` (<= 512 bytes, truncated on a char boundary); `hdr` holds only allowlisted headers (value <= 256 bytes); ASN: `asn_db.lookup(client_ip)` fills `asn`, `asn_class`, `cc` unless the edge supplied them. Header injection defence (Anubis lesson): `X-Detomate-Edge*` and forwarding headers from an untrusted peer are ignored, never partially trusted.
`Signals.client_rtt_us` (optional `u32`, microseconds; older record lines and JSON without it still parse as `None`): the round trip between the CLIENT and whatever terminates its TCP/QUIC connection, the only RTT that reaches a proxy exit. First source that applies: (1) the client's own socket, i.e. `tcp_rtt_us` in direct mode with the peer not in `trusted_proxies`; (2) the verified edge header's `rtt_us` (CDN mode; a `0` counts as absent); (3) peer IS in `trusted_proxies`, any mode, `[net] client_rtt_header` set (default unset = off), optional `client_quic_rtt_header`: the header must occur exactly once and be a decimal integer of whole milliseconds in `1..=5000` (no sign, no fraction; `0`, empty, non-numeric, duplicated or out of range are invalid); the TCP header is used when valid, else the QUIC header (Cloudflare reports `0` on QUIC) when valid, else `None`; `client_rtt_us = ms * 1000`. The header of an untrusted peer is ignored. The configured header names are never copied into `hdr`. It is recorded as `sig.client_rtt_us` and never echoed to the client. **Trust:** the header is not signed; it is believed because the connection comes through the trusted proxy chain and the CDN's rule overwrites any client-supplied copy on every request (`deploy/cloudflare-transform-rule.md`). Where the origin is reachable without the CDN use the signed edge header.
`tcp_rtt_us(fd)`: `getsockopt(IPPROTO_TCP, TCP_INFO)` smoothed `tcpi_rtt` on Linux, `None` on other platforms/errors.

### `asn`
`IpToAsnTsv::load` parses an iptoasn.com TSV (IPv4 and IPv6 ranges, skips `Not routed` / AS0 rows, tolerates comments/blank lines, errors on nothing but I/O); `lookup` is O(log n) (sorted ranges, separate v4/v6 vectors). `classify(description)` (case-insensitive substring heuristics, all `UNVERIFIED` constants): Hosting for `hosting`, `cloud`, `datacenter`, `data center`, `server`, `vps`, `colo`, `amazon`, `aws`, `google`, `microsoft`, `azure`, `digitalocean`, `linode`, `vultr`, `ovh`, `hetzner`, `contabo`, `scaleway`, `oracle`, `alibaba`, `tencent`; Mobile for `mobile`, `wireless`, `cellular`, `lte`, `gsm`; Education for `university`, `college`, `school`, `edu`; Residential for `broadband`, `cable`, `telecom`, `dsl`, `fiber`, `fibre`, `internet service`; Business for `corp`, `inc`, `ltd`, `llc`, `gmbh` only if nothing above matched; else Unknown. First match in the order Hosting, Mobile, Education, Residential, Business wins.

### Network data layers (`geo`, `asn_types`, `prefixes`, composed in `asn::LayeredDb`)
The iptoasn table gives ASN and AS description only. Its country column is the ASN's registration country, **not** the address's (a UK mobile range announced by an Austrian-registered ASN read as AT), and a description cannot say what a network is. Three optional layers fix that; each is a plain file source the owner downloads (`demo/data/fetch.sh` shows how):
- **`geo` (`[net] geo_dir`)**: `GeoDb` loads a directory holding two kinds of file. *Primary*, every `*.csv` in DB-IP Lite country format (one range per line `start_ip,end_ip,CC`, IPv4 and IPv6; `ZZ` and malformed rows skipped; CC BY 4.0, so credit "IP Geolocation by DB-IP" where it is shipped). *Fallback*, every `delegated-<rir>-extended-latest` RIR file (pipe-separated `registry|cc|type|start|value|date|status|...`; only `ipv4`/`ipv6` rows with status `allocated` or `assigned` and a two-letter `cc` count; skip comments, the version line, summary lines whose `cc` is `*`, and `ZZ`; IPv4 `value` is an address **count**, so a row can be a non-CIDR range; IPv6 `value` is a prefix length). The CSV wins where it has a range; the RIR file fills the gaps. Why both: RIR files list only each LIR's *allocation*, one country per allocation (a UK mobile range of an Austrian operator's `/19` reads AT), whereas the CSV is assignment-level. Lookup is O(log n) over sorted ranges.
- **`asn_types` (`[net] asn_types`)**: `AsnTypes` reads a PeeringDB `net` dump (`https://www.peeringdb.com/api/net?depth=0&fields=asn,name,info_type,info_types`). Mapping from `info_types` (use `info_type` if the list is missing): `Cable/DSL/ISP` -> Residential, or Mobile when the AS description contains one of `mobile`, `wireless`, `cellular`, `lte`, `gsm` (case-insensitive); `Educational/Research` -> Education; `Content` -> Unknown (a content network fronts real people, CDNs and relays: evidence neither way; the hosting prefix lists below still catch cloud ranges); `Enterprise` -> Business; every other type (`NSP`, `Network Services`, `Non-Profit`, `Government`, `Route Server`, `Route Collector`, empty) -> no opinion. When an ASN lists several types, precedence is ISP, Educational, Content, Enterprise (a mixed ISP is judged by its prefixes, below, not painted as hosting).
- **`prefixes` (`[net] hosting_dir`, `[net] vpn_dir`)**: `PrefixSet` loads every `*.txt` and `*.csv` in a directory, one CIDR per line (`#` comments and blank lines ignored, unparsable lines skipped, host bits in a prefix masked off). For a line with commas only the first column is read, so Apple's published iCloud Private Relay egress list loads as it is: `https://mask-api.icloud.com/egress-ip-ranges.csv` (`prefix,country,region,city,` per row, IPv4 and IPv6; a header or junk row is skipped). Put it in `vpn_dir` as `apple-egress.csv` and its ranges are `AsnClass::Vpn` (proxy evidence, never bot evidence). The file is optional: without it there are no Apple ranges. Refresh it with the other network data (`demo/data/fetch.sh` and the image build that runs it): `curl -fsSL https://mask-api.icloud.com/egress-ip-ranges.csv -o vpn/apple-egress.csv`; the service reads it at start, so restart after a refresh. Ranges are merged; lookup is O(log n). `hosting_dir` holds cloud and datacenter ranges, `vpn_dir` VPN and relay ranges.
Composition (`LayeredDb::lookup`), first match wins: address in the hosting set -> `Hosting`; in the VPN set -> `Vpn`; PeeringDB class for the ASN -> that class; otherwise the description keyword `classify` as before. `cc` comes from `geo` only (`None` without it; never the ASN country). Layers are optional and independent; with none configured the behaviour is the old keyword-only one except that `cc` is `None`. `asn` still comes from the iptoasn table. Edge-supplied `asn`/`cc` keep priority as before.

### `P/api/up/<load>` (upload test)
`POST`, once per chunk, sequentially (at most `UP_CHUNKS_MAX` = 16 per load). The load must exist and carry the heavy attachment, else `unknown_load` (404); with `heavy.upload_bytes = 0` every load is `unknown_load`. The 17th request is `replayed` (409). A `Content-Length` over `UP_CHUNK_MAX` (262144) or over the bytes still allowed (`upload_bytes` minus what the load already received) is `too_large` (413) before anything is read; a body without one is read only up to that same limit plus one byte and over it is `too_large`; nothing is recorded for that request. The body is read as a stream (never buffered) and discarded unread; the handler keeps the byte count and the service-clock time from the moment the headers were handled to the last non-empty body chunk (a small body often arrives in one read, so timing from its first chunk would count its bytes for free). A short body records what arrived; an empty body counts as a chunk with 0 bytes and 0 ms. Each accepted request adds its bytes, its own transfer time (last minus first body chunk; round trips and client turnaround between requests are excluded) and 1 chunk to the load's totals. The endpoint does not extend the load's or the attachment's lifetime. Contract: `docs/contracts/latency-upload.md` section 2.

### Payload schema
A module is declared by name, so the keys of its payload are listed in `crates/detomate-service/src/payload.rs` (`SCHEMA`; a unit test fails when a registered module is missing from it). A change to what a module reads must change that table. Client-reportable keys are kept from `s0`/`s1`; everything else in a client payload is dropped. Server keys are injected by the service. The record's `cli` is cut to the union of both per module before a line is written.
| Module | Client keys | Server keys |
|---|---|---|
| `clock_tz_consistency` | `ts0` `ts1` `p0` `p1` `res` `tz` | `srv_dt_ms` |
| `latency_probe` | `rtts` | `srv_rtts` |
| `hardware_probes` | `nan` `gl` `chase` `cores` `touch` `mem` `ms` | none |
| `render_consistency` | `page` `worker` `leak` `ms` (inside `page` and `worker` only `renderer` `vendor` `plat` `hc` `lang` `ua`) | none |
| `gl_signature` | `r` `page` `worker` (inside `page` and `worker` only `g` `s`, and inside those only the asked keys) | `asked` |
| `hash_rate_vs_device` | none | `hps` `hashes` |
| `resource_fetch_coherence` | none | `html_age_ms` |
| `heavy_rate_vs_device` | none | `heavy_hps` |
| `upload_vs_network` | none | `bytes` `ms` `chunks` `cli_ms` `ms_adj` `rtt_ms` `detail` |
| `asn_geo_rdns` `tls_ua_coherence` `hidden_url_timing` | none | none |
At most 4096 bytes (JSON) are retained per module; a bigger client payload for a module is dropped whole.
`asked` (`{"g":[..],"s":[..]}`) is the load's profile, injected into `gl_signature` when the load has one and the client sent that payload; a load without a profile drops the client's `gl_signature` entirely. The `probe` object's optional `p` is that profile (`g`: 8 of 25 WebGL readings, `s`: 2 of 64 scenes), chosen per load when the probe is issued, never for heavy; see `randomness.md`.

### Record lines
Every line the service writes (record mode only) is one JSON object. Fields marked optional are absent on lines from before v0.2.0 and where stated. The client address is never written.
- `ts` (ms), `stage` (`passive`, `probe`, `heavy`, or `expired`), `sig` (`Signals` minus `ip`), `cli` (trimmed, above), `scores` (with raw reasons incl. `val`).
- `run`: the load id; the same on the passive, probe and heavy lines of one visit. A visit decided at the passive stage without a load (clean, refused) gets a fresh id.
- `src`: where the evaluation came from. `mirror` or `guard`: the passive line of `P/check`, by `record.check_src` (`mirror` = the proxy mirrors page views to a record-only instance; `guard` = forward-auth that enforces). `widget`: `P/api/start` and the answers of `mode = widget`. `interstitial`: the answers of `mode = interstitial` and `P/continue`.
- `rel`: `<service crate version>/<8 hex>`, the first 4 bytes of SHA-256 over the JSON of the engine configuration (modes, weights, caps, thresholds, presets and every other scoring setting; no paths, no secrets). Two lines with the same `rel` were scored by the same rules.
- `dec`: `allow` (let through at the passive stage), `challenge` (a puzzle or a gate redirect was handed out), `pass` (let through after a challenge), `refuse`.
- `price` (optional, `{bits, mem_kib, count, ms}`): the puzzle this line answers, so the passive line has none, a probe line has the stage-2 puzzle (`mem_kib` 0) and a heavy line the heavy one (`mem_kib` = 2^`mem_log2` x 32 / 1024). `ms` is the solve time as the **service** measured it (for stage 2 the bracket from the hidden hit to the answer, else issue to answer, minus the round trip; for heavy issue to answer minus the round trip); the client reports no solve time. Puzzles that are never answered appear on the `expired` line instead.
- Labels, when an `X-Detomate-Label` header was sent: see "Signed labels". No header, no label fields.
- `expired` line: `{ts, stage: "expired", run, src, rel, price, reached, why}`, written once for a challenge that was issued and never answered. `price` is the unanswered puzzle (no `ms`), `reached` the stage whose puzzle it was (`probe` = stage 2 was issued after the passive line; `heavy`), `why` is `ttl` (the load outlived 300 s from its creation or, with a heavy challenge, from its issue; `ts` is the moment it expired), `evicted` (the store was full) or `wrong` (dropped after `heavy.max_wrong_answers` wrong heavy answers). Only forward-auth (`guard`) and widget challenges can expire: a mirror's challenge page is never shown to anyone. The lines are written without a background thread: every `check`, `start`, `answer`, `heavy` and `continue` call sweeps the load store first and writes what has expired, so the last ones of a quiet period appear with the next request.
Duplicate evaluations are not recorded (render call, above).

### Signed labels
`POST P/api/label` (record mode only; `404` otherwise), JSON `{"kind":"calibrate"|"human","device":"phone"|"tablet"|"desktop"}` (an optional `"v":1` is accepted), at most 256 bytes. `204` with `Set-Cookie: dlabel=<kind>-<device>.<run>.<mac>; Path=/; Max-Age=86400; SameSite=Lax` (+ `Secure` when `service.cookie_secure`). `<run>` is 12 characters `[a-z0-9]`; `<mac>` is 16 hex characters, the first 8 bytes of HMAC-SHA-256 over `"<kind>-<device>.<run>"` under a subkey of its own derived from the deployment secret. A request carrying a valid `dlabel` of kind `calibrate` that asks for `human` keeps its `<run>` (the upgrade); anything else (no cookie, bad MAC, same kind again, `human` to `calibrate`) mints a new run. At most 6 labels per client address per hour (every issue counts), the seventh gets `429 rate_limited` with `Retry-After`. The proxy copies the cookie value into `X-Detomate-Label` (characters `[A-Za-z0-9._-]`, at most 128), overwriting any client value.
The service verifies the header on every recorded line: a valid MAC gives `label` = `<kind>-<device>`, `label_ok: true`, `label_run: <run>`; an unsigned or invalid one gives `label_ok: false`, `label_bad: true` and no `label`; a value starting with one of `record.unsigned_label_prefixes` (default `["test-"]`) is recorded as written, `label` = the value, `label_ok: false`, no `label_bad` (harness and live tests label their own traffic this way). **A label is self-declared evidence**: anyone can call the endpoint, so analysis must read `human-*` as "claims to be human", never as verified ground truth.

### Physics lines
`POST P/api/physics` (record mode only; `404` otherwise), JSON `{"v":1,"data":{..}}` (`v` optional, 1 only; `data` must be an object), at most 32 KiB. `204`; `400` for a malformed body, a non-object `data` or an unsupported `v`; `413` too large; `429` over the label rate limit (shared, per client address). Written as `{ts, stage: "physics", rel, sig, data, <label fields>}` with the address dropped from `sig`; no `run`, `src` or `scores`. The site's nginx answers `202` before the service for a visitor who opted out.

### Load store (`observe`)
Keyed internally by `SHA256(load id)` (raw ids are never stored). TTL 300 s from creation (`LoadStore::TTL_MS`), or from the heavy challenge's issue when a heavy attachment is present (`attach_heavy`), swept opportunistically on every call. Capacity `max_entries` (config `service.max_loads`, default 20_000): when full, the oldest entry is evicted (idle loads first; an attached load counts as active). At most `MAX_FETCHES` fetches and `PING_KEEP` (16) ping arrival times kept per load (extras ignored); the heavy attachment also keeps the load's `UploadObs { bytes, ms, chunks }`, accumulated per chunk (`record_upload`: `Unknown` without an attachment, `Replayed` once `UP_CHUNKS_MAX` = 16 chunks are recorded). `record_*` and `get` return `false`/`None` for unknown or expired loads. No IP is stored; the UA and other signals are stored only in the heavy attachment, until the heavy answer or expiry. All methods thread-safe (one mutex is fine).

## Server-only items (ServiceCore)
- `storage.rs`: `FileSecretStorage` implementing `detomate_token::Storage`: the deployment secret persisted to `service.secret_file` (created with mode 0600, 32 random bytes hex or raw, atomic write-rename), loaded at start; replay set in memory (`MemoryStorage` delegation); `rotate_secret` rewrites the file. Never a per-process random secret (Anubis lesson).
- `config.rs`: TOML via serde, `deny_unknown_fields`. Sections: `[service]` `listen` (default `127.0.0.1:8787`), `prefix`, `assets_dir` (default `client/dist`), `secret_file` (default `detomate.secret`), `pass_ttl_secs` (3600), `pass_max_uses` (300), `cookie_secure` (true), `admin_token` (optional), `max_loads` (20000); `[net]` `mode`, `trusted_proxies` (CIDR list), `edge_key_file`, `edge_max_skew_ms`, `asn_tsv` (optional path), `header_allowlist`, `client_rtt_header` and `client_quic_rtt_header` (header names, default unset), `origin_rtt_ms` (whole ms `0..=5000`, default 0; the CDN-to-origin round trip `latency_probe` subtracts, passed to the module at engine build); `[stage2]` `min_bits` 12, `max_bits` 20, `count` 8; `[heavy]` `enabled` true, `target_ms` 3000, `mem_log2` 16, `count` 4, `min_bits` 1, `max_bits` 10, `upload_bytes` 524288 (`0` disables the upload test; otherwise `4096..=4194304`), `upload_budget_ms` 1500 (`100..=10000`) (validated against the pow limits at startup: `mem_log2` 10..=20, `count` 1..=8, `min_bits <= max_bits <= 12`, `target_ms > 0`); `[engine]` = `detomate_core::Config` verbatim (so presets, module modes, weights live there; modules absent are Record by default); `[record]` `dir` (optional, development-only), `max_bytes_per_day` (50000000, `0` = unlimited), `unsigned_label_prefixes` (`["test-"]`), `check_src` (`"guard"` or `"mirror"`, default `guard`); `[guard]` `noscript` (`"allow"` or `"refuse"`, default `allow`); `[heavy]` also `max_wrong_answers` (2) and `verify_parallelism` (2, `1..=64`); `[net]` also `hosting_dir` and `vpn_dir` (directories of prefix lists, see "Network data layers"). Startup prints `startup_report` and warns loudly when `record.dir` is set.
- `record.rs`: development record mode: if `record.dir` is set, append one JSON line per evaluated load (below) to `<dir>/record-YYYYMMDD.jsonl`, files mode 0600. A runtime option, off by default, never enabled in documentation examples. This is the single documented exception to store-nothing. At most `record.max_bytes_per_day` bytes (default 50 MB, `0` = unlimited) are written per UTC day, counted from what the day's file already holds so a restart does not reset it; beyond it lines are dropped, one `WARN` is logged per day and `P/healthz` reports `record_capped: true` until the day ends.
- `app.rs`/`flow.rs`: axum router, handlers, state (`Engine`, `Funnel`, `GateSet`, `TokenService`, `LoadStore`, `Arc<dyn AsnDb>`, `StageMix`, config), the evaluation pipeline and the interstitial renderer. `main.rs`: `detomate-service --config <file>` (also `--print-default-config`).
- Time: handlers read the clock once per request (`SystemTime`) and pass `now_ms` down; evaluation code takes `now_ms` as a parameter (testable).
- Limits: request bodies capped (16 KiB answer, 4 KiB heavy answer, 256 B label, 1 KiB others); at most `heavy.verify_parallelism` heavy verifications at a time; each upload chunk is streamed and bounded by `UP_CHUNK_MAX` (262144) and the bytes still allowed of `heavy.upload_bytes`; no unbounded buffering; all `P/r`, `P/h` handlers O(1).
- Logging: `tracing`, no client IPs, UAs or notes in logs at `info`.

## Client (`crates/detomate-client` + `client/`)

### Layout
`crates/detomate-client`: `cdylib` + `rlib`, `wasm-bindgen`, depends on `detomate-pow`. Exports: `solve(prefix: &[u8], bits: u8, count: u8, signals_hash: &[u8]) -> Float64Array` (nonces, all `< 2^53`; validates argument lengths and limits, returns an empty array on invalid input, never panics across the boundary) and `sha256(data: &[u8]) -> Uint8Array`.
`client/src/`: `loader.js` (entry; ES2018 module, no deps), `worker.js` (module worker: loads the WASM, runs `solve`), `widget.js` (script-tag widget), `client/test/*.mjs` (node tests). `client/build.sh` builds the WASM with `wasm-pack build crates/detomate-client --target web --release`, runs `wasm-opt -Oz` if present, and assembles `client/dist/` containing exactly: `loader.js widget.js worker.js client.js client_bg.wasm`. `client/dist` is git-ignored.
Budget: `loader.js + worker.js + widget.js + glpool.js` <= 44 KB (45056 bytes) unminified, enforced by `client/build.sh`; `client_bg.wasm` <= 80 KB.

### Loader behaviour (`loader.js`)
Reads its own `<script>` element: `data-mode` = `interstitial|widget` (default `widget`), `data-return`, `data-api` (widget: base URL of the service, default same origin + `P`), `data-field` (widget hidden input name, default `detomate`).
1. Challenge object: interstitial -> parse `#detomate-challenge`; widget -> `POST <api>/api/start`.
2. `next != probe`: act on it immediately (pass/gate/refuse below).
3. Fire the hidden request right before the solve starts (after the WASM is loaded and `s0` is hashed): `fetch(<origin><h>, {headers:{"X-Detomate": load}, credentials:"omit", cache:"no-store"})`; errors ignored.
4. Collect `s0` (budget <= 30 ms main thread, loops run for a fixed duration, never a fixed count): module `clock_tz_consistency`: `ts0 = Date.now()`, `p0 = performance.now()` (taken as the first two statements), `res` = smallest nonzero delta between consecutive `performance.now()` reads over a 20 ms spin, `tz = Intl.DateTimeFormat().resolvedOptions().timeZone` (omit the key if unavailable).
5. `s0` JSON string -> UTF-8 -> bytes; `signals_hash = wasm.sha256(bytes)`.
6. Start the worker with `{prefix, bits, count, signals_hash}`; the worker returns the nonces. Overall deadline 30 s (worker terminated, widget reports a failure the user can retry). A thrown WASM/worker error is a failure, not a pass.
7. `s1 = {"clock_tz_consistency":{"ts1":Date.now(),"p1":performance.now()}}` taken immediately after the worker returns.
8. `POST <api>/api/answer` with `mode`, `load`, `chal`, `nonces`, `s0` (base64url, no padding), `s1`.
9. Handle the `Next` response: `pass` -> interstitial: `location.replace(data-return)` (the cookie is already set); widget: write the note into `<input type="hidden" name=<field>>` inside the closest `<form>` (create it if missing), dispatch a `detomate:pass` CustomEvent. `gate` -> `location.assign(url)` (interstitial) or render a link (widget). `refuse` -> show a plain message. Error `bad_solution|expired|replayed` -> restart from step 1 at most 2 times, then show a failure message with a retry button.

### Accessibility and privacy rules for the client
Status text lives in an element with `role="status"` / `aria-live="polite"`; no visual-only state; no modal; works with keyboard only. Never write the timezone or timestamps anywhere except the answer body. No cookies, no localStorage, no third-party requests.

## Conformance and tests (what "done" means)
- **Service:** in-process tests with `tower::ServiceExt::oneshot` (no sockets) driving the whole flow with a fake clock: clean request -> `200`; scraper UA/hosting ASN with modules `On` -> `401` interstitial containing the challenge JSON; a Rust test solver (from `detomate-pow`) answers `P/api/answer` and gets `pass` + cookie; the cookie then yields `200` on `/check`; replay of the same answer -> `replayed`; tampered `chal`, wrong `load`, reserved keys, oversize body, `bad_solution` leaves the challenge redeemable; `P/continue` with and without fetched resources; open-redirect inputs for `r`; untrusted peer sending `X-Detomate-Edge`/XFF is ignored; CDN mode valid/invalid/skewed signature; `FileSecretStorage` survives a restart (pass note issued before still verifies) and the file is 0600.
- **Edge:** extract in both modes, XFF rightmost-untrusted, edge signature (valid/bad/skewed/untrusted peer/absent key), ASN TSV lookups (v4, v6, boundaries, not-routed), `classify` table, load store TTL/capacity/eviction/threading.
- **Client:** `node --test client/test` runs the loader against a mock fetch + the real WASM (build a `--target nodejs` copy in the test setup or load the web build via `WebAssembly.instantiate`): correct `s0` hash binding (a nonce set solved for `s0` verifies in `detomate-pow` via a tiny Rust check or cross-checked against precomputed vectors), probe loops respect fixed durations, restart-on-error behaviour, widget writes the hidden field, return-path handling. Rust: `cargo test -p detomate-client` (native) for argument validation; `cargo check -p detomate-client --target wasm32-unknown-unknown`.
