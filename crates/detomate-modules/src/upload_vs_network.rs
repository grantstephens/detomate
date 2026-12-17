//! `upload_vs_network`: how fast the upload test next to the heavy solve ran, timed by the
//! server (`cli["upload_vs_network"]["ms"]` for `bytes` received) and by the client (`cli_ms`),
//! next to the network class of the address. Rules: docs/contracts/modules.md, section 10.
//!
//! Data first: the evidence has zero strength and carries the measurement in `val`.

use detomate_core::Module;
use detomate_proto::{
    AsnClass, Direction, Feed, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion, Silence,
    Stage, Value,
};

use crate::util;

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
                &[Feed::Proxy],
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

fn class_name(c: Option<AsnClass>) -> &'static str {
    match c {
        Some(AsnClass::Residential) => "residential",
        Some(AsnClass::Mobile) => "mobile",
        Some(AsnClass::Business) => "business",
        Some(AsnClass::Education) => "education",
        Some(AsnClass::Hosting) => "hosting",
        Some(AsnClass::Vpn) => "vpn",
        Some(AsnClass::Unknown) | None => "unknown",
    }
}

impl Module for UploadVsNetwork {
    fn decl(&self) -> &ModuleDecl {
        &self.decl
    }

    fn run(&self, input: &ModuleInput) -> ModuleOutput {
        // `input.cli` is this module's own payload: `{bytes, ms, chunks, cli_ms}`.
        let Some(up) = input.cli.as_ref() else {
            return ModuleOutput::no_opinion(NoOpinion::NoAnswer);
        };
        let (Some(bytes), Some(ms)) = (
            util::get_num(up, "bytes").filter(|b| *b > 0.0),
            util::get_num(up, "ms").filter(|m| *m >= 0.0),
        ) else {
            return ModuleOutput::no_opinion(NoOpinion::NoAnswer);
        };
        let cli_ms = util::get_num(up, "cli_ms");
        // The service clock has millisecond resolution: a body that arrived within one tick is a
        // datapoint ("faster than we can time"), not a missing one.
        let mbps = (ms > 0.0).then(|| bytes * 8.0 / ms / 1000.0);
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
            ("net", Value::from(class_name(input.sig.asn_class))),
        ]);
        ModuleOutput::evidence(vec![util::ev(
            val,
            Direction::Human,
            Feed::Proxy,
            0.0,
            "upload measured",
        )])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use detomate_proto::Signals;
    use detomate_proto::validate::{validate_decl, validate_output};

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
        assert_eq!(d.feeds, vec![Feed::Proxy]);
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
}
