//! `heavy_rate_vs_probe`: compares the SHA-256 rate of the stage-3 heavy solve
//! (`cli["heavy_hps"]`) with the rate the same client showed at stage 2 (`cli["probe_hps"]`).
//! Both are injected by the service. Rules: docs/contracts/modules.md, section 7.
//!
//! Known limit: a bot that solves both stages on the same fast machine passes with a
//! consistent ratio; what this catches is a stage-2 rate that was held back, or a heavy solve
//! handed to faster hardware than the probe ran on. Slow is never evidence: a memory-starved
//! phone legitimately falls far below its compute rate.

use detomate_core::Module;
use detomate_proto::{
    Direction, Feed, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion, Silence, Stage, Value,
};

use crate::util;

/// Ratios `heavy / probe` inside this closed band look like one machine. The probe rate is the
/// noisy side (a stage-2 solve is tens of milliseconds and includes worker start-up), so it reads
/// 1.3x-3.8x low on real browsers (record data, 40 loads); 5.0 keeps those inside the band.
const MATCH_BAND: (f64, f64) = (0.3, 5.0);
// UNVERIFIED: recalibrate from record-mode data (M5)
const HUMAN_STR: f32 = 0.8;
// UNVERIFIED: recalibrate from record-mode data (M5)
/// Strength just above the band; it then grows by `1 / ABOVE_SPAN` per unit of ratio.
const ABOVE_BASE: f64 = 0.5;
// UNVERIFIED: recalibrate from record-mode data (M5)
const ABOVE_SPAN: f64 = 6.0;

pub struct HeavyRateVsProbe {
    decl: ModuleDecl,
}

impl HeavyRateVsProbe {
    pub fn new() -> Self {
        Self {
            decl: util::decl(
                "heavy_rate_vs_probe",
                Stage::Heavy,
                &[Need::ClientScript],
                &[Feed::Bot],
                Silence::Mild,
                0.6,
                0.6,
            ),
        }
    }
}

impl Default for HeavyRateVsProbe {
    fn default() -> Self {
        Self::new()
    }
}

/// Strength of a ratio above the matching band: `0.5` just over it, `1.0` from twice as far out
/// as the band's top (`r = 6`).
fn above_str(r: f64) -> f32 {
    (ABOVE_BASE + (r - MATCH_BAND.1) / ABOVE_SPAN).min(1.0) as f32
}

impl Module for HeavyRateVsProbe {
    fn decl(&self) -> &ModuleDecl {
        &self.decl
    }

