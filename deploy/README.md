# Deploying the Detomate site

The site runs as one Portainer stack of two images that CI publishes to ghcr.io when a `v*.*.*` tag is pushed:

| Image | What it is |
|---|---|
| `ghcr.io/grantstephens/detomate-site` | nginx (unprivileged) serving the static pages; mirrors every page view to the service and proxies the widget's allow-listed endpoints |
| `ghcr.io/grantstephens/detomate` | the Rust service in record mode with `deploy/detomate.prod.toml` baked in as its config, plus the client assets and the network data |

`compose.example.yml` is the stack. Two containers publish a port, both bound to the LAN address (`SITE_BIND`): `site` and `shadow` (`SHADOW_PORT`, default 8092). `detomate` and `guard` publish none, so their admin and verify endpoints cannot be reached from outside. The `shadow` port does answer `/__shadow/check` and `/__shadow/api/verify`, and trusts every private range as a proxy, so firewall it to the reverse proxy's host.

## First deploy

1. Make the two packages pullable from the Docker host (public, or a `docker login ghcr.io` with a read-only token).
2. In Portainer: Stacks, Add stack, Web editor, paste `compose.example.yml`. In the environment section set the three required variables: `SITE_BIND` (the Docker host's LAN address, written `<lan-ip>` below), `LABEL_KEY` and `SHADOW_SECRET_PKCF` (each `openssl rand -hex 32`). Set `SITE_PORT` if the default `8089` is not right. Pin every image tag to the same version (for example `:0.1.0`).
3. Deploy. `docker ps` should show all four containers `healthy` within about a minute.
4. In Nginx Proxy Manager add a proxy host:
   - Domain `detomate.hub13.xyz`, scheme `http`, forward to `${SITE_BIND}:${SITE_PORT}`.
   - Cache assets off, block common exploits on, **websockets off**.
   - SSL: request or attach a certificate, force SSL. HTTP/2: leave it however your other hosts are set (this site has no websockets, so the usual NPM HTTP/2 and websockets problem does not apply).
   - Cloudflare DNS: proxied (orange cloud) A/AAAA record for `detomate.hub13.xyz`. Real visitor addresses arrive in `CF-Connecting-IP`; NPM must pass them on as `X-Forwarded-For` (its default "real IP from Cloudflare" handling does this). The service treats every private range (`10/8`, `172.16/12`, `192.168/16`) as a trusted proxy and takes the rightmost address that is not one of them. It has to cover whatever subnet Docker gave the stack network (check with `docker network inspect <stack>_internal`): a peer outside the list has its forwarded address ignored, and every visitor then records with no ASN, class or country.
   - **Upload test:** the widget's `/__detomate/api/up/<load>` upload is timed by the service, so a proxy that buffers the request body hides the visitor's real upload speed. The site's nginx already passes it through unbuffered (`proxy_request_buffering off`). In NPM's Advanced tab add:
     ```
     location ~ ^/__detomate/api/up/ {
         proxy_request_buffering off;
         proxy_buffering off;
         proxy_http_version 1.1;
         proxy_set_header Connection "";
         proxy_set_header Host $host;
         proxy_set_header X-Forwarded-For $proxy_add_x_forwarded_for;
         proxy_set_header X-Forwarded-Proto $scheme;
         proxy_pass $forward_scheme://$server:$port;
     }
     ```
     A regex location written in the Advanced tab does not inherit the headers NPM puts on its normal `location /`, so the snippet sets them itself. **Check it works** (do not assume): from a machine on the LAN run
     ```
     node demo/harness/lan/upload-path.mjs http://<SITE_BIND>:<SITE_PORT> test-upload-site                       # control: straight to the site
     node demo/harness/lan/upload-path.mjs https://detomate.hub13.xyz test-upload-npm --npm-ip <NPM LAN address>  # through NPM, not Cloudflare
     node demo/harness/lan/upload-path.mjs https://detomate.hub13.xyz test-upload-cf                              # through Cloudflare too
     ```
     then read the three new heavy lines in the record volume. `upload_vs_network.ms` is the time the service saw the body take: about 1200 for a path that streams, **0 or 1 for one that buffers**. Until all three read about 1200, every upload reading on this site is meaningless. (Each run adds a test visit, labelled `test-upload-*`, to the data.)

     Measured here (2026-12-17) with the Advanced block in place: site 1194 ms, NPM 1192 ms, **Cloudflare 19 ms** for a body that took 1243 ms to send. So NPM can be made to stream, but **Cloudflare buffers request bodies and cannot be told not to**: behind it the service's raw per-request body time (`upload_vs_network.ms`) is not the visitor's upload speed. Since v0.1.4 the service also times the spacing between consecutive chunk requests on its own clock and records a corrected total, `ms_adj` (with the round trip it subtracted, `rtt_ms`, and the raw per-chunk rows, `detail`; `docs/contracts/latency-upload.md` section 2b). Judge uploads on `ms_adj`/`mbps_adj`, not on `ms`/`mbps`. The `buffered` field in the module's `val` is true when a proxy absorbed the body. With the NPM block in place `ms_adj` and `ms` agree on a path that streams; without it (or behind Cloudflare) `ms` collapses toward 0 and `ms_adj` still tracks the client's send time.

## Checks after a deploy

```
curl -sI https://detomate.hub13.xyz/ | head -5            # 200, CSP and nosniff present
curl -s -o /dev/null -w '%{http_code}\n' https://detomate.hub13.xyz/__detomate/admin/mix      # 404
curl -s -o /dev/null -w '%{http_code}\n' https://detomate.hub13.xyz/__detomate/check         # 404
docker exec <detomate container> ls /data/record                                              # record-YYYYMMDD.jsonl appears after the first visit
```

Browse the site once from a normal browser, then confirm that file has a passive line, and later probe and heavy lines (the widget runs after the page has loaded).

## Pulling the data

Records are JSON lines in the `detomate-data` volume, one file per UTC day, never containing an address.

```
docker cp <detomate container>:/data/record ./record        # everything
docker cp <detomate container>:/data/record/record-20261216.jsonl .   # one day
```

Old days compress well. A weekly cron on the Docker host that gzips files older than 7 days is safe (the service only appends to today's file):

```
find /var/lib/docker/volumes/<stack>_detomate-data/_data/record -name 'record-*.jsonl' -mtime +7 -exec gzip {} +
```

**Retention: 90 days, by hand.** The privacy pages promise that raw lines are kept for 90 days and that the operator deletes older ones by hand. Do it, and put it in your calendar until it is automated (the service only appends to today's file). There are three record volumes: the site's, the guard's and the shadow instance's (other websites' visitors):

```
find /var/lib/docker/volumes/<stack>_detomate-data/_data/record /var/lib/docker/volumes/<stack>_guard-data/_data/record \
  /var/lib/docker/volumes/<stack>_shadow-data/_data/record -name 'record-*.jsonl*' -mtime +90 -delete
```

Do not delete record files you still need for analysis without keeping a derived summary first: the summary numbers (counts, medians) may be kept longer than 90 days, individual lines may not.

**Delete everything:** stop the stack, `docker volume rm <stack>_detomate-data <stack>_guard-data <stack>_shadow-data`, start it again. This also resets each instance's `/data/secret`, so passes issued before then stop verifying, which only matters for visitors holding one. The privacy page says raw lines are kept 90 days; keep that true.

## Real client address, rate limits and resource limits

- The site's nginx takes the visitor's address from `X-Forwarded-For` only when the connection comes from a trusted proxy: `site/nginx/trusted-proxies.conf` (baked into the image at `/etc/nginx/detomate/`) trusts loopback and the private ranges, which covers NPM and the Docker network. If your proxy has any other address, mount your own copy of that file over it. A connection from anywhere else keeps its own address whatever it sends, so it cannot pick the address it is limited under.
- The protocol POSTs (`/__detomate/api/*`, `/__guard/api/*`) are limited to 30 per minute per address with a burst of 60 (a calibration run makes about 12 to 20 calls in a few seconds); over it they answer `429`. Upload chunks (`api/up/`) have their own budget, 120 per minute. `/block-test/` itself is limited to 60 per minute, burst 60. The copy of each page view sent to the service is limited to 60 per minute with a burst of 60: over it the COPY is dropped, never the page. An IPv6 client is counted by its `/64`. Visitors behind one shared address (an office, a mobile carrier's NAT) share these budgets.
- `compose.example.yml` sets no `mem_limit` or `pids_limit`: on a Docker host that is itself an LXC container (this deployment) there are no memory or pids cgroup controllers, and every container then fails to create (`memory.max` / `pids.max: no such file`). On a normal Docker host add `mem_limit` (suggested `site` 128m, `detomate` 512m, `guard` 256m) so a flood against one container cannot take down the host. The service's own limits (`max_loads`, heavy-stage verification permits, the record cap) apply either way.
- Nginx also sends `X-Detomate-Render: 1` to the guard only on the second call that fetches the 401 page, and clears any client-sent copy everywhere else; the guard uses it to avoid recording the same visit twice.

## Updating and rollback

- Watchtower (scope `hourly`) updates both containers when a new `latest` or the pinned tag moves. For a controlled update, change the two image tags in the Portainer stack and redeploy through Portainer's stack API or UI. Never edit the compose file on the host by hand; Portainer will overwrite it.
- Rollback: set both tags back to the previous version and redeploy. The volume is compatible across versions that share a record format; the service ignores unknown config keys' absence but not their presence, so keep `detomate.prod.toml` and the image in step (they are, since the config is baked into the image).
- The network data (ASN, geolocation, hosting ranges) is fetched when the image is built, so refreshing it means releasing a new tag.

## The guard (`/block-test/`)

A second container, `guard`, runs the same image with `detomate.guard.toml`: prefix `/__guard`, modules switched on, no gate, so a visitor it cannot clear is refused. It has its own volume (`guard-data`: `/data/secret`, `/data/record`). nginx asks it, with `auth_request`, before serving `/block-test/` and nowhere else; every visitor is asked, whatever their browser says; one who opted out (cookie, GPC, DNT) is checked but not recorded (nginx sets `X-Detomate-No-Record`). Add the `guard` service and the `guard-data` volume from `compose.example.yml` to an existing stack before updating `site` (nginx resolves `guard` per request, so the rest of the site keeps working while it is down, but `/block-test/` is then a 500). Check:

```
curl -s -o /dev/null -w '%{http_code}\n' https://detomate.hub13.xyz/block-test/             # 403: curl is refused outright
curl -s -o /dev/null -w '%{http_code}\n' https://detomate.hub13.xyz/__guard/check           # 404
docker exec <guard container> ls /data/record                                                # after the first visit
```

## Opt-out and labels

**Label key.** `LABEL_KEY` (64 hex characters, `openssl rand -hex 32`) is read by both `detomate` and `guard` (`record.label_key_env = "DETOMATE_LABEL_KEY"`), so a label signed by the record-mode site verifies at the guard, and the guard's record carries `label`, `label_ok` and `label_run` for the calibration run's last step. It keys labels only (tokens, challenges and pass notes stay under each instance's own `/data/secret`). Rotating it makes every outstanding label cookie unverified (they expire in 24 hours anyway); the service refuses to start if the variable is unset or not 64 hex characters.

Visitors opt out at `/privacy/#opt-out` (cookie `detomate_optout`); the `Sec-GPC: 1` and `DNT: 1` headers are honoured too. Both skip the mirror and the widget. The label buttons and the calibration run call `POST /__detomate/api/label`; the service signs the label and sets the `dlabel` cookie itself (six labels per address per hour at most), and the record's `label` is set only when the signature is valid (except a `test-…` label, kept as written with `label_ok: false`). A label is a visitor's own statement, so the data treats `human-*` as "claimed human", never as ground truth. The guard sets `detomate_pass` only on `/block-test/` (below). Nothing else in the stack sets a cookie.
