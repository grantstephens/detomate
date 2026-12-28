//! `upload_vs_network`: how fast the upload test next to the heavy solve ran, timed by the
//! server (`cli["upload_vs_network"]["ms"]` for `bytes` received) and by the client (`cli_ms`),
//! next to the network class of the address. Rules: docs/contracts/modules.md, section 10.
//!
//! Behind a proxy that buffers request bodies (Cloudflare always) the server's own body time `ms`
//! reads about 0 whatever the visitor's line. The service therefore also injects `ms_adj` (the sum
//! of per-chunk body time plus the chunk spacing beyond one round trip, on the service clock),
//! `rtt_ms` and `detail` (`[bytes, body_ms, gap]` per chunk); the rule is then judged on the
//! corrected figure, and the per-chunk rate series is recorded. Without `ms_adj` nothing changes.
//!
//! The evidence always carries the measurement in `val`. Its strength is zero except for one small
//! human-direction rule: on a residential or mobile address, a rate inside the span that real lines
//! of that kind gave (and not the datacenter-class rate) counts as "consistent with an access line".
//!
//! The upload is also a price the visit is asked to pay. Not sending it, or sending it from another
//! network than the visit's, is a small piece of bot evidence; it never refuses by itself.

use detomate_core::Module;
use detomate_proto::{
    Direction, Evidence, Feed, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion, Silence,
    Stage, Value,
};

use crate::util;

// UNVERIFIED: set from the first datapoints (docs/plan.md, "Wired fixed-line client"); recalibrate.
// Server-timed rates seen on access lines: phone mobile 0.5-3.7, VPN 0.7-4, home wired 16-37, phone
// on home wifi 19-31 Mbit/s; a Cloudflare Worker (datacenter) read 51-84. NOTE the 16-37 is the limit
// of the home line the demo server also sits behind, so the upper edge belongs to this deployment.
const RATE_BAND: (f64, f64) = (0.3, 45.0);
/// Less than this arrived, or took less than `MIN_MS`: the rate is dominated by the 1 ms clock and
/// by the first read, so it says nothing.
const MIN_BYTES: f64 = 65_536.0;
const MIN_MS: f64 = 25.0;
// UNVERIFIED: small on purpose; with weight 0.4 this is 0.12 nats toward "not proxied".
const HUMAN_STR: f32 = 0.3;
// UNVERIFIED: small on purpose; with weight 0.4 these are 0.2 and 0.3 nats.
const SKIPPED_STR: f32 = 0.5;
const ELSEWHERE_STR: f32 = 0.75;
/// At most this many `detail` rows are read (the service records at most as many chunks).
const DETAIL_MAX: usize = 16;
/// `buffered` needs a corrected time of at least this many ms ...
const BUFFERED_MIN_MS: f64 = 100.0;
/// ... of which the raw body time is at most this fraction.
const BUFFERED_RAW_FRAC: f64 = 0.2;

/// A finite, non-negative number under `key`; anything else counts as absent.
fn get_nonneg(up: &Value, key: &str) -> Option<f64> {
    util::get_num(up, key).filter(|x| *x >= 0.0)
}

/// Per-chunk rates (Mbit/s) from `detail`: `bytes*8/t/1000` with `t = body + max(0, gap - rtt)`.
/// Rows that are not three finite non-negative numbers, or with `t <= 0`, are skipped.
fn chunk_rates(up: &Value, rtt: f64) -> Vec<f64> {
    let Some(Value::Array(rows)) = util::get(up, "detail") else {
        return Vec::new();
    };
    rows.iter()
        .take(DETAIL_MAX)
        .filter_map(|row| {
            let Value::Array(r) = row else { return None };
            let [b, body, gap] = r.as_slice() else {
                return None;
            };
            let (b, body, gap) = (util::num(b)?, util::num(body)?, util::num(gap)?);
            if b < 0.0 || body < 0.0 || gap < 0.0 {
                return None;
            }
            let t = body + (gap - rtt).max(0.0);
            (t > 0.0).then(|| b * 8.0 / t / 1000.0)
        })
        .filter(|r| r.is_finite())
        .collect()
}

