# Latency pings and upload test contract (v1)

Normative for `detomate-modules`, `detomate-service`, `client/src/*.js` and the docs under `docs/contracts/`. Two new measurements, both **data first**: the modules ship emitting zero-strength evidence (`str = 0.0`, valid per `validate_output`) whose `val` carries the measurement, so every load becomes a datapoint in record mode and even in `on` mode nothing moves a score until a rule with real strength is added from data. Spike results that motivate this: `docs/plan.md` ("Upload probe spike").

## 1. Latency pings (stage 2)
**Client.** Before the hidden request and before the solve starts (so no CPU contention and the hidden-hit bracket of `hash_rate` is unchanged), the loader runs up to `PING_MAX = 6` sequential pings, stopping early when `PING_BUDGET_MS = 1200` of wall time has passed since the first ping started (so a 600 ms VPN link does 2). Ping `i` is `fetch(ping_url + "?i=" + i, {cache: "no-store"})` where `ping_url` is the new `ping` field of the `probe` object (below); the next ping starts only after the previous response arrived. The client records each round trip with `performance.now()` and puts `{"latency_probe": {"rtts": [ms, ...]}}` into `s0` (hashed with the other signals; the array is empty when it could not ping, never absent when the script ran). A failed ping ends the loop. The loader must still work when `ping` is absent (older server).

**Service.**
- `probe` object (both the interstitial-embedded one and `P/api/start`) gains `"ping": "P/ping/<load>"` (a path, like `h` and `hi`).
- `GET P/ping/<load>`: valid load id and known load else `404`; records the arrival time (service clock, ms) in the load, at most `PING_KEEP = 16` entries; responds `204`, `Cache-Control: no-store`, no body. Unknown paths and methods behave as everywhere else under `P`.
- At `P/api/answer`, `srv_rtts` = the gaps in ms between consecutive recorded arrivals (each gap is one full round trip plus client think time, measured entirely on the server clock, so the client cannot make it smaller than the path allows). The service injects it as `cli["latency_probe"]["srv_rtts"]` (array of numbers, possibly empty). `latency_probe` and `srv_rtts` become reserved keys (a client-supplied `srv_rtts` anywhere is `bad_request`, like the other server-injected keys). The client's own `rtts` stays in the payload as sent (validated: array of at most 16 finite numbers in `0..=600000`, else `bad_request`).

**Module `latency_probe`** (stage `Probe`, needs `ClientScript`, feeds `[Proxy]`, weight 0.4, cap 0.4, silence `Ignore`). Inputs: `cli["latency_probe"]` with `rtts` and `srv_rtts` (arrays of numbers; anything else is ignored). With `S` = `srv_rtts`, `C` = `rtts`, `n = |S|`:
- `cli` absent, or both arrays empty/absent -> `NoAnswer`.
- Otherwise one evidence item: dir Human, feed Proxy, **`str = 0.0`**, why "latency measured", `val = { "srv_n": |S|, "srv_min": min S, "srv_med": median S, "srv_jit": population std-dev of S, "cli_n": |C|, "cli_min": min C, "cli_med": median C, "cli_jit": population std-dev of C }`, each statistic omitted (Nil) when its array is empty. Non-finite or negative entries are dropped first. Rules with real strength are explicitly not part of v1.

## 2. Upload test (heavy stage)
**Config** `[heavy]`: `upload_bytes = 524288` (0 disables; validated `0` or `4096..=4194304`).

