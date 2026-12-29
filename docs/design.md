# Detomate: design write-up

Dec 16, 2026 · @Grant Stephens

## Purpose and scope

Detomate is a portable, open source library that decides how much work a client must do before a request is accepted. It prices each page load by how automated it looks, so a clean browser pays almost nothing and an automated client pays more. A flat proof of work charges everyone the same, so a scraper with unlimited resources pays once and walks through; Detomate makes the cost scale with suspicion instead.

**Statement of intent.** No signal here is foolproof, and a determined attacker can get around any of them. The design makes every request cost more and makes the cheapest route past it as expensive as possible. It does not promise to block all bots and it does not prove a client is human. This should be said plainly in the project's own documentation.

**In scope**

- Decisions per page load only. There is no cross-request history and no session scoring.
- Bot detection is primary. Proxy detection is secondary and reported separately.
- Output is scores with reasons, never a verdict. The site owner decides what each band does.
- Many weak signals combined, each one a switchable module.
- Stores nothing about the visitor once the check is done.
- Works directly on an origin server or behind a CDN.

**Not in scope for now**

- Session or navigation-sequence scoring.
- Behavioural biometrics such as mouse dynamics.
- Any permanent per-visitor record.

Working name: Detomate, short for de-automate.

## Scores and the single dial

Every check returns three values, each from 0 to 1 and each with the list of signals that moved it.

| Score | Meaning | Mostly fed by |
| --- | --- | --- |
| Bot | How bot-like the client looks | Hardware probes, hash rate against the claimed device, TLS fingerprint against user agent, hidden-URL timing, clock behaviour, resource-fetch coherence |
| Proxy | How proxy-like the connection looks | Cross-layer RTT gap, geolocation and ASN checks, UDP-versus-TCP comparison |
| Automation | The default dial: bot score adjusted by proxy context | Derived from the other two |

Bot and proxy are kept separate because they are different facts. Plenty of humans use corporate VPNs, privacy VPNs or iCloud Private Relay, and plenty of bots connect directly from a residential line. A site that only cares about VPNs can threshold on the proxy score alone. A site that does not care about proxies can threshold on the bot score alone. The timezone mismatch feeds both.

**How the combination works.** The proxy score acts as context for the bot score rather than being added on top. A proxy alone does not count against a visitor. It matters when the bot score is also elevated, or when the proxy points to a datacenter. A human on a VPN shows an RTT gap but a normal browser fingerprint; a bot on a residential proxy shows both.

Under the hood each signal is evidence that multiplies the odds, as in a naive Bayes filter. Each module contributes a bounded strength, the strengths are summed per score, and the total is squashed into 0 to 1. The exact formula for how proxy context adjusts the bot score is not chosen yet (see open questions).

**What the site owner configures**

- One threshold on the automation score, given as a number or a preset word (relaxed, balanced, strict). Presets move only the threshold. They never switch modules on or off.
- Which modules are off, record only, or on, set separately (see Signal modules).
- Optionally a separate block line above the price curve (see Funnel and gates).

**Readout for tuning.** The library reports what share of recent visitors landed in each stage, from a running count with no per-client history. An owner who sees a third of visitors getting the heavy puzzle knows the threshold is too tight.

**Benchmark targets for choosing default weights.** About 1 in 100 real humans reaching the heavy stage. About 1 in 10,000 real humans reaching the top zone where a gate is applied. A human reaching the heavy stage waits a few seconds and still gets in, so the second number is the one that costs a site real users.

## Signal modules

Every signal is a module with the same small shape, so any can be switched on or off and anyone can add one.

**Per-module setting**

- **Off:** never runs, costs nothing.
- **Record only:** runs and appears in the reasons, but carries zero weight. Every new signal ships this way until it has been measured on real traffic; the built-in ones that have been are on by default.
- **On:** runs and counts.

**Requirements.** A module declares what it needs, such as client script, a UDP endpoint, or edge headers. If a requirement is not met the module quietly turns itself off and the reasons list says why.

**Defaults.** On out of the box: the cheap, low-risk signals (clock checks, hash rate against claimed device, resource-fetch coherence). Off until someone opts in: the UDP check, the speed test, and anything that fingerprints more than it needs to.

**Silence.** Absence does not have one meaning for every module, so each module declares what its silence means: ignore it, mild evidence, or strong evidence. "I could not ask" (for example no UDP endpoint exists) is always ignored. "I asked and got nothing" follows the module's own setting. A client told to run the script that never reports back is suspicious on its own. A missing edge header is not.

