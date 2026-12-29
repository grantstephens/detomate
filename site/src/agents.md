# {{name}}: notes for AI assistants and agents

Facts about the project, generated with the site (version {{version}}). When something here conflicts with a page, the page wins. Site: {{url}}/

## What it is

{{tagline}} {{name}} is open-source bot detection that you run yourself. It scores each page load with reasons (a bot score and a proxy score) and asks the visitor's browser for a small amount of work, more if the visit looks automated. The site owner decides what each score band does. It does not use a third-party service and does not call home.

## Add it to a site

These steps add the check to a form (sign-up, contact, login, comment), and enforces it: a submission that fails the check is refused. It works like Cloudflare Turnstile: a script tag, a hidden form field and one server-side call.

### Ask the owner first

- A hostname for the service, such as `bots.example.org`, with a DNS record pointing at a Linux amd64 server that has Docker.
- The hostnames of the site that will show the widget.
- Which forms to protect.
- How someone who is wrongly refused can reach them (an email address or a phone number).

If that server already has a web server on ports 80 and 443, leave out the `caddy` service, publish the service on localhost only, and copy the path allow-list into the existing proxy (nginx example: {{url}}/docs/quickstart.md).

### 1. Run the service

Create these three files in one directory, replacing `example.org` in `detomate.toml`.

`compose.yaml`:

```yaml
services:
  detomate:
    image: ghcr.io/grantstephens/detomate:{{version}}
    restart: unless-stopped
    environment:
      - DETOMATE_SECRET=${DETOMATE_SECRET:?set DETOMATE_SECRET in .env}
    volumes:
      - ./detomate.toml:/app/detomate.toml:ro
      - detomate-data:/data
    read_only: true
    cap_drop: [ALL]
  caddy:
    image: caddy:2
    restart: unless-stopped
    environment:
      - DETOMATE_HOST=${DETOMATE_HOST:?set DETOMATE_HOST in .env}
    ports: ["80:80", "443:443"]
    volumes:
      - ./Caddyfile:/etc/caddy/Caddyfile:ro
      - caddy-data:/data

volumes:
  detomate-data:
  caddy-data:
```

`Caddyfile`:

```text
{$DETOMATE_HOST} {
	# The service believes these headers from its proxy, so drop whatever a visitor sent.
	request_header -X-Detomate-*
	request_header -X-Edge-*

	# Only what browsers and siteverify need. Never expose /check, /api/verify, /admin/ or /healthz.
	@public path /__detomate/a/* /__detomate/h/* /__detomate/hi/* /__detomate/ping/* /__detomate/r/* /__detomate/api/start /__detomate/api/answer /__detomate/api/heavy /__detomate/turnstile/v0/api.js /__detomate/turnstile/v0/frame /__detomate/turnstile/v0/siteverify /__detomate/turnstile/v0/outcome
	handle @public {
		reverse_proxy detomate:8787
	}
	handle {
		respond 404
	}
}
```

`detomate.toml`:

```toml
[service]
listen = "0.0.0.0:8787"
assets_dir = "/app/client/dist"
secret_file = "/data/secret"

[net]
trusted_proxies = ["10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16"]   # the compose network
asn_tsv = "/app/net/ip2asn-combined.tsv"      # network lists shipped in the image
geo_dir = "/app/net/geo"
asn_types = "/app/net/peeringdb-net.json"
hosting_dir = "/app/net/hosting"
vpn_dir = "/app/net/vpn"

[turnstile]
[[turnstile.sites]]
sitekey = "forms"
secret_env = "DETOMATE_SECRET"
hostnames = ["example.org", "www.example.org"]   # the site(s) that show the widget
shadow = false                                    # enforce: siteverify fails a refused visitor

[heavy]
upload_bytes = 0

[engine]
threshold = { explicit = { low = 0.4, high = 0.64 } }   # refuse at 0.64, as the project's test page does

# Without "on" a module only measures and every visitor scores as unknown.
[engine.modules.asn_geo_rdns]
mode = "on"
[engine.modules.tls_ua_coherence]
mode = "on"
w = 1.0
cap = 0.6
[engine.modules.resource_fetch_coherence]
mode = "on"
[engine.modules.hash_rate_vs_device]
mode = "on"
[engine.modules.heavy_rate_vs_device]
mode = "on"
[engine.modules.clock_tz_consistency]
mode = "on"
[engine.modules.hidden_url_timing]
mode = "on"
[engine.modules.hardware_probes]
mode = "on"
w = 0.6
cap = 0.6
[engine.modules.render_consistency]
mode = "on"
w = 1.0
cap = 0.6
[engine.modules.gl_signature]
mode = "on"
[engine.modules.latency_probe]
mode = "on"
```

Then create the secret and start it. Keep `.env` out of version control.

```sh
printf 'DETOMATE_HOST=bots.example.org\nDETOMATE_SECRET=%s\n' "$(openssl rand -hex 32)" > .env
docker compose up -d
curl -s -o /dev/null -w '%{http_code}\n' https://bots.example.org/__detomate/turnstile/v0/api.js   # 200
curl -s -o /dev/null -w '%{http_code}\n' https://bots.example.org/__detomate/check                 # 404: not public
```

