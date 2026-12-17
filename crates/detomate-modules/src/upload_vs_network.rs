//! `upload_vs_network`: how fast the upload test next to the heavy solve ran, timed by the
//! server (`cli["upload_vs_network"]["ms"]` for `bytes` received) and by the client (`cli_ms`),
//! next to the network class of the address. Rules: docs/contracts/modules.md, section 10.
//!
//! The evidence always carries the measurement in `val`. Its strength is zero except for one small
//! human-direction rule: on a residential or mobile address, a rate inside the span that real lines
//! of that kind gave (and not the datacenter-class rate) counts as "consistent with an access line".

use detomate_core::Module;
use detomate_proto::{
    Direction, Feed, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion, Silence, Stage, Value,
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
            ("net", Value::from(util::class_name(input.sig.asn_class))),
        ]);
        let fits = util::is_access_line(input.sig.asn_class)
            && bytes >= MIN_BYTES
            && ms >= MIN_MS
            && mbps.is_some_and(|r| (RATE_BAND.0..=RATE_BAND.1).contains(&r));
        let (strength, why) = if fits {
            (HUMAN_STR, "upload rate fits a residential or mobile line")
        } else {
            (0.0, "upload measured")
        };
        ModuleOutput::evidence(vec![util::ev(
            val,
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
}