**Bounded contribution.** Each module's strength is capped, so one noisy signal can never push a score over the threshold alone. Several modules must agree. This is the main lesson from the botstop write-up, where single signals that looked perfect in the lab misfired on real customers.

### Bot signals

| Signal | What it measures | Needs | Notes |
| --- | --- | --- | --- |
| Hash rate vs claimed device | Small puzzle solve rate compared with the device the user agent claims; solve time minus RTT gives compute time | Client script | A claimed phone that solves like a server is the tell. Spread is wide: one write-up reports a puzzle taking 10 ms on a developer laptop and 200 to 400 ms on a budget Android phone, so use wide bands |
| Clock and timezone checks | Client wall clock vs performance clock deltas; client timestamps vs server observations across the requests of one load; timezone vs IP geolocation (also feeds proxy) | Client script | Never trust the client clock, only its consistency. Browsers coarsen timers, so nanosecond or suspiciously round values are themselves a tell |
| Hidden-URL timing | Script fires a request to an unguessable per-load URL; server measures gap from HTML served to that request, and checks it carries script-initiated headers | Client script | Missing request is a strong bot signal. No-script variant: a hidden image or stylesheet link only a rendering browser would fetch |
| Resource-fetch coherence | Whether CSS, scripts, fonts, images and the favicon arrive in a browser-like pattern in the seconds after the HTML | None | Works without JavaScript. Catches plain HTTP-library scrapers only; headless Chrome fetches everything. The score exists only after the page is sent, so it prices the next step rather than gating the first response |
| TLS and HTTP/2 fingerprint vs user agent | JA4 and HTTP/2 settings against what the claimed browser sends | Direct socket or edge header | Proper scrapers mimic this, so weight is modest |
| Hardware probes | Shader timing against a CPU loop run just before; cache pointer-chase (96 KB L1); NaN sign bit (x86 vs ARM) | Client script | About 50 ms of main thread. Judge the claim (renderer string, user agent), never a fixed threshold. Skip touch devices. Probes cross-check each other |
| Automation tells | Behaviours of DevTools-driven Chrome, for example eval errors with empty source URL, missing favicon fetch in headless | Client script | Ship at zero weight first and score only those that hold on real traffic |
| Throughput and jitter vs claimed network | Upload speed, jitter, parallel connections, compared with the claimed device and network class | Client script | Heavy stage only. Upload is the better probe, since home upload is slow and datacenter upload is symmetric |
| GPU render timing | Timing distribution of a GPU probe; software-rendered bots reported about five times slower | Client script | Source paper not yet read; evaluate before adopting |

### Proxy signals

| Signal | What it measures | Needs | Notes |
| --- | --- | --- | --- |
| Cross-layer RTT gap | Application-layer round trip (WebSocket or script fetch pings) against the TCP handshake RTT | Direct socket or edge-supplied RTT, plus client script | Take the minimum of many pings, put a nonce in each, accumulate evidence with a sequential test. Invisible when the proxy is near the server or behind a CDN. Beatable by a proxy that schedules its handshake, so never weight it heavily alone |
| ASN, geolocation, reverse DNS | Hosting or datacenter ranges, PTR names, IP location against browser timezone | None | Cheap and passive. Corporate VPNs and travellers cause false positives |
| UDP vs TCP path | Public IP seen over WebRTC STUN or QUIC against the TCP source IP; UDP RTT against TCP RTT | UDP endpoint, client script | Off by default. No published evaluation found. Missing UDP must stay neutral, since many networks block it. Compare public IP only and discard any local address |
| TTL vs claimed OS | Initial TTL family against the claimed operating system | Packet-level collector or edge header | Cheap to fake, low priority |

## Module and core interface

The core never looks inside a module. It collects module results, sums their strengths per score, and squashes each total to 0 to 1. The proxy total then adjusts the bot total to give the automation score.

**Two kinds of module behind one interface**

- **Native modules** are Rust, compiled into the core. All built-in signals are native, for speed. Native modules are not loadable at runtime.
- **Custom modules** are WASM components the core loads at startup. They are sandboxed: they see only what the core hands them and cannot open sockets or read files. A custom module that needs a network call asks the core to make it. A site can load a module from a stranger without trusting it with the server.

The core does not care which kind it calls. A native module can later be swapped for a WASM one or the reverse.

