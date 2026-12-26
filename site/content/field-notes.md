---
title: Field notes
seo_title: "Detomate field notes: what the measurements show"
description: "What the measurements have shown so far, dated and with their caveats: human and bot datapoints, what did not work and why."
section: project
order: 1
---

# Field notes

What we have measured so far, as of December 2026. These are early results from small samples, mostly from one person's devices and one bot harness. None of them is a detection rate, and the numbers will change. Where something turned out wrong, it says so.

<aside class="invite" data-calibrate-invite data-nosnippet hidden aria-label="Help tune Detomate">

**Help tune Detomate in about 40 seconds.** We need real visits from real people on all kinds of phones, computers and networks, and we have very few. Press one button and a short slide show runs by itself. It labels your visits as a person on your device, so the data has ground truth, and your IP address is never stored.

<a class="btn primary" href="/calibrate/">Take part</a> <button type="button" data-invite-dismiss>Not now</button>

</aside>

## The setup

The bot side comes from a harness that runs eight browser stacks (Playwright, Puppeteer, stealth variants, Rebrowser, Patchright) and nine plain HTTP bots against a demo in record mode. The human side is a handful of real sessions on desktop and Android phones, over home wifi, mobile data and a VPN. Early runs were from loopback, so they carried no network evidence.

## What the first bot runs showed

282 record lines, 17 scenarios, loopback only.

- Stock and stealth automation was indistinguishable from the machine's own browser on every module then built. Clocks were consistent, the hidden request was script-initiated and the hash rate fitted. A native solver that pays the puzzle passes it.
- With all modules switched on at default weights nothing reached the top band under any preset. Every bot landed in the probe band. The cost layer is what bites, as the design expected.
- The desktop hash-rate band was wrong: real hardware measured 0.7 to 1.4 million hashes per second in the browser solver against a guessed lower edge of 1.0. It was recalibrated to about 0.2 million. After that fix, stock headless Playwright and Puppeteer were flagged; stealth stacks and a spoofed user agent still looked human on every module.

## First human sessions

Four loads, then 25 probe loads once more had been collected. Four loads is far too few for any rate.

- Every human load read human on every module that had an opinion.
- One desktop load got a "no answer" from the hidden-request check because the hidden hit and the answer travel on different connections and can arrive in either order. The service now waits up to a second for the hit.
- The address classifier made mistakes. A UK residential ISP was read as a business. A UK address announced by an Austrian-registered network was given the wrong country, because the free ASN data gives the network's registration country, not the address's. We layered country data, PeeringDB types and published prefix lists to fix it. Small ISPs still fall through to a keyword guess.
- Of the loads away from home networks, most reported the same foreign timezone matching their VPN exit, so the timezone check stayed silent for them. A "mobile" network in that country gave human credit to a VPN exit.

## From a hosting address

With the bot suite posing as an Amazon address, every bot's automation score rose by about 0.11. By design the proxy evidence only reaches the automation score in proportion to existing bot evidence. A human on a VPN or hosting exit (median 0.522) was indistinguishable from a stealth bot on that address (0.527). The score cannot separate them. Raising the price can, and that is the lever we use.

## What did not work, and why

**The stage-2 hash rate is noisy.** The short solve includes worker start-up and under-reads on phones. Across 40 browser loads the heavy rate was steady at 1.8 to 3.1 million per second while the probe read 0.6 to 1.7. On four Android loads the stage-2 rate was 4.6 to 14.3 times below the heavy rate, and two honest phones were flagged. As a result:

- the heavy-versus-probe check is now human-evidence only;
- the stage-2 hash-rate check no longer accuses below its band, only above it;
- heavy difficulty is sized from the larger of the stage-2 rate and a device-class floor.

The heavy rate itself held steady across desktop and phones. Phone heavy solves ran 1.3 to 2.5 million per second. How long a phone takes at the default 3 second target has not been measured.

**Loopback bots.** Our bots run on the machine that serves them, so their round trips and upload speed describe loopback, not a datacenter. A fair comparison needs a remote vantage point. We tried two: a Cloudflare Worker (which cannot solve puzzles, so a driver solved them and handed the answers back) and a wired home line.

- From the datacenter: round trip 25 to 28 ms, upload 51 to 84 Mbit/s.
- From the wired home line: 33 to 34 ms and 16 to 37 Mbit/s.
- Phone on home wifi: 48 to 55 ms and 19 to 31 Mbit/s. Phone on mobile: 80 to 105 ms and 0.5 to 4. Phone on a VPN: 250 to 460 ms and 0.7 to 4.

So upload separated the datacenter from the residential line and round trip did not. Both are single-site observations. They say nothing about other residential lines or farther datacenters.

**Upload that waited too long.** The first upload test sent one 512 KiB body and waited for all of it. On a 0.7 Mbit/s link that was about 9 seconds from probe to heavy. It is now sent in time-boxed chunks. One mobile load still overran its budget until the loader was changed to size later chunks conservatively.

**The upload ceiling.** The public demo's own path capped at about 22 Mbit/s, so that setup could not test whether datacenter upload is fast and symmetric. The upper edge of the upload rule (45 Mbit/s) reflects one home line, not a general fact.

## The corrected threshold analysis

An early analysis concluded that clean humans projecting at 0.415 against a `low` of 0.35 to 0.45 was acceptable, since nobody skips the probe on weak evidence. That conclusion was wrong in one respect, and we corrected it.

- Probe-stage scores are measured after the client has paid the probe. "Below low" there means let in after paying, not skipping the probe. Passive-stage scores never fall below low for anyone, because only the network module speaks then.
- Since the same low applied at every stage, and a clean human projected at 0.415 against the balanced low of 0.40, every human would have gone on to the heavy stage and the default gate would have refused them. The presets were not fine as they stood.
- The fix at the time was a post-probe pass line: `low + probe_margin`, default 0.07, from the probe stage on (replaced in 0.2.0 by a rule on the total bot evidence, `probe_pass_bot_nats`). Projected on the recorded loads: home phone loads 100% let in after the probe at every preset, home desktop 50%, away phone loads 31 to 46%. VPN and hosting-exit humans mostly do not clear it (62% of away loads at balanced) and reach heavy or a gate.
- Moving `low` or scaling human evidence cannot separate stealth bots from home humans; they score the same because a competent bot on real hardware produces the same human-direction evidence. Human-direction items therefore stay small. The calibration work that matters is new bot-side signals.

That projection is circular in one place: the bands for latency and upload were read off the same loads they were replayed over.

## Hardware probes, first readings

Five headless Chromium stacks on x86. Four of five read a software-rendered graphics renderer; the stealth stack overrides the renderer string and earned the "hardware matches" credit. Two bugs showed up only on a real browser: a memory-timing value 100 times too small, and the service rejecting every real load because a key name collided with another module's.

## A bug in the bot harness

Found on 26 December 2026: the stealth plugin our harness uses adds a setting that hides the browser's automation flag to a list every browser was launched from. Each browser started after the first stealth client was therefore better disguised than its name said. Earlier runs overstated what got through: the "faked phone" that got in on 24 December was wearing the stealth plugin's disguise, and is refused without it. The runs on the home page are from after the fix.

## Caveats

- Very few humans, mostly one person on a few devices. Rates mean nothing yet.
- No bot was run from a real residential proxy.
- Thresholds, weights and bands are first guesses held as named constants and marked for recalibration.
- Most numbers are from one machine and one network.
- Public automation tools change; a signal that works today may not next month.

The live site in [help tune Detomate](/calibrate/) exists to fix the first of these. See [how it works](/how-it-works/) for the record-first workflow and [research](/research/) for prior work.
