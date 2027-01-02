# Shadow deployment, Turnstile compatibility, outcomes, hard evidence

Normative. Four pieces; each has one owner when built in parallel.

## 1. Hard evidence (core, modules, proto)

**Rule: findings add up, and the score against `high` decides** (`docs/contracts/scoring.md`, "What refuses").
`hard` marks findings an owner may additionally require.

- `Evidence` gains `hard: bool` (serde default `false`, omitted when false).
- **Hard** = a real person's unmodified browser cannot produce it: a self-declared HTTP library or headless user agent,
  an automation flag, a physically impossible value, a wrapper leak or page/worker contradiction that only tampering
  produces. **Soft** = anything an honest unusual setup can produce: network class, VPN/proxy/hosting, latency,
  time zone, software or virtual graphics, slow or fast hardware, missing features, timing bands, silence.
  When in doubt it is soft.
- The funnel returns `Gate`/`Block` for a script-capable client only at `auto >= high`. Below it the visitor goes
  on up the funnel (passive to probe, probe to heavy) and after the heavy stage passes with `Trust::Low`.
- `[engine] refuse_needs_hard` (bool, default `false`). When true, refusing also needs at least one reason with
  `hard`, `feed = bot`, `eff > 0` (a hard item from a `record`-mode module has `eff = 0` and does not count).
