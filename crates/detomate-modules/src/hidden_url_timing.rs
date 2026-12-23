//! `hidden_url_timing`: the per-load unguessable URL.
//!
//! The script variant has the loader `fetch()` the URL; the no-script variant
//! points a hidden `<img>`/stylesheet at it. A request that beats the network
//! round trip, arrives without script headers although a script was served, or
//! arrives without script headers does not look like a rendering browser. One that arrives very
//! late says nothing: a phone tab in the background (or a throttled one) sends it late.
//!
//! Known limit: a headless browser runs the script and fetches the URL with
//! script headers at a plausible time, so it passes this check.

use detomate_core::Module;
use detomate_proto::{
    Direction, Feed, ModuleDecl, ModuleInput, ModuleOutput, NoOpinion, Silence, Stage, Value,
};

use crate::util;

// UNVERIFIED: recalibrate from record-mode data (M5)
/// Fraction of the TCP round trip below which a hidden request cannot be a real response to the HTML.
const RTT_FLOOR_FRAC: f64 = 0.8;
// UNVERIFIED: recalibrate from record-mode data (M5)
/// Absolute floor (ms) when the round trip is unknown.
const UNKNOWN_RTT_FLOOR_MS: f64 = 2.0;
// UNVERIFIED: recalibrate from record-mode data (M5)
/// Hidden request later than this (ms) after the HTML is "very late": no opinion either way (a backgrounded
/// tab). It used to count as bot evidence; one real phone refused the guard because of it, and in 586 probes
/// (bots included) it never fired on anything else.
const LATE_MS: f64 = 30_000.0;
// UNVERIFIED: recalibrate from record-mode data (M5)
const STR_TOO_FAST: f32 = 0.8;
// UNVERIFIED: recalibrate from record-mode data (M5)
const STR_NO_SCRIPT_HDRS: f32 = 0.5;
// UNVERIFIED: recalibrate from record-mode data (M5)
const STR_HUMAN_SCRIPT: f32 = 0.3;
// UNVERIFIED: recalibrate from record-mode data (M5)
const STR_HUMAN_IMAGE: f32 = 0.2;

pub struct HiddenUrlTiming {
    decl: ModuleDecl,
}

impl HiddenUrlTiming {
    pub fn new() -> Self {
        Self {
            decl: util::decl(
                "hidden_url_timing",
                Stage::Probe,
                &[],
                &[Feed::Bot],
                Silence::Mild,
                0.6,
                0.6,
            ),
        }
    }
}

impl Default for HiddenUrlTiming {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for HiddenUrlTiming {
    fn decl(&self) -> &ModuleDecl {
        &self.decl
    }

