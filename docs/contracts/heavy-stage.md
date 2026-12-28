# Heavy stage contract (v1)

Normative for `detomate-pow`, `detomate-token`, `detomate-modules`, `detomate-service`, `detomate-client` and `client/src/*.js`. Stage 3 of `docs/design.md`: a larger puzzle of a different kind from stage 2, difficulty set from the hash rate stage 2 measured. **Not in this contract (still deferred):** the upload/throughput test, hardware probes.

## What it is for
After the probe, a client whose bot evidence is above the probe pass line (`probe_pass_bot_nats`) and whose score is under `high` solves a memory-hard puzzle sized from its own stage-2 hash rate, and the funnel re-decides at `Stage::Heavy`: from there only a gate can let it in (a gate that costs `Medium` or more is reachable only at this stage). The solve itself adds one piece of evidence, the heavy hash rate (`heavy_rate_vs_device`, scored against the claimed device); an earlier module that compared it with the stage-2 rate (`heavy_rate_vs_probe`) was removed because a bot running a real browser matches itself and the comparison cannot tell a person from it. The heavy stage is pricing, not proof of being human: a bot that pays simply pays; a client that cannot or will not pay is refused/gated as before. No-script clients never reach it (they cannot run work) and keep going to a gate.

## The puzzle: `sha256-romix` (detomate-pow)
Parameters: `mem_log2` (`m = 2^mem_log2` blocks of 32 bytes), `bits`, `count`, a 16-byte `prefix`.
```
eval(prefix, signals_hash, nonce):                  # signals_hash is always 32 zero bytes at the heavy stage
  V[0] = SHA256(prefix || signals_hash || nonce_u64_le)
  V[i] = SHA256(V[i-1])            for i in 1..m
  X    = V[m-1]
  repeat m times:
      j = u32_le(X[0..4]) & (m-1)
      X = SHA256(X xor V[j])       # 32-byte xor
  return X
```
A nonce meets the puzzle when `leading_zero_bits(eval(..)) >= bits`. The client finds `count` such nonces counting up from 0, strictly increasing (same rule as stage 2). One `eval` costs exactly `2m` SHA-256 compressions of one block each (m for the fill including the seed, m for the mix) and `32 * m` bytes of memory. The expected number of evals is `count * 2^bits`.

Limits: `mem_log2` in `10..=20`; `bits <= 12`; `count` in `1..=8`. Out of range is a `PowError`.

API (new in `detomate-pow`, no std-only features; wasm32-unknown-unknown must still build):
```rust
pub const HEAVY_MIN_MEM_LOG2: u8 = 10;  pub const HEAVY_MAX_MEM_LOG2: u8 = 20;
pub const HEAVY_MAX_BITS: u8 = 12;      pub const HEAVY_MAX_COUNT: u8 = 8;
pub struct HeavyPuzzle { .. }           // Clone, Copy, Debug, PartialEq, Eq; fields validated by new
impl HeavyPuzzle {
    pub fn new(prefix: [u8; 16], bits: u8, count: u8, mem_log2: u8) -> Result<Self, PowError>;
    pub fn prefix(&self) -> &[u8; 16]; pub fn bits(&self) -> u8; pub fn count(&self) -> u8; pub fn mem_log2(&self) -> u8;
}
pub fn heavy_hash(p: &HeavyPuzzle, signals_hash: &[u8; 32], nonce: u64) -> [u8; 32];   // eval above
pub fn solve_heavy(p: &HeavyPuzzle, signals_hash: [u8; 32]) -> Vec<u64>;
pub fn verify_heavy(p: &HeavyPuzzle, signals_hash: [u8; 32], nonces: &[u64]) -> Result<(), PowError>;
                                         // same rules and error variants as `verify`; stops at the first bad nonce
pub fn heavy_hashes(p: &HeavyPuzzle, nonces: &[u64]) -> Option<f64>;
                                         // (last_nonce + 1) * 2m, the SHA-256 work a solver scanning from 0 did; None for an empty slice
pub struct HeavyRange { pub min_bits: u8, pub max_bits: u8 }   // default 1..=10
pub fn heavy_difficulty(hps: f64, target_ms: u64, mem_log2: u8, count: u8, range: HeavyRange) -> u8;
                                         // smallest bits whose expected work count*2^bits*2m is >= hps * target_ms/1000, rounded to nearest log2, clamped to range;
                                         // NaN, zero or negative hps give range.min_bits; monotone non-decreasing in hps
pub enum Work { Hashcash(Puzzle), Heavy(HeavyPuzzle) }
impl Work {                              // Clone, Copy, Debug, PartialEq, Eq
    pub fn prefix(&self) -> &[u8; 16]; pub fn bits(&self) -> u8; pub fn count(&self) -> u8;
    pub fn verify(&self, signals_hash: [u8; 32], nonces: &[u64]) -> Result<(), PowError>;
    pub fn hashes(&self, nonces: &[u64]) -> Option<f64>;   // hashcash: (last_nonce+1); heavy: heavy_hashes
}
pub fn hash_rate(work: &Work, nonces: &[u64], elapsed_ms: f64, rtt_ms: f64) -> Option<f64>;  // work.hashes(nonces) (the work actually done) / compute seconds
```
`Puzzle` stays as it is; `hash_rate` now takes `&Work` and every caller migrates (clean cutover, no shim).