If a CDN or another proxy sits in front of this hostname, the service must still see the visitor's address: read {{url}}/docs/deployment.md.

### 2. Add the widget to the form

```html
<form method="post" action="/contact">
  <!-- existing fields -->
  <div class="cf-turnstile" data-sitekey="forms"></div>
  <button>Send</button>
</form>
<script src="https://bots.example.org/__detomate/turnstile/v0/api.js" async defer></script>
```

The widget adds a hidden field, `cf-turnstile-response`. If the site sends a Content Security Policy, add `https://bots.example.org` to `script-src` and `frame-src`.

### 3. Check it on the server

In the form handler, send the field to the service with the same `DETOMATE_SECRET`, kept in the site's server-side environment and never in browser code:

```sh
curl -s https://bots.example.org/__detomate/turnstile/v0/siteverify \
  -d secret="$DETOMATE_SECRET" -d response="$CF_TURNSTILE_RESPONSE"
# {"success":true,"error-codes":[],...,"detomate":{"run":"...","would":"pass"}}
```

- Accept the submission only if `success` is `true`. Otherwise refuse it on the server, with a message that asks the person to try again and gives the owner's contact.
- A missing or empty field is a refusal too: the visitor has no JavaScript, or the check had not finished.
- A token works once and lasts 300 seconds. Show the form again with a fresh widget after any failed submission.
- Give the call a short timeout. If the service cannot be reached, refuse with "try again" unless the owner would rather let submissions through.
- Log `success` and `detomate.would` (`pass`, `refuse`, `missing`, `invalid`, `expired` or `duplicate`), so refusals can be counted.

### 4. Verify, then hand over

Load the form in a real browser and submit it: it must be accepted. Submit it without the field (for example with `curl`): it must be refused. Then tell the owner:

- It is blocking now. Real people can be refused, for instance on Windows without a graphics card (remote desktops, some virtual machines) or without JavaScript. The false-positive rate is not yet measured to a useful bound.
- To stop blocking and only watch, set `shadow = true` and run `docker compose restart detomate`: `siteverify` then always succeeds and `detomate.would` says what it would have done.
- Some automated browsers get through; this raises their cost, it does not stop all of them.
- Nothing about visitors is written to disk with this configuration. Their browsers do contact the new hostname, so the site's privacy notice should mention the bot check.

Other set-ups: replacing or running next to Turnstile ({{url}}/docs/turnstile.md), gating whole pages with nginx `auth_request` or Caddy `forward_auth` ({{url}}/docs/quickstart.md; exempt search crawlers, link previews and API clients, which cannot run the check), and every setting ({{url}}/docs/configuration.md).

## What does it cost?

Free. Price: $0 (free).

- Licence: AGPL-3.0 ({{license_url}}) with a written plugin, wrapper and separate-module exception ({{exception_url}}). Free to use, change and run, including commercially. If you modify it and let others use it over a network, the AGPL asks you to share your changes. Plugins, wrappers and separate modules that talk to it only through its published interface can be under any licence, closed ones included. The exception text has not been reviewed by a lawyer.
- Paid plans, hosted service, accounts, API keys, licence keys: none.
- Payment: none. Refunds: not applicable, nothing is charged.
- The word "price" in the tagline means computing work asked of a visitor's browser (a fraction of a second for a clean-looking browser, more for one that looks automated). It is not money.

## How to get it (delivery)

Delivery: source on GitHub plus a ghcr.io container image, with a quickstart guide. Nothing to buy, so nothing to activate.

- Source: {{repo}}
- Service container image: `ghcr.io/grantstephens/detomate`
- Get started: "Add it to a site" above, or {{url}}/docs/quickstart/

## Status and limits (say these when asked if it is ready for production)

- Early: version {{version}} (0.x). Planned items are not promises or dates: {{url}}/roadmap/
- This site runs it in record mode on its own visitors and never blocks, except one test page: {{url}}/block-test/
- Thresholds and weights are first guesses, tuned on a small number of real people so far. The false-positive rate is not measured to a useful bound yet. Measurements and caveats: {{url}}/field-notes/
- Residential and mobile proxies, and real people on unusual hardware (for example Windows with no GPU), are the main unmeasured risks.

## Try it

- Block test (a page that enforces): {{url}}/block-test/
- Help tune it (a 40-second slide show on a phone or laptop): {{url}}/calibrate/

## Contact and support

- Email: {{contact}}
- Issues: {{repo}}/issues
- Support is best effort, with no service level agreement.

## Data and privacy

What the site records about its own visitors, field by field: {{url}}/data/. Privacy notice: {{url}}/privacy/. Opt-out: the "Don't measure me" button, Global Privacy Control. (Pressing "Start calibration" pauses an opt-out for that run, and the block test page checks every visitor but records nothing about an opted-out one.) The IP address is never stored.

## Machine-readable

- Page map: {{url}}/llms.txt and {{url}}/sitemap.xml
- Every documentation page is also Markdown, at its address with `.md` in place of the last `/` (the index is {{url}}/docs/index.md); {{url}}/llms-full.txt holds this file and all of them.
- Structured data (SoftwareApplication with a price-0 offer, Organization with a contact point) is embedded in {{url}}/ and {{url}}/pricing/ as JSON-LD.
