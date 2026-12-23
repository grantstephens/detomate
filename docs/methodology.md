# Methodology: how Detomate is measured, and what the numbers can and cannot support

This page is the plan for turning the record data into thresholds and claims. It exists because three independent reviews of v0.1.14 reached the same conclusion: the live record had too little ground truth, too few distinct people, and no way to group the lines of one visit, so it could not support a false-positive rate or a detection rate. v0.2.0 fixes the record (run ids, decisions, prices, signed labels; see `docs/contracts/hardening.md`). This page says how to use it.

Rules that hold throughout:

- **Labels are claims.** A `human-*` or `calibrate-*` label is self-declared by whoever called the label endpoint. v0.2.0 signs it, which stops hand-minted cookies, not scripted calls. Analysis says "claimed human", never "verified human". Only panel participants who arrived with an invite code are treated as people.
- **The unit is the person, not the load.** Ten loads from one phone are one observation, not ten.
- **Report n and an interval beside every rate.** A bare percentage is not a result.
- **Tune on one dataset, judge on another.** See the frozen-config rule below.

## 1. What a zero count proves (false-positive table)

With 0 refusals among n independent people, the one-sided 95% upper bound on the false-positive rate is the exact Clopper-Pearson value $1-0.05^{1/n}$, about $3/n$ (the "rule of three"). `demo/harness/live.mjs` computes this exactly for any count of refusals; no library is involved.

| People, 0 refused | 95% upper bound on false-refusal rate |
|---|---|
| 4 | 52.7% |
| 25 | 11.3% |
| 59 | 4.9% |
| 60 | 4.9% |
| 300 | 0.99% |
| about 30,000 | 0.01% (the "1 in 10,000" goal) |

With one refusal allowed, a 1% bound needs 473 people. With 3 refusals in 60 the bound is 12.4%; with 1 in 60 it is 7.7%. A claim such as "100% of humans let in" from a handful of loads is therefore a statement about one phone, not about people.

## 2. Loads are not independent (design effect)

Repeated loads from one device are correlated. With $m$ loads per device and within-device correlation $\rho$, the design effect is $1+(m-1)\rho$. At $m=10$ and $\rho$ between 0.5 and 0.9 it is 5.5 to 9.1, so 25 loads from about 3 devices are worth roughly 3 to 5 independent samples. That is why the unit is the person and why `live.mjs` counts visits (grouped by `run`), not lines.

Scores are also not probabilities. They are sums of log-odds from correlated modules (ASN class, latency and upload all encode network type). Until there are a few hundred labelled samples per class, report empirical quantiles and DET curves per stage; calibrate (isotonic or Platt) only after that.

Base rate: unlabelled traffic on a small site is almost all automated, so any flag looks precise without any skill. Unlabelled "browser" lines cannot stand in for humans. On a customer site that is mostly humans, the false-positive rate dominates the cost.

## 3. The frozen-config rule

1. Tune weights, caps, thresholds and presets on the data collected so far.
2. **Freeze.** The service records `rel = "<version>/<config hash>"` on every line; the hash covers the scoring-relevant config. Write the frozen `rel` down before the evaluation starts.
3. Evaluate only on lines whose `rel` equals the frozen value and that were collected after the freeze. Anything collected before it, or under another `rel`, is tuning data.
4. A config change after the freeze starts a new round with new data. Do not edit and re-evaluate.

A module earns weight only if its likelihood ratio, estimated on the probe and heavy stages and then re-checked on post-freeze data, holds.

## 4. Experiments, in order

### 4.1 Pipeline fix and audit
Ship the record fields (`run`, `src`, `rel`, `dec`, `price`, `label_ok`, `expired`). Run 20 scripted runs each through the mirror, the widget and the guard. Pass if each run gives exactly one line per (`src`, stage), every line joins by `run`, and unanswered challenges appear as `expired` lines. Duplicate guard evaluations are not recorded (render header).

### 4.2 Human panel
Freeze the guard config first. Primary outcome: refused or gated by the frozen config. Secondary: time to pass; the 95th percentile must stay within the design budget.

- **Recruitment:** invite codes, one per person, so each participant has provenance. Friends, or a paid crowd platform (an [INFERENCE] of about one pound per participant; not verified).
- **Quotas:** iOS and Safari; Windows; macOS; Brave and Firefox (browsers that randomise or block fingerprinting, the people most likely to be wrongly flagged); mobile, home, corporate and VPN networks; several countries. Browsers that send the Global Privacy Control signal by default (Brave, DuckDuckGo) must not be excluded by an opt-out rule in the panel, or the sample structurally misses them.
- **Unit:** the person. Several loads by one person are one observation.
- **Stage A, 60 people.** If 0 are refused, the false-refusal rate is under 5% (95% confidence); proceed to stage B. If 3 or more are refused, stop and fix the module responsible before collecting more.
- **Stage B, 300 people.** Zero refusals bounds the rate under 1%. Publish n and the bound, not "0%".

### 4.3 Bot matrix
About 6 client stacks by 5 egress points by 20 runs per cell (home, mobile hotspot, and at least three cloud providers). Report detection and the price paid per cell with confidence intervals.