## Tokens (detomate-token)
`ChallengeWire` gains `mem: Option<u8>` (`#[serde(default)]`): `None` is a stage-2 hashcash challenge, `Some(m)` a heavy one. `Challenge.puzzle: Puzzle` becomes `Challenge.work: Work`. Invariant checked on issue and on open: `stage == Stage::Heavy` if and only if the work is `Heavy`; anything else is `TokenError::Invalid("stage")`. Wire bytes of existing stage-2 challenges do not change. `redeem` verifies through `Work::verify` and `Redeemed` gains `work: Work`. New issuer:
```rust
pub fn issue_heavy_challenge(&self, bits: u8, count: u8, mem_log2: u8, ctx: Option<&[u8]>, now_ms: u64) -> Result<String, TokenError>;
```
Everything else about challenges (TTL 300 s, replay record only after a correct answer, signature, ctx binding) is unchanged. Heavy `signals_hash` is `[0u8; 32]`; replay protection and binding come from the signed prefix and the load-bound `ctx`.

Flow. In `answer` (probe), when the funnel returns `Decision::Heavy` and heavy is enabled (a measured rate is not required):
1. `bits = heavy_difficulty(max(hps, floor), target_ms, mem_log2, count, range)` where `floor` is `floor_hps_desktop` (1.0e6) or `floor_hps_mobile` (6.0e5) by the UA's device class (none for an unknown claim, 0 disables); `hps` here is the rate over the hidden-request bracket, capped at 5e6 hashes/s (the highest real rate recorded was 3.5e6); without one, the floor alone sizes the puzzle (an unknown claim gets `min_bits`). It is not the issue-to-answer rate that `hash_rate_vs_device` receives, which typically reads 3-5x lower. The stage-2 rate under-reads on real phones by 3x-14x, so it alone would under-price them; then `bits = min(max_bits, bits + proxy_extra)` with `proxy_extra = min(proxy_max_extra_bits, round(proxy_bits_per_nat * max(0, ln(proxy / (1 - proxy)))))` using the probe-stage `scores.proxy` (neutral or human-looking adds 0; 0 per nat switches it off); `chal = issue_heavy_challenge(bits, count, mem_log2, Some(&SHA256(load)), now_ms)`.
2. Keep the load alive and attach to it what the heavy answer needs: the `Signals` and merged client payload from the probe, and the heavy issue time. The load is removed only when the heavy answer is consumed or the load expires. A load without that attachment cannot be answered at heavy.
3. Respond `{"v":1,"next":"heavy","load":..,"chal":..,"prefix":"<b64url 16>","bits":..,"count":..,"mem":<mem_log2>,"ttl_s":300,"api":"P/api/heavy"}`. If heavy is disabled, the cheapest gate is used.
New endpoint `POST P/api/heavy`, body (<= 4 KiB): `{"v":1,"mode":"widget|interstitial","load":"..","chal":"..","nonces":[..]}`. Steps, each failure aborting with the stated error: parse/size/`v` (`bad_request`, `too_large`); `loads.get` and the heavy attachment else `unknown_load`; `open_challenge`, `stage == Heavy` and `ctx == SHA256(load)` else `bad_request`; `redeem(chal, [0;32], nonces)` mapping errors exactly as `answer` does; `heavy_hps = Work::hashes(nonces) / compute_seconds` with `compute_seconds = (now_ms - iat_ms - rtt_ms) / 1000` (`rtt_ms = sig.tcp_rtt_us / 1000` if known else 0); inject `heavy_rate_vs_device.heavy_hps` into the stored payload; `engine.evaluate(Stage::Heavy, ..)` and `Funnel::decide(Stage::Heavy, ..)`; remove the load; respond with a `Next` (`pass`, `gate` or `refuse`; never `probe` or `heavy`). In `interstitial` mode a `pass` also sets the cookie exactly as the probe answer does. Records written in record mode include the heavy-stage line (`stage = "heavy"`).
Stage mix: `Exit::PassedHeavy` and `Exit::Gated` are already defined; record them from this endpoint.
Interstitial and widget: no server-rendered change beyond `Next` gaining the `heavy` variant.

