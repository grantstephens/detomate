---
title: What is stored
seo_title: "What Detomate stores about each visit"
description: "Exactly what this site records about each visit: every field of a record line, an example, what is not stored, and how long it is kept."
section: legal
order: 10
---

# What is stored

This site runs Detomate in record mode on its own visitors, to collect the data used to tune the system. This page lists everything that is written down. It is written from the code that writes it, and it is updated whenever that code changes. For the legal side (who is responsible, why this is allowed, your rights) see the [privacy notice](/privacy/). To stop it, use [the opt-out](/privacy/#opt-out).

## The short version

- One line of text per visit measurement, appended to a file on the site owner's own server.
- Your **IP address is never written**. The service uses it to look up the network it belongs to (its ASN and country) and then drops it before the line is written.
- A line holds your browser's user agent string, the network and country, some timings and hardware facts your browser reported, and the scores the system gave. Nothing in it names you.
- A line carries a random number for the visit (`run`), so the lines of one visit can be joined. It carries no name and no cookie id, but it is **not anonymous**: see [what the lines can be linked by](#linkability) below.
- Raw lines are kept for 90 days. Older files are deleted automatically, once a day.

## When a line is written

A line is written each time the service evaluates a visit:

- **`passive`**: for every page view, including crawlers and visitors without JavaScript. The web server copies the page request to the service in the background. It only sees the request's headers.
- **`probe`**: when your browser runs the small background check (unless you opted out), after the page has loaded.
- **`heavy`**: when that check goes on to the second, larger puzzle and the upload test.

- **`expired`**: a check that was handed out and never answered before it timed out or was dropped, or was answered wrongly. It records how far it got and the puzzle it asked for, so that people who gave up are counted too.

Nothing you see is delayed by this, and the result of the check is ignored: nobody is blocked or shown a challenge. The one exception is the [block test](/block-test/) page, which has its own guard instance. It evaluates visits to that page in the same way and writes the same kinds of line (`passive`, `probe`, `heavy`, `expired`, from the same fields) to a separate record, and what it decides is acted on there. A visitor who is challenged first is evaluated more than once and can leave up to three lines. The second fetch of the check page, which is only there to show it, is not recorded again.

The size of what is written is capped per day: past the cap further lines are dropped, so a flood of requests cannot fill the disk.

## The fields of a line

A line is one JSON object with these top-level keys. All times are Unix milliseconds.

| Key | Contents |
|---|---|
| `ts` | When the line was written. |
| `stage` | `passive`, `probe`, `heavy` or `expired`. |
| `run` | A random id for the load. The `passive`, `probe` and `heavy` lines of one visit share it. It is not stored in your browser and is new every visit. |
| `src` | Where the evaluation came from: `mirror` (the copy of a page request), `widget` (the background check's own calls), or `interstitial` / `guard` (the block test page's check). |
| `rel` | The release version (the software's own version number for a build that was not released) and a short hash of the scoring settings that produced the line (`0.2.0/1a2b3c4d`), so lines from different settings are never mixed up. |
| `dec` | What the system decided for this load at this stage: `allow`, `challenge`, `pass` or `refuse`. On this site nothing acts on it except on the block test page. |
| `price` | The puzzle your browser was asked to solve at this stage: `bits` (difficulty), `mem_kib`, `count`, and on the line that answers it `ms`, the solve time as the service measured it. Absent when nothing was asked. |
| `reached`, `why` | Only on `expired` lines: the stage whose puzzle was never answered, and what happened (`ttl`: it timed out; `evicted`: dropped to make room; `wrong`: the answer did not check out). Such a line has no `sig`, `cli` or `scores`. |
| `sig` | What the service learned from the request itself (below). |
| `cli` | What your browser reported or the service measured for the check (below). Empty for `passive` lines. |
| `scores` | The system's scores and the reasons for them (below). |
| `label` | Only if you pressed a button on [Help tune Detomate](/calibrate/) or ran calibration, and the service's signature on it was valid (`label_ok` true; the one exception is below): `human-phone`, `human-tablet` or `human-desktop` (you pressed a button, or calibration saw a real tap, click, key press or scroll-wheel turn), or `calibrate-phone`, `calibrate-tablet` or `calibrate-desktop` (you followed the [calibration link](/calibrate/start/); no claim that you are a person). Otherwise absent. |
| `label_ok`, `label_run`, `label_bad` | `label_ok` says whether the label's signature was valid. `label_run` is the run number inside it (it stays the same for the 24 hours the label lasts). `label_bad` is true when a label was present but not validly signed; the label text is then not kept. The exception: a label starting `test-`, which the owner's own tests send, is kept as written, with `label_ok` false. |

The guard (the block test page) accepts the same label: calibration ends with a step there, so the guard's own record carries `label`, `label_ok` and `label_run` for that visit, and the two files can be joined on `label_run`. A label is a visitor's own statement: the service signs it so it can tell its own from made-up ones, but anyone can ask it for one. The data treats `human-…` as "claimed to be a person", never as proof.

### `sig`: the request

| Key | Contents |
|---|---|
| `net` | `direct` or `cdn`: how the service was reached. `direct` on this site. |
| `caps` | Four yes/no values (`script`, `udp`, `edge`, `direct`): which kinds of evidence were available. |
| `ip` | **Always `null`.** The address is removed before writing. |
| `tcp_rtt_us` | Round-trip time of the connection to the service. `null` on this site, because the connection is from the web server, not from you. |
| `client_rtt_us` | Round-trip time between your device and the first server that ends your connection, as measured by that server (a CDN, if the site is behind one), in microseconds. It is passed to the service in a request header the CDN sets itself on every request. `null` when the site is not behind a CDN that reports it. It is not shown to you. |
| `colo` | The Cloudflare data centre that served your request, as a three or four letter code such as `LHR`. It is taken from the end of a header Cloudflare adds to each request; the rest of that header, a per-request id, is not stored. It is used to judge round-trip times fairly, because the distance between the data centre and our server varies. |
| `http_version`, `tls_version` | Which versions of HTTP and TLS your connection to Cloudflare used, for example `HTTP/2` and `TLSv1.3`. Cloudflare passes them to the service in request headers it sets itself. They are recorded to find out whether they help tell browsers from scripts; nothing is scored from them. |
| `ttl` | Network hop limit. `null` on this site. |
| `ja4`, `h2` | TLS and HTTP/2 fingerprints. `null` on this site, because nothing in front of it supplies them. |
| `ua` | Your browser's `User-Agent` header, cut at 512 bytes. |
| `asn` | The number of the network the address belongs to (your internet provider's, a mobile operator's, a hosting company's). |
| `asn_class` | A guess at what kind of network that is: `residential`, `mobile`, `business`, `education`, `hosting`, `vpn` or `unknown`. |
| `cc` | The country of the address, as a two-letter code. |
| `ptr` | Reverse-DNS hostname. Always `null`: that lookup is not built. |
| `hdr` | Request headers copied on an allow-list. This site's configuration has no allow-list, so it is always empty. |
| `fetches` | Which of the check page's helper files (stylesheet, script, image, font, favicon) were fetched and how many milliseconds after the page was made. For `passive` lines, empty. |
| `hidden` | When, and with what kind of request headers, a hidden address was fetched. Whether it came from a script. `null` if it never was. |

### `cli`: the check

Each key is a module name. These are the values the check records:

| Module | Keys | What they are |
|---|---|---|
| `clock_tz_consistency` | `ts0`, `ts1`, `p0`, `p1`, `res`, `tz`, `srv_dt_ms` | Your browser's wall clock (`ts0`, `ts1`) and performance clock (`p0`, `p1`) at two moments, the smallest step of its timer (`res`), your **time zone name in full** (for example `Europe/London`), and the server's own measurement of the same interval. |
| `hash_rate_vs_device` | `hps`, `hashes` | How fast your browser solved the small puzzle, in hashes per second, timed by the server from handing the puzzle out to receiving the answer; and how many hashes the answer shows were computed. |
| `heavy_rate_vs_device` | `heavy_hps` | The second puzzle's hash rate. |
| `hardware_probes` | `nan`, `gl.renderer`, `gl.vendor`, `chase`, `cores`, `touch`, `mem`, `wd`, `ms` | A number that tells x86 from ARM processors; your graphics driver's renderer and vendor strings (or `null` if there is no WebGL); the time of dependent memory loads at four sizes (`chase`); the number of processor cores, touch points and the device memory your browser reports; whether it says it is being driven by automation (`wd`); how long the probes took. |
| `render_consistency` | `page`, `worker`, `leak`, `ms` | The same six readings taken twice, once by the page and once by a short-lived background worker the page starts from the same site: the graphics renderer and vendor (`renderer`, `vendor`; left out when there is no WebGL), the platform name your browser reports (`plat`, for example `Win32`), the number of processor cores it reports (`hc`), its language setting (`lang`, for example `en-US`) and its full user agent string (`ua`), each cut to 200 characters. A browser agrees with itself; a tool that rewrites what the page sees usually does not reach the worker. `worker` is `null` when the worker could not answer within 0.4 seconds. `leak` is `true` or `false`: whether a graphics function on the page looks as if a script has wrapped it (this reads no data about you). `ms` is how long the check took. No other value is stored and no hash or fingerprint is built from them. |
| `gl_signature` | `r`, `page`, `worker`, `asked` | A few graphics limits and test drawings, different on every visit. The server picks, for each visit, 8 of 25 limits (3 from a fixed set of limits that real graphics cards and software renderers report differently, the other 5 at random) your graphics driver reports (for example the largest texture size, the number of shader inputs, the supported precision, a short hash of the list of extension names) and 2 of 64 small test scenes. Your browser reads those limits and draws the two scenes, once on the page and once in a short-lived background worker, and reports each limit as a short text (at most 32 characters) and each drawing as an 8-character hash of the pixels. `r` is your graphics renderer string again (cut to 200 characters); `asked` lists which of the 25 limits and 64 scenes were requested, which the server adds. The reason for the randomness: a program pretending to be another device has to answer every possible question as that device would, not only the ones it has seen before. The limits are compared with the known values of software renderers (a graphics card made of CPU code, which headless bots often use). The drawing hashes are recorded and not scored yet: they are kept so that, over many visitors, a reference for each graphics driver can be learned. On this site the module only records (it carries no weight). |
| `latency_probe` | `rtts`, `srv_rtts`, `nav`, `navp` | Up to six round-trip times in milliseconds, timed by your browser and by the server, and three timings (connect, secure handshake, first response) of your page's own connection with its protocol name, such as `h2`. |
| `resource_fetch_coherence` | `html_age_ms` | How old the check page was when you answered. |
| `widget_frame` | `stamp`, `age_ms`, `same_ip`, `same_asn` | Only for the invisible check on the other websites named on the [privacy page](/privacy/). The frame it runs in carries a signed note from the server; this says whether the note came back (`ok`, `missing` or `invalid`), how many milliseconds old it was, and whether the address and the network that fetched the frame were the same ones that started the check (`true` or `false`). Neither address nor network is recorded here. |
| `upload_vs_network` | `bytes`, `ms`, `chunks`, `cli_ms`, `ms_adj`, `rtt_ms`, `detail`, `up_asked`, `up_spent_ms`, `up_budget_ms`, `up_elsewhere` | How many bytes of random data the upload test received, how long it took on the server's clock and on yours, and in how many chunks. Also a second duration that includes the time between chunk requests (`ms_adj`), the shortest round trip the server measured to you (`rtt_ms`), and one row per chunk (at most 16) of bytes, the server's body time in milliseconds and the gap before that chunk in milliseconds (`detail`). And how many bytes were asked for and in what time (`up_asked`, `up_budget_ms`), when the last of them arrived (`up_spent_ms`), and whether any came from a different network than the visit (`up_elsewhere`). These numbers carry no identifier. The data uploaded is random and is not stored. |

### `scores`: the verdict

| Key | Contents |
|---|---|
| `v`, `ver` | Format and scoring version (`ver` is `2` since 0.2.0: only the hardware probes can count as evidence that you are a person; every other finding that points that way is listed with a contribution of zero). |
| `stage` | As above. |
| `bot`, `proxy`, `auto` | Three scores from 0 to 1. |
| `reasons` | A list, one entry per finding: `m` (module), `feed` (`bot` or `proxy`), `dir` (`bot` or `human`), `mode` (`record`), `str` (confidence), `eff` (contribution, zero in record mode), `why` (a short phrase such as "residential or mobile network") and `val`, the raw numbers the finding rested on. |

The `val` of a reason repeats numbers from `sig` and `cli`, in a short form. It also holds a few values derived from them: the continent part of your time zone (`Europe`, not the city), the device class taken from your user agent (`desktop`, `phone`, `tablet`), which reading differed between the page and the worker (a word such as `renderer` or `plat`, not the readings themselves), the minimum, median and spread of the round-trip times, and the upload speed in Mbit/s.

## Lines from other sites {#other-sites}

The watch-mode instance used by [other websites](/privacy/) writes the same lines, plus `site` (the site's public key) on a widget flow. `reasons` entries carry `hard` when the finding could justify a refusal. Two more kinds of line join to a flow by `run`: `stage: "verify"` (the site's server asked about a token: `would` is what enforcement would have answered) and `stage: "outcome"` (the site later said the run was `real` or `spam`).

## Example

This is a real line, written during the project's own testing on the development demo (not by a visitor to this site), then redacted by hand. The only change is the network number, replaced by `64500`, a number reserved for documentation (the real one named an internet provider). The user agent, the country, the time zone and the timings are as recorded. It is a `heavy` line, so it is the longest kind.

```json
{"ts":1797482992324,"stage":"heavy","sig":{"net":"direct","caps":{"script":true,"udp":false,"edge":false,"direct":false},"ip":null,"tcp_rtt_us":null,"ttl":null,"ja4":null,"h2":null,"ua":"Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0.0.0 Safari/537.36","asn":64500,"asn_class":"residential","cc":"GB","ptr":null,"hdr":{},"fetches":[{"k":"css","dt_ms":122},{"k":"image","dt_ms":123},{"k":"script","dt_ms":124},{"k":"favicon","dt_ms":328}],"hidden":{"dt_ms":836,"script_hdrs":true}},"cli":{"clock_tz_consistency":{"p0":804.8999999985099,"p1":954.89999999851,"res":0.09999999776482582,"srv_dt_ms":978,"ts0":1797482990988,"ts1":1797482991138,"tz":"Europe/London"},"hash_rate_vs_device":{"hps":461521.1267605634},"heavy_rate_vs_device":{"heavy_hps":2937187.6750700283},"heavy_rate_vs_probe":{"heavy_hps":2937187.6750700283,"probe_hps":461521.1267605634},"latency_probe":{"rtts":[226.39999999850988,131.09999999776483,38.19999999925494,36.5,111.59999999776484,35.80000000074506],"srv_rtts":[131,37,38,37,111]},"resource_fetch_coherence":{"html_age_ms":978},"upload_vs_network":{"bytes":524288,"cli_ms":271.70000000298023,"ms":216}},"scores":{"v":1,"ver":"1","stage":"heavy","bot":0.5,"proxy":0.5,"auto":0.5,"reasons":[{"m":"asn_geo_rdns","feed":"proxy","dir":"human","mode":"record","str":0.2,"eff":0.0,"why":"residential or mobile network","val":{"cls":"residential","asn":64500,"ptr":false}},{"m":"hash_rate_vs_device","feed":"bot","dir":"human","mode":"record","str":0.15,"eff":0.0,"why":"hash rate fits claimed device","val":{"hps":461521.1267605634,"dev":"desktop"}},{"m":"clock_tz_consistency","feed":"bot","dir":"human","mode":"record","str":0.15,"eff":0.0,"why":"clocks consistent","val":{"dw":150.0,"res":0.09999999776482582,"tz":"Europe"}},{"m":"clock_tz_consistency","feed":"proxy","dir":"human","mode":"record","str":0.2,"eff":0.0,"why":"timezone matches IP country","val":{"dw":150.0,"res":0.09999999776482582,"tz":"Europe"}},{"m":"hidden_url_timing","feed":"bot","dir":"human","mode":"record","str":0.3,"eff":0.0,"why":"script fired hidden request","val":{"dt":836,"scr":true}},{"m":"heavy_rate_vs_probe","feed":"bot","dir":"human","mode":"record","str":0.8,"eff":0.0,"why":"heavy solve matches the probe rate","val":{"r":6.364145658263306,"probe_hps":461521.1267605634,"heavy_hps":2937187.6750700283}},{"m":"heavy_rate_vs_device","feed":"bot","dir":"human","mode":"record","str":0.15,"eff":0.0,"why":"heavy solve rate fits claimed device","val":{"heavy_hps":2937187.6750700283,"dev":"desktop"}},{"m":"latency_probe","feed":"proxy","dir":"human","mode":"record","str":0.0,"eff":0.0,"why":"latency measured","val":{"srv_n":5,"srv_min":37.0,"srv_med":38.0,"srv_jit":41.47481163308641,"cli_n":6,"cli_min":35.80000000074506,"cli_med":74.89999999850988,"cli_jit":69.50119902969098}},{"m":"upload_vs_network","feed":"proxy","dir":"human","mode":"record","str":0.0,"eff":0.0,"why":"upload measured","val":{"bytes":524288.0,"ms":216.0,"mbps":19.418074074074074,"cli_ms":271.70000000298023,"cli_mbps":15.437261685513409,"net":"residential"}}]},"label":"human-desktop"}
```

This example was written by version 0.1.x, before the fields `run`, `src`, `rel`, `dec`, `price` and `label_ok` existed, and it includes a module (`heavy_rate_vs_probe`) that has since been removed. Current lines have the fields described above.

Read it as: a Linux desktop Chrome, on a residential network in the UK, whose three helper files and favicon were fetched, which fetched the hidden address 836 ms in with script headers, solved the first puzzle at about 460 thousand hashes per second and the second at about 2.9 million, and uploaded 512 KiB in 216 ms. Every reason is in `record` mode, so `eff` is zero everywhere and the scores stay at the neutral 0.5.

## The physics page

The hidden page `/physics/` has a button. Only when you press it, it measures your graphics and processor in your browser and sends the result to us, and we keep it as one extra line: the numbers it shows you (core count, graphics timings, 25 graphics limits, 64 small test renders as short codes, your browser's graphics renderer name), plus the same `sig` fields as any other line and your label if you have one. Never your IP address. An opted-out visitor (cookie, Global Privacy Control, Do Not Track) sends nothing: the page says so. Those lines are kept for the same time as all the others.

## What is not stored

- **Your IP address.** Not in any field. Checked in the code: the recorder sets `ip` to empty before it serialises a line, and a test checks that an address handed to it does not appear in the file.
- **The contents of any cookie, except your label.** The `detomate_optout` and `detomate_calibrating` cookies are only looked for, never copied. The background check's own requests carry your cookies to this site's own server, and the server forwards nothing from them except the `dlabel` label. The `dlabel` cookie's value, if you have one, is checked and becomes the `label`, `label_ok` and `label_run` fields; nothing else is read from cookies.
- **Pass cookies or pass notes.** Only the [block test](/block-test/) page issues one, and only when you pass its check. The note is not stored in a line; the line says only that a pass happened.
- **The page you looked at.** No URL, path, query string, referrer, or anything else of the sort.
- **Page content or anything you typed.** The check does not look at forms or text.
- **Other request headers.** Apart from `User-Agent`, none are copied into a record line on this site.
- **A user ID, account or cookie id.** Lines carry none. They do carry the per-visit `run` number and, for a labelled browser, `label_run`; see below.
- **The random data of the upload test.** The server counts it and drops it.

Ordinary operations outside Detomate are a separate matter. Cloudflare, which sits in front of this site, necessarily handles your IP address to deliver pages, and the site owner's web server and proxy may keep ordinary operational logs. These are described in the [privacy notice](/privacy/); they are not part of the record lines.

## What the lines can be linked by {#linkability}

It is not true that the lines cannot be linked to each other or to a visit. They can:

- the `run` number joins the lines of one visit, and `label_run` joins every line of a labelled browser for 24 hours;
- the time (to the millisecond), your user agent, your network and country, your full time zone name, your graphics renderer, your processor count and the graphics limits and test-drawing hashes (a different random selection each visit) together are distinctive enough to tie a device's lines to each other;
- the [Umami statistics](#visitor-statistics-are-separate) on the same server hold the page address, referrer and time of each page view, so the page behind a line could be found by comparing times.

Nothing is built to do this, and the files are not published, but it can be done, so the data is personal data in the sense that matters and is treated as such (see the [privacy notice](/privacy/)).

## Visitor statistics are separate

Everything above describes the measurement lines. This site also counts visits with Umami, which the owner runs on their own server (`a7s.hub13.xyz`), and that is a different record with different contents: it **does** store the page address and title, the referrer, screen size, browser language, browser, operating system, device type and an approximate location, for each page view. It sets no cookies and does not store your IP address as a field (the address is used for location and to derive an anonymous session identifier with a monthly-changing salt). It is not loaded for anyone who opted out or whose browser sends Global Privacy Control or Do Not Track. Details are in the [privacy notice](/privacy/#visitor-statistics-umami).

## How long it is kept

Raw lines are kept for 90 days, so that the parameters of the system can be re-tuned against recent data when the rules change. Older files are deleted automatically, once a day. The owner may compress files in the meantime, and deletes all of them if the project stops or on a valid request. Summary numbers (counts, medians) with no individual line in them may be kept longer.

## Who can see it

The files are on the site owner's own server, readable only by the service and the owner. They are not published and not given to anyone. Summaries (counts, medians) may appear in the [field notes](/field-notes/); individual lines do not.

## How it is used

To tune a bot-detection system: to see what real people's browsers look like next to automated ones, and to choose weights and thresholds from that. It is not used for advertising, profiling or tracking you across visits, and nothing is built to do that. A line carries no account or cookie id, but lines can be linked (see above), so this is a promise about use, not a technical impossibility.

## Asking for deletion

Write to [{{contact}}](mailto:{{contact}}). Because lines carry no identifier, say roughly when you visited (a day and an hour is plenty) and give your browser's user agent string (visit any "what is my user agent" page, or give the browser and version). The owner can then find lines that match and delete them. It is not possible to prove that a matching line was yours, and the owner will not hand over lines that could belong to someone else. Details are in the [privacy notice](/privacy/).