- Own harness stacks (`demo/harness`): `matrix.mjs` drives the 14 browser stacks (two of them claim a phone: `playwright-phone-ua`, `playwright-phone-emulated`) plus two no-JavaScript clients through one guarded page from one egress point and writes a JSON file of cells (start/end time, outcome, what the page said). `matrix-report.mjs` joins the files into a stack by egress table, and with `--record DIR` joins each cell to the guard's record by time window (production signs only `calibrate`/`human` labels, so bots are not labelled). Cells run one at a time with a 20 s gap, which keeps the time windows unambiguous and stays under the guard's rate limit. Free egress points: the home connection, and the manual `Bot matrix` workflow (a GitHub runner, which is a datacenter address). Run one egress at a time, never two at once.
- Paid "traffic-bot" services aimed **at our own site only**, as the FP-Inconsistent authors did.
- Free third-party automation you can trigger yourself: PageSpeed, WebPageTest, Slack, WhatsApp and Discord link previews.
- A robots-disallowed honeypot link.
- Label these by a path-based tag (`/t/<label>/` mapped by nginx; the path itself is not stored).
- **No residential proxies.** Buying residential proxy traffic funds a market in which some peers are compromised or unaware hosts (Mi et al.). The relay trial below uses a proxy we run or that is run by a consenting party.

### 4.4 Is the `calibrate-*` tier usable?
Compare `calibrate-*`, `human-*` and panel distributions per module. If more than 5% of `calibrate-*` visits come from hosting networks or tool user agents, drop the tier from tuning and keep it only as an unverified convenience label. The first live data already showed Google PageSpeed and Lighthouse traffic carrying `calibrate-*` labels, which is why `live.mjs` reports `calibrate` as its own bucket and drops `test-*`.

### 4.5 Threshold choice
Draw one DET curve per stage from the probe and heavy data (Martin et al., 1997). Choose each threshold from stated costs at a **fixed human false-refusal rate**, not from the base rate of whatever traffic happened to arrive.

### 4.6 Relay trial
The only signal in the reviews aimed at headless Chrome behind a residential proxy is the gap between transport-layer RTT (which reaches the proxy exit) and application-layer RTT (which reaches the real browser). Before building anything, run: 20 loads from a phone direct, the same phone through a SOCKS proxy, and the same phone on Firefox's built-in VPN. Pass criterion: the gap separates the proxied loads from the direct ones by more than the direct-load spread. The same trial measures how often privacy relays (Apple iCloud Private Relay, Firefox VPN) put real people on CDN networks.

### 4.7 Bandwidth-pricing experiment
Proof of work is priced in CPU, but a residential-proxy operator bills per gigabyte. The heavy-stage upload therefore costs such a bot far more than the hashing does. Experiment: run the bot matrix through a consenting proxy and measure dollars per pass for the puzzle alone versus the puzzle plus the upload, and the cost to a metered mobile human of the same upload. Scale bandwidth, not extra puzzle bits, for proxy-looking clients only if the numbers justify it.

## 5. What is deliberately not built yet

| Item | Why not now | What would trigger building it |
|---|---|---|
| Edge cross-layer RTT (an edge Worker returns the transport RTT with the pings; the gap is the browser-to-proxy-exit leg) | Needs an edge deployment and only helps against proxied bots; unproven on our traffic. Does nothing against device farms or bots on their own line. | The relay trial (4.6) separates proxied from direct loads. |
| Privacy Pass (RFC 9576, 9578) and Web Bot Auth | Needs an issuer relationship and token verification. The standards are still moving; Web Bot Auth is an IETF draft. | A valid token would be the expensive-to-fake human evidence the scoring needs, so build when a real issuer or signed-agent traffic is measurable on our sites. |
| WebGL consistency (renderer string against parameters, extensions and a draw-timing test) | The renderer string is spoofable; the separating power is unmeasured. | An experiment recording extension hash, MAX parameters and a short draw timing across the harness stacks (real GPU and software renderer) shows the spoofed string separates. |
| Equihash-style puzzle (cheap to verify, expensive to find) | The present heavy puzzle is `sha256-romix`; the verifier recomputes it. Verification has not been the bottleneck, and a new primitive adds surface. | Heavy-stage verification cost becomes a limiting load (the verify semaphore refuses real traffic). |

Also not built, by decision: behavioural signals (trusted input events carry no information when a bot drives the browser through the DevTools protocol; interaction timing is recorded only until there is data) and any calibration of scores to probabilities (see section 2).

## 6. Sources

Cited by the reviews and checked by them:

