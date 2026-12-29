---
title: Configuration
seo_title: "Detomate configuration reference (TOML)"
description: "Every key of the Detomate service's TOML configuration with its default and limits, the presets and thresholds, and a complete example."
section: docs
order: 30
---

# Configuration

The service reads one TOML file: `detomate-service --config <file>`. `detomate-service --print-default-config` prints every setting with its default. Unknown keys are rejected, so a typo cannot silently weaken a deployment. Values are checked at start-up and the service refuses to start on a bad one.

Anything you leave out takes its default. The sections are `[service]`, `[net]`, `[stage2]`, `[heavy]`, `[engine]`, `[record]`, `[guard]`, `[[gates]]` and `[turnstile]`.

## `[service]`

| Key | Default | Meaning and limits |
|---|---|---|
| `listen` | `127.0.0.1:8787` | Address and port to listen on. |
| `prefix` | `/__detomate` | URL prefix of every endpoint. Must start with `/`, have no trailing slash, and use segments of letters, digits, `_` and `-`; at most 64 bytes. |
| `assets_dir` | `client/dist` | Directory with the built browser client, served under `<prefix>/a/`. |
| `secret_file` | `detomate.secret` | The deployment secret. Created on first start with mode `0600` and read on later starts, so pass cookies survive a restart. |
| `pass_ttl_secs` | `3600` | How long a pass cookie (and the note it carries) is valid, in seconds. `1` to `31536000`. |
| `pass_max_uses` | `300` | How many requests one pass note may admit before the visitor is challenged again. The note is also bound to the device class and network it was issued to. Above zero. |
| `cookie_secure` | `true` | Add `Secure` to the `detomate_pass` cookie. Set `false` only for plain-HTTP testing. |
| `admin_token` | not set | Bearer token for `<prefix>/admin/mix`. While unset, that endpoint answers `404`. If set, it must not be empty. |
| `max_loads` | `20000` | How many in-flight checks the service remembers. When full, the oldest is dropped. Must be above zero. |
| `credit` | `true` | Show a small "Protected by Detomate" line (a link to detomate.hub13.xyz) at the bottom of the check page. Set `false` to remove it. |
| `hidden_grace_ms` | `1000` | How long an answer may wait for the matching hidden-URL request, which travels on another connection and can arrive second. `0` means do not wait. |

## `[net]`