    fn run(&self, input: &ModuleInput) -> ModuleOutput {
        let key = |name: &str| input.cli.as_ref().and_then(|c| util::get(c, name));
        let (Some(probe), Some(heavy)) = (key("probe_hps"), key("heavy_hps")) else {
            return ModuleOutput::no_opinion(NoOpinion::NoAnswer);
        };
        let (Some(probe_hps), Some(heavy_hps)) = (
            util::num(probe).filter(|&h| h > 0.0),
            util::num(heavy).filter(|&h| h > 0.0),
        ) else {
            return ModuleOutput::no_opinion(NoOpinion::Neutral);
        };
        let r = heavy_hps / probe_hps;
        if !r.is_finite() {
            return ModuleOutput::no_opinion(NoOpinion::Neutral);
        }
        let val = util::map([
            ("r", Value::from(r)),
            ("probe_hps", Value::from(probe_hps)),
            ("heavy_hps", Value::from(heavy_hps)),
        ]);
        let item = |dir: Direction, strength: f32, why: &str| {
            ModuleOutput::evidence(vec![util::ev(val.clone(), dir, Feed::Bot, strength, why)])
        };
        if r > MATCH_BAND.1 {
            item(
                Direction::Bot,
                above_str(r),
                "heavy solve much faster than the probe suggested",
            )
        } else if r >= MATCH_BAND.0 {
            item(
                Direction::Human,
                HUMAN_STR,
                "heavy solve matches the probe rate",
            )
        } else {
            ModuleOutput::no_opinion(NoOpinion::Neutral)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use detomate_proto::Signals;
    use detomate_proto::validate::{validate_decl, validate_output};

    fn input(cli: Option<Value>) -> ModuleInput {
        let mut i = ModuleInput::new(Stage::Heavy, 0, Signals::default());
        i.cli = cli;
        i
    }

    fn rates(probe: Value, heavy: Value) -> ModuleOutput {
        let m = HeavyRateVsProbe::new();
        let out = m.run(&input(Some(util::map([
            ("probe_hps", probe),
            ("heavy_hps", heavy),
        ]))));
        validate_decl(m.decl()).unwrap();
        validate_output(m.decl(), &out).unwrap();
        out
    }

    /// Output for a probe rate of 1e6 and a heavy rate of `r` times that.
    fn ratio(r: f64) -> ModuleOutput {
        rates(Value::from(1.0e6), Value::from(1.0e6 * r))
    }

    fn one(out: &ModuleOutput) -> &detomate_proto::Evidence {
        assert_eq!(out.ev.len(), 1, "{out:?}");
        &out.ev[0]
    }

    fn assert_human(r: f64) {
        let out = ratio(r);
        let e = one(&out);
        assert_eq!((e.dir, e.feed, e.str), (Direction::Human, Feed::Bot, 0.8));
        assert_eq!(e.why, "heavy solve matches the probe rate");
    }

    fn bot_str(r: f64) -> f32 {
        let out = ratio(r);
        let e = one(&out);
        assert_eq!((e.dir, e.feed), (Direction::Bot, Feed::Bot));
        assert_eq!(e.why, "heavy solve much faster than the probe suggested");
        e.str
    }

    #[test]
    fn decl_matches_contract() {
        let d = HeavyRateVsProbe::new();
        let d = d.decl();
        assert_eq!(d.n, "heavy_rate_vs_probe");
        assert_eq!(d.stage, Stage::Heavy);
        assert_eq!(d.needs, vec![Need::ClientScript]);
        assert_eq!(d.feeds, vec![Feed::Bot]);
        assert_eq!(d.silence, Silence::Mild);
        assert_eq!((d.w, d.cap), (0.6, 0.6));
    }

    #[test]
    fn a_key_that_is_absent_is_no_answer() {
        let m = HeavyRateVsProbe::new();
        let one_key = |k: &str| Some(util::map([(k, Value::from(1.0e6))]));
        for cli in [
            None,
            Some(Value::Nil),
            Some(Value::from(5)),
            Some(util::map([])),
            one_key("probe_hps"),
            one_key("heavy_hps"),
        ] {
            assert_eq!(m.run(&input(cli)).no, Some(NoOpinion::NoAnswer));
        }
    }

    #[test]
    fn present_but_unusable_input_is_neutral() {
        for bad in [
            Value::from("fast"),
            Value::F64(f64::NAN),
            Value::F64(f64::INFINITY),
            Value::from(0),
            Value::from(-5),
            Value::F64(-0.0),
            Value::Nil,
        ] {
            let good = Value::from(1.0e6);
            for out in [
                rates(bad.clone(), good.clone()),
                rates(good.clone(), bad.clone()),
            ] {
                assert_eq!(out.no, Some(NoOpinion::Neutral), "{bad:?}");
                assert!(out.ev.is_empty());
            }
        }
        // Finite inputs whose ratio overflows say nothing either.
        let out = rates(Value::F64(f64::MIN_POSITIVE), Value::F64(f64::MAX));
        assert_eq!(out.no, Some(NoOpinion::Neutral));
    }

    #[test]
    fn matching_band_is_human_and_closed() {
        for r in [0.3, 0.30001, 1.0, 2.0, 3.8, 4.99999, 5.0] {
            assert_human(r);
        }
        // Integers count as numbers.
        let out = rates(Value::from(2_000_000u64), Value::from(2_000_000u64));
        assert_eq!(one(&out).dir, Direction::Human);
    }

    #[test]
    fn slow_is_not_evidence() {
        for r in [0.2999, 0.1, 1e-3, 1e-12] {
            let out = ratio(r);
            assert_eq!(out.no, Some(NoOpinion::Neutral), "{r}");
            assert!(out.ev.is_empty());
        }
    }

    #[test]
    fn strength_ramps_from_half_at_five_to_full_at_eight() {
        let just_over = bot_str(5.0 + 1e-6);
        assert!((just_over - 0.5).abs() < 1e-5, "{just_over}");
        assert!((bot_str(6.5) - 0.75).abs() < 1e-6);
        assert_eq!(bot_str(8.0), 1.0);
        assert_eq!(bot_str(11.0), 1.0);
        assert_eq!(bot_str(1e6), 1.0);
        assert!(bot_str(5.5) < bot_str(6.0) && bot_str(6.0) < bot_str(7.0));
        // The ramp is exactly where the contract puts it, not just monotone.
        for r in [5.6, 6.2, 7.4] {
            let want = (0.5 + (r - 5.0) / 6.0) as f32;
            assert!((bot_str(r) - want).abs() < 1e-5, "{r}");
        }
    }

    #[test]
    fn val_carries_ratio_and_both_rates() {
        let out = rates(Value::from(2.0e6), Value::from(5.0e6));
        let e = one(&out);
        assert_eq!(util::get_num(&e.val, "r"), Some(2.5));
        assert_eq!(util::get_num(&e.val, "probe_hps"), Some(2.0e6));
        assert_eq!(util::get_num(&e.val, "heavy_hps"), Some(5.0e6));
        let out = rates(Value::from(1.0e6), Value::from(9.0e6));
        assert_eq!(util::get_num(&one(&out).val, "r"), Some(9.0));
    }

    #[test]
    fn hostile_input_never_panics() {
        let m = HeavyRateVsProbe::new();
        let big = "A".repeat(64 * 1024);
        let values = [
            Value::F64(f64::NAN),
            Value::F64(f64::INFINITY),
            Value::F64(f64::NEG_INFINITY),
            Value::F64(f64::MAX),
            Value::F64(f64::MIN_POSITIVE),
            Value::F32(f32::NAN),
            Value::from(i64::MIN),
            Value::from(i64::MAX),
            Value::from(u64::MAX),
            Value::from(big.as_str()),
            Value::Nil,
            Value::Boolean(true),
            Value::Array(vec![Value::from(1)]),
            Value::Map(vec![]),
            Value::Binary(vec![1, 2, 3]),
        ];
        let mut clis: Vec<Option<Value>> = vec![
            None,
            Some(Value::Nil),
            Some(Value::from(big.as_str())),
            Some(Value::from(5)),
            Some(Value::Array(vec![])),
            Some(Value::Map(vec![(Value::from(1), Value::from(2))])),
        ];
        for a in &values {
            for b in &values {
                clis.push(Some(util::map([
                    ("probe_hps", a.clone()),
                    ("heavy_hps", b.clone()),
                ])));
            }
        }
        for cli in clis {
            validate_output(m.decl(), &m.run(&input(cli))).unwrap();
        }
    }
}
