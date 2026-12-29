---
title: Quickstart
seo_title: "Quickstart: run the Detomate bot detection service"
description: "Run the Detomate service, put it behind nginx or Caddy, add the widget to a form, and check that it works."
section: docs
order: 20
---

# Quickstart

Using a coding agent? Paste this into it. The [instructions it reads](/agents.md) set up the form widget with the published image and block what fails the check.

<div class="agent-line">

```text
Add Detomate bot protection to my site. Read {{url}}/agents.md and follow it.
```

</div>

This page takes you from nothing to a working setup in record mode: the service runs, your reverse proxy asks it about each request, and you can see what it measured. Nothing is blocked until you decide to turn modules on.

Detomate is early software. Images are published to `ghcr.io/grantstephens/detomate` (the service) and `ghcr.io/grantstephens/detomate-site`, or you can build the service from source or from the `Dockerfile` at the root of the [repository](https://github.com/grantstephens/detomate). The commands below were run against a release build.

## 1. How the pieces fit

Detomate is a small HTTP service. It does not sit in front of your site. Instead your reverse proxy asks it a question for each request:

1. The proxy sends the request's details to `/__detomate/check` (nginx `auth_request`, Caddy `forward_auth`).
2. The service answers `200` (let the request through), `401` with an HTML page (the visitor must first pass a short check), `302` (go to a gate), or `403` (refused).
3. A visitor who gets the check page solves a small puzzle in the browser. The service then sets a `detomate_pass` cookie and the visitor continues to the page they asked for. While the cookie is valid, `/check` answers `200` straight away.

The browser also loads some files and calls some endpoints on the service itself. Those paths must be proxied to the service, on the same origin as your site. [Protocol](/docs/protocol/) has the full list.

## 2. Build and run the service

You need a Rust toolchain. The browser client is built separately; it needs `wasm-pack`, the `wasm32-unknown-unknown` target, and the `brotli` and `zstd` commands.

```sh
bash client/build.sh                          # writes client/dist/
cargo build --release -p detomate-service     # writes target/release/detomate-service
./target/release/detomate-service --print-default-config > detomate.toml
```

`--print-default-config` prints every setting with its default value. For a first run, write this smaller file instead:

```toml
[service]
listen = "127.0.0.1:8787"
assets_dir = "client/dist"
secret_file = "detomate.secret"
cookie_secure = false          # only because this first test is plain HTTP; leave it true in production

[net]
trusted_proxies = ["127.0.0.1/32", "::1/128"]   # your reverse proxy

[record]
dir = "record"

[[gates]]
kind = "allow"
```

Start it:

```sh
./target/release/detomate-service --config detomate.toml
```

The service warns that record mode is on, lists each module as record-only (all modules are record-only unless you configure them), and logs `listening on 127.0.0.1:8787`. The secret file is created on first start with mode `0600`. Keep it: it signs the challenges and pass cookies, so a new secret invalidates every pass cookie in circulation.

Why these settings:

- `trusted_proxies` says which peers may tell the service who the real client is and which URL was requested. A request from any other peer has its forwarding headers ignored. Leave your proxy out of this list and every visitor looks like the proxy.
- With no `[engine.modules.*]` entries every module is in `record` mode: it measures and is listed, but carries no weight. Nobody scores low, so everybody is sent to a check, and passes it because nothing counts against them. The `allow` gate is there so that nobody can be refused. That is exactly what you want while you are learning what your traffic looks like. [Configuration](/docs/configuration/) shows how to turn modules on.
- With no `[[gates]]` the service refuses whoever reaches the gate stage.

The same service, run from the container image, reads its config from a mounted file. The `Dockerfile` defaults to `--config /app/detomate.toml`; mount your own file over it and a volume at `/data` for the secret and records.

### Check that it is alive

```sh
curl -s http://127.0.0.1:8787/__detomate/healthz
# ok
```

## 3. nginx with `auth_request`

This is a complete server block. It was run against the service above with nginx from the official container image: a plain browser user agent got `401` with the check page, the continuation set `detomate_pass`, and the next request returned the page. `/__detomate/check`, `/__detomate/admin/mix`, `/__detomate/api/verify` and `/__detomate/healthz` returned `404` from nginx.

```nginx
upstream detomate { server 127.0.0.1:8787; keepalive 8; }

server {
    listen 80;
    server_name example.com;
    client_max_body_size 300k;

    # The service's public paths. An allow-list: not /check, /api/verify, /admin/ or /healthz.
    location ~ ^/__detomate/(a|h|hi|ping|r)/            { proxy_pass http://detomate; include snippets/detomate_proxy.conf; }
    location = /__detomate/continue                      { proxy_pass http://detomate; include snippets/detomate_proxy.conf; }
    location ~ ^/__detomate/api/(start|answer|heavy|pass)$ { proxy_pass http://detomate; include snippets/detomate_proxy.conf; }
    # Only if you use the Turnstile-compatible API; see "Instead of Turnstile".
    location ~ ^/__detomate/turnstile/v0/(api\.js|frame|siteverify|outcome)$ { proxy_pass http://detomate; include snippets/detomate_proxy.conf; }
    location ~ ^/__detomate/api/up/ {
        proxy_pass http://detomate;
        proxy_http_version 1.1;
        proxy_request_buffering off;          # buffering would hide the client's upload speed
        include snippets/detomate_proxy.conf;
    }
    location /__detomate/ { return 404; }

    # The question nginx asks for every request to the protected site.
    location = /_detomate_check {
        internal;
        proxy_pass http://detomate/__detomate/check;
        proxy_pass_request_body off;
        proxy_set_header Content-Length "";
        include snippets/detomate_proxy.conf;
        proxy_set_header X-Forwarded-Uri $request_uri;
    }

    # auth_request discards the body of a 401 or 403, so ask again to fetch the page.
    location @detomate_challenge {
        rewrite ^ /__detomate/check break;
        proxy_pass http://detomate;
        proxy_pass_request_body off;
        proxy_set_header Content-Length "";
        include snippets/detomate_proxy.conf;
        proxy_set_header X-Forwarded-Uri $request_uri;
        proxy_set_header X-Detomate-Render 1;    # second call of the same visit: do not record it again
    }

    location / {
        auth_request /_detomate_check;
        error_page 401 403 = @detomate_challenge;
        root /var/www/example;               # or proxy_pass to your application
    }
}
```

`snippets/detomate_proxy.conf` holds the headers the service reads:

```nginx
proxy_set_header Host $host;
proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
# The service believes these from a trusted proxy, so never pass on what a client sent. Empty = not sent.
proxy_set_header X-Detomate-Label "";
proxy_set_header X-Detomate-Render "";
proxy_set_header X-Detomate-No-Record "";
```

What the service needs from the proxy, and why:

| Header | Used for |
|---|---|
| `X-Forwarded-For` | The client address, for the network lookups. The service takes the rightmost entry that is not in `trusted_proxies`. |
| `X-Forwarded-Uri` | The original path and query. Paths under the service prefix are always answered `200`, and the check page returns the visitor to this path. Set it to `$request_uri`. |
| `X-Detomate-Label`, `X-Detomate-Render`, `X-Detomate-No-Record` | Instructions from the proxy (attach a label, this is the second fetch of the check page, do not record). Clear them on every request unless you set them yourself. |
| `Cookie` | The `detomate_pass` cookie. Sent by default. |
| `User-Agent` and the rest | Passed on by default; the user agent is read by several modules. |

Things to know:

- **Redirect gates.** nginx treats any `auth_request` answer other than `2xx`, `401` or `403` as an error. A `302` from `/check` would become a `500`. With the default `min_stage_to_skip_to_gate = "probe"` the service does not send a `302` from `/check` at all, because the first request only reaches the passive stage. Do not lower that setting with nginx, or use the Caddy form below. This combination has not been tested.
- **A challenged request is evaluated twice** (once by the subrequest, once by the replay in `@detomate_challenge`). The `X-Detomate-Render: 1` header on the replay keeps it from being recorded twice.
- **Secure cookies.** With `cookie_secure = true` (the default) the browser keeps `detomate_pass` only on HTTPS, wherever TLS ends.
- **Content security policy.** The check page sends its own. A page of yours that embeds the widget needs `script-src 'self' 'wasm-unsafe-eval'; worker-src 'self'; connect-src 'self'`.
- **Score headers.** If `location /` passes to an application that reads `X-Detomate-*` headers, set each one there from `auth_request_set` (or to `""`), so a client cannot send its own.

## 4. Caddy with `forward_auth`

This follows Caddy's documented behaviour: `forward_auth` sends a `GET` to the upstream with the URI rewritten, sets `X-Forwarded-Method` and `X-Forwarded-Uri` to the original request's, and on any non-`2xx` answer copies the upstream's response (status, headers, body) to the client. That is what the `401` check page and the `302` and `403` answers need. **This example has not yet been run against a live Caddy.**

```caddyfile
example.com {
    # Never pass on X-Detomate-* headers a client sent.
    request_header -X-Detomate-*
    @detomate path /__detomate/a/* /__detomate/h/* /__detomate/hi/* /__detomate/ping/* /__detomate/r/* /__detomate/continue /__detomate/api/start /__detomate/api/answer /__detomate/api/heavy /__detomate/api/pass /__detomate/api/up/* /__detomate/turnstile/v0/api.js /__detomate/turnstile/v0/frame /__detomate/turnstile/v0/siteverify /__detomate/turnstile/v0/outcome
    handle @detomate {
        reverse_proxy 127.0.0.1:8787
    }
    handle /__detomate/* {
        respond 404
    }
    handle {
        forward_auth 127.0.0.1:8787 {
            uri /__detomate/check
        }
        root * /var/www/example
        file_server
    }
}
```

Caddy's own address (here `127.0.0.1`) must be in `trusted_proxies`. If you want your application to see the scores, add `copy_headers X-Detomate-Auto X-Detomate-Bot X-Detomate-Proxy X-Detomate-Trust X-Detomate-Reasons` inside the `forward_auth` block. Caddy does not buffer request bodies by default, which is what the upload test wants.

## 5. A widget for a form

The widget runs the same check inside a page and puts a signed pass note in a hidden form field. Use it where you cannot or do not want to challenge the whole page, such as a contact or sign-up form.

```html
<form method="post" action="/contact">
  <input name="email" type="email">
  <script type="module" src="/__detomate/a/widget.js" data-field="detomate"></script>
  <button>Send</button>
</form>
```

When the check passes, the widget writes the note into `<input type="hidden" name="detomate">` in the closest form (it creates the input if missing) and fires a `detomate:pass` event. Each matching script tag present when the module loads gets one widget; a form added or re-mounted later does not start a new one. The widget must be served from the same origin as the page: the service sends no CORS headers.

Your backend then verifies the note with the service. This endpoint is for your server only; do not expose it publicly.

```sh
curl -s -X POST http://127.0.0.1:8787/__detomate/api/verify \
  -d '{"v":1,"pass":"<the note from the form>"}'
# {"ok":true,"band":1,"exp":1767225600,"v":1}   a valid note
# {"ok":false,"v":1}                              anything else, never says why
```

A note only proves admission to the site that issued it. `band` is 0 to 3, from the final score (0 is the most human-looking). **Verifying a note does not use it up:** the same note verifies again until it expires, so your backend must remember the notes it has accepted and reject repeats. The token a redirect gate hands over is not a pass: `verify` answers `"ok": false` with `"gate": true` for a genuine one, and `/check` rejects it.

## 6. First things to check

1. **Health.** `curl http://127.0.0.1:8787/__detomate/healthz` returns `ok`.
2. **The proxy path.** With a browser user agent, `curl -i -H 'User-Agent: Mozilla/5.0 Chrome/159.0.0.0' http://your-site/` should return `401` and a page titled "Checking your browser". If you get your normal page, the proxy is not asking the service. If you get `500`, look at the proxy's error log first.
3. **The public paths.** `curl -I http://your-site/__detomate/a/widget.js` returns `200`, and `/__detomate/admin/mix` and `/__detomate/check` return `404` from the public side.
4. **A record file.** With `[record] dir` set, the first request writes a line to `record/record-YYYYMMDD.jsonl`. `jq . record/*.jsonl | head -50` shows what each module saw. The client address is not in it.
5. **A real browser.** Load the site once in a browser. You should see the check page for a moment, then your page, and a `detomate_pass` cookie. Records for that visit appear at the `passive`, `probe` and, if the funnel sends it there, `heavy` stages.
6. **The stage mix.** Set `service.admin_token`, then `curl -H 'Authorization: Bearer <token>' http://127.0.0.1:8787/__detomate/admin/mix` for a count of where visitors left the funnel. The endpoint is `404` while no token is set.

When you are ready to act on what the modules say, read [Configuration](/docs/configuration/) for the `on` mode, thresholds and gates, and [Deployment](/docs/deployment/) for production setups behind a CDN.