- Arp et al., "Dos and Don'ts of Machine Learning in Computer Security", USENIX Security 2022: <https://www.usenix.org/system/files/sec22-arp.pdf>
- Axelsson, "The base-rate fallacy and the difficulty of intrusion detection", ACM TISSEC 3(3), 2000: <https://dl.acm.org/doi/10.1145/357830.357849>
- Hanley and Lippman-Hand, "If Nothing Goes Wrong, Is Everything All Right?", JAMA 1983 (rule of three): <https://jamanetwork.com/journals/jama/fullarticle/385438>
- Martin et al., "The DET curve in assessment of detection task performance", Eurospeech 1997: <https://www.isca-archive.org/eurospeech_1997/martin97b_eurospeech.html>
- Niculescu-Mizil and Caruana, "Predicting good probabilities with supervised learning", ICML 2005: <https://dl.acm.org/doi/10.1145/1102351.1102430>
- Cawley and Talbot, "On over-fitting in model selection and subsequent selection bias in performance evaluation", JMLR 2010: <https://jmlr.org/papers/v11/cawley10a.html>
- Li, Azad, Rahmati, Nikiforakis, "Good Bot, Bad Bot: Characterizing Automated Browsing Activity", IEEE S&P 2021: <https://amir.rahmati.com/dl/ieeesp21/aristaeus_ieeesp.pdf>
- Venugopalan et al., "FP-Inconsistent: Measurement and Analysis of Fingerprint Inconsistencies in Evasive Bot Traffic" (arXiv 2406.07647; IMC 2025): <https://arxiv.org/abs/2406.07647>, <https://dl.acm.org/doi/10.1145/3730567.3732919>
- Vastel et al., "FP-Crawlers: Studying the Resilience of Browser Fingerprinting to Block Crawlers", MADWeb 2020: <https://madweb.work/papers/2020/madweb20-vastel.pdf>
- Mi et al., "Resident Evil: Understanding Residential IP Proxy as a Dark Service", IEEE S&P 2019: <https://ieeexplore.ieee.org/document/8835239>
- Laperdrix et al., "Browser Fingerprinting: A Survey", ACM TWEB 2020: <https://dl.acm.org/doi/10.1145/3386040>
- Bursztein et al., "Picasso: Lightweight Device Class Fingerprinting for Web Clients", SPSM 2016: <https://dl.acm.org/doi/10.1145/2994459.2994467>
- Iliou et al., DTRAP 2021: <https://dl.acm.org/doi/10.1145/3447815>; dataset: <https://m4d.iti.gr/web-bot-detection-dataset> (no hardware or proof-of-work features, so of limited use here)
- Laurie and Clayton, "Proof-of-Work Proves Not to Work", WEIS 2004: <https://www.cl.cam.ac.uk/~rnc1/proofwork2.pdf>
- Ormandy, "Anubis": <https://cmpxchg8b.com/anubis.html>
- Ramesh, Winter, Korman, Ensafi, "CalcuLatency", USENIX Security 2024: <https://www.usenix.org/conference/usenixsecurity24/presentation/ramesh>
- "The Discriminative Power of Cross-layer RTTs in Fingerprinting Proxy Traffic", NDSS 2025: <https://www.ndss-symposium.org/wp-content/uploads/2025-966-paper.pdf>
- "Beyond RTT: An Adversarially Robust Two-Tiered Approach for Residential Proxy Detection", NDSS 2026: <https://www.ndss-symposium.org/ndss-paper/beyond-rtt-an-adversarially-robust-two-tiered-approach-for-residential-proxy-detection/>
- "Towards Detecting and Geolocalizing Web Scrapers with Round Trip Time Measurements", TMA 2023: <https://dl.ifip.org/db/conf/tma/tma2023/tma2023-extended-abstract-paper3.pdf>
- Laor et al., "DRAWN APART: A Device Identification Technique based on Remote GPU Fingerprinting", NDSS 2022: <https://www.ndss-symposium.org/ndss-paper/drawn-apart-a-device-identification-technique-based-on-remote-gpu-fingerprinting/>
- RFC 9576 (Privacy Pass architecture): <https://www.rfc-editor.org/rfc/rfc9576.html>; RFC 9578 (issuance protocols): <https://www.rfc-editor.org/rfc/rfc9578.html>
- IETF Web Bot Auth working group: <https://datatracker.ietf.org/wg/webbotauth/documents/>; Cloudflare, "Signed agents": <https://blog.cloudflare.com/signed-agents>
- Cloudflare transport telemetry changelog, 2026-04-01: <https://developers.cloudflare.com/changelog/post/2026-04-01-l4-transport-telemetry-fields>
- Apple iCloud Private Relay egress list: <https://mask-api.icloud.com/egress-ip-ranges.csv>
- Fastly, the proxy behind Firefox's built-in VPN: <https://www.fastly.com/blog/we-built-proxy-behind-firefoxs-new-built-in-vpn-heres-how-it-works>
- Future of Privacy Forum, survey of universal opt-out mechanisms (Global Privacy Control): <https://fpf.org/blog/survey-of-current-universal-opt-out-mechanisms>

**Unverified recollections, not relied on above.** One review listed Web Runner 2049 (Azad et al., DIMVA 2020) as verified and the other as unverified; it is left out. The reviews also mention, without checking them: Gueye et al., constraint-based geolocation (IMC 2004); Weinberg et al., "How to Catch when Proxies Lie" (IMC 2018); BeCAPTCHA-Mouse; Iqbal et al., "Fingerprinting the Fingerprinters" (S&P 2021); and whether JA4 forwarding needs Cloudflare Enterprise Bot Management. Treat all of these as unchecked.
