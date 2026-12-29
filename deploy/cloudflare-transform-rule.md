# Cloudflare rule: tell the origin the visitor's round trip to the edge

Detomate's `latency_probe` compares two round trips: the one the visitor's browser measures to the
origin, and the one between the visitor and whatever ends the visitor's connection. Behind a CDN
that second number is only known to the CDN, so the CDN has to pass it on. This page is the one rule
that does it. Without it everything still works; the transport-gap rule has nothing to compare and is
silent (`client_rtt_ms` and `gap_ms` stay empty in the record).

Contract: `docs/contracts/render-and-transport.md` (X1 to X3). Nothing here is applied for you: you
create the rule in your own zone.

## The rule

A **Request Header Transform Rule** (Rules > Transform Rules > Modify Request Header > Create rule):

| Field | Value |
|---|---|
| Rule name | `Detomate: client round trip` |
| If incoming requests match | **Custom filter expression**, edit the expression and enter `true` (matches every request) |
| Then: first header, operation | **Set dynamic** |
| Header name | `X-Edge-Tcp-Rtt` |
| Value | `to_string(cf.timings.client_tcp_rtt_msec)` |
| Then: second header, operation | **Set dynamic** |
| Header name | `X-Edge-Quic-Rtt` |
| Value | `to_string(cf.timings.client_quic_rtt_msec)` |
| Then: third header, operation | **Set dynamic** |
| Header name | `X-Edge-Http-Version` |
| Value | `http.request.version` |
| Then: fourth header, operation | **Set dynamic** |
| Header name | `X-Edge-Tls-Version` |
| Value | `cf.tls_version` |

The last two are optional and only recorded (`sig.http_version`, `sig.tls_version`); no module reads them.

Every header here uses **Set**, never "Add": Set replaces any header of that name the visitor sent. Keep the
expression at `true`; a narrower expression leaves the requests it does not match carrying whatever
the visitor typed (see "Trust" below).

Cloudflare reports the TCP value as `0` on QUIC (HTTP/3) connections and the QUIC value as `0` on TCP
ones, so the origin gets one real number and one `0`. The service accepts 1 to 5000 whole
milliseconds, ignores `0`, and takes the TCP header when it is valid, else the QUIC one.

### The same rule through the API

`PUT /zones/{zone_id}/rulesets/{ruleset_id}` of the zone's `http_request_late_transform` ruleset (or
`POST /zones/{zone_id}/rulesets` with `kind: "zone"`, `phase: "http_request_late_transform"` when the
zone has none yet; `PUT` replaces the whole rule list, so merge this rule into the existing ones).
Token permission: `Zone Transform Rules Write`.

```json
{
  "rules": [
    {
      "ref": "detomate_client_rtt",
      "description": "Detomate: client round trip",
      "expression": "true",
      "action": "rewrite",
      "action_parameters": {
        "headers": {
          "X-Edge-Tcp-Rtt": {
            "operation": "set",
            "expression": "to_string(cf.timings.client_tcp_rtt_msec)"
          },
          "X-Edge-Quic-Rtt": {
            "operation": "set",
            "expression": "to_string(cf.timings.client_quic_rtt_msec)"
          },
          "X-Edge-Http-Version": {
            "operation": "set",
            "expression": "http.request.version"
          },
          "X-Edge-Tls-Version": {
            "operation": "set",
            "expression": "cf.tls_version"
          }
        }
      }
    }
  ]
}
```

## The service side

In the service config (`[net]`), both keys off by default:

```toml
[net]
client_rtt_header      = "X-Edge-Tcp-Rtt"
client_quic_rtt_header = "X-Edge-Quic-Rtt"   # optional
http_version_header    = "X-Edge-Http-Version"   # optional, recorded only
tls_version_header     = "X-Edge-Tls-Version"    # optional, recorded only
# CDN-to-origin round trip in ms, if you know it (see "origin_rtt_ms" below).
# origin_rtt_ms = 0
```

The header names are yours to choose: use other names in the rule and put the same names in the two
config keys. If you change them, change the two `proxy_set_header` lines in `site/nginx/proxy-headers.conf`
as well (nginx forwards those two names explicitly; other proxies in the chain must not strip them).

The value is read only from a peer in `[net] trusted_proxies`, in direct and in CDN mode, and it
becomes `client_rtt_us` in the record (microseconds, `ms * 1000`). It is never sent back to the visitor.

## Trust

**This header is not signed.** The service believes it because (1) the connection reaches the service
through the trusted proxy chain, and (2) the rule above overwrites any visitor-supplied copy on
EVERY request (expression `true`, operation Set), so a visitor cannot choose the number. Both halves
matter:

- Do not narrow the expression, do not use Add, and do not put another rule after this one that removes or
  rewrites these headers.
- Your origin must only accept connections from the CDN (firewall to the CDN's published ranges, or a tunnel).
  A visitor who can reach the origin directly, through any address in `trusted_proxies`, can send any
  number. If the origin can be reached without the CDN, use the signed edge header (`[net] mode = "cdn"`
  and `edge_key_file`, see `docs/contracts/service-protocol.md`) instead; it carries `rtt_us` and is
  checked with a key.
- A wrong or forged value moves only the gap rule of `latency_probe`, which ships in `record` mode. Where
  that module is `on` (this repository's guard and shadow configs) a large gap counts as bot evidence
  too, so a visitor who can forge a high value here hides that evidence.

## What the number means (and `origin_rtt_ms`)

`client_rtt_us` is the round trip between the visitor and Cloudflare. The browser's own pings travel
visitor to Cloudflare to the origin and back, so the gap (`srv_rtts` minimum minus `client_rtt_ms`)
contains the Cloudflare-to-origin leg even for an honest visitor. Set `[net] origin_rtt_ms` to that leg's round
trip in whole milliseconds (default 0) and the module subtracts it before judging. One way to measure it: on loads of
your own, the median of `gap_ms` in the record. Both numbers are UNVERIFIED until read from the record
(`docs/contracts/render-and-transport.md`).

## If `to_string` is not allowed on your plan

Dynamic header values need a function that makes text out of the number. If the dashboard refuses
`to_string(...)` (or the fields) on your plan, the same two headers can come from elsewhere; the service
cares only that a trusted peer delivers a decimal integer in each:

- A **Worker** on the route that sets `X-Edge-Tcp-Rtt` from `request.cf.clientTcpRtt` and `X-Edge-Quic-Rtt`
  from `request.cf.clientQuicRtt` on a copy of the request (`headers.set`, for every request, and
  delete the header when the value is absent so a visitor's copy never survives).
- Or leave the feature off (do not set the two config keys). Nothing else depends on it.

A Worker has the same trust rules as the rule above: it must overwrite the headers on every request.
