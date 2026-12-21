# Hardening contract (v0.2.0)

Source: the three Opus reviews (detection, security, methodology) of v0.1.14. Normative for everyone working on this batch. Each slice has ONE owner per file; interfaces between slices are listed here and nowhere else. Anything not listed is that slice's own business.

## Slices and file ownership
| Slice | Owns | Does NOT touch |
|---|---|---|
| **A: scoring** | `crates/detomate-core`, `crates/detomate-modules`, `crates/detomate-proto`, `crates/detomate-pow`, `crates/detomate-conformance`, `conformance/`, `docs/contracts/{scoring,modules,hardware-probes,latency-upload}.md` | `crates/detomate-service`, `crates/detomate-token`, `site/`, `deploy/` |
| **B: service** | `crates/detomate-service`, `crates/detomate-token`, `docs/contracts/{service-protocol,heavy-stage}.md`, `docs/design.md`, `deploy/*.toml` | scoring crates, `site/`, `deploy/compose*.yml` |
| **C: site** | `site/**`, `deploy/compose.example.yml`, `deploy/README.md`, `docs/contracts/site.md`, `client/**` only if a change is unavoidable | Rust crates |
| **D: data and docs** | `demo/harness/**`, `docs/methodology.md` (new), `docs/field-notes.md`, repo-wide scrub of private infrastructure details (not `site/`, not `docs/contracts/*`, not `docs/plan.md`) | Rust crates, `site/` |

`docs/plan.md` belongs to the parent agent. Nobody commits, tags, or runs the whole workspace suite. Run only the checks for your own files (each slice names them). Use your own `CARGO_TARGET_DIR=/tmp/target-<slice>` so builds do not block each other. A compile error that originates in another slice's files is transient: wait and retry, never "fix" it.

## Interfaces

### I1. Record line: new fields (B writes, D reads)
Every line written by the service gains, all optional on read (old lines lack them):
- `run`: string, the load id (same id on the passive, probe and heavy lines of one visit).
- `src`: `"mirror"` | `"widget"` | `"interstitial"` | `"guard"`. Where the evaluation came from. `mirror` = the nginx `mirror` of a page view; `widget` = the JS widget's API calls; `interstitial`/`guard` = the forward-auth path.
- `rel`: string, `"<crate version>/<config hash 8 hex>"`. The config hash covers the scoring-relevant config (modes, weights, caps, thresholds, presets), not paths or secrets.
- `dec`: `"allow"` | `"challenge"` | `"pass"` | `"refuse"`, the decision made for this load at this stage.
- `price`: `{"bits": n, "mem_kib": n, "count": n}` the puzzle the client was asked to pay at this stage (absent when none), plus `"ms"` on the answering line = the client-reported solve time.
- `label_ok`: bool, true only when the `X-Detomate-Label` header carried a valid signature (I3). `label` is the label string without run id and MAC, set ONLY when `label_ok`.
- New line stage `"expired"`: a challenge that was issued and never answered before its load expired or was evicted. Carries `run`, `src`, `rel`, `price`, and the stage reached.
- Duplicate evaluations are not recorded: see I2.

### I2. Render header (C sets, B reads)
`X-Detomate-Render: 1` is set by nginx ONLY on the guard's challenge-render subrequest (the second call that fetches the 401 body). nginx must clear any client-sent value on every other path. The service, when it sees it from a trusted proxy, evaluates normally but writes NO record line and does not count the load twice (the first `/check` call already recorded it). If the header is absent, behaviour is unchanged.

### I3. Signed labels (B issues and verifies, C calls and forwards)
- `POST /__detomate/api/label` (JSON `{"kind":"calibrate"|"human","device":"phone"|"tablet"|"desktop"}`), same-origin, no body size over 256 B. Response `204` with
  `Set-Cookie: dlabel=<kind>-<device>.<run>.<mac>; Path=/; Max-Age=86400; Secure; SameSite=Lax` (Secure omitted when `cookie_secure = false`; NOT HttpOnly is not required: nothing in JS reads it).
- `<run>` = 12 chars `[a-z0-9]`, `<mac>` = 16 hex chars: truncated HMAC-SHA-256 over `"<kind>-<device>.<run>"` with a dedicated subkey derived from the service secret. A second call with a valid existing label for the same run upgrades `calibrate` to `human` and keeps `<run>`; otherwise a new run id is minted. Rate limit: at most 6 issues per client IP per hour (more get `429`).
- nginx still forwards the cookie value as `X-Detomate-Label` (character set `[A-Za-z0-9._-]`, now up to 128 chars), overwriting any client header, exactly as before.
- The service verifies the MAC. Valid: record `label` = `<kind>-<device>`, `label_ok: true`, `label_run: <run>`. Invalid or unsigned: `label_ok: false`, `label` absent, `label_bad: true`. Config `[record] unsigned_label_prefixes = ["test-"]`: a label starting with one of these is recorded as-is with `label_ok: false` (so harness and live tests keep working).
- Labels remain SELF-DECLARED evidence: a bot can call the endpoint. Analysis treats `human-*` as "claimed human", never as verified ground truth. The documents must say so.

