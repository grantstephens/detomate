//! `latency_probe`: the round-trip times of a few sequential pings, measured twice: by the
//! client (`cli["latency_probe"]["rtts"]`) and by the server from the gaps between the pings'
//! arrivals (`srv_rtts`, injected by the service). Rules: docs/contracts/modules.md, section 9.
//!
//! The evidence always carries the measurement in `val`, so every load is a datapoint. Its strength
//! is zero except for one small human-direction rule: on a residential or mobile address, a
//! server-measured round trip inside the span real access lines gave counts as "consistent with an
//! access line". It speaks only for those classes: a VPN's 250-460 ms or a datacenter's 25 ms say
//! nothing without knowing where the address is.

use detomate_core::Module;
use detomate_proto::{
    Direction, Feed, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion, Silence, Stage, Value,
};

use crate::util;

// UNVERIFIED: set from the first datapoints (docs/plan.md, "Wired fixed-line client"); recalibrate.
// Server-measured minimum round trips on access lines: wired home 33-34 ms, phone on home wifi
// 48-55, phone on mobile 80-146. The server sits near the humans measured, so this is a UK-local span.
const RTT_BAND: (f64, f64) = (15.0, 150.0);
/// Fewer server-measured round trips than this are too thin to judge (a slow link gets few pings).
const MIN_SAMPLES: usize = 3;
// UNVERIFIED: small on purpose; with weight 0.4 this is 0.12 nats toward "not proxied".
const HUMAN_STR: f32 = 0.3;

pub struct LatencyProbe {
    decl: ModuleDecl,
}

impl LatencyProbe {
    pub fn new() -> Self {
        Self {
            decl: util::decl(
                "latency_probe",
                Stage::Probe,
                &[Need::ClientScript],
                &[Feed::Proxy],
                Silence::Ignore,
                0.4,
                0.4,
            ),
        }
    }
}

impl Default for LatencyProbe {
    fn default() -> Self {
        Self::new()
    }
}

/// The finite, non-negative numbers of the array at `key`; empty for anything else.
fn samples(v: &Value, key: &str) -> Vec<f64> {
    match util::get(v, key) {
        Some(Value::Array(a)) => a
            .iter()
            .filter_map(util::num)
            .filter(|x| *x >= 0.0)
            .collect(),
        _ => Vec::new(),
    }
}

/// `{prefix}_n/_min/_med/_jit` of `xs`; the statistics are Nil when `xs` is empty.
fn stats(prefix: &str, xs: &mut [f64], out: &mut Vec<(Value, Value)>) {
    let mut put = |suffix: &str, v: Value| out.push((Value::from(format!("{prefix}_{suffix}")), v));
    put("n", Value::from(xs.len() as u64));
    if xs.is_empty() {
        for s in ["min", "med", "jit"] {
            put(s, Value::Nil);
        }
        return;
    }
    xs.sort_by(f64::total_cmp);
    let n = xs.len();
    let med = if n % 2 == 1 {
        xs[n / 2]
    } else {
        (xs[n / 2 - 1] + xs[n / 2]) / 2.0
    };
    let mean = xs.iter().sum::<f64>() / n as f64;
    let jit = (xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n as f64).sqrt();
    put("min", Value::from(xs[0]));
    put("med", Value::from(med));
    put("jit", Value::from(jit));
}

impl Module for LatencyProbe {
    fn decl(&self) -> &ModuleDecl {
        &self.decl
    }