**Message format: MessagePack.** Modules receive their collected values as one MessagePack map and return their result as another. Protocol Buffers were rejected as too much overhead (schema and build step) for tiny payloads. Cap'n Proto and FlatBuffers were rejected because zero-copy only pays off with large messages. Expected sizes are a few hundred bytes to about 2 KB in and under 200 bytes out per module, so a few kilobytes per page load even with ten modules.

- Field names are short and fixed.
- Messages are versioned so the format can grow without breaking older custom modules.
- The core rejects malformed results.
- WASM calls cost a little, so a module called on every request should do its work in one call.

**Module result**

| Field | Meaning |
| --- | --- |
| value | What the module measured |
| direction | Toward bot-like or human-like, and which score it feeds: bot or proxy |
| strength | How much the evidence is worth. Bounded by a cap. Zero in record-only mode |
| reason | Short text shown in the reasons list |

A module may also return "no opinion", which is different from "looks human". Whether silence counts as evidence follows the module's declared setting (see Signal modules).

**Module declaration.** Name, version, needs (client script, UDP endpoint, edge headers), which score it feeds, what its silence means, and default strength. An owner can override any module's strength and mode in config.

**Plug points**

1. **Signal modules**, as above.
2. **Gates**, as below. A gate runs at the end of the funnel. It is told the score and reasons and returns one of: let in, send somewhere, or refuse. It declares its cost (from free, like a redirect, to expensive, like a text message). It may carry an optional flag saying whether it has a non-visual route; the library never blocks on it, but the startup report lists configured gates that lack one. The library hands the gate a signed token with the score and reasons, and issues the normal signed pass note when the client passes.
3. **Storage** for challenge replay records and the deployment secret. In-memory by default, with options such as Redis or a database for multi-server setups. Proposed, not discussed in detail.
4. **Scorer.** The default is the weighted-evidence combination. A swappable scorer (signals and module settings in, three scores with reasons out) was proposed so a site could use a trained model; the user did not confirm it. Treat it as optional.

## Funnel and gates

Three stages. Cheap probes run on everyone and a client only moves up when the running automation score looks off. The score is checked against the owner's thresholds at the end of every stage. A client leaves the funnel as soon as its score is below the low threshold, and never moves backwards.

1. **Stage 1: passive.** Uses only what the server sees for free: ASN class, TLS fingerprint against user agent, TCP RTT, TTL, headers, and the server-side half of the no-script signals (resource-fetch coherence, hidden image). No client work. (As built, with the default settings no first score is low enough to stop here: every visitor without a pass goes on.)
2. **Stage 2: cheap active probe plus small proof of work, in one round trip.** The script runs the clock and timezone checks, hidden-URL timing, a few latency pings for jitter and the first hardware probes. The small puzzle runs alongside. It is also a measurement: hash rate against the claimed device feeds the bot score, and solve time minus RTT gives compute time. Costs the client a few hundred milliseconds.
3. **Stage 3: heavy.** Only for clients still above the high threshold. A larger puzzle of a different kind from stage 2 (ideally memory-hard, so a farm that solved the small one cheaply gets no head start), with difficulty set from the hash rate stage 2 measured. A claimed phone that hashed like a server gets a much bigger puzzle. It runs together with the upload and throughput test under one shared deadline, so the wait is the longer of the two and a client cannot do them one after the other without it showing in the total. Hashing eats CPU and upload eats network, so they overlap. On a weak device the hash can starve the upload, so score the upload against a baseline from stage 2 or run the hash in a worker.

**Entry rule.** Stage 1 produces a running score and each stage has an entry threshold on it. Below the low threshold: let through with no puzzle or script (as built, a first score is never below 0.5 with the default settings, so this does not happen). Between low and high: stage 2. Above high: go to a gate. If stage 1 can see little (for example behind a CDN with no edge headers), the score starts in the middle, so missing information means a quick cheap probe rather than a free pass.

**Gates.** The top of the funnel is a pluggable gate. Nobody is blocked outright by default design; the owner supplies a gate that redirects to an email check, a two-factor prompt, a traditional captcha, or any URL, and the library only needs to know whether the client came back having passed. Refusing is the default gate when none is supplied.