### I4. Network classes (B classifies, A consumes)
- PeeringDB `Content` networks map to `AsnClass::Unknown`, not `Hosting` (CDNs front real people on relays; evidence neither way).
- Apple's published iCloud Private Relay egress ranges (`https://mask-api.icloud.com/egress-ip-ranges.csv`) are loaded into the existing VPN prefix feed (`AsnClass::Vpn`): proxy evidence, never bot evidence. B adds the loader and a way to refresh the file with the other net data; the file is optional (missing = no Apple ranges).
- A: `Vpn` alone must NOT reach `high` at any preset (the old arithmetic gave 0.5226 vs 0.52). Pin it with a test.

### I5. Scoring rules (A)
1. **Bot-only scoring.** Human-direction evidence counts only from modules named in `human_credit_modules` (config, default `["hardware_probes"]`: mobile GPU/ARM claims are costly to fake). For every other module human-direction items stay in the reason list with `eff = 0` and a note. Verdict version bumps to `"2"`.
2. **Delete `heavy_rate_vs_probe`** (module, registry entry, config references everywhere including `deploy/*.toml`; B edits the tomls, A everything else). It cannot discriminate (a bot's real browser matches itself).
3. **Delete `probe_margin`.** From `Stage::Probe` on the funnel passes any client whose total BOT evidence is small: pass iff `L_bot_pos <= probe_pass_bot_nats` (config, default `0.15`), where `L_bot_pos` is the sum of positive `eff` on the bot feed. No refusal above `high` changes.
4. **Corroboration at the passive stage.** Config `passive_refuse_min_modules` (default `2`): at `Stage::Passive` a score at or above `high` refuses only if at least that many distinct modules contributed positive bot `eff`; otherwise the visitor is challenged. A known-tool UA is its own module signal, so `curl` and friends are still refused on one request. `min_stage_to_skip_to_gate` keeps meaning what it means.
5. `hardware_probes`: the NaN-byte rule applies only when the UA is Chromium-family (Chrome, Edge, Opera, Samsung Internet; not Firefox, not Safari). Firefox canonicalizes NaN.
6. `hash_rate_vs_device` stage 2 divides actual work (`Work::hashes`) by the solve time, not `expected_hashes`, when the client reports it. If the protocol does not carry it, B adds `hashes` to the stage-2 answer; A consumes it when present.

### I6. Service rules (B)
1. **Pass notes.** A pass note carries a keyed hash of the UA device class (already `hw`) and of the client ASN (or `0` if unknown). `Flow::check` rejects a note whose `hw` or ASN hash does not match the current request. Each note has a use budget `pass_max_uses` (config, default `300`), counted in Storage keyed by the note hash, expiring with the note; beyond it the visitor re-challenges. TTL unchanged.
2. **Heavy stage.** (a) A load is dropped after `heavy.max_wrong_answers` wrong answers (default `2`). (b) `verify_heavy` runs on `tokio::task::spawn_blocking` behind a semaphore of `heavy.verify_parallelism` permits (default `2`); a full semaphore returns `429`/refuse-retry, never blocks the runtime. (c) Only keys declared by each module are stored from a payload (`merge_payload` keeps declared fields only), and nothing larger than 4 KiB per module is retained. (d) `max_loads` default drops to `20000`.
3. **Record cap.** `[record] max_bytes_per_day` (default `50_000_000`, `0` = unlimited): beyond it lines are dropped (one `WARN` per day) and `/healthz` reports `record_capped: true`. `cli` payloads are trimmed to each module's declared schema before writing (the I1 line size must stay under 4 KiB on typical lines).
4. **No-script guard.** `[guard] noscript = "allow" | "refuse"`, default `allow`; the guard config sets `refuse`. Under `refuse`, `/continue` (the no-script path) never issues a pass; it renders a 403 page saying a browser with JavaScript is required. Under `allow`, behaviour is unchanged.
5. **Opt-out is a recording rule on the guard, not a bypass**: no change in the service; C decides what nginx does (see C below).
6. **Expired lines** (I1). Implement without a background thread if possible (on eviction/expiry in Storage); a bounded sweep per request is fine.
7. `docs/design.md:201` is wrong ("It never skips a stage...") once notes carry budget and binding: B rewrites it to say what the note does.

### I7. Site rules (C)
1. nginx: guard everything under the prefix. `location ^~ /block-test/` (or `internal` on the page), so `/block-test/index.html` and `/block-test//index.html` cannot bypass the guard. Tests for both in section (g).
2. nginx: sets `X-Detomate-Render: 1` only on the render subrequest, `proxy_set_header X-Detomate-Render ""` everywhere else (I2). Keeps all existing header hygiene.
3. nginx: `limit_req` on `/__detomate/api/` and the mirror upstream, keyed on the real client IP (add `real_ip` handling from the trusted proxies first; it must not let an untrusted peer choose its address). A burst allowance that a normal calibration run (about 12 API calls in a minute) never touches.
4. Calibration: when an opt-out signal (cookie, GPC or DNT) is present, `/calibrate/start/` must NOT start by itself. It shows the notice and a visible "Start anyway" button; only a click starts the run (countdown 3 s). Visitors without an opt-out keep the hands-free start. The text on the start page, `calibrate.md`, `privacy.md`, `data.md` and slide 6 match.
5. Calibration labels: `measure.js` stops writing `dlabel` itself. It calls `POST /__detomate/api/label` (I3): `calibrate` at the countdown end, `human` on the first trusted gesture or the manual button. If the call fails, no label is set and the run continues unlabelled.
6. `robots.txt` gains `Disallow: /calibrate/` and `Disallow: /block-test/` (keep all existing lines).
7. Compose: no container resource limits in the shipped file. `mem_limit` and `pids_limit` were tried and took production down: an LXC-hosted Docker has no memory or pids cgroup controller and the containers fail to create. They are documented in `deploy/README.md` as an option for ordinary hosts.
8. Public pages (`privacy.md`, `data.md`, `calibrate.md`, `block-test.md`, slides): fix every stale or contradictory statement the review found: countdown is 3 s (5 s only when pausing an opt-out is replaced by "needs a click"); `privacy.md:74` vs `:51` contradiction; "lines are not linked" is false (time, UA, network and device details link a device's lines: say so); name the device-access rule (UK PECR reg. 6 and ePrivacy Art. 5(3)) and say plainly it is not legal advice and that the site relies on a stated exception that a lawyer has not confirmed; state a retention period (raw lines 90 days; the operator deletes older ones by hand until automated: say "by hand"); the pass cookie now binds to the browser class and network and has a use budget; labels are self-declared; an honest note that opt-out means "not checked" on the guard page, not "not recorded", and why (see 9).
9. Opt-out on `/block-test/`: served unchecked, as today. Documented as a deliberate gap of a TEST page (a real deployment would check and not record). **Superseded in v0.3.2** by `docs/contracts/site.md` (checked, not recorded).

### I8. Data and docs (D)
1. `live.mjs`: (a) separate buckets by `label_ok`: `human` only when `label_ok` or the line predates I1 AND the label starts `human-` (print the count of unverifiable old lines); `calibrate` stays its own; labels starting `test-` are dropped; (b) add `WhatsApp/`, `Slackbot`, `Discordbot`, `facebookexternalhit`, `Twitterbot`, `TelegramBot`, `Chrome-Lighthouse`, `Google-InspectionTool`, `PageSpeed` to the tool/link-preview patterns; (c) new bucket `unknown-network` for ASN class `unknown` or null ASN; (d) dedupe guard double-evaluations (same `ts` ms and UA and stage) on old data; (e) use `run` to group visits when present and report visits (not lines) per bucket; (f) report n and a one-sided 95% Clopper-Pearson upper bound on refusal rate for human buckets (exact, no library); (g) `--drop-ua` stays but the help text warns that Chrome's reduced UA is shared.
2. `demo/harness/report.mjs`: add `dec`, `price`, `rel`, `src` columns when present.
3. `docs/methodology.md` (new): the false-positive table (n versus upper bound), design effect, the frozen-config rule, panel protocol (invite codes, quotas: iOS, Windows, macOS, Brave and Firefox, mobile/home/corporate/VPN, several countries; unit = person; stage A 60 people then 300), bot matrix protocol (6 stacks by 5 egress points by 20 runs; paid traffic-bot services against our own site only; no residential proxies), the "is `calibrate-*` usable" test (drop the tier if over 5% come from hosting or tool UAs), threshold choice (DET curves, fixed human FPR), the relay trial (phone direct, via proxy, on Firefox VPN), the bandwidth-pricing experiment, and what is deliberately NOT built yet (edge cross-layer RTT, Privacy Pass / Web Bot Auth, WebGL consistency, equihash puzzle) with one line each on why and what would trigger building it. Cite the papers the reviews verified, with their links.
4. Scrub private infrastructure details from every file D owns and from `README.md`, `demo/**`, `docs/field-notes.md`, `docs/design.md` (read-only: B edits design.md line 201 only; D leaves that file alone), `.github/**`: no LAN addresses (`192.168.x.x`), no LXC/the hypervisor/Tailscale host details, no named home ISPs or carriers tied to the operator, no phone address prefixes. Replace with neutral wording (`<lan-host>`, `a home ISP`). Report what remains in files D does not own (C and B scrub theirs with the same rule: C owns `site/**` and `deploy/compose.example.yml` and `deploy/README.md` and `docs/contracts/site.md`).
