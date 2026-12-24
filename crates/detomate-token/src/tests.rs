use std::sync::{Arc, Barrier};

use super::*;

const NOW: u64 = 1_700_000_000;
const NOW_MS: u64 = NOW * 1000 + 250;
const SIG: [u8; 32] = [3; 32];
const HW: [u8; 16] = [9; 16];
const ASN: [u8; 16] = [7; 16];

fn svc() -> (TokenService, Arc<MemoryStorage>) {
    let st = Arc::new(MemoryStorage::new());
    (TokenService::new(st.clone()), st)
}

fn issue(s: &TokenService) -> String {
    s.issue_challenge(Stage::Probe, 8, 4, None, NOW_MS).unwrap()
}

fn solve(s: &TokenService, token: &str, sig: [u8; 32]) -> Vec<u64> {
    match s.open_challenge(token, NOW_MS).unwrap().work {
        Work::Hashcash(p) => detomate_pow::solve(&p, sig),
        Work::Heavy(p) => detomate_pow::solve_heavy(&p, sig),
    }
}

const ZERO: [u8; 32] = [0; 32];

fn issue_heavy(s: &TokenService, bits: u8, count: u8) -> String {
    s.issue_heavy_challenge(bits, count, 10, Some(b"ctx"), NOW_MS)
        .unwrap()
}

fn parts(token: &str) -> (Vec<u8>, Vec<u8>) {
    let (p, m) = token.split_once('.').unwrap();
    (
        URL_SAFE_NO_PAD.decode(p).unwrap(),
        URL_SAFE_NO_PAD.decode(m).unwrap(),
    )
}

fn join(payload: &[u8], mac: &[u8]) -> String {
    format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(payload),
        URL_SAFE_NO_PAD.encode(mac)
    )
}

#[test]
fn challenge_roundtrip_carries_every_field() {
    let (s, _) = svc();
    let t = s
        .issue_challenge(Stage::Probe, 10, 5, Some(&[1, 2, 3]), NOW_MS)
        .unwrap();
    let c = s.open_challenge(&t, NOW_MS + 10_000).unwrap();
    assert_eq!(c.stage, Stage::Probe);
    assert!(matches!(c.work, Work::Hashcash(_)));
    assert_eq!((c.work.bits(), c.work.count()), (10, 5));
    assert_eq!((c.iat_ms, c.exp), (NOW_MS, NOW + CHALLENGE_TTL_SECS));
    assert_eq!(c.ctx.as_deref(), Some(&[1, 2, 3][..]));
}

#[test]
fn challenges_get_distinct_prefixes() {
    let (s, _) = svc();
    let a = s.open_challenge(&issue(&s), NOW_MS).unwrap();
    let b = s.open_challenge(&issue(&s), NOW_MS).unwrap();
    assert_ne!(a.work.prefix(), b.work.prefix());
}

#[test]
fn issue_rejects_bad_parameters() {
    let (s, _) = svc();
    assert_eq!(
        s.issue_challenge(Stage::Probe, 8, 4, Some(&[0; 33]), NOW_MS),
        Err(TokenError::Invalid("ctx"))
    );
    assert!(matches!(
        s.issue_challenge(Stage::Probe, 29, 4, None, NOW_MS),
        Err(TokenError::Pow(_))
    ));
    assert!(matches!(
        s.issue_challenge(Stage::Probe, 8, 0, None, NOW_MS),
        Err(TokenError::Pow(_))
    ));
    assert!(
        s.issue_challenge(Stage::Probe, 8, 4, Some(&[0; 32]), NOW_MS)
            .is_ok()
    );
}

#[test]
fn tampered_payload_rejected() {
    let (s, _) = svc();
    let t = issue(&s);
    let (payload, mac) = parts(&t);
    // Re-encode the payload with an easier puzzle but keep the old MAC.
    let mut w: ChallengeWire = decode(&payload, 1024).unwrap();
    w.bits = 1;
    assert_eq!(
        s.open_challenge(&join(&encode(&w).unwrap(), &mac), NOW_MS),
        Err(TokenError::BadSignature)
    );
    // Flip one payload byte.
    let mut p = payload.clone();
    *p.last_mut().unwrap() ^= 1;
    assert_eq!(
        s.open_challenge(&join(&p, &mac), NOW_MS),
        Err(TokenError::BadSignature)
    );
}