| Key | Default | Meaning and limits |
|---|---|---|
| `mode` | `direct` | `direct`: the service sees the visitor's connection or a trusted proxy's. `cdn`: a CDN adds a signed edge header. See [Deployment](/docs/deployment/). |
| `trusted_proxies` | `[]` | CIDR ranges of peers whose forwarding headers are believed. The client address is the rightmost `X-Forwarded-For` entry not in this list. From any other peer, forwarding and edge headers are ignored. |
| `edge_key_file` | not set | File holding the HMAC key that signs the edge header (CDN mode). Surrounding whitespace is trimmed; an empty file is an error. |
| `edge_max_skew_ms` | `30000` | How far the edge header's timestamp may differ from the service's clock. |
| `asn_tsv` | not set | An [iptoasn.com](https://iptoasn.com/) style TSV. Without it no ASN information is available. |
| `geo_dir` | not set | Directory of country data: DB-IP Lite `*.csv` files (preferred) and RIR `delegated-*` files (fallback). Without it no country is known. The country in the iptoasn table is the ASN's, not the address's, and is not used. |
| `asn_types` | not set | A PeeringDB `net` JSON dump, giving the network type per ASN. |
| `hosting_dir` | not set | Directory of `*.txt` files, one CIDR per line, listing cloud and datacentre ranges. |
| `vpn_dir` | not set | The same for VPN and relay ranges. |
| `header_allowlist` | `[]` | Request header names copied into the signals (and so into record lines), matched case-insensitively. Each must be a valid header name; values are cut at 256 bytes. |
| `client_rtt_header` | not set | Name of the header (for example `X-Edge-Tcp-Rtt`) in which a trusted proxy reports the visitor's TCP round trip as whole milliseconds, 1 to 5000. Read only from a peer in `trusted_proxies`, in either mode; anything else is ignored. Becomes `client_rtt_us` in the record. **It is not signed:** it is believed because the CDN's request-header rule overwrites any visitor-supplied copy on every request and the origin only accepts the CDN. See `deploy/cloudflare-transform-rule.md` in the repository. |
| `colo_header` | not set | Name of the header (for example `CF-Ray`) whose text after the last `-` is the CDN data centre that served the visitor. Only its three or four capital letters (for example `LHR`) are kept, as `sig.colo` in the record; the rest of the value, a per-request id, is dropped and never stored. Read only from a peer in `trusted_proxies`. The round trip between a CDN and your origin depends on the data centre, so the transport gap has to be judged per data centre. |
| `origin_rtt_by_colo` | empty | The same round trip as `origin_rtt_ms`, per CDN data centre, as a table: `[net.origin_rtt_by_colo]` with entries such as `LHR = 18` and `JNB = 150`. A visit whose data centre (see `colo_header`) is listed uses its entry instead of `origin_rtt_ms`; every other visit uses `origin_rtt_ms`. Keys are three or four capital letters, values 0 to 5000. The leg between a data centre and your origin grows with the visitor's distance from your origin, so a single number mistakes far-away visitors for proxy users. `demo/harness/colo-baseline.mjs` derives the entries from your record, and refuses to suggest one from too few visits. |
| `client_quic_rtt_header` | not set | The same for QUIC (HTTP/3) connections (for example `X-Edge-Quic-Rtt`), used when the TCP header is absent or invalid (Cloudflare reports 0 for it on QUIC). |
| `http_version_header` | not set | Name of the header (for example `X-Edge-Http-Version`) in which a trusted proxy reports the visitor's HTTP version. Recorded as `sig.http_version`; no module reads it. Only the known version strings are kept, and only from a peer in `trusted_proxies`. |
| `tls_version_header` | not set | The same for the TLS version (for example `X-Edge-Tls-Version`), recorded as `sig.tls_version`. |
| `origin_rtt_ms` | `0` | Round trip between a CDN and this origin in whole milliseconds, 0 to 5000. `latency_probe` subtracts it from the gap between the browser's round trip and the visitor's connection RTT, because that leg is in the first and not the second. Leave 0 when there is no CDN. |

### Network data layers

All four data sources are optional and independent. When more than one is present, the first match wins in this order: the address is in a `hosting_dir` range (class `hosting`), then in a `vpn_dir` range (`vpn`), then the PeeringDB type of its ASN (its "Content" networks, the clouds, CDNs and platforms, count as `hosting`), then a keyword match on the ASN's description. The ASN number always comes from `asn_tsv`, and the country only from `geo_dir`. The files are not part of the service: you download them yourself, and `demo/data/fetch.sh` in the repository shows how. It also collects the exits of two browser VPNs for `vpn_dir`, iCloud Private Relay and Firefox's built-in VPN, so their users are not taken for data centre traffic. The published images carry these lists and are rebuilt weekly when they change. DB-IP Lite is licensed CC BY 4.0, so credit "IP Geolocation by DB-IP" wherever you ship it.

## `[stage2]`

The small proof-of-work puzzle of the probe stage. The difficulty (in bits, each bit doubling the work) is chosen from the visitor's automation score within this range.

| Key | Default | Limits |
|---|---|---|
| `min_bits` | `12` | At most `max_bits`. |
| `max_bits` | `20` | At most `28`. |
| `count` | `8` | Solutions required, `1` to `32`. |

## `[heavy]`

The stage-3 puzzle and the upload test. When `enabled = false`, a visitor who would have gone to the heavy stage goes to the cheapest gate instead.

| Key | Default | Meaning and limits |
|---|---|---|
| `enabled` | `true` | Turn the heavy stage on or off. |
| `target_ms` | `3000` | How long the puzzle should take a client that hashes at its measured rate. Above zero. |
| `mem_log2` | `16` | The puzzle uses `2^mem_log2` blocks of 32 bytes (2 MiB at the default). `10` to `20`. |
| `count` | `4` | Solutions required, `1` to `8`. |
| `min_bits` | `1` | At most `max_bits`. |
| `max_bits` | `10` | At most `12`. |
| `floor_hps_desktop` | `1000000` | Lowest SHA-256 rate (compressions per second) a desktop browser is sized for. The puzzle is sized from the larger of the measured probe rate (counted as at most 5 million per second) and this floor, because the short probe solve under-reads real phones by a large factor. `0` disables the floor. Not negative. |
| `floor_hps_mobile` | `600000` | The same for phones and tablets. |
| `proxy_bits_per_nat` | `3.0` | Extra puzzle bits per nat of proxy log-odds, so a client that looks proxied pays more. Only positive log-odds count. `0` switches it off. |
| `proxy_max_extra_bits` | `4` | Most bits the proxy scaling may add. At most `12`. The total still stops at `max_bits`. |
| `upload_bytes` | `524288` | Most bytes the upload test may send in total. `0` disables the test; otherwise `4096` to `4194304`. |
| `upload_proxied_bytes` | `0` | Bytes asked of a visit that looks proxied (a hosting or VPN address, a relayed connection, a long hop past the edge), with 6 seconds to send them. `0`, or anything not above `upload_bytes`, asks the same of everyone; otherwise `4096` to `4194304`. |
| `upload_budget_ms` | `1500` | Time budget of the upload test, handed to the client, which stops sending chunks once it is spent. `100` to `10000`. |
| `max_wrong_answers` | `2` | A heavy-stage load is dropped after this many wrong answers. Above zero. |
| `verify_parallelism` | `2` | Heavy answers verified at the same time (on blocking threads); beyond it the service answers `429`. `1` to `64`. |

The probe margin and the thresholds, which decide who reaches this stage, are under `[engine]`.

## `[engine]`

The scoring engine's settings: which modules count, how, and where the thresholds sit.

| Key | Default | Meaning and limits |
|---|---|---|
| `threshold` | `{ preset = "balanced" }` | The single dial. Either a preset or explicit numbers; see below. |
| `probe_pass_bot_nats` | `0.15` | From the probe stage on, a client passes when the sum of the positive (bot-direction) contributions on the bot score is at most this many nats. Finite, not negative. It replaces the old `probe_margin`; no refusal above `high` is changed by it. |
| `passive_refuse_min_modules` | `2` | At the passive stage a score at or above `high` refuses only if at least this many different modules contributed bot evidence; otherwise the visitor is challenged. A known command-line client's user agent counts as a module of its own, so `curl` is still refused on one request. At least `1`. |
| `human_credit_modules` | `["hardware_probes"]` | The modules whose human-direction findings count. For every other module they are listed with a contribution of zero. |
| `refuse_needs_hard` | `false` | Also require hard evidence, something a real person's unmodified browser cannot produce, before refusing (gate or block) a script-capable client. Off, the score against `high` decides. |
| `block` | not set | An optional score above which a visitor is blocked outright, but only on strong evidence of its own. Between `high` and `1`. See the note below. |
| `min_stage_to_skip_to_gate` | `"probe"` | Earliest stage from which a visitor may skip to a cheap gate: `"passive"`, `"probe"` or `"heavy"`. The default keeps passive signals alone from sending anybody to a gate. |
| `proxy.k` | `0.5` | Weight of proxy evidence in the automation score. Finite, not negative. |
| `proxy.b0` | `0.5` | Offset in the proxy gate. Finite. |
| `caps` | all `false` | What the deployment provides (`script`, `udp`, `edge`, `direct`). Used only by the start-up report. Per request, what the request actually carries decides which modules run. |
| `modules.<name>` | see below | Per-module settings. |

### Presets and thresholds

The automation score runs from 0 to 1. Two thresholds, `low` and `high`, divide visitors:

| Preset | `low` | `high` |
|---|---|---|
| `relaxed` | 0.45 | 0.75 |
| `balanced` (default) | 0.40 | 0.64 |
| `strict` | 0.35 | 0.57 |

A visitor whose score is below `low` passes at the passive stage. From the probe stage on, a visitor passes when the bot evidence against it is small (`probe_pass_bot_nats`). Otherwise it goes to the next stage, or, at `high` or above, to a cheap gate if one is reachable. Below `high` nobody is gated: after the heavy stage such a visitor passes with low trust, and at `high` or above goes to a gate.

Set the preset with `threshold = { preset = "strict" }` under `[engine]`, or explicit numbers with `threshold = { explicit = { low = 0.4, high = 0.64 } }`. Explicit numbers must satisfy `0 < low < 0.5` and `low < high < 1`. The upper bound on `low` is what makes an unknown visitor (score 0.5) leave the passive stage. Presets move only the thresholds, never the module settings.

### Modules

Each built-in module can be set under `[engine.modules.<name>]`:

| Key | Default | Meaning |
|---|---|---|
| `mode` | `on` (`record` for `upload_vs_network` and `widget_frame`) | `off`: not run. `record`: runs and is listed, but carries no weight. `on`: counts toward the scores. |
| `w` | the module's own weight | Weight override. Finite, not negative. |
| `cap` | the module's own cap | Cap on one item's contribution, in nats. Finite, not negative, and never above 1.5. |

A module with no entry is `on`, except `upload_vs_network` and `widget_frame`, which only record until they are verified on real traffic. New modules ship record-only. Set `mode = "record"` on any module you want to measure before it counts. The names, default weights and caps are on the [Modules](/docs/modules/) page. A name that is not a built-in module is reported at start-up and ignored.

About `block`: it acts only when a module that is `on` and declares strong silence gets no answer. None of the built-in modules declares strong silence, so with the built-in set `block` has no effect today.

## `[record]`

| Key | Default | Meaning |
|---|---|---|
| `dir` | not set | If set, every evaluated visit is appended as one JSON line to `<dir>/record-YYYYMMDD.jsonl` (the day is in UTC; files are created with mode `0600`). The client address is dropped before writing. See [what is stored](/data/) for every field. |

Record mode exists to collect calibration data. The service logs a warning at start-up whenever it is on. Do not turn it on for visitors who have not been told.

When a line is written, it also carries a `label` if the request had an `X-Detomate-Label` header (at most 128 bytes) whose signature is valid, and `label_ok: true`. A label is issued by `POST <prefix>/api/label` and signed with a key derived from the service secret; an unsigned or wrongly signed label is recorded only as `label_bad: true`, except for the prefixes in `unsigned_label_prefixes` (default `["test-"]`, for test traffic). A proxy in front of the service must set the header from the visitor's `dlabel` cookie and strip any value a client sends. Labels are a visitor's own statement: anyone can ask the service for one, so treat `human-*` as "claimed human", never as ground truth.

| Key | Default | Meaning |
|---|---|---|
| `max_bytes_per_day` | `50000000` | Most bytes written per day; beyond it lines are dropped (one warning per day) and `/healthz` reports `record_capped`. `0` means no limit. |
| `unsigned_label_prefixes` | `["test-"]` | Labels starting with one of these are recorded as they are, with `label_ok: false`. |
| `label_key_env` | not set | Name of an environment variable holding a 64-hex-character key used only to sign labels, so two instances accept each other's. Unset, labels are keyed by the instance's own secret. |
| `check_src` | `"guard"` | The `src` written on the lines of `P/check`: `"guard"` where it enforces, `"mirror"` where it only watches copies of page views. |

## `[guard]`

| Key | Default | Meaning |
|---|---|---|
| `noscript` | `"allow"` | What `P/continue` (the no-script path) does. `"allow"`: a client that fetched the page's files may be passed. `"refuse"`: it never issues a pass and answers with a `403` page saying a browser with JavaScript is required. Use `"refuse"` wherever the service enforces. |

## `[[gates]]`

A gate is what a visitor who is not clean enough reaches. Gates are tried in order of cost, then in the order written. With no `[[gates]]` the service refuses such visitors.

| Key | Default | Meaning |
|---|---|---|
| `kind` | required | `allow`: lets everyone who reaches it in. For record mode and demos. `redirect`: sends the visitor to `url` with a signed `detomate_token` appended. |
| `url` | required for `redirect` | An `http://` or `https://` URL. |
| `cost` | `free` | `free`, `low`, `medium` or `high`. Gates costing `medium` or more are reached only at the heavy stage; cheaper ones from `min_stage_to_skip_to_gate`. Visitors who cannot run script (no puzzle is possible) can reach every gate. |
| `non_visual` | `true` for `allow`, `false` for `redirect` | Whether the gate has a route that needs no vision. The service warns at start-up when a gate has none. |

Other gates, such as SMS, email or CAPTCHA, are not built into the service. They are `Gate` implementations that an embedding program hands to the service library. The return trip from an external gate (the visitor coming back "having passed") is not built either: a redirect gate's token is handed over and that is all.

## `[turnstile]`

The Cloudflare Turnstile compatible API, for other sites; see [use it instead of Turnstile](/docs/turnstile/). Without sites none of its routes exist.

| Key | Default | Meaning |
|---|---|---|
| `test_keys` | `false` | Accept the dummy secrets, for tests. |
| `sites[].sitekey` | required | Public name of the site, `[A-Za-z0-9_-]{1,64}`. |
| `sites[].secret_env` | none | Environment variable holding the `siteverify` secret, at least 32 characters. Without it the site has a widget only. |
| `sites[].hostnames` | required | Pages allowed to embed the widget (enforced with `frame-ancestors`). |
| `sites[].shadow` | `false` | Watch only: `siteverify` succeeds for any right secret and says what it would have done. |

## A complete example

This is a shortened version of the configuration the site's record-only instance uses: record mode on every visitor, nothing blocked there. (The [block test](/block-test/) page has its own instance that does block.) It leaves out some of that instance's settings, such as `gl_signature`, the edge round-trip and data-centre headers and `label_key_env`.

```toml
[service]
listen = "0.0.0.0:8787"
assets_dir = "/app/client/dist"
secret_file = "/data/secret"
cookie_secure = true

[net]
trusted_proxies = ["172.16.0.0/12", "10.0.0.5/32"]   # the docker network, and your reverse proxy (example address)
asn_tsv = "/app/net/ip2asn-combined.tsv"
geo_dir = "/app/net/geo"
asn_types = "/app/net/peeringdb-net.json"
hosting_dir = "/app/net/hosting"
vpn_dir = "/app/net/vpn"

[record]
dir = "/data/record"

# [stage2], [heavy] and the rest of [engine] keep their defaults.

[engine.modules.asn_geo_rdns]
mode = "record"
[engine.modules.tls_ua_coherence]
mode = "record"
[engine.modules.resource_fetch_coherence]
mode = "record"
[engine.modules.hash_rate_vs_device]
mode = "record"
[engine.modules.clock_tz_consistency]
mode = "record"
[engine.modules.hidden_url_timing]
mode = "record"
[engine.modules.heavy_rate_vs_device]
mode = "record"
[engine.modules.latency_probe]
mode = "record"
[engine.modules.upload_vs_network]
mode = "record"
[engine.modules.hardware_probes]
mode = "record"
[engine.modules.render_consistency]
mode = "record"
[engine.modules.widget_frame]
mode = "record"

[[gates]]
kind = "allow"
```

To act on the findings instead of only recording them, delete the `[engine.modules.*]` entries and replace the `allow` gate with a real one, or with no gate to refuse. Without real visitors to compare against, record first: watch the [stage mix](/docs/quickstart/) and read the [field notes](/field-notes/). All weights are first guesses.
