//! `latency_probe`: the round-trip times of a few sequential pings, measured twice: by the
//! client (`cli["latency_probe"]["rtts"]`) and by the server from the gaps between the pings'
//! arrivals (`srv_rtts`, injected by the service). Rules: docs/contracts/modules.md, section 9.
//!
//! Data first: the evidence has zero strength and carries the measurement in `val`, so every
//! load becomes a datapoint in record mode and nothing moves a score until a rule is added
//! from data.

use detomate_core::Module;
use detomate_proto::{
    Direction, Feed, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion, Silence, Stage, Value,
};

use crate::util;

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
        ModuleOutput::evidence(vec![util::ev(
            Value::Map(pairs),
            Direction::Human,
            Feed::Proxy,
            0.0,
            "latency measured",
        )])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use detomate_proto::Signals;
    use detomate_proto::validate::{validate_decl, validate_output};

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
}