- **Two independent levers.** The price curve (the score sets how expensive the work is) and an optional block line above it. A bot that happily pays simply pays. The block line is the tool for bots that do not care about price, and it can be switched off for a site that only wants to charge.
- **Cost-aware reach.** Each gate declares what it costs. Cheap gates can be reached early: a client that is obviously automated after stage 1 may go straight to a free gate. Expensive gates (SMS, email that costs money) are reached only after the heavy stage, so the cheap stages filter first. By default some stage-2 evidence is required before skipping to a gate on passive signals alone, because passive signals are the easiest to get wrong; owners can lower this.
- **A block needs strong evidence on its own.** Examples: no answer at all, or a solution that is impossibly fast. A high score alone should not lock out a real person.

**Output.** The three scores with reasons, plus a signed pass note with an expiry (see Pass note and privacy).

## Deployment

**Two network modes, one switch.** The scoring layer never knows which mode it is in. It receives a signals object where each field is present or absent.

- **Direct mode:** the library sits on the origin and measures network signals itself: TCP handshake RTT, TTL, client address.
- **CDN mode:** one config switch tells it to read the same signals from headers the CDN supplies. Behind a CDN the origin sees only the edge node, so RTT, TTL and passive OS fingerprinting describe the CDN-to-origin link and are useless for the client, and the TLS ClientHello terminates at the CDN.

Two safeguards in CDN mode: a trusted-proxy list, so headers are believed only when the request arrives from the CDN's own address ranges; and signing by the CDN adapter, so someone who finds the origin address cannot forge a round trip or fingerprint. Signals that cannot be obtained are absent, and absence follows each module's silence rule rather than counting as suspicious.

Edge compute (for example Fastly Compute or Cloudflare Workers) sits on the real client connection and can measure true RTT, then pass a signed result to the origin. Cloudflare already exposes JA4 and a per-request bot score. In CDN mode the upload test must be a real pass-through or measured at the edge, and some CDNs terminate QUIC at the edge, so UDP signals may need an adapter or edge component.

**Two integration forms, both built from the start.** They share one core and produce the same pass note, verified with the same call, so an owner can run the widget on forms and the interstitial site-wide without changing backend code.

- **Widget:** a script tag and a div, usually on a form. The check runs inside it and writes the signed pass note into a hidden form field; the site's backend verifies the field on submit with one library call. Easiest to adopt and fits where spam and sign-ups happen.
- **Interstitial:** the proxy or middleware intercepts the request, serves a challenge page, and on success sets the pass note as a cookie and redirects to the original page. Protects whole pages from scrapers.

**Two packaging forms, both supported.**

- **Rust core as a shared object** with a small C interface, and thin wrappers per language (for example a Go middleware wrapping the shared object). The same core can compile to WASM for the browser half. Keep the interface plain: a handle, MessagePack in and out, no callbacks, no shared memory beyond the handle.
- **Standalone service** (sidecar or forward-auth endpoint). The proxy asks it about each request and it answers allow, challenge or block. Works for any language with no porting and is the natural home for edge signals.

Cost of the wrapper route: cgo-style wrappers need a C toolchain and prebuilt binaries per platform, which makes small sites' lives harder. The service form avoids that and is the zero-install route.

## Client script, no-JavaScript path and accessibility

**Client script.** It loads on every page that uses the check, so it must be small: a few tens of kilobytes at most. Stage 1 runs on the server alone, so most visitors download only a tiny loader that says whether anything more is needed. The heavy parts, such as hashing, are a WASM file fetched only when a client reaches stage 2. Probe loops must run until a fixed time has passed rather than for a fixed count, because browsers coarsen timers. Total main-thread budget for the hardware probes is about 50 ms per load.

**When JavaScript is off or blocked.** Everything stage 1 uses runs server-side with no script: ASN class, TLS fingerprint against user agent, TCP RTT, TTL, headers. Resource-fetch coherence works too, and the hidden-URL idea has a no-script form (a hidden image or stylesheet only a rendering browser fetches). What is lost is anything the client must compute: clock and timezone checks, hardware probes, hash rate, the proofs of work, and the speed test.

So a no-script client gets a partial score, not an automatic gate.

- A clean passive score and normal resource fetching: let through at a low trust level, or send to a cheap gate.
- Already looks automated: gate with no puzzle.
- The score of a no-script client is capped so it can never look as clean as a fully measured browser.
- The owner chooses the gate. Plenty of real people block scripts, so an owner who cares about them should pick a free, easy gate. The library warns at startup if only an expensive gate is configured, since costly gates normally require proof of work first and a no-script client cannot do it.