#[test]
fn tampered_mac_rejected() {
    let (s, _) = svc();
    let t = issue(&s);
    let (payload, mut mac) = parts(&t);
    mac[0] ^= 0x80;
    assert_eq!(
        s.open_challenge(&join(&payload, &mac), NOW_MS),
        Err(TokenError::BadSignature)
    );
    // Wrong-length MACs.
    let (payload, mac) = parts(&t);
    assert!(
        s.open_challenge(&join(&payload, &mac[..31]), NOW_MS)
            .is_err()
    );
    assert!(s.open_challenge(&join(&payload, &[]), NOW_MS).is_err());
    assert!(
        s.open_challenge(&join(&payload, &[mac.as_slice(), &[0]].concat()), NOW_MS)
            .is_err()
    );
}

#[test]
fn each_token_has_one_string_form() {
    // The replay record is keyed on the token string, so a different spelling of the
    // same token must not decode.
    let (s, _) = svc();
    let t = issue(&s);
    let (head, last) = t.split_at(t.len() - 1);
    let accepted = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_"
        .chars()
        .filter(|c| s.open_challenge(&format!("{head}{c}"), NOW_MS).is_ok())
        .count();
    assert_eq!(
        accepted, 1,
        "only the original spelling `{last}` may verify"
    );
}

#[test]
fn garbage_and_truncated_input_is_an_error_not_a_panic() {
    let (s, _) = svc();
    for bad in [
        "", ".", "..", "a.b", "a.", ".b", "é.é", "a.b.c", "!!!.!!!", "\0.\0",
    ] {
        assert!(s.open_challenge(bad, NOW_MS).is_err(), "{bad:?}");
        assert!(s.verify_pass(bad, NOW).is_err(), "{bad:?}");
    }
    let t = issue(&s);
    for n in 0..t.len() {
        if t.is_char_boundary(n) {
            assert!(s.open_challenge(&t[..n], NOW_MS).is_err(), "prefix of {n}");
        }
    }
    // Correctly signed, but the payload is not a challenge.
    let key = s.key(DOMAIN_CHALLENGE).unwrap();
    for junk in [
        &[0xc1u8, 0xff][..],
        &[],
        &[0x91, 0x01],
        &encode(&"x").unwrap(),
    ] {
        let t = join(junk, &hmac(&key, junk));
        assert_eq!(s.open_challenge(&t, NOW_MS), Err(TokenError::Malformed));
    }
}

#[test]
fn oversize_input_rejected_before_parsing() {
    let (s, _) = svc();
    let big = "A".repeat(MAX_TOKEN_LEN + 1);
    assert_eq!(s.open_challenge(&big, NOW_MS), Err(TokenError::TooLong));
    assert_eq!(s.verify_pass(&big, NOW), Err(TokenError::TooLong));
    assert_eq!(s.redeem(&big, SIG, &[], NOW_MS), Err(TokenError::TooLong));
}

#[test]
fn challenge_and_pass_are_not_interchangeable() {
    let (s, _) = svc();
    let chal = issue(&s);
    let pass = s.issue_pass(2, HW, ASN, 3600, NOW).unwrap();
    assert!(s.open_challenge(&pass, NOW_MS).is_err());
    assert!(s.verify_pass(&chal, NOW).is_err());
    assert!(s.redeem(&pass, SIG, &[1, 2, 3, 4], NOW_MS).is_err());
}

#[test]
fn typ_is_checked_even_with_a_valid_signature() {
    let (s, _) = svc();
    // Signed with the right key but carrying the other kind's `typ`.
    let wire = PassWire {
        typ: TYP_CHALLENGE.into(),
        v: 1,
        band: 0,
        iat: NOW,
        exp: NOW + 10,
        hw: HW,
        asn: ASN,
    };
    let t = seal(&s.key(DOMAIN_PASS).unwrap(), &wire).unwrap();
    assert_eq!(s.verify_pass(&t, NOW), Err(TokenError::WrongType));
    let wire = ChallengeWire {
        typ: TYP_PASS.into(),
        v: 1,
        stage: Stage::Probe,
        prefix: [0; 16],
        bits: 8,
        count: 4,
        iat_ms: NOW_MS,
        exp: NOW + 10,
        ctx: None,
        mem: None,
    };
    let t = seal(&s.key(DOMAIN_CHALLENGE).unwrap(), &wire).unwrap();
    assert_eq!(s.open_challenge(&t, NOW_MS), Err(TokenError::WrongType));
}

#[test]
fn old_payload_version_rejected_even_when_signed() {
    let (s, _) = svc();
    let wire = PassWire {
        typ: TYP_PASS.into(),
        v: 0,
        band: 0,
        iat: NOW,
        exp: NOW + 10,
        hw: HW,
        asn: ASN,
    };
    let t = seal(&s.key(DOMAIN_PASS).unwrap(), &wire).unwrap();
    assert_eq!(s.verify_pass(&t, NOW), Err(TokenError::UnsupportedVersion));
    let wire = ChallengeWire {
        typ: TYP_CHALLENGE.into(),
        v: 0,
        stage: Stage::Probe,
        prefix: [0; 16],
        bits: 8,
        count: 4,
        iat_ms: NOW_MS,
        exp: NOW + 10,
        ctx: None,
        mem: None,
    };
    let t = seal(&s.key(DOMAIN_CHALLENGE).unwrap(), &wire).unwrap();
    assert_eq!(
        s.open_challenge(&t, NOW_MS),
        Err(TokenError::UnsupportedVersion)
    );
}

