# Research: Anubis and papers (scout report, 2026-12-16)

Unverified items marked [UNVERIFIED]/[INFERENCE].

## Anubis (TecharoHQ/anubis)
Go reverse proxy with a PoW wall. MIT, ~25k stars, active (push 2026-12-14). Declarative rules (path, UA, headers, CIDR, GeoIP, ASN) with ALLOW/DENY/CHALLENGE/WEIGH actions and CEL thresholds. A policy engine, not a classifier.

| Detomate item | Anubis |
|---|---|
| Hash rate vs device | Partial: difficulty only |
| Clock/tz, hidden-URL, resource coherence | No |
| TLS/JA4/H2 vs UA | No (UA regex) |
| Hardware probes, automation tells, throughput, GPU | No |
| RTT / UDP / TTL | No |
| ASN/geo/rDNS | Partial: GeoIP/ASN as +10 WEIGH |
| Pluggable modules | Partial: YAML/CEL only [UNVERIFIED] |
| Off/record/on | No [INFERENCE] |
| Score + reasons | Partial: named additive WEIGH rules; reasons not returned [INFERENCE] |
| Signed stateless challenge + pass | Yes: ed25519 JWT cookie, nbf/exp |
| Pass reuse across instances | No: keypair regenerated per process |
| Forward-auth | Partial: `auth_request` mode; no C-ABI [UNVERIFIED] |
| Widget / interstitial | Yes: Meta Refresh, Preact, PoW pages |

Copy / avoid:
1. **Never trust client headers in policy.** GHSA-6wcg-mqvh-fcvg: `PathChecker.Check()` honoured client-supplied `X-Original-URI`, bypassing path-only ALLOW rules. Strip such headers at ingress before evaluation. Maps to our CDN-mode trusted-proxy list.
2. **No per-process signing keys.** Use a shared/configured secret via Storage (already in design).
3. **Weight -> tier with thresholds in one place.** Anubis docs and `botPolicies.yaml` disagree on boundaries; keep one source of truth.
4. **CalcuLatency RTT rule:** flag when |delta_app - delta_net| >= 50 ms with n >= 10 app pings and a unique nonce per echo; reported FN 2.9%, FP 0.95%. Insufficient alone: NDSS 2026 "Beyond RTT" scheduling attack drops cross-layer RTT classifier recall from 99% to 8%.
5. **Ship at weight 0 first.** botstop's first hardware probes flagged 29% of paying customers' views; an Apple Silicon L1 probe ratio flipped 0.9 -> 2.4 when Chrome went to background priority (two-tier cores); GPU shader threshold needed a per-GPU-model reference.

## Figures to carry over
- NDSS 2025 cross-layer RTT: T = 15 ms; >= 3 request-response pairs before deciding; per-flow FPR 0.6-0.7% on ISP traffic; obfs4 increases detectability; delayed ACK (500 ms) halves detections; IMAP port 993 ~1/3 of false positives.
- arXiv 2607.23389 (GPU render timing): pilot only (26 human / 273 software-bot / 20 hard-negative sessions, one GPU architecture). Hypothesis, not validated. Answers design Q6 for GPU: keep record-only, low priority.

## Source URLs (fills the design's missing-URL gaps)
- CalcuLatency: https://www.usenix.org/system/files/usenixsecurity24-ramesh.pdf
- NDSS 2025 cross-layer RTT: https://www.ndss-symposium.org/ndss-paper/the-discriminative-power-of-cross-layer-rtts-in-fingerprinting-proxy-traffic/ (PDF: https://www.ndss-symposium.org/wp-content/uploads/2025-966-paper.pdf)
- NDSS 2026 Beyond RTT: https://www.ndss-symposium.org/wp-content/uploads/2026-f2086-paper.pdf (abstract + intro read only)
- GPU render timing: https://arxiv.org/abs/2607.23389
- botstop timing side channels / hardware probes: https://incolumitas.com/2026/11/10/the-machine-behind-the-browser/
- Anubis docs: how-anubis-works, policies, thresholds, proof-of-work, why-proof-of-work (raw.githubusercontent.com/TecharoHQ/anubis/main/docs/docs/...); advisory GHSA-6wcg-mqvh-fcvg

Not verified: GHSA-5gwm-367w-7fgj (PTR bypass), Anubis discussions #127/#406, public PoW-solver PoCs, advisory affected-version wording. Picasso paper still unread.