**Accessibility.** The puzzle runs invisibly in the background, so screen reader users never see it. The risk is the gate. Gates shipped with the library must have a non-visual route. For third-party gates this is only documentation and an optional flag in the gate interface; the library does not enforce it and the startup report simply shows which configured gates lack one.

## Pass note, challenges and privacy

**Rule: the library stores nothing about the visitor once the check is done.** This is partly for GDPR and partly good design. Whether the design strictly satisfies GDPR is a legal question that depends on how a site uses the output; have a lawyer review it.

**Challenges.** A challenge is a signed blob carrying its own expiry. The time to live is 5 minutes, long enough for a heavy puzzle and upload test on a slow phone. After expiry it is rejected on the signature alone and forgotten.

**Replay protection.** The only server-side memory is a record of challenges already answered in the last 5 minutes, kept as hashes of the challenge with no visitor data, and deleted at expiry. An attacker who replays an answer has at most five minutes, and the answer is good only for the one challenge it was tied to.

**Pass note.** A signed JWT-style note that says only "this client passed before". It is not a credential and does not let anyone through by itself.

- Claims: score band from the last pass, issue time, expiry, a hardware-class hash and a network hash. No identifier of the visitor.
- Expiry has no fixed lifetime. The owner can set it from weeks to months.
- On the next visit a valid note admits the client without any check: it skips every stage until it expires. What limits a stolen or copied note is its binding and its budget, not a re-challenge. The note carries keyed hashes of the browser class (device class and OS from the user agent) and of the client's ASN, and a request whose browser class or network differs is evaluated from scratch as if it had no note. Each note also has a use budget (300 acceptances by default, counted by the service until the note expires), after which the visitor is challenged again. Neither limit identifies a person, and a bot on the same browser class and network can still replay a note it earned; the note is an admission cookie, not a credential.
- The app's final check is one call that verifies the note.

**Binding the note.** Not by IP address, since people move between wifi, mobile and VPNs. The note carries two keyed hashes. One covers the browser class: today the device class and operating system the user agent claims, kept coarse so that a browser update does not make a real person lose their note and so many machines share each hash; hardware probes (CPU family, cache class, a banded shader time) can refine it later. The other covers the client's network, its ASN, which is stable across a person's day on one connection and changes when they move to another; a request from a different ASN is checked from scratch. An address inside the same ASN does not change the hash.

**Per-deployment secret.** Each deployment generates a random secret at first start and salts the hash with it, so hashes are meaningless between deployments and cannot be linked across sites. The secret is stored by the deployment, not baked into the library. In a multi-server setup all servers share the same secret, which belongs with the pluggable storage. Rotating the secret invalidates every note at once; everyone just starts at normal entry cost. That is the owner's emergency reset.

**Collection rule for probes.** Keep only what the one page load needs: for example a shader time, a cache ratio, a class label such as ARM or x86. Never store the raw renderer string or any identifier that picks out one machine within its class. The reasons list is returned to the site and not kept by the library. The single exception is development record mode (see Rollout and testing), which is off by default and clearly marked as a training-data tool.

## Evasion and honest limits

Assume the attacker has read this whole document. No signal is safe once it is targeted. The design relies on combining many signals and on cost, and the project should say so.

| What the attacker does | Which signals fall | What still holds |
| --- | --- | --- |
| Fix self-reported attributes with a stealth tool (user agent, renderer string, timezone) | Anything where the browser reports itself and the page believes it | Signals that measure the machine rather than ask it |
| Schedule or buffer the proxy handshake to hide the RTT gap | Cross-layer RTT. A published attack cut a strong classifier's recall from 99% to 8% | Hardware, throughput and timing signals; RTT stays useful against lazy proxies only |
| Hook the clock and typed arrays, or patch the browser in C++ | Hardware probes | The cheapest route past the probes is to run on the hardware being claimed, so they raise the price rather than close the door |
| Run a farm of real browsers on cheap hardware over residential proxies, clean on every signal | Every probe passes | Cost only: proof of work and the throughput test make each request pay in compute and bandwidth, and residential proxies are metered per gigabyte |
| Simply solve the puzzle | Proof of work as a gate | The price still scales with how bot-like the client looked, and a gate can follow |

**Base rates.** If bots are a small share of traffic, even a low false-positive rate means a noticeable share of flagged clients are humans. A server-side study at a 0.2% false-positive rate saw precision fall to about 71% when relayed traffic was half a percent of the total. This is why a flag buys only a harder puzzle and why blocks need strong evidence on their own.