#[test]
fn newer_payload_version_rejected() {
    let (s, _) = svc();
    let wire = PassWire {
        typ: TYP_PASS.into(),
        v: PROTO_VERSION + 1,
        band: 0,
        iat: NOW,
        exp: NOW + 10,
        hw: HW,
        asn: ASN,
    };
    let t = seal(&s.key(DOMAIN_PASS).unwrap(), &wire).unwrap();
    assert_eq!(s.verify_pass(&t, NOW), Err(TokenError::Malformed));
}

#[test]
fn token_from_another_deployment_rejected() {
    let (a, _) = svc();
    let (b, _) = svc();
    assert_eq!(
        b.open_challenge(&issue(&a), NOW_MS),
        Err(TokenError::BadSignature)
    );
    let p = a.issue_pass(1, HW, ASN, 60, NOW).unwrap();
    assert_eq!(b.verify_pass(&p, NOW), Err(TokenError::BadSignature));
}

#[test]
fn expiry_boundary() {
    let (s, _) = svc();
    let t = issue(&s);
    // Expiry is measured in whole seconds: exp = floor(NOW_MS / 1000) + TTL.
    let exp_ms = (NOW + CHALLENGE_TTL_SECS) * 1000;
    assert!(s.open_challenge(&t, exp_ms - 1).is_ok());
    assert_eq!(s.open_challenge(&t, exp_ms), Err(TokenError::Expired));
    assert_eq!(
        s.open_challenge(&t, exp_ms + 1_000_000),
        Err(TokenError::Expired)
    );
    let n = solve(&s, &t, SIG);
    assert_eq!(s.redeem(&t, SIG, &n, exp_ms), Err(TokenError::Expired));
    assert!(s.redeem(&t, SIG, &n, exp_ms - 1).is_ok());

    let p = s.issue_pass(1, HW, ASN, 100, NOW).unwrap();
    assert!(s.verify_pass(&p, NOW + 99).is_ok());
    assert_eq!(s.verify_pass(&p, NOW + 100), Err(TokenError::Expired));
}

#[test]
fn redeem_reports_the_challenge_and_replay_is_refused() {
    let (s, _) = svc();
    let t = s
        .issue_challenge(Stage::Probe, 8, 4, Some(b"ctx"), NOW_MS)
        .unwrap();
    let n = solve(&s, &t, SIG);
    let r = s.redeem(&t, SIG, &n, NOW_MS + 2000).unwrap();
    assert_eq!(
        r,
        Redeemed {
            stage: Stage::Probe,
            bits: 8,
            count: 4,
            work: Work::Hashcash(Puzzle::new(*r.work.prefix(), 8, 4).unwrap()),
            iat_ms: NOW_MS,
            exp: NOW + CHALLENGE_TTL_SECS,
            ctx: Some(b"ctx".to_vec())
        }
    );
    assert_eq!(r.elapsed_ms(NOW_MS + 2000), 2000);
    assert_eq!(r.elapsed_ms(NOW_MS - 5), 0, "clock going back saturates");
    assert_eq!(
        s.redeem(&t, SIG, &n, NOW_MS + 3000),
        Err(TokenError::Replayed)
    );
    // A different valid answer to the same challenge is still a replay.
    let mut other = n.clone();
    *other.last_mut().unwrap() = detomate_pow::solve(
        &Puzzle::new(*s.open_challenge(&t, NOW_MS).unwrap().work.prefix(), 8, 5).unwrap(),
        SIG,
    )[4];
    assert!(other != n);
    assert_eq!(
        s.redeem(&t, SIG, &other, NOW_MS + 3000),
        Err(TokenError::Replayed)
    );
}