- `Reason` carries the same `hard` flag so records show it.
- A client that cannot run script is unchanged (`guard.noscript` is the owner's explicit policy).
- `docs/contracts/scoring.md` lists every hard item.

## 2. Turnstile compatibility (service, token)

Config (all optional; no sites = none of these routes exist, 404):

```toml
[turnstile]
test_keys = false          # accept Turnstile-style dummy secrets
[[turnstile.sites]]
sitekey = "pkcf"           # [A-Za-z0-9_-]{1,64}
secret_env = "DT_SECRET_PKCF"   # optional; env var holding the secret (>= 32 chars, else startup error). None = no siteverify.
hostnames = ["pkcycleforum.org.uk", "www.pkcycleforum.org.uk"]
shadow = true              # never block: siteverify always succeeds for a right secret
```

Routes, under the service prefix `P`:

| Route | |
|---|---|
| `GET P/turnstile/v0/api.js` | `api.js` from the assets dir. Cacheable for 5 min. No `Cross-Origin-Resource-Policy`. |
| `GET P/turnstile/v0/frame?sitekey=&host=&id=&action=&cdata=` | The challenge document (HTML). `400` for an unknown sitekey or a `host` not in the site's list. Sends `Content-Security-Policy: default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; connect-src 'self'; img-src 'self'; style-src 'unsafe-inline'; frame-ancestors <https://host for each hostname>` (`http://` for `localhost`/`127.0.0.1`, any port: `http://localhost:*`), `no-store`, `Referrer-Policy: no-referrer`, no `X-Frame-Options`. Its `<head>` carries `<meta name="detomate-stamp" content="<stamp>">` (below). |
| `POST P/turnstile/v0/siteverify` | Form or JSON: `secret`, `response`, `remoteip` (ignored), `idempotency_key` (ignored). Always `200` JSON (except over-size body `413`). |
| `POST P/turnstile/v0/outcome` | Form or JSON: `secret`, `run`, `outcome` = `real`\|`spam`. `200` JSON `{success, "error-codes"}`. |

Frame document body (fixed, C relies on it):

```html
<body><main><p role="status" aria-live="polite">Checking your browser…</p></main>
<script type="module" src="P/a/frame.js"></script></body>
```

`frame.js` reads the query string of its own document.

**Start:** `POST P/api/start` body may carry `"turnstile": {"sitekey","host","action","cdata"}` (`action` matches
`^[A-Za-z0-9_-]{0,32}$`, `cdata` `^[A-Za-z0-9_-]{0,255}$`, both optional; `host` is the embedding page's hostname).
Unknown sitekey / host not listed / bad field: `400 {"error":"bad_site"}`. Every *terminal* reply of that flow
(`pass`, `gate`, `refuse`, from start, answer or heavy) carries `"response": "<token>"`, including refusals.
The `next` value is what the engine would do; the token records it.

**Frame stamp:** every served frame carries a fresh stamp: MAC'd with its own domain separation, holding the time, the
client's ASN and a keyed hash of its address. `frame.js` sends it back as `"stamp"` next to `turnstile` in the
`start` body. The service never refuses a start over it: it injects `cli["widget_frame"]` = `{stamp:
"ok"|"missing"|"invalid", age_ms, same_ip, same_asn}` (the last three only with `ok`; `same_*` only when both requests
had one) for module `widget_frame` (`docs/contracts/modules.md`, 14). A stamp is not single use.

**Token:** opaque, <= 2048 chars, MAC'd with a key derived from the deployment secret (its own domain separation),
holding sitekey, host, action, cdata, run, issue time, would (`pass`\|`refuse`; `gate` counts as `refuse`).
Valid 300 s for siteverify, single use. A token of an opted-out visit is marked quiet: siteverify writes no `verify` line for it and returns no `detomate.run`.

**siteverify reply:**

```json
{"success": true, "error-codes": [], "challenge_ts": "2026-01-01T00:00:00.000Z",
 "hostname": "pkcycleforum.org.uk", "action": "", "cdata": "",
 "detomate": {"run": "abc123", "would": "pass"}}
```

Codes: `missing-input-secret`, `invalid-input-secret`, `missing-input-response`, `invalid-input-response`,
`timeout-or-duplicate`, `bad-request`, `internal-error`. A token of another site is `invalid-input-response`.
**Enforcing site:** `success` iff the token is valid, unused and `would = pass`.
**Shadow site:** `success: true`, `error-codes: []` for any right secret, whatever the token. `detomate.would` is
`pass`, `refuse`, `missing` (no token), `invalid`, `expired` or `duplicate`; `run` only when the token's MAC held.
**Test keys** (only with `test_keys`): secret `1x0000000000000000000000000000000AA` succeeds, `2x…AA` fails with
`invalid-input-response`, `3x…AA` fails with `timeout-or-duplicate`, for any non-empty `response`
(host `localhost`, run `test`). Secrets are compared in constant time.

**Outcome:** `run` is `^[A-Za-z0-9_-]{1,64}$`. Bad secret / missing: the secret codes; bad run or outcome:
`bad-request`. A test secret succeeds and records nothing.

**Records** (when `record.dir` is set): lines of a turnstile flow carry `site: "<sitekey>"`. Each siteverify with a right
secret writes `{ts, stage:"verify", site, rel, run?, would, shadow, success}`; each accepted outcome writes
`{ts, stage:"outcome", site, rel, run, outcome}`. No secret, address or token is written.

## 3. Browser side (client)

`api.js`: classic script, no dependencies, no cookies, no storage, never throws into the host page. Its service base
is its own `src` minus `/turnstile/v0/api.js`. It never runs the checks itself: it creates an iframe on
`…/turnstile/v0/frame` and talks by `postMessage`, accepting a message only when `event.origin` is the service's
origin **and** `event.source` is that iframe's window.

Frame to parent: `{detomate: 1, id, type: "ready"}` once it has started, then `{detomate: 1, id, type: "token", token, would}` or `{detomate: 1, id, type: "error", code}`. A frame that says nothing for 30 s makes the parent call `error-callback("load_timeout")`.
`postMessage` target origin is the embedding origin (`document.referrer` / `ancestorOrigins`, else `"*"`; the token is
single-use and bound to the hostname).

Modes, from the script's query string:

- **default** (drop-in): `window.turnstile` with `render(container, params) -> id`, `reset(id)`, `remove(id)`,
  `getResponse(id)`, `isExpired(id)`, `execute(container)`, `ready(fn)`; `?render=explicit`, `?onload=name`;
  implicit render of `.cf-turnstile`. Params / data attributes: `sitekey`, `callback`, `error-callback`,
  `expired-callback`, `action`, `cdata`, `size` (`normal`\|`flexible`\|`compact`\|`invisible`), `theme`,
  `response-field` (default true), `response-field-name` (default `cf-turnstile-response`). The hidden input goes in the
  widget's container. A token older than 290 s expires: clear it, call `expired-callback`, reload the frame. Age is also checked when the page returns from the back/forward cache or from sleep.
- **`?mode=alongside`**: next to the real Turnstile. Global `window.detomate`, never touches `window.turnstile`;
  renders `.detomate` elements invisibly; field name `detomate-response`.
- **`?mode=page&sitekey=…`**: whole-site shadow. No element needed: after load and idle, one invisible frame per full
  page load. Does nothing when `navigator.globalPrivacyControl`, `navigator.doNotTrack === "1"` or the cookie
  `detomate_optout` is set. No callbacks, no fields.

`frame.js` runs the existing widget flow of `loader.js` (same-origin to the service, `credentials: "omit"`), adding the
`turnstile` object and the frame's `stamp` to `start`, and posts the token of whatever terminal reply arrives (`refuse` included). A failed flow
posts `error`.

## 4. Deployment: one `shadow` instance

Same image, `deploy/detomate.shadow.toml`, prefix `/__shadow`, own volume. Engine settings are the guard's, so a record's
`dec`/`would` is what enforcement *would* do; nothing it says is ever acted on. No upload test, cheap heavy puzzle.
Sites: `perthshire` and `rexfuzzle` (no secret, `?mode=page`), `pkcf` (secret). Published on the docker host's LAN address, port 8092, for the
perthshire proxy; also proxied (allow-list) by the site nginx at `https://detomate.hub13.xyz/__shadow/` for other sites.
The perthshire proxy mirrors page views to `P/check` without cookies or `Authorization`, skipping opted-out visitors
(`DNT`, `Sec-GPC`, `detomate_optout`), non-GET, API, asset and admin paths.