## Client (detomate-client crate, client/src/*.js)
Wasm export `solve_heavy(prefix: &[u8], bits: u8, count: u8, mem_log2: u8) -> Vec<u64>` (or the existing array convention) running `solve_heavy` with a zero `signals_hash`, in the worker. When a `Next` with `"next":"heavy"` arrives (after `P/api/answer` in both modes) the loader/widget runs it in the worker, posts `{v:1, mode, load, chal, nonces}` to `api`, and treats the reply like any `Next` (`pass` -> existing success path, `gate` -> redirect, `refuse` -> existing refusal path). Interstitial mode follows the cookie the answer sets as before. Size budgets of `client/build.sh` (80 KiB wasm, 50 KiB js) still hold. The solve must not block the UI thread and must tolerate memory allocation failure by reporting an error to the loader (treated like any failure).

## Invariants and tests
1. `eval` matches the pseudocode on a fixed vector pinned in `conformance/pow/heavy.json` (prefix, bits, count, mem_log2, signals_hash zero, the solved nonces and their hashes); the Rust crate, the wasm build and the service all agree with it.
2. `verify_heavy` rejects: wrong count, non-increasing, any nonce under `bits`; accepts exactly `solve_heavy`'s output. `Work::hashes` equals `(last+1)*2m`.
3. `heavy_difficulty` is monotone in `hps`, clamped, and for a 300k hps phone with defaults (`target 3000 ms, mem 16, count 4`) gives 1 bit (6.9 evals wanted, 4 * 2^1 = 8); for a 10x faster device 4 bits (69 evals wanted, 4 * 2^4 = 64).
4. A heavy token cannot be redeemed as a stage-2 token and vice versa; a replayed correct heavy answer is `replayed`; a wrong one burns nothing.
5. `answer` -> heavy -> `api/heavy` end to end in `detomate-service` tests: pass when the heavy evidence brings the score under the pass line; gate otherwise; a probe answer cannot be resubmitted to `api/heavy`; heavy disabled keeps today's behaviour.
6. Browser end to end: `client/e2e.mjs` passes against a service configured so that a clean client reaches heavy.
7. Verification cost per heavy answer is at most `count` evals (a wrong answer stops at the first bad nonce).

## Service limits (v0.2.0)
- **Wrong answers.** A wrong heavy answer burns nothing, but a load is dropped after `heavy.max_wrong_answers` (default 2) of them: the load leaves the store (the record gets an `expired` line with `why: "wrong"`), and later answers for it get `replayed` while its challenge is still valid, else `unknown_load`.
- **Bounded verification.** `verify_heavy` is the most expensive thing a client can make the server do (up to `count` evaluations of 2^`mem_log2` blocks). `Flow::heavy` therefore runs on `tokio::task::spawn_blocking` behind a semaphore of `heavy.verify_parallelism` permits (default 2, `1..=64`). A request that cannot take a permit at once is answered `429 {"v":1,"error":"busy"}` with `Retry-After: 1` and costs nothing else; the async runtime (health checks, the check page) never waits for it.
- **Payload retention.** The payload kept on a load for the heavy answer holds only declared client keys plus server keys, and at most 4096 bytes per module (`docs/contracts/service-protocol.md`, "Payload schema"), so a flood of loads cannot pin large client payloads in memory. `service.max_loads` defaults to 20000.
- **Pass notes** issued after the heavy stage are bound and budgeted like any other (`service-protocol.md`, "Pass note issue and verify").
