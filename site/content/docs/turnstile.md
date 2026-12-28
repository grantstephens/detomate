---
title: Instead of Turnstile
seo_title: "Use Detomate instead of Cloudflare Turnstile"
description: "A self-hosted, Turnstile-compatible widget and siteverify API: the same script tag, form field and server call, with a watch-only mode to try it first."
section: docs
order: 25
---

# Use it instead of Turnstile

{{name}} serves the parts of Cloudflare Turnstile a typical form uses: the widget script, the `cf-turnstile-response` field and `siteverify`. Switching a site means changing two URLs and two keys. You host it yourself.

## Configure the service

```toml
[turnstile]
[[turnstile.sites]]
sitekey = "forms"
secret_env = "DT_SECRET_FORMS"       # openssl rand -hex 32
hostnames = ["example.org"]
shadow = true                        # watch first, enforce later
```

## The page

```html
<div class="cf-turnstile" data-sitekey="forms"></div>
<script src="https://bots.example.org/__detomate/turnstile/v0/api.js" async defer></script>
```

If a reverse proxy sits in front of the service, expose `/__detomate/turnstile/v0/` `api.js`, `frame`, `siteverify` and `outcome` along with the widget's own paths ([quickstart](/docs/quickstart/)).

`window.turnstile` (`render`, `reset`, `remove`, `getResponse`, `isExpired`, `execute`, `ready`), `?render=explicit`, `?onload=`, the `data-callback` family, `data-action`, `data-cdata`, `data-response-field-name` and `data-size="invisible"` work. The challenge runs in an iframe on your {{name}} host, so your page needs that host in `script-src` and `frame-src` and nothing else. A content security policy that allows Turnstile needs only the host swapped.

## The server

`POST https://bots.example.org/__detomate/turnstile/v0/siteverify` with `secret` and `response` (form or JSON) answers like Turnstile: `success`, `error-codes`, `challenge_ts`, `hostname`, `action`, `cdata`. Tokens are single use and last 300 seconds. It also returns `detomate.run` and `detomate.would`.

## Watch first

With `shadow = true` every `siteverify` with the right secret succeeds, whatever the token, and `detomate.would` says what enforcement would have done. To try it **next to** a real Turnstile without touching its behaviour, load the script with `?mode=alongside`: it renders `.detomate` elements invisibly, writes `detomate-response`, and leaves `window.turnstile` alone.

To watch a whole site with no form, add one tag: `…/turnstile/v0/api.js?mode=page&sitekey=…`. Visitors with Do Not Track or Global Privacy Control are skipped.

## Tell it what really happened

Your site knows more than any check does: who confirmed an account, what turned out to be spam. Send it back:

```sh
curl https://bots.example.org/__detomate/turnstile/v0/outcome \
  -d secret="$SECRET" -d run="$RUN" -d outcome=real
```

`demo/harness/live.mjs` then reports, per site, how many of your real people enforcement would have refused: your own false-refusal figure, from your own traffic.

## What is different

- Refusal needs [enough evidence](/block-test/#what-gets-refused), so a well-disguised automated browser gets through. Turnstile is a commercial service with far more data; do not expect the same catch rate.
- No multipart `siteverify` bodies, no `remoteip` use, no dashboard.
- Used tokens are remembered in memory: after a restart a token from the last five minutes could be accepted again.
