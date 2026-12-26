//! `latency_probe`: the round-trip times of a few sequential pings, measured twice: by the
//! client (`cli["latency_probe"]["rtts"]`) and by the server from the gaps between the pings'
//! arrivals (`srv_rtts`, injected by the service). Rules: docs/contracts/modules.md, section 9.
//!
//! The evidence always carries the measurement in `val`, so every load is a datapoint. Its strength
//! is zero except for two small rules. A human-direction one: on a residential or mobile address, a
//! server-measured round trip inside the span real access lines gave counts as "consistent with an
//! access line". It speaks only for those classes: a VPN's 250-460 ms or a datacenter's 25 ms say
//! nothing without knowing where the address is. And a proxy-direction one, the transport gap: the
//! browser's round trip to the origin (`srv_rtts`, the whole path) compared with the round trip of
//! the connection the edge sees (`sig.client_rtt_us`, which ends at the first hop). A long gap is a
//! hop the edge cannot see. A real VPN or privacy relay shows the same gap, so it prices a visit as
//! proxied and is never bot evidence. The module has one evidence item (one per feed), so a fired
//! gap rule replaces the human-direction item.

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
/// The gap rule needs only two: the ping loop stops after 1.2 s, so a path of 300+ ms round trips
/// (exactly the distant proxy the gap is for) fits three pings, which give two server-side gaps.
/// The minimum of two can only read the path as longer, and a gap this rule flags is a big one.
const GAP_MIN_SAMPLES: usize = 2;
/// A path whose round trips are slower than the 1.2 s ping budget allows two of (a residential exit
/// 500+ ms away) leaves ONE server-timed round trip. That is judged only when it alone is far beyond
/// anything a long ordinary path explains: this many extra milliseconds (beyond the data centre's leg).
/// Measured 22 Dec through residential exits in the US and South Africa: 445 to 600 ms against edge
/// round trips of 12 to 120 ms. UNVERIFIED on real humans with bad links; the strength is the strong one.
const GAP_SINGLE_MS: f64 = 200.0;
/// With NO server-timed round trip at all (the path is so slow that not even one ping came back inside
/// the ping budget), the browser's own measurement of the same pings is used instead, at this many extra
/// milliseconds and the weak strength. It is reported by the client, so a bot could report less: that
/// only hides this one weak item, it never invents evidence. Measured 22 Dec: 1.5 s browser round trips
/// through a US residential exit with the edge at 12 ms.
const GAP_CLIENT_MS: f64 = 300.0;
const GAP_CLIENT_STR: f32 = 0.3;
/// A server-timed gap this far beyond the CDN-to-origin leg of the visitor's data centre is BOT evidence
/// as well as proxy evidence: far more than a hop through a home line explains (the residential exits
/// of 22 Dec through European data centres sat 50 to 100 ms above their leg). Only where the data
/// centre's leg is known (`origin_rtt_by_colo`), because only then is "beyond it" a measurement.
/// UNVERIFIED on real visitors; it can only matter in `on` mode.
const GAP_BOT_MS: f64 = 150.0;
/// Without a known leg for the data centre the default leg is a guess, and a real visitor on the far side
/// of the world legitimately sits hundreds of milliseconds above it, so the line is much higher.
const GAP_BOT_UNKNOWN_MS: f64 = 400.0;
const GAP_BOT_STR: f32 = 0.5;
// UNVERIFIED: small on purpose; with weight 0.4 this is 0.12 nats toward "not proxied".
const HUMAN_STR: f32 = 0.3;
// UNVERIFIED: the gap rule's strengths and bands are guesses until the record has loads through a
// known distant exit (`demo/harness/lan/delay-proxy.mjs`) and a plain CDN. Ships in record mode.
/// Extra milliseconds (beyond `origin_rtt_ms`) at which the gap is strong proxy evidence.
const GAP_STRONG_MS: f64 = 80.0;
const GAP_STRONG_STR: f32 = 0.6;
/// Extra milliseconds at which the gap is weak proxy evidence.
const GAP_WEAK_MS: f64 = 40.0;
const GAP_WEAK_STR: f32 = 0.3;
// UNVERIFIED on real visitors. Residential exits measured 144 ms and up to connect with a TLS
// handshake shorter than that in 152 of 159 loads; direct loads 0 of 11 (plan.md, 23 Dec).
const NAV_TCP_MS: f64 = 100.0;
/// Proxy strength, and the small bot strength (0.2 nats at weight 0.4) that makes the visit pay more.
const NAV_STR: f32 = 0.6;
const NAV_BOT_STR: f32 = 0.5;