**Lab results mislead.** The botstop write-up's first version of the hardware probes flagged 29% of paying customers' page views and a fixed shader limit flagged sixteen real machines. Real human traffic must drive the defaults, not only bot suites.

**Proof-of-work economics are disputed.** Critics argue a well-funded attacker barely notices the cost, and Codeberg reported that many AI scraper bots had learned to solve Anubis challenges. OWASP's bot-management guidance says proof of work raises automation cost but does not establish that a client is human. Detomate's answer is to scale the price by evidence rather than charge everyone the same, and to pair proof of work with signals that are costly to fake together.

## Rollout and testing

Default weights come from measurement, not guesses. Nothing ships scored until it has been counted on real traffic.

1. **Phase 1: demo site in record mode.** Run real and simulated traffic through a proof-of-concept demo site. Every signal is logged with its raw value and carries no weight. Simulated bots come from public automation test suites, so ground truth is known.
2. **Phase 2: default weights.** Derive defaults from the data, from human traffic as well as bots, aiming at the benchmark targets (about 1 in 100 humans to the heavy stage, about 1 in 10,000 to the top gate).
3. **Phase 3: live site, still in record mode.** The demo has few real users and a skewed audience, so the live site is where false positives appear.
4. **Phase 4: turn signals on one at a time,** weakest evidence last, tuning as data arrives.

**Record mode** is a development tool only: a temporary dump of raw per-load signal values, with a label where known, used as training data. It is not a shipped feature, is off by default, and is the one exception to the store-nothing rule.

**Bot ground truth.** No standard labelled dataset exists that holds both humans and bots for this kind of signal; two recent papers say so themselves. Useful public test suites cover the automation side: a browsers benchmark on GitHub that tests automation engines against commercial anti-bot systems, the rebrowser bot detector (Puppeteer and Playwright leaks), and the Web Scraping Club stealth benchmark. The Web Bot Detection Dataset has logs and mouse movement, which does not match the timing and hardware signals. Human traffic must be the project's own.

**Versioning.** Version every verdict. In the botstop experience, changing the rules changed 46% of verdicts, so tuning needs to be traceable.

**Correctness testing**

- A conformance suite of fixed inputs and expected outputs that every wrapper and module must pass, so a Go and a Python wrapper provably give the same score for the same signals. It also lets authors of custom WASM modules check theirs.
- A small set of known bots run against each release using the public suites above, so a release that stops catching a stealth stack it used to catch is seen before shipping.

**Suggested scope for the first build (proposed, not confirmed).** The Rust core, the passive stage, the small proof of work, and a handful of cheap signals such as the clock checks and resource-fetch coherence. The heavy stage, the throughput test and the UDP check can wait.

## Prior art and literature

Nothing found combines these signals as inputs to an adaptive proof-of-work price. The research shows the pieces separately, mostly as proxy detection, and the open source projects mostly run plain or lightly adaptive proof of work. The search was shallow and mostly from snippets; the first job for the implementation plan is to read the closest projects properly and check what they already cover.

**Existing projects**