    fn run(&self, input: &ModuleInput) -> ModuleOutput {
        let sig = &input.sig;
        let Some(h) = sig.hidden else {
            return ModuleOutput::no_opinion(NoOpinion::NoAnswer);
        };
        let dt = f64::from(h.dt_ms);
        let script = sig.caps.script;

        // A zero RTT is an unmeasured handshake (or loopback), not a real zero.
        let floor = match sig.tcp_rtt_us {
            Some(us) if us > 0 => RTT_FLOOR_FRAC * (f64::from(us) / 1000.0),
            _ => UNKNOWN_RTT_FLOOR_MS,
        };

        // Strongest finding wins; the checks are ordered by strength.
        let finding = if dt < floor {
            Some((STR_TOO_FAST, "hidden request faster than a round trip"))
        } else if script && !h.script_hdrs {
            Some((
                STR_NO_SCRIPT_HDRS,
                "hidden URL fetched without script headers",
            ))
        } else {
            None
        };
        if finding.is_none() && dt > LATE_MS {
            return ModuleOutput::no_opinion(NoOpinion::Neutral);
        }

        let val = util::map([
            ("dt", Value::from(h.dt_ms)),
            ("scr", Value::from(h.script_hdrs)),
        ]);
        let (dir, strength, why) = match (finding, script, h.script_hdrs) {
            (Some((s, w)), _, _) => (Direction::Bot, s, w),
            (None, true, true) => (
                Direction::Human,
                STR_HUMAN_SCRIPT,
                "script fired hidden request",
            ),
            (None, false, false) => (
                Direction::Human,
                STR_HUMAN_IMAGE,
                "rendering browser fetched hidden image",
            ),
            (None, _, _) => return ModuleOutput::no_opinion(NoOpinion::Neutral),
        };
        ModuleOutput::evidence(vec![util::ev(val, dir, Feed::Bot, strength, why)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use detomate_proto::{Caps, Hidden, Signals, validate_decl, validate_output};

    fn input(hidden: Option<Hidden>, script: bool, rtt_us: Option<u32>) -> ModuleInput {
        let sig = Signals {
            caps: Caps {
                script,
                ..Caps::default()
            },
            tcp_rtt_us: rtt_us,
            hidden,
            ..Signals::default()
        };
        ModuleInput::new(Stage::Probe, 0, sig)
    }

    fn h(dt_ms: u32, script_hdrs: bool) -> Option<Hidden> {
        Some(Hidden { dt_ms, script_hdrs })
    }

    /// Run, validate against own decl, and return `(dir, str, why)` or the no-opinion.
    fn check(i: &ModuleInput) -> Result<(Direction, f32, String), NoOpinion> {
        let m = HiddenUrlTiming::new();
        validate_decl(m.decl()).unwrap();
        let out = m.run(i);
        validate_output(m.decl(), &out).unwrap();
        match out.no {
            Some(n) => Err(n),
            None => {
                assert_eq!(out.ev.len(), 1);
                let e = &out.ev[0];
                assert_eq!(e.feed, Feed::Bot);
                Ok((e.dir, e.str, e.why.clone()))
            }
        }
    }

    fn bot(i: &ModuleInput, s: f32) {
        let (d, got, why) = check(i).unwrap();
        assert_eq!((d, got), (Direction::Bot, s), "{why}");
    }

    fn human(i: &ModuleInput, s: f32) {
        let (d, got, why) = check(i).unwrap();
        assert_eq!((d, got), (Direction::Human, s), "{why}");
    }

    #[test]
    fn decl_matches_contract() {
        let m = HiddenUrlTiming::new();
        let d = m.decl();
        assert_eq!(d.n, "hidden_url_timing");
        assert_eq!(d.stage, Stage::Probe);
        assert!(d.needs.is_empty());
        assert_eq!(d.feeds, vec![Feed::Bot]);
        assert_eq!(d.silence, Silence::Mild);
        assert_eq!((d.w, d.cap), (0.6, 0.6));
    }

    #[test]
    fn missing_hidden_is_no_answer() {
        for script in [true, false] {
            assert_eq!(
                check(&input(None, script, Some(20_000))),
                Err(NoOpinion::NoAnswer)
            );
        }
    }

    #[test]
    fn rtt_known_floor_is_eighty_percent_of_rtt() {
        // rtt 50 ms -> floor 40 ms
        for script in [true, false] {
            bot(&input(h(39, script), script, Some(50_000)), 0.8);
            // Not too fast: falls through to the human item.
            human(
                &input(h(41, script), script, Some(50_000)),
                if script { 0.3 } else { 0.2 },
            );
        }
        // A zero rtt is treated as unmeasured: the absolute 2 ms floor applies.
        bot(&input(h(1, true), true, Some(0)), 0.8);
        human(&input(h(2, true), true, Some(0)), 0.3);
    }

    #[test]
    fn rtt_known_overrides_small_absolute_floor() {
        // 10 ms is above the unknown-rtt 2 ms floor but below 0.8 * 100 ms.
        bot(&input(h(10, true), true, Some(100_000)), 0.8);
        bot(&input(h(10, false), false, Some(100_000)), 0.8);
        // ...and a tiny rtt moves the floor below 5 ms.
        human(&input(h(3, true), true, Some(2_000)), 0.3);
        bot(&input(h(1, true), true, Some(2_000)), 0.8);
    }

    #[test]
    fn rtt_unknown_floor_is_two_ms() {
        for script in [true, false] {
            bot(&input(h(0, script), script, None), 0.8);
            bot(&input(h(1, script), script, None), 0.8);
            // Loopback image fetches measured 4-5 ms in the harness run: not a tell.
            human(
                &input(h(4, script), script, None),
                if script { 0.3 } else { 0.2 },
            );
            human(
                &input(h(2, script), script, None),
                if script { 0.3 } else { 0.2 },
            );
        }
    }

    #[test]
    fn script_served_without_script_headers() {
        bot(&input(h(500, false), true, None), 0.5);
        bot(&input(h(500, false), true, Some(50_000)), 0.5);
        let (_, _, why) = check(&input(h(500, false), true, None)).unwrap();
        assert!(why.contains("script headers"));
    }

    #[test]
    fn too_fast_beats_missing_script_headers() {
        bot(&input(h(1, false), true, None), 0.8);
    }

    #[test]
    fn very_late_boundary() {
        for script in [true, false] {
            let hdrs = script;
            let want_human = if script { 0.3 } else { 0.2 };
            human(&input(h(30_000, hdrs), script, None), want_human);
            // Over the limit: no opinion, neither human credit nor bot evidence.
            assert_eq!(
                check(&input(h(30_001, hdrs), script, None)),
                Err(NoOpinion::Neutral)
            );
            assert_eq!(
                check(&input(h(36_374, hdrs), script, Some(19_000))),
                Err(NoOpinion::Neutral)
            );
        }
    }

    #[test]
    fn missing_script_headers_beats_late() {
        bot(&input(h(60_000, false), true, None), 0.5);
    }

    #[test]
    fn human_items() {
        // script variant: script ran and the request looked script-initiated
        let (d, s, why) = check(&input(h(300, true), true, Some(40_000))).unwrap();
        assert_eq!((d, s), (Direction::Human, 0.3));
        assert!(why.contains("script"));
        // no-script variant: subresource-style request
        let (d, s, why) = check(&input(h(300, false), false, Some(40_000))).unwrap();
        assert_eq!((d, s), (Direction::Human, 0.2));
        assert!(why.contains("image"));
    }

    #[test]
    fn script_headers_without_served_script_is_neutral() {
        assert_eq!(
            check(&input(h(300, true), false, None)),
            Err(NoOpinion::Neutral)
        );
        assert_eq!(
            check(&input(h(300, true), false, Some(40_000))),
            Err(NoOpinion::Neutral)
        );
        assert_eq!(
            check(&input(h(30_001, true), false, None)),
            Err(NoOpinion::Neutral)
        );
        // too fast still applies
        bot(&input(h(1, true), false, None), 0.8);
    }

    #[test]
    fn val_carries_raw_measurements() {
        let m = HiddenUrlTiming::new();
        let out = m.run(&input(h(1234, true), true, None));
        let v = &out.ev[0].val;
        assert_eq!(util::get_num(v, "dt"), Some(1234.0));
        assert_eq!(util::get(v, "scr"), Some(&Value::Boolean(true)));
    }

    #[test]
    fn hostile_input_never_panics() {
        let m = HiddenUrlTiming::new();
        let big = "x".repeat(64 * 1024);
        let hostile_cli = [
            None,
            Some(Value::Nil),
            Some(Value::F64(f64::NAN)),
            Some(Value::F64(f64::INFINITY)),
            Some(Value::from(i64::MIN)),
            Some(Value::from(i64::MAX)),
            Some(Value::from("")),
            Some(Value::from(big.as_str())),
            Some(Value::Array(vec![Value::Nil; 100])),
            Some(util::map([("dt", Value::from(big.as_str()))])),
        ];
        for dt in [0, 1, u32::MAX] {
            for rtt in [None, Some(0), Some(1), Some(u32::MAX)] {
                for script in [true, false] {
                    for hdrs in [true, false] {
                        for hidden in [None, h(dt, hdrs)] {
                            for cli in &hostile_cli {
                                let mut i = input(hidden, script, rtt);
                                i.cli = cli.clone();
                                i.sig.ua = Some(big.clone());
                                i.sig.ptr = Some(String::new());
                                i.now_ms = u64::MAX;
                                let out = m.run(&i);
                                validate_output(m.decl(), &out).unwrap();
                            }
                        }
                    }
                }
            }
        }
    }
}