pub struct LatencyProbe {
    decl: ModuleDecl,
    /// Round trip between a CDN and this origin in ms (0 without one). It lies inside `srv_rtts`
    /// but not inside the client's own connection RTT, so the gap rule subtracts it.
    origin_rtt_ms: f64,
    /// The same per CDN data centre (`Signals.colo`); an entry wins over `origin_rtt_ms`.
    by_colo: std::collections::BTreeMap<String, f64>,
}

impl LatencyProbe {
    pub fn new() -> Self {
        Self::with_origin_rtt_ms(0)
    }

    /// With the CDN-to-origin round trip of this deployment, in whole milliseconds.
    pub fn with_origin_rtt_ms(origin_rtt_ms: u32) -> Self {
        Self::with_origin(crate::OriginRtt {
            default_ms: origin_rtt_ms,
            by_colo: std::collections::BTreeMap::new(),
        })
    }

    /// With a default and per data centre CDN-to-origin round trips.
    pub fn with_origin(origin: crate::OriginRtt) -> Self {
        Self {
            origin_rtt_ms: f64::from(origin.default_ms),
            by_colo: origin
                .by_colo
                .into_iter()
                .map(|(colo, ms)| (colo, f64::from(ms)))
                .collect(),
            decl: util::decl(
                "latency_probe",
                Stage::Probe,
                &[Need::ClientScript],
                &[Feed::Proxy, Feed::Bot],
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
        let nav = samples(lp, "nav");
        if srv.is_empty() && cli.is_empty() && nav.len() != 3 {
            return ModuleOutput::no_opinion(NoOpinion::NoAnswer);
        }
        let mut pairs = Vec::with_capacity(8);
        stats("srv", &mut srv, &mut pairs);
        stats("cli", &mut cli, &mut pairs);
        // `stats` sorted `srv`, so its first element is the minimum.
        let fits = util::is_access_line(input.sig.asn_class)
            && srv.len() >= MIN_SAMPLES
            && (RTT_BAND.0..=RTT_BAND.1).contains(&srv[0]);
        pairs.push((
            Value::from("net"),
            Value::from(util::class_name(input.sig.asn_class)),
        ));
        let client_rtt_ms = input
            .sig
            .client_rtt_us
            .map(|us| f64::from(us) / 1000.0)
            .filter(|ms| *ms > 0.0);
        // The CDN-to-origin round trip for THIS visit: its data centre's entry, else the deployment's.
        let (origin_ms, origin_src) = match input
            .sig
            .colo
            .as_deref()
            .and_then(|colo| self.by_colo.get(colo))
        {
            Some(ms) => (*ms, "colo"),
            None => (self.origin_rtt_ms, "default"),
        };
        // `srv[0]` is the smallest server-timed round trip. Two or more samples are enough for the normal
        // thresholds; a single one counts only when it is enormous (`GAP_SINGLE_MS`).
        let gap_ms = client_rtt_ms.and_then(|c| {
            if srv.len() >= GAP_MIN_SAMPLES {
                Some(srv[0] - c)
            } else if srv.len() == 1 {
                let g = srv[0] - c;
                (g - origin_ms >= GAP_SINGLE_MS).then_some(g)
            } else {
                None
            }
        });
        // No server-timed sample at all: the browser's own smallest round trip, if it is enormous.
        let cli_gap_ms = client_rtt_ms
            .filter(|_| srv.is_empty())
            .and_then(|c| cli.first().map(|m| m - c))
            .filter(|g| g - origin_ms >= GAP_CLIENT_MS);
        let num_or_nil = |x: Option<f64>| x.map_or(Value::Nil, Value::from);
        pairs.push((Value::from("client_rtt_ms"), num_or_nil(client_rtt_ms)));
        pairs.push((Value::from("gap_ms"), num_or_nil(gap_ms)));
        pairs.push((Value::from("cli_gap_ms"), num_or_nil(cli_gap_ms)));
        // The browser's own connection timing (render-and-transport.md, 4g).
        if let [tcp, tls, req] = nav[..] {
            pairs.push((Value::from("nav_tcp_ms"), Value::from(tcp)));
            pairs.push((Value::from("nav_tls_ms"), Value::from(tls)));
            pairs.push((Value::from("nav_req_ms"), Value::from(req)));
            pairs.push((
                Value::from("nav_ratio"),
                num_or_nil((tcp > 0.0).then(|| tls / tcp)),
            ));
            if let Some(p) = util::get_str(lp, "navp") {
                pairs.push((Value::from("nav_proto"), Value::from(p)));
            }
        }
        pairs.push((Value::from("origin_rtt_ms"), Value::from(origin_ms)));
        pairs.push((Value::from("origin_src"), Value::from(origin_src)));
        let extra = gap_ms.map_or(0.0, |g| g - origin_ms);
        let gap_str = (extra >= GAP_WEAK_MS).then_some(if extra >= GAP_STRONG_MS {
            GAP_STRONG_STR
        } else {
            GAP_WEAK_STR
        });
        // A relay answers the TCP connect only after making its own onward one, while TLS runs end
        // to end: a connect slower than the handshake is a connection through another machine.
        let relayed = matches!(nav[..], [tcp, tls, _] if tcp >= NAV_TCP_MS && tls < tcp);
        let (dir, strength, why) = if let Some(str) = gap_str.filter(|s| !relayed || *s >= NAV_STR)
        {
            (
                Direction::Bot,
                str,
                format!(
                    "round trip is {} ms longer than the connection the edge sees: a hop the edge cannot see",
                    extra.round() as u64
                ),
            )
        } else if relayed {
            (
                Direction::Bot,
                NAV_STR,
                "the TCP connect took longer than the TLS handshake: a relayed connection"
                    .to_owned(),
            )
        } else if let Some(g) = cli_gap_ms {
            (
                Direction::Bot,
                GAP_CLIENT_STR,
                format!(
                    "the browser reports a round trip {} ms longer than the connection the edge sees (client-reported: weaker)",
                    (g - origin_ms).round() as u64
                ),
            )
        } else if fits {
            (
                Direction::Human,
                HUMAN_STR,
                "round trip fits a residential or mobile line".to_owned(),
            )
        } else {
            (Direction::Human, 0.0, "latency measured".to_owned())
        };
        let mut items = vec![util::ev(
            Value::Map(pairs),
            dir,
            Feed::Proxy,
            strength,
            &why,
        )];
        // Way above the baseline: also bot evidence (a server-timed gap only, never the browser's own).
        let bot_line = if origin_src == "colo" {
            GAP_BOT_MS
        } else {
            GAP_BOT_UNKNOWN_MS
        };
        if extra >= bot_line {
            items.push(util::ev(
                Value::Nil,
                Direction::Bot,
                Feed::Bot,
                GAP_BOT_STR,
                &format!(
                    "round trip is {} ms beyond the leg from the visitor's data centre to the origin: far more than a hop through a home line",
                    extra.round() as u64
                ),
            ));
        } else if relayed {
            items.push(util::ev(
                Value::Nil,
                Direction::Bot,
                Feed::Bot,
                NAV_BOT_STR,
                "the browser's connection is relayed through another machine",
            ));
        }
        ModuleOutput::evidence(items)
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
    fn nav_timing_is_recorded_and_only_a_slow_connect_before_a_quick_handshake_is_judged() {
        let nav = |xs: &[f64]| {
            run(Some(util::map([
                ("nav", arr(xs)),
                ("navp", Value::from("h2")),
            ])))
        };
        let out = nav(&[200.0, 120.0, 130.0]);
        assert_eq!(out.ev.len(), 2);
        assert_eq!((out.ev[0].dir, out.ev[0].str), (Direction::Bot, NAV_STR));
        assert_eq!(
            (out.ev[1].dir, out.ev[1].str),
            (Direction::Bot, NAV_BOT_STR)
        );
        // At the line it counts; a quick connect, or a handshake as long as the connect, does not.
        assert_eq!(nav(&[100.0, 99.0, 5.0]).ev.len(), 2);
        for direct in [&[99.0, 20.0, 5.0][..], &[200.0, 200.0, 5.0][..]] {
            let out = nav(direct);
            assert_eq!(out.ev.len(), 1, "{direct:?}");
            assert_eq!((out.ev[0].dir, out.ev[0].str), (Direction::Human, 0.0));
        }
        assert_eq!(util::num(val(&out, "nav_tcp_ms")), Some(200.0));
        assert_eq!(util::num(val(&out, "nav_tls_ms")), Some(120.0));
        assert_eq!(util::num(val(&out, "nav_req_ms")), Some(130.0));
        assert_eq!(util::num(val(&out, "nav_ratio")), Some(0.6));
        assert_eq!(util::get_str(&out.ev[0].val, "nav_proto"), Some("h2"));
        // A zero connect phase has no ratio; a malformed or partial array is ignored altogether.
        assert_eq!(val(&nav(&[0.0, 5.0, 5.0]), "nav_ratio"), &Value::Nil);
        for bad in [&[1.0, 2.0][..], &[1.0, -2.0, 3.0][..]] {
            assert_eq!(nav(bad).ev.len(), 0, "{bad:?}");
        }
    }

    #[test]
    fn decl_matches_contract() {
        let m = LatencyProbe::new();
        validate_decl(m.decl()).unwrap();
        let d = m.decl();
        assert_eq!(d.n, "latency_probe");
        assert_eq!(d.stage, Stage::Probe);
        assert_eq!(d.needs, vec![Need::ClientScript]);
        assert_eq!(d.feeds, vec![Feed::Proxy, Feed::Bot]);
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

    /// One run with `srv` server-measured round trips, the client's own connection RTT in
    /// microseconds, and the deployment's `origin_rtt_ms`.
    fn gap(
        class: Option<AsnClass>,
        srv: &[f64],
        client_us: Option<u32>,
        origin: u32,
    ) -> ModuleOutput {
        let m = LatencyProbe::with_origin_rtt_ms(origin);
        let mut i = ModuleInput::new(
            Stage::Probe,
            0,
            Signals {
                asn_class: class,
                client_rtt_us: client_us,
                ..Signals::default()
            },
        );
        i.cli = Some(util::map([("srv_rtts", arr(srv)), ("rtts", arr(&[]))]));
        let out = m.run(&i);
        validate_output(m.decl(), &out).unwrap();
        out
    }

    /// `(dir, str)` of the single item.
    fn item(out: &ModuleOutput) -> (Direction, f32) {
        assert_eq!(out.ev[0].feed, Feed::Proxy);
        (out.ev[0].dir, out.ev[0].str)
    }

    const NONE: (Direction, f32) = (Direction::Human, 0.0);
    const WEAK: (Direction, f32) = (Direction::Bot, 0.3);
    const STRONG: (Direction, f32) = (Direction::Bot, 0.6);

    #[test]
    fn the_gap_thresholds_are_at_40_and_80_ms() {
        // The edge sees 20 ms; the browser's minimum is 20 ms + gap. Hosting class: the human rule is silent.
        let h = Some(AsnClass::Hosting);
        for (srv_min, want) in [
            (100.0, STRONG),
            (99.999, WEAK),
            (60.0, WEAK),
            (59.999, NONE),
            (20.0, NONE),
            (500.0, STRONG),
            // The browser measuring a shorter trip than the edge's is no evidence either way.
            (5.0, NONE),
        ] {
            let out = gap(h, &[srv_min, srv_min + 5.0, srv_min + 9.0], Some(20_000), 0);
            assert_eq!(item(&out), want, "srv_min {srv_min}");
        }
    }

    #[test]
    fn the_gap_is_measured_against_the_smallest_server_round_trip() {
        // A slow first ping must not create a gap: only the minimum counts.
        let out = gap(None, &[300.0, 40.0, 90.0, 41.0], Some(30_000), 0);
        assert_eq!(item(&out), NONE);
        assert_eq!(util::num(val(&out, "gap_ms")), Some(10.0));
        // Sub-millisecond precision of the edge value is kept (20.001 ms).
        let out = gap(None, &[60.0, 61.0, 62.0], Some(20_001), 0);
        assert_eq!(item(&out), NONE, "39.999 ms is under the weak line");
    }

    #[test]
    fn val_carries_the_edge_rtt_and_the_gap() {
        let out = gap(None, &[120.0, 130.0, 140.0], Some(25_000), 0);
        assert_eq!(util::num(val(&out, "client_rtt_ms")), Some(25.0));
        assert_eq!(util::num(val(&out, "gap_ms")), Some(95.0));
        // The existing keys are untouched.
        assert_eq!(util::num(val(&out, "srv_min")), Some(120.0));
        assert_eq!(util::num(val(&out, "srv_n")), Some(3.0));
        assert_eq!(val(&out, "net"), &Value::from("unknown"));
        assert_eq!(
            out.ev[0].why,
            "round trip is 95 ms longer than the connection the edge sees: a hop the edge cannot see"
        );
        let out = gap(None, &[60.0, 61.0, 62.0], Some(20_000), 0);
        assert_eq!(
            out.ev[0].why,
            "round trip is 40 ms longer than the connection the edge sees: a hop the edge cannot see"
        );
    }

    #[test]
    fn origin_rtt_shifts_both_thresholds() {
        // A CDN-to-origin leg of 30 ms is inside the browser's round trip but not the edge's.
        for (srv_min, want) in [
            (130.0, STRONG), // gap 110, extra 80
            (129.0, WEAK),   // extra 79
            (90.0, WEAK),    // gap 70, extra 40
            (89.0, NONE),    // extra 39
            (50.0, NONE),    // gap 30, the CDN leg alone
        ] {
            let out = gap(None, &[srv_min, srv_min, srv_min], Some(20_000), 30);
            assert_eq!(item(&out), want, "srv_min {srv_min}");
            // `gap_ms` itself is the raw difference.
            assert_eq!(util::num(val(&out, "gap_ms")), Some(srv_min - 20.0));
        }
        // The same load without the parameter is flagged.
        let out = gap(None, &[100.0, 100.0, 100.0], Some(20_000), 0);
        assert_eq!(item(&out), STRONG);
        let out = gap(None, &[100.0, 100.0, 100.0], Some(20_000), 30);
        assert_eq!(item(&out), WEAK);
        // A larger origin RTT than the gap never goes negative into a rule.
        let out = gap(None, &[25.0, 25.0, 25.0], Some(20_000), 500);
        assert_eq!(item(&out), NONE);
    }

    #[test]
    fn absent_edge_rtt_leaves_the_module_as_it_was() {
        let srv = [34.0, 35.0, 34.0, 36.0, 40.0];
        let r = Some(AsnClass::Residential);
        let with_none = gap(r, &srv, None, 0);
        assert_eq!(item(&with_none), (Direction::Human, HUMAN_STR));
        assert_eq!(
            with_none.ev[0].why,
            "round trip fits a residential or mobile line"
        );
        assert_eq!(val(&with_none, "client_rtt_ms"), &Value::Nil);
        assert_eq!(val(&with_none, "gap_ms"), &Value::Nil);
        // The same load through the helper without an edge value gives the same item.
        let old = on(r, &srv);
        assert_eq!(old.ev[0].dir, with_none.ev[0].dir);
        assert_eq!(old.ev[0].str, with_none.ev[0].str);
        assert_eq!(old.ev[0].val, with_none.ev[0].val);
        // A zero edge value (nothing measured) is the same as absent.
        let zero = gap(r, &srv, Some(0), 0);
        assert_eq!(zero.ev[0].val, with_none.ev[0].val);
    }

    #[test]
    fn a_gap_needs_two_server_samples_not_three() {
        // One ordinary round trip is too thin; entries dropped as invalid do not count.
        for srv in [vec![200.0], vec![200.0, -1.0, f64::NAN]] {
            let out = gap(None, &srv, Some(20_000), 0);
            assert_eq!(item(&out), NONE);
            assert_eq!(util::num(val(&out, "client_rtt_ms")), Some(20.0));
            assert_eq!(val(&out, "gap_ms"), &Value::Nil);
        }
        // Two is enough: a 300 ms path only fits three pings (two server-side gaps) in the loop's budget.
        let out = gap(None, &[300.0, 310.0], Some(20_000), 0);
        assert_eq!(util::num(val(&out, "gap_ms")), Some(280.0));
        assert_eq!(item(&out), STRONG);
        // No server round trips at all (only the client's own): still no gap.
        let m = LatencyProbe::new();
        let mut i = ModuleInput::new(
            Stage::Probe,
            0,
            Signals {
                client_rtt_us: Some(20_000),
                ..Signals::default()
            },
        );
        i.cli = Some(util::map([("rtts", arr(&[300.0, 300.0, 300.0]))]));
        let out = m.run(&i);
        assert_eq!(item(&out), NONE);
        assert_eq!(val(&out, "gap_ms"), &Value::Nil);
    }

    #[test]
    fn one_enormous_server_sample_counts_and_one_ordinary_one_does_not() {
        // Residential exits measured on 22 Dec: one round trip of 511 ms against a 26 ms edge, 444 against 70.
        for (srv, edge_us) in [(511.0, 26_000), (444.0, 70_000), (599.0, 120_000)] {
            let out = gap(None, &[srv], Some(edge_us), 0);
            assert_eq!(item(&out), STRONG, "{srv} vs {edge_us}");
            assert_eq!(util::num(val(&out, "srv_n")), Some(1.0));
            assert_eq!(
                util::num(val(&out, "gap_ms")),
                Some(srv - f64::from(edge_us) / 1000.0)
            );
        }
        // The line is 200 extra ms, inclusive; just under it is not judged at all.
        assert_eq!(item(&gap(None, &[220.0], Some(20_000), 0)), STRONG);
        let under = gap(None, &[219.0], Some(20_000), 0);
        assert_eq!(item(&under), NONE);
        assert_eq!(val(&under, "gap_ms"), &Value::Nil);
        // The CDN-to-origin leg is subtracted first: 511 - 26 - 300 = 185 is ordinary for that origin.
        assert_eq!(item(&gap(None, &[511.0], Some(26_000), 300)), NONE);
        assert_eq!(item(&gap(None, &[511.0], Some(26_000), 250)), STRONG);
        // No edge round trip, or an invalid sample next to a real one: nothing changes.
        assert_eq!(item(&gap(None, &[511.0], None, 0)), NONE);
        assert_eq!(
            item(&gap(None, &[511.0, -1.0, f64::NAN], Some(26_000), 0)),
            STRONG
        );
    }

    /// The helper with the browser's own round trips as well.
    fn gap_cli(srv: &[f64], cli: &[f64], client_us: Option<u32>, origin: u32) -> ModuleOutput {
        let m = LatencyProbe::with_origin_rtt_ms(origin);
        let mut i = ModuleInput::new(
            Stage::Probe,
            0,
            Signals {
                client_rtt_us: client_us,
                ..Signals::default()
            },
        );
        i.cli = Some(util::map([("srv_rtts", arr(srv)), ("rtts", arr(cli))]));
        let out = m.run(&i);
        validate_output(m.decl(), &out).unwrap();
        out
    }

    #[test]
    fn with_no_server_sample_an_enormous_browser_round_trip_is_weak_evidence() {
        // Residential exits on 22 Dec: the browser measured 1563 ms and 1686 ms, the edge saw 12 and 116 ms.
        for (cli, edge_us) in [(1563.5, 12_000), (1685.9, 116_000), (400.0, 20_000)] {
            let out = gap_cli(&[], &[cli], Some(edge_us), 0);
            assert_eq!(item(&out), WEAK, "{cli} vs {edge_us}");
            assert_eq!(
                val(&out, "gap_ms"),
                &Value::Nil,
                "never mistaken for a server-timed gap"
            );
            assert_eq!(
                util::num(val(&out, "cli_gap_ms")),
                Some(cli - f64::from(edge_us) / 1000.0)
            );
        }
        // The smallest of the browser's round trips is used.
        assert_eq!(
            item(&gap_cli(&[], &[900.0, 1500.0, 700.0], Some(20_000), 0)),
            WEAK
        );
        assert_eq!(item(&gap_cli(&[], &[900.0, 250.0], Some(20_000), 0)), NONE);
        // 300 extra ms, inclusive; the origin leg is subtracted first.
        assert_eq!(item(&gap_cli(&[], &[320.0], Some(20_000), 0)), WEAK);
        assert_eq!(item(&gap_cli(&[], &[319.0], Some(20_000), 0)), NONE);
        assert_eq!(item(&gap_cli(&[], &[500.0], Some(20_000), 250)), NONE);
        // Not without an edge round trip, and not when any server-timed sample exists: that one speaks.
        assert_eq!(item(&gap_cli(&[], &[1500.0], None, 0)), NONE);
        let with_srv = gap_cli(&[60.0], &[1500.0], Some(20_000), 0);
        assert_eq!(item(&with_srv), NONE);
        assert_eq!(val(&with_srv, "cli_gap_ms"), &Value::Nil);
        // Hostile entries are dropped, and a gap from the server-timed side wins over this weaker one.
        assert!(
            gap_cli(&[], &[-5.0, f64::NAN], Some(20_000), 0)
                .ev
                .is_empty(),
            "nothing usable: no opinion"
        );
        assert_eq!(item(&gap_cli(&[600.0], &[1500.0], Some(20_000), 0)), STRONG);
    }

    fn at_colo(
        m: &LatencyProbe,
        colo: Option<&str>,
        srv: &[f64],
        cli: &[f64],
        edge_us: u32,
    ) -> ModuleOutput {
        let mut i = ModuleInput::new(
            Stage::Probe,
            0,
            Signals {
                client_rtt_us: Some(edge_us),
                colo: colo.map(str::to_owned),
                ..Signals::default()
            },
        );
        i.cli = Some(util::map([("srv_rtts", arr(srv)), ("rtts", arr(cli))]));
        let out = m.run(&i);
        validate_output(m.decl(), &out).unwrap();
        out
    }

    #[test]
    fn a_data_centres_own_origin_leg_stops_a_far_away_person_looking_proxied() {
        // The real South African mobile visitor of 22 Dec: edge round trip 80 ms, browser to origin 198 ms,
        // a 118 ms gap and no proxy at all. Flat, that is strong proxy evidence.
        let flat = LatencyProbe::with_origin_rtt_ms(0);
        let far = at_colo(&flat, Some("JNB"), &[198.0, 210.0], &[198.0], 80_000);
        assert_eq!(item(&far), STRONG);
        assert_eq!(val(&far, "origin_src"), &Value::from("default"));
        // With the Johannesburg leg measured at 110 ms, 118 - 110 is nothing; London keeps its own.
        let table = LatencyProbe::with_origin(crate::OriginRtt {
            default_ms: 20,
            by_colo: [("JNB".to_owned(), 110), ("LHR".to_owned(), 15)].into(),
        });
        let far = at_colo(&table, Some("JNB"), &[198.0, 210.0], &[198.0], 80_000);
        assert_eq!(item(&far), NONE);
        assert_eq!(val(&far, "origin_src"), &Value::from("colo"));
        assert_eq!(util::num(val(&far, "origin_rtt_ms")), Some(110.0));
        // A residential-proxied bot through the same data centre still shows: 300 ms gap, 110 subtracted.
        assert_eq!(
            item(&at_colo(
                &table,
                Some("JNB"),
                &[400.0, 410.0],
                &[400.0],
                80_000
            )),
            STRONG
        );
        // London: a 90 ms gap is 75 beyond its 15 ms leg, the weak line; at the default of 20 it would be 70.
        let near = at_colo(&table, Some("LHR"), &[100.0, 105.0], &[100.0], 10_000);
        assert_eq!(item(&near), WEAK);
        assert_eq!(util::num(val(&near, "origin_rtt_ms")), Some(15.0));
        // A data centre not in the table, and a visit without one, use the default.
        for colo in [Some("AMS"), None] {
            let out = at_colo(&table, colo, &[100.0, 105.0], &[100.0], 10_000);
            assert_eq!(util::num(val(&out, "origin_rtt_ms")), Some(20.0));
            assert_eq!(val(&out, "origin_src"), &Value::from("default"));
            // 90 ms gap minus the default 20 ms: 70 extra, the weak line.
            assert_eq!(item(&out), WEAK, "{colo:?}");
        }
        // The single-sample and browser-reported rules subtract the same per-data-centre leg.
        let one = |srv: &[f64], cli: &[f64]| item(&at_colo(&table, Some("JNB"), srv, cli, 30_000));
        assert_eq!(one(&[500.0], &[500.0]), STRONG); // 470 - 110 = 360 extra
        assert_eq!(one(&[300.0], &[300.0]), NONE); // 270 - 110 = 160: ordinary for Johannesburg
        assert_eq!(one(&[], &[450.0]), WEAK); // 420 - 110 = 310 extra, browser-reported
        assert_eq!(one(&[], &[400.0]), NONE);
    }

    /// The bot-feed item of an output, if any: `(dir, str)`.
    fn bot_item(out: &ModuleOutput) -> Option<(Direction, f32)> {
        let bots: Vec<_> = out.ev.iter().filter(|e| e.feed == Feed::Bot).collect();
        assert!(bots.len() <= 1);
        bots.first().map(|e| (e.dir, e.str))
    }

    #[test]
    fn a_gap_way_above_a_known_data_centre_leg_is_also_bot_evidence() {
        let table = LatencyProbe::with_origin(crate::OriginRtt {
            default_ms: 0,
            by_colo: [("JNB".to_owned(), 110), ("AMS".to_owned(), 25)].into(),
        });
        let jnb = |srv: &[f64]| at_colo(&table, Some("JNB"), srv, &[], 80_000);
        // A real visitor at the baseline or a little above: proxy-level at most, never bot evidence.
        assert_eq!(bot_item(&jnb(&[198.0, 210.0])), None); // the real 118 ms gap: 8 extra
        assert_eq!(bot_item(&jnb(&[330.0, 340.0])), None); // 250 - 110 = 140 extra
        // 150 extra ms, inclusive: 80 + 110 + 150 = 340 ms round trip.
        let out = jnb(&[340.0, 345.0]);
        assert_eq!(bot_item(&out), Some((Direction::Bot, 0.5)));
        assert_eq!(item(&out), STRONG, "the proxy item is still there");
        assert_eq!(out.ev.len(), 2);
        assert_eq!(out.ev[1].val, Value::Nil);
        // The 22 Dec residential exits through Johannesburg: 418 ms gap, 308 beyond the leg.
        assert_eq!(bot_item(&jnb(&[498.0, 505.0])), Some((Direction::Bot, 0.5)));
        // Amsterdam, leg 25: a proxied visit 100 ms above it is proxy evidence only; 150 above is bot evidence.
        let ams = |srv: f64| at_colo(&table, Some("AMS"), &[srv, srv + 5.0], &[], 15_000);
        assert_eq!(bot_item(&ams(15.0 + 25.0 + 100.0)), None);
        assert_eq!(item(&ams(15.0 + 25.0 + 100.0)), STRONG);
        assert_eq!(
            bot_item(&ams(15.0 + 25.0 + 150.0)),
            Some((Direction::Bot, 0.5))
        );
        // A data centre the table does not know uses the default leg and a much higher line: 400 extra.
        let other = |srv: f64| at_colo(&table, Some("SYD"), &[srv, srv + 5.0], &[], 20_000);
        assert_eq!(bot_item(&other(20.0 + 399.0)), None);
        assert_eq!(bot_item(&other(20.0 + 400.0)), Some((Direction::Bot, 0.5)));
        assert_eq!(
            bot_item(&at_colo(&table, None, &[420.0, 425.0], &[], 20_000)),
            Some((Direction::Bot, 0.5))
        );
        // One very slow server sample counts the same way; the browser's own report never does.
        assert_eq!(bot_item(&jnb(&[600.0])), Some((Direction::Bot, 0.5)));
        let cli_only = at_colo(&table, Some("JNB"), &[], &[2000.0], 80_000);
        assert_eq!(item(&cli_only), WEAK);
        assert_eq!(bot_item(&cli_only), None);
        // Without an edge round trip there is no gap and so no bot evidence.
        assert_eq!(bot_item(&gap(None, &[900.0, 910.0], None, 0)), None);
    }

    #[test]
    fn a_gap_replaces_the_human_rule_and_speaks_for_every_class() {
        // 110 ms is inside the residential band, which alone would earn human credit.
        let srv = [110.0, 115.0, 120.0];
        assert_eq!(
            item(&gap(Some(AsnClass::Residential), &srv, None, 0)),
            (Direction::Human, HUMAN_STR)
        );
        for class in [
            Some(AsnClass::Residential),
            Some(AsnClass::Mobile),
            Some(AsnClass::Hosting),
            Some(AsnClass::Vpn),
            None,
        ] {
            assert_eq!(
                item(&gap(class, &srv, Some(20_000), 0)),
                STRONG,
                "{class:?}"
            );
        }
        // A gap below the weak line leaves the human rule in force.
        assert_eq!(
            item(&gap(Some(AsnClass::Residential), &srv, Some(100_000), 0)),
            (Direction::Human, HUMAN_STR)
        );
    }

    #[test]
    fn an_absurd_gap_still_gives_a_valid_short_reason() {
        for us in [Some(u32::MAX), Some(1), Some(5_000_000)] {
            let out = gap(None, &[1.0e300, 1.0e300, 1.0e300], us, 5000);
            assert_eq!(item(&out), STRONG);
        }
    }
}