**Service.**
- The `heavy` `Next` gains `"up": {"api": "P/api/up/<load>", "bytes": <upload_bytes>}` when `upload_bytes > 0`, omitted otherwise. Existing heavy fields are unchanged.
- `POST P/api/up/<load>`: the load must exist and carry the heavy attachment and no upload yet, else `unknown_load` (`404`); an upload already recorded is `replayed` (`409`). Body length: `Content-Length` over `bytes` is `too_large` before anything is read; a body without one is read only up to `bytes + 1` and over that is `too_large`. The handler reads the body as a stream and records `first_ms` (service clock at the first non-empty chunk) and `last_ms` (at the last chunk) and the byte count actually received; a short body (fewer than `bytes`) still records what arrived. The body content is discarded and never inspected. Responds `204`. One upload per load; once recorded it cannot be overwritten. The upload does not need to finish before the heavy answer is accepted (a heavy answer without one just has no upload data).
- The attachment keeps `UploadObs { bytes, first_ms, last_ms }`.
- `POST P/api/heavy` body gains optional `up_ms` (finite number in `0..=600000`, the client's own timing of its upload; anything else is `bad_request`). At the heavy answer the service injects `cli["upload_vs_network"] = { "bytes": B, "ms": last_ms - first_ms, "cli_ms": up_ms }` (keys omitted when unknown; `ms` omitted when no upload was recorded). `bytes`, `ms`, `cli_ms` become reserved keys.
- The heavy attachment's lifetime and the load's expiry are as today; the upload endpoint does not extend them.

**Client.** On a `heavy` `Next` with `up`, the loader starts the upload on the main thread at the same time as it starts the worker solve (hash in the worker so it cannot starve the upload): `POST up.api` with `up.bytes` random bytes (`crypto.getRandomValues`, filled in 65536-byte slices), `cache: "no-store"`, same credentials policy as the other calls. It waits for both, then posts the heavy answer with `up_ms` = its own `performance.now()` duration of the upload (omitted when the upload failed). A failed or rejected upload never fails the heavy stage. When `up` is absent nothing changes.

**Module `upload_vs_network`** (stage `Heavy`, needs `ClientScript`, feeds `[Proxy]`, weight 0.4, cap 0.4, silence `Ignore`). Inputs: `cli["upload_vs_network"]` `{bytes, ms, cli_ms}` and `sig.asn_class`.
- `cli` absent, `bytes` absent/not finite/`<= 0`, or `ms` absent/not finite/negative -> `NoAnswer`; `ms = 0` is a datapoint with `mbps` Nil (faster than the 1 ms clock can time).
- Otherwise one evidence item: dir Human, feed Proxy, **`str = 0.0`**, why "upload measured", `val = { "bytes": B, "ms": ms, "mbps": B*8/ms/1000, "cli_ms": cli_ms (Nil when absent), "cli_mbps": B*8/cli_ms/1000 (Nil when absent or <= 0), "net": <asn class as a string, "unknown" when none> }`. No rule with strength in v1.

## 3. Report, docs, records
`demo/harness/report.mjs`: a table of the new measurements per label (median [p10..p90]): `srv_min`, `srv_jit`, `cli_min`, `upload mbps` (server timing), `cli_mbps`, over the probe lines (latency) and heavy lines (upload), and both modules added to its module table. `docs/contracts/modules.md` gets sections 9 (`latency_probe`) and 10 (`upload_vs_network`) in the existing style; `docs/contracts/service-protocol.md` gets the new endpoints/fields.

## 4. Invariants and tests
1. Both modules always emit `str = 0.0`: in `on` mode the scores of a load are byte-identical with and without them (a service/engine test compares verdicts).
2. Module tests per rule above (absent, empty, one-element arrays, NaN/negative/huge entries, wrong types, hostile input never panics, median of even/odd counts).
3. Ping endpoint: records at most 16, unknown load `404`, no body, `no-store`; gaps computed from recorded arrivals with a controllable clock; a client-supplied `srv_rtts`/`ms`/`bytes`/`cli_ms` anywhere is `bad_request`; client `rtts` bounds enforced.
4. Upload endpoint: accepted once; a second is `replayed`; over-long body (declared and undeclared) is `too_large` and records nothing; a load without the heavy attachment is `unknown_load`; first/last timing uses the service clock (test with a stream that advances the clock per chunk); a short body records what arrived; the heavy answer then carries `ms`/`bytes` into the record line (`stage = "heavy"`).
5. Heavy still passes/gates exactly as before with the upload present, absent, failed or short (existing heavy tests unchanged in outcome).
6. Client: ping loop honours `PING_MAX` and `PING_BUDGET_MS` (mock fetch with delays), puts `rtts` in `s0`, tolerates a missing `ping` field; upload runs concurrently with the solve, `up_ms` sent, upload failure does not fail the stage, absent `up` changes nothing. Size budgets of `client/build.sh` hold.
7. Browser end to end (lead runs): real Chromium through the demo records both measurements.