pub struct UploadVsNetwork {
    decl: ModuleDecl,
}

impl UploadVsNetwork {
    pub fn new() -> Self {
        Self {
            decl: util::decl(
                "upload_vs_network",
                Stage::Heavy,
                &[Need::ClientScript],
                &[Feed::Proxy, Feed::Bot],
                Silence::Ignore,
                0.4,
                0.4,
            ),
        }
    }
}

impl Default for UploadVsNetwork {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for UploadVsNetwork {
    fn decl(&self) -> &ModuleDecl {
        &self.decl
    }

    fn run(&self, input: &ModuleInput) -> ModuleOutput {
        // `input.cli` is this module's own payload: `{bytes, ms, chunks, cli_ms}` plus, when the
        // service had chunk timings, `{ms_adj, rtt_ms, detail}`.
        let Some(up) = input.cli.as_ref() else {
            return ModuleOutput::no_opinion(NoOpinion::NoAnswer);
        };
        let toll = toll(up);
        let (Some(bytes), Some(ms)) = (
            util::get_num(up, "bytes").filter(|b| *b > 0.0),
            util::get_num(up, "ms").filter(|m| *m >= 0.0),
        ) else {
            return match toll {
                Some(item) => ModuleOutput::evidence(vec![item]),
                None => ModuleOutput::no_opinion(NoOpinion::NoAnswer),
            };
        };
        let cli_ms = util::get_num(up, "cli_ms");
        // The service clock has millisecond resolution: a body that arrived within one tick is a
        // datapoint ("faster than we can time"), not a missing one.
        let mbps = (ms > 0.0).then(|| bytes * 8.0 / ms / 1000.0);
        let ms_adj = get_nonneg(up, "ms_adj");
        let rtt_ms = get_nonneg(up, "rtt_ms");
        let ms_eff = ms_adj.filter(|a| *a >= ms).unwrap_or(ms);
        let mbps_adj = (ms_eff > 0.0).then(|| bytes * 8.0 / ms_eff / 1000.0);
        let buffered = ms_adj.is_some_and(|a| a >= BUFFERED_MIN_MS && ms <= BUFFERED_RAW_FRAC * a);
        let rates = chunk_rates(up, rtt_ms.unwrap_or(0.0));
        let opt = |v: Option<f64>| v.filter(|x| x.is_finite()).map_or(Value::Nil, Value::from);
        let val = util::map([
            ("bytes", Value::from(bytes)),
            ("ms", Value::from(ms)),
            ("chunks", opt(util::get_num(up, "chunks"))),
            ("mbps", opt(mbps)),
            ("cli_ms", opt(cli_ms)),
            (
                "cli_mbps",
                opt(cli_ms
                    .filter(|m| *m > 0.0)
                    .map(|m| bytes * 8.0 / m / 1000.0)),
            ),
            ("net", Value::from(util::class_name(input.sig.asn_class))),
            ("ms_adj", opt(ms_adj)),
            ("mbps_adj", opt(mbps_adj)),
            ("rtt_ms", opt(rtt_ms)),
            ("buffered", Value::Boolean(buffered)),
            ("rate_first", opt(rates.first().copied())),
            ("rate_last", opt(rates.last().copied())),
            ("rate_min", opt(rates.iter().copied().reduce(f64::min))),
            ("rate_max", opt(rates.iter().copied().reduce(f64::max))),
        ]);
        let fits = util::is_access_line(input.sig.asn_class)
            && bytes >= MIN_BYTES
            && ms_eff >= MIN_MS
            && mbps_adj.is_some_and(|r| (RATE_BAND.0..=RATE_BAND.1).contains(&r));
        let (strength, why) = if fits {
            (HUMAN_STR, "upload rate fits a residential or mobile line")
        } else {
            (0.0, "upload measured")
        };
        let mut items = vec![util::ev(val, Direction::Human, Feed::Proxy, strength, why)];
        items.extend(toll);
        ModuleOutput::evidence(items)
    }
}

/// Bot evidence from how the asked-for upload was paid: `up_elsewhere`, or less than half of
/// `up_asked` with the client done in under half of `up_budget_ms`. A slow line usually spends its
/// budget and is not charged, but a very slow or stalled one can be: a chunk the client aborts at
/// the budget never arrives through a buffering proxy, so it counts as neither sent nor spent.
fn toll(up: &Value) -> Option<Evidence> {
    let (str, why) = if util::get(up, "up_elsewhere") == Some(&Value::Boolean(true)) {
        (
            ELSEWHERE_STR,
            "the upload came from a different network than the visit",
        )
    } else {
        let asked = get_nonneg(up, "up_asked")?;
        let spent = get_nonneg(up, "up_spent_ms")?;
        let budget = get_nonneg(up, "up_budget_ms")?;
        let sent = get_nonneg(up, "bytes").unwrap_or(0.0);
        if sent * 2.0 >= asked || spent * 2.0 >= budget {
            return None;
        }
        (SKIPPED_STR, "did not send the upload it was asked for")
    };
    Some(util::ev(Value::Nil, Direction::Bot, Feed::Bot, str, why))
}

#[cfg(test)]
mod tests {
    use super::*;
    use detomate_proto::validate::{validate_decl, validate_output};
    use detomate_proto::{AsnClass, Signals};