| Project | What it is | Relevance |
| --- | --- | --- |
| [ALTCHA](https://altcha.org/open-source-captcha/) | Self-hosted proof-of-work captcha, MIT, with official server libraries for many languages; adaptive protection is in paid tiers | The portable-library model |
| [Cap](https://github.com/tiagozip/cap) | Self-hosted proof-of-work plus instrumentation challenges, Apache 2.0, Docker | Closest on instrumentation; check its signal list |
| [mCaptcha](https://cacm.acm.org/?p=760447) | Variable-difficulty proof of work; pre-1.0 and slow-moving | Origin of the variable-difficulty idea |
| [Anubis](https://github.com/techarohq/anubis) | Reverse-proxy proof-of-work wall for AI scrapers, in Go, with weighted rules that raise difficulty | Proxy-level model, policy weights |
| [FCaptcha](https://github.com/WebDecoy/FCaptcha/wiki) | Open source; combines proof of work with environmental and interaction evidence and exposes every scored reason; Go, Python, Node SDKs | Probably the closest existing project; read first |
| [Prosopo](https://prosopo.io/products/bot-protection/) | Open at the base; JA4, DNS resolver observation, residential-proxy classification, adaptive challenges | Edge and TLS signals; ML scoring layer is commercial |
| Private Captcha, Friendly Captcha, Cloudflare Turnstile | Self-hostable PoW, managed PoW, and closed behavioural scoring respectively | Context |

**Research and write-ups**

- **CalcuLatency** (USENIX Security 2024): cross-layer latency to detect proxy-enabled abuse; WebSocket pings, nonces, minimum of many samples; authors suggest deploying it as part of a captcha. [Paper](https://usenix.org/system/files/usenixsecurity24-ramesh.pdf)
- **Cross-layer RTT difference, NDSS 2025:** sequential hypothesis test that accumulates evidence; weak per connection, much stronger per site visit. No URL recorded.
- **Beyond RTT, NDSS 2026:** shows an RTT-based detector can be defeated by scheduling the handshake; uses traffic correlation that needs an ISP vantage. No URL recorded.
- **SNITCH** (MADWeb 2025): IP geolocation plus landmarks plus delay measurements for active VPN detection. [Paper](https://ndss-symposium.org/wp-content/uploads/madweb25-8.pdf)
- **Active geolocation of VPN servers** (IMC 2018): ping-time multilateration shows advertised locations can lie. [Paper](https://www.cs.umd.edu/class/fall2022/cmsc614/papers/proxies-lie.pdf)
- **JA4 and TLS fingerprinting:** used by Auth0 and in recent bot-detection papers such as [When Handshakes Tell the Truth](https://arxiv.org/html/2602.09606). OWASP's [bot management cheat sheet](https://cheatsheetseries.owasp.org/cheatsheets/Bot_Management_and_Anti-Automation_Cheat_Sheet) lists JA4 and HTTP/2 fingerprints at the edge layer.
- **botstop write-up on timing side channels and hardware probes:** source of the shader, cache and NaN probes and of the zero-weight and false-positive lessons. No URL recorded.
- **Picasso** (Google): device-class fingerprint with a hardware-bound proof of work. Seen as a title only.
- **GPU render timing, 2026 arXiv:** not read; the fetch was rate-limited.
- **Doran and Gokhale** on web-robot detection from resource request patterns: basis for resource-fetch coherence.
- **UDP vs TCP comparison:** no academic paper found; exists only as WebRTC leak tests and QUIC tooling. Treat as unproven.

## Licence, name and open questions

**Licence.** AGPL for the core, with a written exception stating that plugins, wrappers and separate modules that talk to the core through its interface are not covered. The AGPL is chosen because the library runs behind websites, so a company running a modified core as a hosted service must share its changes; the exception lets custom modules and language wrappers stay private. Custom WASM modules are separate programs either way. A custom exception is easy to get subtly wrong and whether a plugin is a separate work is arguable, so the wording needs a lawyer. Many companies avoid the AGPL, which may limit adoption; the MPL (file-level) was the lighter alternative considered.

**Name.** Detomate, spelled D-E-T-O-M-A-T-E, a blend of de-automate. Searches found no software under that name, but registry availability is unconfirmed. Check with `npm view detomate`, `cargo search detomate`, PyPI, GitHub and a domain lookup, then claim names. It sounds close to "detonate" when spoken. For now the project lives under the author's own GitHub account, not an organisation. "UnBot" was rejected because several small projects, an npm CLI and an agent tool with its own domain already use it.

**Open questions for the implementation plan**

1. The formula for how proxy context adjusts the bot score.
2. Default weights and strength caps for every signal, from record-mode data.
3. How much client script can be shared between the browser build and the Rust core compiled to WASM.
4. Whether the scorer is a plug point, and the storage interface for challenges and the deployment secret.
5. Exact concrete rule for resource-fetch coherence, and the time window after the HTML.
6. The GPU render timing paper and the Picasso paper, neither read in full.
7. What FCaptcha and Cap already cover, to avoid rebuilding it.
8. Time budget per stage, and how signal updates ship as browsers change.
9. The exact hardware features and bucket sizes in the pass-note hash.
10. Whether stage 1 may skip straight to a free gate on passive signals alone, and the default for how much stage-2 evidence is required first.

**Suggested first steps for the implementation plan**

- Read FCaptcha and Cap in detail and tabulate which of these signals each already covers.
- Define the MessagePack module message and the conformance suite before writing modules.
- Build the Rust core with the passive stage, the small puzzle, record mode and a handful of cheap native modules, then the widget and the service form.
- Stand up the demo site in record mode and run public bot suites through it.