#[test]
fn heavy_challenge_roundtrip_and_redeem() {
    let (s, _) = svc();
    let t = issue_heavy(&s, 2, 3);
    let c = s.open_challenge(&t, NOW_MS + 1000).unwrap();
    assert_eq!(c.stage, Stage::Heavy);
    let Work::Heavy(p) = c.work else {
        panic!("not heavy: {:?}", c.work)
    };
    assert_eq!((p.bits(), p.count(), p.mem_log2()), (2, 3, 10));
    assert_eq!((c.iat_ms, c.exp), (NOW_MS, NOW + CHALLENGE_TTL_SECS));
    assert_eq!(c.ctx.as_deref(), Some(&b"ctx"[..]));
    let n = solve(&s, &t, ZERO);
    let r = s.redeem(&t, ZERO, &n, NOW_MS + 4000).unwrap();
    assert_eq!(r.stage, Stage::Heavy);
    assert_eq!((r.bits, r.count, r.work), (2, 3, c.work));
    assert_eq!(r.work.hashes(&n), detomate_pow::heavy_hashes(&p, &n));
    assert_eq!(
        s.redeem(&t, ZERO, &n, NOW_MS + 5000),
        Err(TokenError::Replayed)
    );
}

#[test]
fn heavy_issue_enforces_pow_limits() {
    let (s, _) = svc();
    let issue = |bits, count, mem| s.issue_heavy_challenge(bits, count, mem, None, NOW_MS);
    assert!(issue(12, 8, 20).is_ok());
    assert_eq!(
        issue(13, 4, 16),
        Err(TokenError::Pow(PowError::HeavyBitsTooHigh(13)))
    );
    assert_eq!(
        issue(2, 0, 16),
        Err(TokenError::Pow(PowError::HeavyCountOutOfRange(0)))
    );
    assert_eq!(
        issue(2, 4, 9),
        Err(TokenError::Pow(PowError::MemOutOfRange(9)))
    );
    assert_eq!(
        s.issue_heavy_challenge(2, 4, 16, Some(&[0; 33]), NOW_MS),
        Err(TokenError::Invalid("ctx"))
    );
}

#[test]
fn stage_and_work_must_agree_on_issue_and_open() {
    let (s, _) = svc();
    // Issue: a hash-cash challenge cannot claim the heavy stage.
    assert_eq!(
        s.issue_challenge(Stage::Heavy, 8, 4, None, NOW_MS),
        Err(TokenError::Invalid("stage"))
    );
    // Open: forge correctly signed tokens with the two mismatches.
    let key = s.key(DOMAIN_CHALLENGE).unwrap();
    let wire = |stage, mem| ChallengeWire {
        typ: TYP_CHALLENGE.into(),
        v: PROTO_VERSION,
        stage,
        prefix: [5; 16],
        bits: 2,
        count: 2,
        iat_ms: NOW_MS,
        exp: NOW + CHALLENGE_TTL_SECS,
        ctx: None,
        mem,
    };
    for (stage, mem) in [
        (Stage::Heavy, None),
        (Stage::Probe, Some(10)),
        (Stage::Passive, Some(10)),
    ] {
        let t = seal(&key, &wire(stage, mem)).unwrap();
        assert_eq!(
            s.open_challenge(&t, NOW_MS),
            Err(TokenError::Invalid("stage")),
            "{stage:?} mem {mem:?}"
        );
        assert_eq!(
            s.redeem(&t, ZERO, &[0, 1], NOW_MS),
            Err(TokenError::Invalid("stage"))
        );
    }
    // The matching combinations open.
    for (stage, mem) in [(Stage::Probe, None), (Stage::Heavy, Some(10))] {
        let t = seal(&key, &wire(stage, mem)).unwrap();
        assert!(s.open_challenge(&t, NOW_MS).is_ok());
    }
    // A forged out-of-range mem is a pow error, not a panic or an allocation.
    let t = seal(&key, &wire(Stage::Heavy, Some(30))).unwrap();
    assert_eq!(
        s.open_challenge(&t, NOW_MS),
        Err(TokenError::Pow(PowError::MemOutOfRange(30)))
    );
}

/// The payload of a stage-2 challenge as it was before heavy existed.
#[derive(Serialize)]
struct LegacyChallengeWire {
    typ: String,
    v: u8,
    stage: Stage,
    prefix: [u8; 16],
    bits: u8,
    count: u8,
    iat_ms: u64,
    exp: u64,
    ctx: Option<Vec<u8>>,
}