    fn run(&self, input: &ModuleInput) -> ModuleOutput {
        // `input.cli` is this module's own payload: `{rtts, srv_rtts}`.
        let Some(lp) = input.cli.as_ref() else {
            return ModuleOutput::no_opinion(NoOpinion::NoAnswer);
        };
        let (mut srv, mut cli) = (samples(lp, "srv_rtts"), samples(lp, "rtts"));
        if srv.is_empty() && cli.is_empty() {
            return ModuleOutput::no_opinion(NoOpinion::NoAnswer);
        }
        let mut pairs = Vec::with_capacity(8);
        stats("srv", &mut srv, &mut pairs);
        stats("cli", &mut cli, &mut pairs);
        // `stats` sorted `srv`, so its first element is the minimum.
        let fits = util::is_access_line(input.sig.asn_class)
            && srv.len() >= MIN_SAMPLES
            && (RTT_BAND.0..=RTT_BAND.1).contains(&srv[0]);
        let (strength, why) = if fits {
            (HUMAN_STR, "round trip fits a residential or mobile line")
        } else {
            (0.0, "latency measured")
        };
        pairs.push((
            Value::from("net"),
            Value::from(util::class_name(input.sig.asn_class)),
        ));
        ModuleOutput::evidence(vec![util::ev(
            Value::Map(pairs),
            Direction::Human,
            Feed::Proxy,
            strength,
            why,
        )])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use detomate_proto::validate::{validate_decl, validate_output};
    use detomate_proto::{AsnClass, Signals};

    fn arr(xs: &[f64]) -> Value {
        Value::Array(xs.iter().map(|x| Value::from(*x)).collect())
    }

    fn run(cli: Option<Value>) -> ModuleOutput {
        let m = LatencyProbe::new();
        let mut i = ModuleInput::new(Stage::Probe, 0, Signals::default());
        i.cli = cli;
        let out = m.run(&i);
        validate_output(m.decl(), &out).unwrap();
        out
    }

    fn lp(srv: Value, cli: Value) -> ModuleOutput {
        run(Some(util::map([("srv_rtts", srv), ("rtts", cli)])))
    }

    fn val<'a>(out: &'a ModuleOutput, k: &str) -> &'a Value {
        util::get(&out.ev[0].val, k).unwrap_or_else(|| panic!("no {k}"))
    }

    #[test]
    fn decl_matches_contract() {
        let m = LatencyProbe::new();
        validate_decl(m.decl()).unwrap();
        let d = m.decl();
        assert_eq!(d.n, "latency_probe");
        assert_eq!(d.stage, Stage::Probe);
        assert_eq!(d.needs, vec![Need::ClientScript]);
        assert_eq!(d.feeds, vec![Feed::Proxy]);
        assert_eq!(d.silence, Silence::Ignore);
        assert_eq!((d.w, d.cap), (0.4, 0.4));
    }

    #[test]
    fn nothing_to_report_is_no_answer() {
        for cli in [
            None,
            Some(util::map([])),
            Some(Value::from(3)),
            Some(util::map([("rtts", arr(&[])), ("srv_rtts", arr(&[]))])),
            Some(util::map([
                ("rtts", Value::from("x")),
                ("srv_rtts", Value::Nil),
            ])),
        ] {
            assert_eq!(run(cli), ModuleOutput::no_opinion(NoOpinion::NoAnswer));
        }
    }

    #[test]
    fn evidence_has_zero_strength_and_the_statistics() {
        let out = lp(arr(&[30.0, 10.0, 20.0]), arr(&[5.0, 7.0]));
        assert_eq!(out.ev.len(), 1);
        let e = &out.ev[0];
        assert_eq!((e.dir, e.feed, e.str), (Direction::Human, Feed::Proxy, 0.0));
        assert_eq!(e.why, "latency measured");
        assert_eq!(util::num(val(&out, "srv_n")), Some(3.0));
        assert_eq!(util::num(val(&out, "srv_min")), Some(10.0));
        assert_eq!(util::num(val(&out, "srv_med")), Some(20.0));
        let jit = util::num(val(&out, "srv_jit")).unwrap();
        assert!((jit - (200.0f64 / 3.0).sqrt()).abs() < 1e-9, "{jit}");
        assert_eq!(util::num(val(&out, "cli_n")), Some(2.0));
        assert_eq!(util::num(val(&out, "cli_min")), Some(5.0));
        assert_eq!(util::num(val(&out, "cli_med")), Some(6.0), "even count");
        assert_eq!(util::num(val(&out, "cli_jit")), Some(1.0));
    }

    #[test]
    fn one_element_has_zero_jitter_and_an_empty_side_is_nil() {
        let out = lp(arr(&[42.0]), arr(&[]));
        assert_eq!(util::num(val(&out, "srv_min")), Some(42.0));
        assert_eq!(util::num(val(&out, "srv_med")), Some(42.0));
        assert_eq!(util::num(val(&out, "srv_jit")), Some(0.0));
        assert_eq!(util::num(val(&out, "cli_n")), Some(0.0));
        for k in ["cli_min", "cli_med", "cli_jit"] {
            assert_eq!(val(&out, k), &Value::Nil, "{k}");
        }
        let out = run(Some(util::map([("rtts", arr(&[9.0]))])));
        assert_eq!(util::num(val(&out, "srv_n")), Some(0.0));
        assert_eq!(val(&out, "srv_med"), &Value::Nil);
        assert_eq!(util::num(val(&out, "cli_med")), Some(9.0));
    }

    #[test]
    fn hostile_entries_are_dropped_and_never_panic() {
        let junk = Value::Array(vec![
            Value::from(f64::NAN),
            Value::from(f64::INFINITY),
            Value::from(-1.0),
            Value::from("12"),
            Value::Nil,
            Value::Array(vec![]),
            Value::from(1.0e300),
            Value::from(10.0),
        ]);
        let out = lp(junk, Value::from(true));
        assert_eq!(util::num(val(&out, "srv_n")), Some(2.0));
        assert_eq!(util::num(val(&out, "srv_min")), Some(10.0));
        assert!(util::num(val(&out, "srv_med")).is_some());
        // Everything dropped: nothing to report.
        let out = lp(arr(&[-5.0, f64::NAN]), arr(&[]));
        assert_eq!(out, ModuleOutput::no_opinion(NoOpinion::NoAnswer));
    }

    fn on(class: Option<AsnClass>, srv: &[f64]) -> ModuleOutput {
        let m = LatencyProbe::new();
        let mut i = ModuleInput::new(
            Stage::Probe,
            0,
            Signals {
                asn_class: class,
                ..Signals::default()
            },
        );
        i.cli = Some(util::map([("srv_rtts", arr(srv)), ("rtts", arr(&[]))]));
        let out = m.run(&i);
        validate_output(m.decl(), &out).unwrap();
        out
    }

    fn strength(out: &ModuleOutput) -> f32 {
        let e = &out.ev[0];
        assert_eq!((e.dir, e.feed), (Direction::Human, Feed::Proxy));
        e.str
    }

    #[test]
    fn an_access_line_round_trip_is_small_human_evidence() {
        // Wired home 33-34 ms, wifi phone 48-55, mobile 80-146 (minimum of the server-timed gaps).
        for (class, srv) in [
            (AsnClass::Residential, vec![34.0, 35.0, 34.0, 36.0, 40.0]),
            (AsnClass::Residential, vec![51.0, 55.0, 53.0, 52.0]),
            (AsnClass::Mobile, vec![105.0, 203.0, 110.0, 120.0]),
            (AsnClass::Mobile, vec![146.0, 183.0, 150.0]),
        ] {
            let out = on(Some(class), &srv);
            assert_eq!(strength(&out), HUMAN_STR, "{class:?} {srv:?}");
        }
    }

    #[test]
    fn the_round_trip_band_edges_are_inclusive() {
        let r = AsnClass::Residential;
        assert_eq!(strength(&on(Some(r), &[15.0, 20.0, 30.0])), HUMAN_STR);
        assert_eq!(strength(&on(Some(r), &[150.0, 160.0, 170.0])), HUMAN_STR);
        assert_eq!(strength(&on(Some(r), &[14.999, 20.0, 30.0])), 0.0);
        assert_eq!(strength(&on(Some(r), &[150.001, 160.0, 170.0])), 0.0);
        // Loopback-class (the harness bots measured 3-4 ms) and a VPN-class 400 ms are outside.
        assert_eq!(strength(&on(Some(r), &[3.0, 4.0, 4.0])), 0.0);
        assert_eq!(strength(&on(Some(r), &[398.0, 460.0, 420.0])), 0.0);
    }

    #[test]
    fn too_few_samples_and_other_classes_get_no_strength() {
        let r = AsnClass::Residential;
        assert_eq!(strength(&on(Some(r), &[34.0, 35.0])), 0.0);
        assert_eq!(strength(&on(Some(r), &[34.0])), 0.0);
        for class in [
            Some(AsnClass::Hosting),
            Some(AsnClass::Vpn),
            Some(AsnClass::Business),
            Some(AsnClass::Education),
            Some(AsnClass::Unknown),
            None,
        ] {
            assert_eq!(
                strength(&on(class, &[34.0, 35.0, 34.0, 36.0])),
                0.0,
                "{class:?}"
            );
        }
        // The client's own numbers alone never earn strength: only the server-measured ones do.
        let m = LatencyProbe::new();
        let mut i = ModuleInput::new(
            Stage::Probe,
            0,
            Signals {
                asn_class: Some(r),
                ..Signals::default()
            },
        );
        i.cli = Some(util::map([("rtts", arr(&[34.0, 35.0, 36.0, 34.0]))]));
        assert_eq!(strength(&m.run(&i)), 0.0);
    }
}