    fn run_with(sig: Signals, cli: Option<Value>) -> ModuleOutput {
        let m = UploadVsNetwork::new();
        let mut i = ModuleInput::new(Stage::Heavy, 0, sig);
        i.cli = cli;
        let out = m.run(&i);
        validate_output(m.decl(), &out).unwrap();
        out
    }

    fn up(pairs: &[(&str, Value)]) -> Option<Value> {
        Some(Value::Map(
            pairs
                .iter()
                .map(|(k, v)| (Value::from(*k), v.clone()))
                .collect(),
        ))
    }

    fn val<'a>(out: &'a ModuleOutput, k: &str) -> &'a Value {
        util::get(&out.ev[0].val, k).unwrap_or_else(|| panic!("no {k}"))
    }

    #[test]
    fn decl_matches_contract() {
        let m = UploadVsNetwork::new();
        validate_decl(m.decl()).unwrap();
        let d = m.decl();
        assert_eq!(d.n, "upload_vs_network");
        assert_eq!(d.stage, Stage::Heavy);
        assert_eq!(d.needs, vec![Need::ClientScript]);
        assert_eq!(d.feeds, vec![Feed::Proxy, Feed::Bot]);
        assert_eq!(d.silence, Silence::Ignore);
        assert_eq!((d.w, d.cap), (0.4, 0.4));
    }

    #[test]
    fn missing_or_unusable_measurement_is_no_answer() {
        let none = ModuleOutput::no_opinion(NoOpinion::NoAnswer);
        let f = |x: i64| Value::from(x);
        let d = |x: f64| Value::from(x);
        for cli in [
            None,
            Some(util::map([])),
            up(&[]),
            up(&[("bytes", f(1000))]),
            up(&[("ms", f(10))]),
            up(&[("bytes", f(1000)), ("ms", f(-5))]),
            up(&[("bytes", f(0)), ("ms", f(5))]),
            up(&[("bytes", f(1000)), ("ms", d(f64::NAN))]),
            up(&[("bytes", f(1000)), ("ms", Value::from("10"))]),
            up(&[("bytes", d(f64::INFINITY)), ("ms", f(10))]),
            up(&[("cli_ms", f(10))]),
            Some(f(7)),
        ] {
            assert_eq!(run_with(Signals::default(), cli), none);
        }
    }

    #[test]
    fn an_unpaid_upload_counts_only_when_there_was_time_to_pay_it() {
        let paid = |bytes: u64, spent: u64, elsewhere: bool| {
            let out = run_with(
                Signals::default(),
                up(&[
                    ("bytes", Value::from(bytes)),
                    ("ms", Value::from(5)),
                    ("up_asked", Value::from(1_000_000)),
                    ("up_spent_ms", Value::from(spent)),
                    ("up_budget_ms", Value::from(6000)),
                    ("up_elsewhere", Value::Boolean(elsewhere)),
                ]),
            );
            out.ev
                .iter()
                .filter(|e| e.feed == Feed::Bot)
                .map(|e| e.str)
                .collect::<Vec<_>>()
        };
        assert_eq!(paid(0, 0, false), [SKIPPED_STR], "nothing sent at all");
        assert_eq!(paid(32_768, 40, false), [SKIPPED_STR], "one token chunk");
        assert!(paid(500_000, 40, false).is_empty(), "half of it arrived");
        assert!(paid(32_768, 3000, false).is_empty(), "a slow line");
        assert_eq!(paid(1_000_000, 900, true), [ELSEWHERE_STR]);
    }

    #[test]
    fn measurement_becomes_zero_strength_evidence() {
        let sig = Signals {
            asn_class: Some(AsnClass::Hosting),
            ..Signals::default()
        };
        let out = run_with(
            sig,
            up(&[
                ("bytes", Value::from(500_000)),
                ("ms", Value::from(400)),
                ("cli_ms", Value::from(500.0)),
                ("chunks", Value::from(3)),
            ]),
        );
        assert_eq!(util::num(val(&out, "chunks")), Some(3.0));
        assert_eq!(out.ev.len(), 1);
        let e = &out.ev[0];
        assert_eq!((e.dir, e.feed, e.str), (Direction::Human, Feed::Proxy, 0.0));
        assert_eq!(e.why, "upload measured");
        assert_eq!(util::num(val(&out, "mbps")), Some(10.0));
        assert_eq!(util::num(val(&out, "cli_mbps")), Some(8.0));
        assert_eq!(util::get_str(&out.ev[0].val, "net"), Some("hosting"));
    }

    #[test]
    fn a_body_inside_one_clock_tick_is_a_datapoint_without_a_rate() {
        let out = run_with(
            Signals::default(),
            up(&[("bytes", Value::from(524288)), ("ms", Value::from(0))]),
        );
        assert_eq!(out.ev.len(), 1);
        assert_eq!(util::num(val(&out, "ms")), Some(0.0));
        assert_eq!(val(&out, "mbps"), &Value::Nil);
        assert_eq!(val(&out, "chunks"), &Value::Nil);
    }

    #[test]
    fn client_time_is_optional_and_a_zero_one_gives_no_rate() {
        let out = run_with(
            Signals::default(),
            up(&[("bytes", Value::from(1000)), ("ms", Value::from(8))]),
        );
        assert_eq!(val(&out, "cli_ms"), &Value::Nil);
        assert_eq!(val(&out, "cli_mbps"), &Value::Nil);
        assert_eq!(util::get_str(&out.ev[0].val, "net"), Some("unknown"));
        let out = run_with(
            Signals::default(),
            up(&[
                ("bytes", Value::from(1000)),
                ("ms", Value::from(8)),
                ("cli_ms", Value::from(0)),
            ]),
        );
        assert_eq!(util::num(val(&out, "cli_ms")), Some(0.0));
        assert_eq!(val(&out, "cli_mbps"), &Value::Nil);
    }

    fn rate(class: Option<AsnClass>, bytes: i64, ms: i64) -> ModuleOutput {
        let sig = Signals {
            asn_class: class,
            ..Signals::default()
        };
        let out = run_with(
            sig,
            up(&[("bytes", Value::from(bytes)), ("ms", Value::from(ms))]),
        );
        assert_eq!(out.ev.len(), 1);
        out
    }

    fn strength(out: &ModuleOutput) -> f32 {
        let e = &out.ev[0];
        assert_eq!((e.dir, e.feed), (Direction::Human, Feed::Proxy));
        e.str
    }

    #[test]
    fn an_access_line_rate_is_small_human_evidence() {
        // Seen on real lines: home wifi phone 30.8 Mbit/s (512 KiB in 136 ms), mobile 1.9 (244 KB in
        // 1079 ms), wired home 26.2 (512 KiB in 160 ms).
        for (class, bytes, ms) in [
            (AsnClass::Residential, 524_288, 136),
            (AsnClass::Residential, 524_288, 160),
            (AsnClass::Mobile, 249_856, 1079),
        ] {
            let out = rate(Some(class), bytes, ms);
            assert_eq!(strength(&out), HUMAN_STR, "{class:?} {bytes} {ms}");
        }
    }

    #[test]
    fn the_rate_band_edges_are_inclusive_and_a_datacenter_rate_is_outside() {
        // Bytes that make exactly `mbps` over `ms` milliseconds.
        let at = |mbps: f64, ms: i64| {
            rate(
                Some(AsnClass::Residential),
                (mbps * 1000.0 * ms as f64 / 8.0) as i64,
                ms,
            )
        };
        assert_eq!(strength(&at(45.0, 100)), HUMAN_STR);
        assert_eq!(strength(&at(0.3, 3000)), HUMAN_STR);
        assert_eq!(strength(&at(46.0, 100)), 0.0);
        assert_eq!(strength(&at(0.29, 3000)), 0.0);
        // A Cloudflare Worker read 51-84 Mbit/s.
        assert_eq!(
            strength(&rate(Some(AsnClass::Residential), 524_288, 70)),
            0.0
        );
        assert_eq!(
            strength(&rate(Some(AsnClass::Residential), 524_288, 50)),
            0.0
        );
    }

    #[test]
    fn thin_or_instant_measurements_and_other_classes_get_no_strength() {
        // Too few bytes, too little time (1 ms clock), zero ms.
        assert_eq!(
            strength(&rate(Some(AsnClass::Residential), 32_768, 200)),
            0.0
        );
        assert_eq!(
            strength(&rate(Some(AsnClass::Residential), 524_288, 24)),
            0.0
        );
        assert_eq!(
            strength(&rate(Some(AsnClass::Residential), 524_288, 0)),
            0.0
        );
        // Only residential and mobile addresses are spoken for.
        for class in [
            Some(AsnClass::Hosting),
            Some(AsnClass::Vpn),
            Some(AsnClass::Business),
            Some(AsnClass::Education),
            Some(AsnClass::Unknown),
            None,
        ] {
            assert_eq!(strength(&rate(class, 524_288, 160)), 0.0, "{class:?}");
        }
    }

    fn full(bytes: i64, ms: i64, extra: Vec<(&str, Value)>) -> Option<Value> {
        let mut p = vec![("bytes", Value::from(bytes)), ("ms", Value::from(ms))];
        p.extend(extra);
        up(&p)
    }

    fn resi() -> Signals {
        Signals {
            asn_class: Some(AsnClass::Residential),
            ..Signals::default()
        }
    }

    fn rows(r: &[[f64; 3]]) -> Value {
        Value::Array(
            r.iter()
                .map(|x| Value::Array(x.iter().map(|n| Value::from(*n)).collect()))
                .collect(),
        )
    }

    #[test]
    fn ms_adj_is_the_time_the_rule_uses() {
        // Buffered: raw 19 ms (and 512 KiB in 19 ms = 220 Mbit/s) would not fit; corrected 1243 ms
        // is 3.4 Mbit/s.
        let out = run_with(
            resi(),
            full(524_288, 19, vec![("ms_adj", Value::from(1243))]),
        );
        assert_eq!(strength(&out), HUMAN_STR);
        assert!((util::num(val(&out, "mbps_adj")).unwrap() - 3.374).abs() < 0.01);
        assert!(util::num(val(&out, "mbps")).unwrap() > 200.0);
        // Raw fits (4.2 Mbit/s, 1000 ms) but the corrected time puts it under the band.
        let out = run_with(resi(), full(524_288, 1000, vec![]));
        assert_eq!(strength(&out), HUMAN_STR);
        let out = run_with(
            resi(),
            full(524_288, 1000, vec![("ms_adj", Value::from(20_000))]),
        );
        assert_eq!(strength(&out), 0.0);
        // A corrected time under MIN_MS never rescues a too-short measurement.
        let out = run_with(resi(), full(524_288, 10, vec![("ms_adj", Value::from(20))]));
        assert_eq!(strength(&out), 0.0);
    }

    #[test]
    fn ms_adj_below_ms_is_ignored_for_the_rule_but_hostile_ones_are_absent() {
        let out = run_with(
            resi(),
            full(524_288, 160, vec![("ms_adj", Value::from(50))]),
        );
        assert_eq!(strength(&out), HUMAN_STR);
        assert_eq!(
            util::num(val(&out, "mbps_adj")),
            util::num(val(&out, "mbps"))
        );
        for bad in [
            Value::F64(f64::NAN),
            Value::F64(f64::INFINITY),
            Value::from(-5),
            Value::from("900"),
            Value::Nil,
        ] {
            let out = run_with(
                resi(),
                full(524_288, 160, vec![("ms_adj", bad.clone()), ("rtt_ms", bad)]),
            );
            assert_eq!(val(&out, "ms_adj"), &Value::Nil);
            assert_eq!(val(&out, "rtt_ms"), &Value::Nil);
            assert_eq!(val(&out, "buffered"), &Value::Boolean(false));
            assert_eq!(strength(&out), HUMAN_STR);
        }
    }

    #[test]
    fn buffered_means_a_proxy_absorbed_the_body() {
        let b = |ms: i64, adj: Option<i64>| {
            let ex = adj
                .map(|a| vec![("ms_adj", Value::from(a))])
                .unwrap_or_default();
            let out = run_with(resi(), full(524_288, ms, ex));
            val(&out, "buffered").clone()
        };
        assert_eq!(b(19, Some(1243)), Value::Boolean(true));
        assert_eq!(b(200, Some(1000)), Value::Boolean(true)); // exactly 0.2
        assert_eq!(b(201, Some(1000)), Value::Boolean(false));
        assert_eq!(b(5, Some(99)), Value::Boolean(false)); // under 100 ms
        assert_eq!(b(5, Some(100)), Value::Boolean(true));
        assert_eq!(b(1194, Some(1200)), Value::Boolean(false)); // unbuffered
        assert_eq!(b(19, None), Value::Boolean(false));
    }

    #[test]
    fn rate_series_first_last_min_max_with_rtt_subtracted() {
        // t = body + max(0, gap - rtt); rtt 20. 125000 B = 1 Mbit.
        // row0: t=100+0 -> 10 Mbit/s; row1: skipped (t = 0); row2: t=0+80 -> 12.5; row3: t=50+0
        // (gap below rtt is clamped, not negative) -> 20; row4: bad (2 numbers); row5: negative.
        let d = Value::Array(vec![
            rows(&[[125_000.0, 100.0, 20.0]]).as_array().unwrap()[0].clone(),
            rows(&[[125_000.0, 0.0, 20.0]]).as_array().unwrap()[0].clone(),
            rows(&[[125_000.0, 0.0, 100.0]]).as_array().unwrap()[0].clone(),
            rows(&[[125_000.0, 50.0, 5.0]]).as_array().unwrap()[0].clone(),
            Value::Array(vec![Value::from(1), Value::from(2)]),
            rows(&[[-1.0, 10.0, 10.0]]).as_array().unwrap()[0].clone(),
        ]);
        let out = run_with(
            resi(),
            full(
                524_288,
                100,
                vec![("detail", d), ("rtt_ms", Value::from(20))],
            ),
        );
        assert_eq!(util::num(val(&out, "rtt_ms")), Some(20.0));
        assert_eq!(util::num(val(&out, "rate_first")), Some(10.0));
        assert_eq!(util::num(val(&out, "rate_last")), Some(20.0));
        assert_eq!(util::num(val(&out, "rate_min")), Some(10.0));
        assert_eq!(util::num(val(&out, "rate_max")), Some(20.0));
        // Without rtt the whole gap counts.
        let out = run_with(
            resi(),
            full(
                524_288,
                100,
                vec![("detail", rows(&[[125_000.0, 0.0, 100.0]]))],
            ),
        );
        assert_eq!(util::num(val(&out, "rate_first")), Some(10.0));
        assert_eq!(util::num(val(&out, "rate_last")), Some(10.0));
        // Nothing usable: all Nil.
        let out = run_with(
            resi(),
            full(524_288, 100, vec![("detail", rows(&[[1.0, 0.0, 0.0]]))]),
        );
        for k in ["rate_first", "rate_last", "rate_min", "rate_max"] {
            assert_eq!(val(&out, k), &Value::Nil, "{k}");
        }
    }

    #[test]
    fn only_the_first_sixteen_detail_rows_are_read() {
        let mut r = vec![[125_000.0, 100.0, 0.0]; 16];
        r.push([125_000.0, 1.0, 0.0]); // 17th: would be rate_last / rate_max 1000
        let out = run_with(resi(), full(524_288, 100, vec![("detail", rows(&r))]));
        assert_eq!(util::num(val(&out, "rate_last")), Some(10.0));
        assert_eq!(util::num(val(&out, "rate_max")), Some(10.0));
    }

    #[test]
    fn hostile_new_keys_never_panic() {
        let big = Value::Array(vec![
            rows(&[[1.0, 1.0, 1.0]]).as_array().unwrap()[0].clone();
            100_000
        ]);
        let weird = Value::Array(vec![
            Value::Nil,
            Value::from("x"),
            Value::Array(vec![]),
            Value::Array(vec![Value::F64(f64::NAN); 3]),
            Value::Array(vec![Value::from(i64::MIN); 3]),
            Value::Array(vec![Value::from(u64::MAX); 3]),
            Value::Array(vec![
                Value::F64(f64::INFINITY),
                Value::from(1),
                Value::from(1),
            ]),
            Value::Array(vec![Value::from(1); 4]),
        ]);
        for d in [
            big,
            weird,
            Value::from("rows"),
            Value::Map(vec![]),
            Value::from(3),
        ] {
            for adj in [
                Value::from(u64::MAX),
                Value::from(i64::MIN),
                Value::F64(f64::NAN),
            ] {
                let _ = run_with(
                    resi(),
                    full(
                        524_288,
                        100,
                        vec![
                            ("detail", d.clone()),
                            ("ms_adj", adj),
                            ("rtt_ms", Value::from(u64::MAX)),
                        ],
                    ),
                );
            }
        }
    }

    #[test]
    fn without_the_new_keys_the_old_output_is_unchanged() {
        // The pre-change output for this input, key by key.
        let out = run_with(
            resi(),
            up(&[
                ("bytes", Value::from(524_288)),
                ("ms", Value::from(160)),
                ("chunks", Value::from(3)),
                ("cli_ms", Value::from(200.0)),
            ]),
        );
        let e = &out.ev[0];
        assert_eq!(
            (e.dir, e.feed, e.str),
            (Direction::Human, Feed::Proxy, HUMAN_STR)
        );
        assert_eq!(e.why, "upload rate fits a residential or mobile line");
        let old = util::map([
            ("bytes", Value::from(524_288.0)),
            ("ms", Value::from(160.0)),
            ("chunks", Value::from(3.0)),
            ("mbps", Value::from(524_288.0 * 8.0 / 160.0 / 1000.0)),
            ("cli_ms", Value::from(200.0)),
            ("cli_mbps", Value::from(524_288.0 * 8.0 / 200.0 / 1000.0)),
            ("net", Value::from("residential")),
        ]);
        let Value::Map(old) = old else { unreachable!() };
        for (k, v) in old {
            assert_eq!(util::get(&e.val, k.as_str().unwrap()), Some(&v), "{k}");
        }
        assert_eq!(val(&out, "mbps_adj"), val(&out, "mbps"));
        assert_eq!(val(&out, "ms_adj"), &Value::Nil);
        assert_eq!(val(&out, "buffered"), &Value::Boolean(false));
    }
}