#[test]
fn stage2_wire_bytes_are_unchanged_and_old_tokens_open() {
    let (s, _) = svc();
    let key = s.key(DOMAIN_CHALLENGE).unwrap();
    let legacy = LegacyChallengeWire {
        typ: TYP_CHALLENGE.into(),
        v: PROTO_VERSION,
        stage: Stage::Probe,
        prefix: [7; 16],
        bits: 6,
        count: 3,
        iat_ms: NOW_MS,
        exp: NOW + CHALLENGE_TTL_SECS,
        ctx: Some(b"ctx".to_vec()),
    };
    // An old-format token (no `mem` key) opens as hash-cash and is redeemable.
    let old = seal(&key, &legacy).unwrap();
    let c = s.open_challenge(&old, NOW_MS).unwrap();
    assert_eq!(c.stage, Stage::Probe);
    assert_eq!(c.work, Work::Hashcash(Puzzle::new([7; 16], 6, 3).unwrap()));
    let n = solve(&s, &old, SIG);
    assert_eq!(s.redeem(&old, SIG, &n, NOW_MS).unwrap().work, c.work);
    // The current encoder writes the very same bytes for a stage-2 challenge, with and
    // without ctx, and the word `mem` appears nowhere.
    for ctx in [Some(b"ctx".to_vec()), None] {
        let current = ChallengeWire {
            typ: TYP_CHALLENGE.into(),
            v: PROTO_VERSION,
            stage: Stage::Probe,
            prefix: [7; 16],
            bits: 6,
            count: 3,
            iat_ms: NOW_MS,
            exp: NOW + CHALLENGE_TTL_SECS,
            ctx: ctx.clone(),
            mem: None,
        };
        let old = LegacyChallengeWire {
            ctx,
            ..LegacyChallengeWire {
                typ: TYP_CHALLENGE.into(),
                v: PROTO_VERSION,
                stage: Stage::Probe,
                prefix: [7; 16],
                bits: 6,
                count: 3,
                iat_ms: NOW_MS,
                exp: NOW + CHALLENGE_TTL_SECS,
                ctx: None,
            }
        };
        let bytes = encode(&current).unwrap();
        assert_eq!(bytes, encode(&old).unwrap());
        assert!(!bytes.windows(3).any(|w| w == b"mem"));
    }
    // And a freshly issued stage-2 token has no `mem` key; a heavy one does.
    let (payload, _) = parts(&issue(&s));
    assert!(!payload.windows(3).any(|w| w == b"mem"));
    let (payload, _) = parts(&issue_heavy(&s, 1, 1));
    assert!(payload.windows(3).any(|w| w == b"mem"));
}

#[test]
fn heavy_and_stage2_tokens_do_not_redeem_as_each_other() {
    let (s, st) = svc();
    // Flipping `mem` in a signed payload breaks the signature, both ways.
    let t = issue(&s);
    let (payload, mac) = parts(&t);
    let mut w: ChallengeWire = decode(&payload, 1024).unwrap();
    w.mem = Some(10);
    assert_eq!(
        s.open_challenge(&join(&encode(&w).unwrap(), &mac), NOW_MS),
        Err(TokenError::BadSignature)
    );
    let h = issue_heavy(&s, 1, 1);
    let (payload, mac) = parts(&h);
    let mut w: ChallengeWire = decode(&payload, 1024).unwrap();
    w.mem = None;
    assert_eq!(
        s.open_challenge(&join(&encode(&w).unwrap(), &mac), NOW_MS),
        Err(TokenError::BadSignature)
    );

    // Heavy token (12 bits) given a nonce that is a perfectly good 0-bit hash-cash answer.
    let heavy = s.issue_heavy_challenge(12, 1, 10, None, NOW_MS).unwrap();
    let Work::Heavy(hp) = s.open_challenge(&heavy, NOW_MS).unwrap().work else {
        unreachable!()
    };
    let weak = (0..)
        .find(|&k| detomate_pow::verify_heavy(&hp, ZERO, &[k]).is_err())
        .unwrap();
    let easy = s.issue_challenge(Stage::Probe, 0, 1, None, NOW_MS).unwrap();
    assert!(matches!(
        s.redeem(&heavy, ZERO, &[weak], NOW_MS),
        Err(TokenError::Pow(PowError::TooFewBits(0)))
    ));
    assert_eq!(st.len(), 0);
    assert!(s.redeem(&easy, ZERO, &[weak], NOW_MS).is_ok());

    // And the other way: a stage-2 token (12 bits) given a nonce that is a good 0-bit
    // heavy answer.
    let hard = s
        .issue_challenge(Stage::Probe, 12, 1, None, NOW_MS)
        .unwrap();
    let Work::Hashcash(cp) = s.open_challenge(&hard, NOW_MS).unwrap().work else {
        unreachable!()
    };
    let weak = (0..)
        .find(|&k| detomate_pow::verify(&cp, ZERO, &[k]).is_err())
        .unwrap();
    let easy = s.issue_heavy_challenge(0, 1, 10, None, NOW_MS).unwrap();
    assert!(matches!(
        s.redeem(&hard, ZERO, &[weak], NOW_MS),
        Err(TokenError::Pow(PowError::TooFewBits(0)))
    ));
    assert!(s.redeem(&easy, ZERO, &[weak], NOW_MS).is_ok());
}

