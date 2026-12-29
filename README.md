# Detomate

**Bot detection that charges by how automated a visit looks.** Open source ([AGPL-3.0](LICENSE) with a [plugin exception](LICENSE-EXCEPTION.md)), self-hosted, tuned on real visits.

Detomate decides how much work a client must do before a request is accepted. A flat proof of work charges everyone the same, so a scraper with plenty of resources pays once and walks through. Detomate makes the cost follow suspicion: a clean-looking browser pays almost nothing, and a client that looks automated pays more, or is refused. Every score comes with its reasons; the site owner decides what each band does.

The name is *de-automate* run together: Detomate takes the advantage out of automating requests by making automation cost more.

- **Site, docs and live test page:** <https://detomate.hub13.xyz> (try the blocking at [/block-test/](https://detomate.hub13.xyz/block-test/))
- **How it works:** <https://detomate.hub13.xyz/how-it-works/>
- **Quickstart:** <https://detomate.hub13.xyz/docs/quickstart/>

## Add it to your site

Paste this into your coding agent:

```text
Add Detomate bot protection to my site. Read https://detomate.hub13.xyz/agents.md and follow it.
```

Or follow [the same instructions](https://detomate.hub13.xyz/agents.md) yourself: the published image, three small files and a form widget that blocks what fails the check.

## Status

Early. The Rust core, the small and heavy proof-of-work puzzles, the standalone service, the browser client and thirteen signal modules are built and tested. Thresholds and weights are not final: all modules but the upload test count by default, and a new one starts in record mode (measures, carries no weight) until it has been counted on real traffic. The [roadmap](https://detomate.hub13.xyz/roadmap/) and [field notes](https://detomate.hub13.xyz/field-notes/) say what is measured, what is not and what did not work.

No signal is foolproof, and a determined attacker can get round any of them. Detomate aims to make each request cost more and the cheapest route past it as expensive as possible. It does not prove a client is human.

## What is in this repository

| Path | What |
|---|---|
| `crates/` | The Rust workspace: protocol types, scoring core, tokens, proof of work, the signal modules and the standalone service |
| `client/` | The browser client (WebAssembly solver, loader, widget) and its tests |
| `site/` | The documentation and marketing site, as a static generator with a hardened nginx config |
| `deploy/` | Example Docker Compose file and service configuration |
| `docs/contracts/` | The normative specifications the code is written against |
| `docs/plan.md`, `docs/methodology.md` | Running notes: what was measured, and how to judge the results |
| `demo/` | Test harnesses: bot matrix, live-record analysis, delay proxies |
| `conformance/` | Fixtures that pin the wire formats and puzzle outputs |

## Run it

```sh
bash client/build.sh                          # the browser client -> client/dist/ (needs wasm-pack, brotli, zstd)
cargo build --release -p detomate-service     # the service -> target/release/detomate-service
./target/release/detomate-service --print-default-config > detomate.toml
```

The full set-up (behind nginx or Caddy, the widget on a form, Cloudflare) is in the [quickstart](https://detomate.hub13.xyz/docs/quickstart/) and [deployment guide](https://detomate.hub13.xyz/docs/deployment/). Container images are published to `ghcr.io/grantstephens/detomate` and `ghcr.io/grantstephens/detomate-site`.

## Try a rule change before you ship it

In record mode each line holds the inputs of an evaluation, not only the verdict, so the engine can be run again over your own past traffic under different rules:

```sh
./target/release/detomate-service replay --config detomate.toml \
  --set engine.modules.gl_signature.w=1.2 --set engine.modules.gl_signature.cap=1.8 record/
```

It reports how many visits would pass, be refused or be asked for more, before and after, split by network class (and by the labels and outcomes you reported), then lists who changes and why. `--base other.toml` compares two files, and with neither `--set` nor `--base` the comparison is with what the record says happened, which shows what a new release would do to old traffic. It only reads, and the same configuration and version reproduce the recorded scores.

The outcomes are what the rules decide: a record-only instance or a shadow site lets everyone in whatever they say. A replay cannot know more than was recorded: a visit that was let through early has no later measurements, and network classes are not looked up again. Record mode stores what it measures (see [Privacy](#privacy)), so turn it on for as long as you need the evidence.

## Licence

[GNU Affero General Public License v3.0 only](LICENSE), with the additional permission in [LICENSE-EXCEPTION.md](LICENSE-EXCEPTION.md). You can run Detomate unmodified for your own site without publishing anything. If you modify it and let other people use your version over a network, the AGPL asks you to offer them your source. Plugins, wrappers and separate modules that talk to Detomate only through its published interface can be under any licence, closed ones included; the exception's text has not been reviewed by a lawyer. This is a summary, not legal advice; read the licence and the exception.

## Privacy

The service stores nothing about visitors by default. The record mode that the project's own site uses to collect calibration data is off unless you turn it on, and the [data page](https://detomate.hub13.xyz/data/) lists every field it keeps.

## Help tune it

The thresholds and weights are set from measurements, and real people on real devices are what is scarce. If you have a minute, open <https://detomate.hub13.xyz/calibrate/> and press the button: a 40-second slide show runs by itself and labels your visits as a person on your device. It is skipped if you opted out or your browser sends Global Privacy Control (it ignores Do Not Track), and your IP address is never stored.

## Contact

<hello@hub13.xyz>