#[test]
fn heavy_replay_is_refused_and_a_wrong_answer_burns_nothing() {
    let (s, st) = svc();
    let t = issue_heavy(&s, 3, 2);
    let n = solve(&s, &t, ZERO);
    // Wrong binding (heavy answers are bound to the zero signals hash), wrong count and
    // a non-solution all leave the challenge redeemable and store nothing.
    let Work::Heavy(hp) = s.open_challenge(&t, NOW_MS).unwrap().work else {
        unreachable!()
    };
    // At 3 bits and 2 solutions, the answer for ZERO also solves about 1 other binding in
    // 64 (the prefix is random): take one it does not solve.
    let other = (1..=u8::MAX)
        .map(|b| {
            let mut o = ZERO;
            o[0] = b;
            o
        })
        .find(|&o| detomate_pow::verify_heavy(&hp, o, &n).is_err())
        .unwrap();
    assert!(matches!(
        s.redeem(&t, other, &n, NOW_MS),
        Err(TokenError::Pow(_))
    ));
    assert!(matches!(
        s.redeem(&t, ZERO, &n[..1], NOW_MS),
        Err(TokenError::Pow(PowError::WrongCount { .. }))
    ));
    let one = HeavyPuzzle::new(*hp.prefix(), 3, 1, 10).unwrap();
    let weak = (n[0] + 1..)
        .find(|&k| detomate_pow::verify_heavy(&one, ZERO, &[k]).is_err())
        .unwrap();
    assert_eq!(
        s.redeem(&t, ZERO, &[n[0], weak], NOW_MS),
        Err(TokenError::Pow(PowError::TooFewBits(1)))
    );
    assert_eq!(st.len(), 0, "failures must store nothing");
    assert!(s.redeem(&t, ZERO, &n, NOW_MS).is_ok());
    assert_eq!(st.len(), 1);
    assert_eq!(s.redeem(&t, ZERO, &n, NOW_MS), Err(TokenError::Replayed));
    assert_eq!(st.len(), 1);
}

#[test]
fn failed_pow_does_not_consume_the_challenge() {
    let (s, st) = svc();
    let t = issue(&s);
    let n = solve(&s, &t, SIG);
    let mut other_sig = SIG;
    other_sig[0] ^= 1;
    assert!(matches!(
        s.redeem(&t, other_sig, &n, NOW_MS),
        Err(TokenError::Pow(_))
    ));
    assert!(matches!(
        s.redeem(&t, SIG, &n[..2], NOW_MS),
        Err(TokenError::Pow(_))
    ));
    assert!(matches!(
        s.redeem(&t, SIG, &[1, 1, 1, 1], NOW_MS),
        Err(TokenError::Pow(_))
    ));
    assert_eq!(st.len(), 0, "failures must store nothing");
    assert!(s.redeem(&t, SIG, &n, NOW_MS).is_ok());
    assert_eq!(st.len(), 1);
}

#[test]
fn concurrent_redeem_succeeds_exactly_once() {
    let (s, _) = svc();
    let s = Arc::new(s);
    let t = issue(&s);
    let n = solve(&s, &t, SIG);
    let barrier = Arc::new(Barrier::new(16));
    let handles: Vec<_> = (0..16)
        .map(|_| {
            let (s, t, n, b) = (s.clone(), t.clone(), n.clone(), barrier.clone());
            std::thread::spawn(move || {
                b.wait();
                s.redeem(&t, SIG, &n, NOW_MS)
            })
        })
        .collect();
    let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
    assert!(
        results
            .iter()
            .filter(|r| r.is_err())
            .all(|r| *r == Err(TokenError::Replayed))
    );
}

#[test]
fn memory_storage_evicts_expired_keys() {
    let st = MemoryStorage::new();
    assert_eq!(st.insert_if_absent([1; 32], 100, 0), Ok(true));
    assert_eq!(st.insert_if_absent([2; 32], 200, 0), Ok(true));
    assert_eq!(st.insert_if_absent([1; 32], 100, 99), Ok(false));
    assert_eq!(st.len(), 2);
    // At its expiry the key is forgotten; the other is kept.
    assert_eq!(st.insert_if_absent([3; 32], 300, 100), Ok(true));
    assert_eq!(st.len(), 2);
    assert_eq!(st.insert_if_absent([2; 32], 200, 100), Ok(false));
    assert_eq!(st.insert_if_absent([1; 32], 400, 100), Ok(true));
    assert_eq!(st.insert_if_absent([4; 32], 500, 1000), Ok(true));
    assert_eq!(st.len(), 1);
}

#[test]
fn memory_storage_secret_is_stable_until_rotated() {
    let st = MemoryStorage::new();
    let a = st.get_or_create_secret().unwrap();
    assert_eq!(a.as_bytes(), st.get_or_create_secret().unwrap().as_bytes());
    st.rotate_secret().unwrap();
    assert_ne!(a.as_bytes(), st.get_or_create_secret().unwrap().as_bytes());
    assert_eq!(format!("{a:?}"), "Secret(<redacted>)");
}

#[test]
fn rotation_invalidates_challenges_and_pass_notes() {
    let (s, _) = svc();
    let t = issue(&s);
    let n = solve(&s, &t, SIG);
    let p = s.issue_pass(2, HW, ASN, 3600, NOW).unwrap();
    s.rotate_secret().unwrap();
    assert_eq!(s.open_challenge(&t, NOW_MS), Err(TokenError::BadSignature));
    assert_eq!(s.redeem(&t, SIG, &n, NOW_MS), Err(TokenError::BadSignature));
    assert_eq!(s.verify_pass(&p, NOW), Err(TokenError::BadSignature));
}

#[test]
fn pass_roundtrip_and_limits() {
    let (s, _) = svc();
    let p = s.issue_pass(3, HW, ASN, 86_400, NOW).unwrap();
    assert_eq!(
        s.verify_pass(&p, NOW + 5),
        Ok(Pass {
            band: 3,
            iat: NOW,
            exp: NOW + 86_400,
            hw: HW,
            asn: ASN,
        })
    );
    assert_eq!(
        s.issue_pass(4, HW, ASN, 60, NOW),
        Err(TokenError::Invalid("band"))
    );
    assert_eq!(
        s.issue_pass(0, HW, ASN, 0, NOW),
        Err(TokenError::Invalid("ttl"))
    );
    assert_eq!(
        s.issue_pass(0, HW, ASN, MAX_PASS_TTL_SECS + 1, NOW),
        Err(TokenError::Invalid("ttl"))
    );
    assert!(s.issue_pass(0, HW, ASN, MAX_PASS_TTL_SECS, NOW).is_ok());
    assert_eq!(
        s.issue_pass(0, HW, ASN, 60, u64::MAX),
        Err(TokenError::Invalid("time"))
    );
}

#[test]
fn pass_tampering_rejected() {
    let (s, _) = svc();
    let p = s.issue_pass(0, HW, ASN, 3600, NOW).unwrap();
    let (payload, mac) = parts(&p);
    let mut w: PassWire = decode(&payload, 1024).unwrap();
    w.band = 3;
    assert_eq!(
        s.verify_pass(&join(&encode(&w).unwrap(), &mac), NOW),
        Err(TokenError::BadSignature)
    );
}

#[test]
fn hw_class_hash_is_stable_per_deployment_only() {
    let (a, _) = svc();
    let (b, _) = svc();
    let f = b"arm64|l2-big|shader-3";
    assert_eq!(a.hw_class_hash(f).unwrap(), a.hw_class_hash(f).unwrap());
    assert_ne!(a.hw_class_hash(f).unwrap(), b.hw_class_hash(f).unwrap());
    assert_ne!(
        a.hw_class_hash(f).unwrap(),
        a.hw_class_hash(b"x86").unwrap()
    );
    let before = a.hw_class_hash(f).unwrap();
    a.rotate_secret().unwrap();
    assert_ne!(before, a.hw_class_hash(f).unwrap());
}

#[test]
fn subkeys_are_domain_separated() {
    let secret = Secret::from_bytes([5; 32]);
    let c = subkey(&secret, DOMAIN_CHALLENGE);
    let p = subkey(&secret, DOMAIN_PASS);
    let h = subkey(&secret, DOMAIN_HW);
    let a = subkey(&secret, DOMAIN_ASN);
    let l = subkey(&secret, DOMAIN_LABEL);
    let all = [&*c, &*p, &*h, &*a, &*l];
    for (i, x) in all.iter().enumerate() {
        for y in &all[i + 1..] {
            assert_ne!(x, y);
        }
    }
    assert_ne!(*c, *secret.as_bytes());
}

#[test]
fn asn_hash_is_keyed_and_distinguishes_networks() {
    let (a, _) = svc();
    let (b, _) = svc();
    assert_eq!(
        a.asn_hash(Some(64500)).unwrap(),
        a.asn_hash(Some(64500)).unwrap()
    );
    assert_ne!(
        a.asn_hash(Some(64500)).unwrap(),
        a.asn_hash(Some(64501)).unwrap()
    );
    assert_ne!(
        a.asn_hash(Some(64500)).unwrap(),
        b.asn_hash(Some(64500)).unwrap()
    );
    // An unknown network hashes as ASN 0, and is not the hardware hash of the same bytes.
    assert_eq!(a.asn_hash(None).unwrap(), a.asn_hash(Some(0)).unwrap());
    assert_ne!(
        a.asn_hash(None).unwrap(),
        a.hw_class_hash(&0u32.to_be_bytes()).unwrap()
    );
}

#[test]
fn a_pass_note_has_a_use_budget_that_expires_with_it() {
    let (s, st) = svc();
    let note = s.issue_pass(1, HW, ASN, 100, NOW).unwrap();
    let other = s.issue_pass(1, HW, ASN, 100, NOW + 1).unwrap();
    let p = s.verify_pass(&note, NOW).unwrap();
    for _ in 0..3 {
        assert!(s.spend_pass(&note, &p, 3, NOW).unwrap());
    }
    assert!(!s.spend_pass(&note, &p, 3, NOW).unwrap());
    assert!(!s.spend_pass(&note, &p, 3, NOW + 50).unwrap());
    // Another note has its own budget.
    let q = s.verify_pass(&other, NOW + 1).unwrap();
    assert!(s.spend_pass(&other, &q, 3, NOW + 1).unwrap());
    // The count is forgotten once the note has expired.
    assert_eq!(st.uses_len(), 2);
    let third = s.issue_pass(1, HW, ASN, 100, NOW + 500).unwrap();
    let r = s.verify_pass(&third, NOW + 500).unwrap();
    assert!(s.spend_pass(&third, &r, 3, NOW + 500).unwrap());
    assert_eq!(st.uses_len(), 1);
}

#[test]
fn a_shared_label_secret_shares_labels_and_nothing_else() {
    let shared = Secret::from_bytes([9; 32]);
    let (a, _) = svc();
    let (b, _) = svc();
    let (a, b) = (
        a.with_label_secret(shared.clone()),
        b.with_label_secret(shared),
    );
    // Labels signed by one instance verify on the other...
    let m = a.label_mac(b"human-phone.abc123def456").unwrap();
    assert!(b.label_mac_ok(b"human-phone.abc123def456", &m).unwrap());
    // ...a different label secret does not...
    let (c, _) = svc();
    let c = c.with_label_secret(Secret::from_bytes([8; 32]));
    assert!(!c.label_mac_ok(b"human-phone.abc123def456", &m).unwrap());
    // ...and an instance without one keeps its own secret.
    let (d, _) = svc();
    assert!(!d.label_mac_ok(b"human-phone.abc123def456", &m).unwrap());
    // Challenges are still under each instance's own secret.
    let ch = a.issue_challenge(Stage::Probe, 8, 1, None, NOW_MS).unwrap();
    assert!(b.open_challenge(&ch, NOW_MS).is_err());
}

fn claims() -> ResponseClaims {
    ResponseClaims {
        sitekey: "s".repeat(64),
        host: "h".repeat(253),
        action: "a".repeat(32),
        cdata: "c".repeat(255),
        run: "r".repeat(22),
        iat_ms: NOW_MS,
        pass: true,
    }
}

#[test]
fn response_tokens_hold_their_claims_and_are_spent_once() {
    let (s, _) = svc();
    let want = claims();
    let t = s.issue_response(&want).unwrap();
    assert!(t.len() <= MAX_TOKEN_LEN, "{}", t.len());
    assert_eq!(s.open_response(&t).unwrap(), want);
    let last = NOW_MS + RESPONSE_TTL_MS;
    assert!(!want.expired(last) && want.expired(last + 1));
    // The first redemption counts, also in the last valid millisecond; a second one never does.
    assert!(s.spend_response(&t, &want, last).unwrap());
    assert!(!s.spend_response(&t, &want, last).unwrap());
}

#[test]
fn response_tokens_are_their_own_kind() {
    let (s, _) = svc();
    let t = s.issue_response(&claims()).unwrap();
    assert_eq!(s.verify_pass(&t, NOW), Err(TokenError::BadSignature));
    assert_eq!(s.open_response(&issue(&s)), Err(TokenError::BadSignature));
    let (other, _) = svc();
    assert_eq!(other.open_response(&t), Err(TokenError::BadSignature));
    let too_big = ResponseClaims {
        cdata: "c".repeat(2000),
        ..claims()
    };
    assert_eq!(s.issue_response(&too_big), Err(TokenError::TooLong));
}

#[test]
fn label_macs_are_keyed_and_checked_in_constant_time_form() {
    let (a, _) = svc();
    let (b, _) = svc();
    let m = a.label_mac(b"human-phone.abc123def456").unwrap();
    assert!(a.label_mac_ok(b"human-phone.abc123def456", &m).unwrap());
    assert!(!a.label_mac_ok(b"human-phone.abc123def457", &m).unwrap());
    assert!(!b.label_mac_ok(b"human-phone.abc123def456", &m).unwrap());
    assert!(
        !a.label_mac_ok(b"human-phone.abc123def456", &m[..7])
            .unwrap()
    );
}
