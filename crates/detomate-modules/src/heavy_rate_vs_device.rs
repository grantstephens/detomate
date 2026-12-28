//! `heavy_rate_vs_device`: compares the SHA-256 compression rate of the heavy-stage solve
//! (`cli["heavy_hps"]`, injected by the service) with what the claimed device class can do in a
//! browser. Unlike the stage-2 rate this one is measured over seconds, so it is stable; and it
//! counts the work of the whole scan, so a solver that spreads the nonce search over threads
//! shows up as a rate no single browser tab reaches. Rules: docs/contracts/modules.md, section 8.
//!
//! Known limit: a bot that claims the device class its hardware really is, or that hashes slowly
//! on purpose, passes; the bands are wide.

use detomate_core::Module;
use detomate_proto::{
    Direction, Feed, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion, Silence, Stage, Value,
};

use crate::ua::{self, Device};
use crate::util;

// UNVERIFIED: recalibrate from record-mode data (M5)
/// At or above this rate (compressions/second) no single browser tab can be the one hashing.
const IMPOSSIBLE: f64 = 1.0e8;
// UNVERIFIED: recalibrate from record-mode data (M5). Desktop Chromium measured 1.8e6 to 3.1e6
// (40 loads, one machine); native single-thread code does about 2e7 on the same machine.
const DESKTOP_BAND: (f64, f64) = (1.5e5, 1.0e7);
// UNVERIFIED: no phone data yet
const MOBILE_BAND: (f64, f64) = (3.0e4, 8.0e6);
// UNVERIFIED: recalibrate from record-mode data (M5)
const ABOVE_BASE: f32 = 0.4;
// UNVERIFIED: recalibrate from record-mode data (M5)
const ABOVE_SLOPE: f64 = 0.6;
// UNVERIFIED: recalibrate from record-mode data (M5)
const HUMAN_STR: f32 = 0.15;

pub struct HeavyRateVsDevice {
    decl: ModuleDecl,
}

impl HeavyRateVsDevice {
    pub fn new() -> Self {
        Self {
            decl: util::decl(
                "heavy_rate_vs_device",
                Stage::Heavy,
                &[Need::ClientScript],
                &[Feed::Bot],
                Silence::Ignore,
                0.6,
                0.6,
            ),
        }
    }
}

impl Default for HeavyRateVsDevice {
    fn default() -> Self {
        Self::new()
    }
}

fn band(device: Device) -> Option<((f64, f64), &'static str)> {
    match device {
        Device::Desktop => Some((DESKTOP_BAND, "desktop")),
        Device::Phone => Some((MOBILE_BAND, "phone")),
        Device::Tablet => Some((MOBILE_BAND, "tablet")),
        Device::Unknown => None,
    }
}

fn dev_name(device: Device) -> &'static str {
    band(device).map_or("unknown", |(_, n)| n)
}

impl Module for HeavyRateVsDevice {
    fn decl(&self) -> &ModuleDecl {
        &self.decl
    }

    fn run(&self, input: &ModuleInput) -> ModuleOutput {
        let hps = match input
            .cli
            .as_ref()
            .and_then(|c| util::get_num(c, "heavy_hps"))
        {
            Some(h) if h > 0.0 => h,
            _ => return ModuleOutput::no_opinion(NoOpinion::NoAnswer),
        };
        let ua = input.sig.ua.as_deref().map(ua::parse);
        let device = ua.map_or(Device::Unknown, |u| u.device);
        let val = || {
            util::map([
                ("heavy_hps", Value::from(hps)),
                ("dev", Value::from(dev_name(device))),
            ])
        };
        let bot = |strength: f32, why: &str| {
            ModuleOutput::evidence(vec![util::ev(
                val(),
                Direction::Bot,
                Feed::Bot,
                strength,
                why,
            )])
        };

        if hps >= IMPOSSIBLE {
            // Hard: timed by the service over a solve of seconds, and a stall only lowers it.
            let mut out = bot(1.0, "heavy solve faster than any browser tab can hash");
            out.ev[0].hard = true;
            return out;
        }
        let Some(ua) = ua else {
            return ModuleOutput::no_opinion(NoOpinion::Neutral);
        };
        if ua.device == Device::Unknown && !ua.claims_browser() {
            return ModuleOutput::no_opinion(NoOpinion::Neutral);
        }
        let Some(((lower, upper), _)) = band(ua.device) else {
            return ModuleOutput::no_opinion(NoOpinion::Neutral);
        };
        if hps > upper {
            let s = (f64::from(ABOVE_BASE) + ABOVE_SLOPE * (hps / upper).log10()).min(1.0);
            bot(s as f32, "heavy solve faster than claimed device")
        } else if hps < lower {
            // Slow is no evidence: the time runs from issue to answer, so a suspended tab or a
            // network stall reads as a slow device.
            ModuleOutput::no_opinion(NoOpinion::Neutral)
        } else {
            ModuleOutput::evidence(vec![util::ev(
                val(),
                Direction::Human,
                Feed::Bot,
                HUMAN_STR,
                "heavy solve rate fits claimed device",
            )])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use detomate_proto::Signals;
    use detomate_proto::validate::{validate_decl, validate_output};

    const DESKTOP: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";
    const PHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1";
    const TABLET: &str = "Mozilla/5.0 (iPad; CPU OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1";

    fn input(ua: Option<&str>, cli: Option<Value>) -> ModuleInput {
        let sig = Signals {
            ua: ua.map(str::to_string),
            ..Default::default()
        };
        let mut i = ModuleInput::new(Stage::Heavy, 0, sig);
        i.cli = cli;
        i
    }

    fn with_hps(ua: Option<&str>, hps: f64) -> ModuleOutput {
        let m = HeavyRateVsDevice::new();
        let out = m.run(&input(
            ua,
            Some(util::map([("heavy_hps", Value::from(hps))])),
        ));
        validate_decl(m.decl()).unwrap();
        validate_output(m.decl(), &out).unwrap();
        out
    }

    fn one(out: &ModuleOutput) -> &detomate_proto::Evidence {
        assert_eq!(out.ev.len(), 1, "{out:?}");
        &out.ev[0]
    }

    fn bot_str(ua: &str, hps: f64) -> f32 {
        let out = with_hps(Some(ua), hps);
        let e = one(&out);
        assert_eq!(e.dir, Direction::Bot);
        assert_eq!(e.feed, Feed::Bot);
        e.str
    }

    fn assert_human(ua: &str, hps: f64) {
        let out = with_hps(Some(ua), hps);
        let e = one(&out);
        assert_eq!(e.dir, Direction::Human);
        assert_eq!(e.str, HUMAN_STR);
    }

    #[test]
    fn decl_matches_contract() {
        let d = HeavyRateVsDevice::new();
        let d = d.decl();
        assert_eq!(d.n, "heavy_rate_vs_device");
        assert_eq!(d.stage, Stage::Heavy);
        assert_eq!(d.needs, vec![Need::ClientScript]);
        assert_eq!(d.feeds, vec![Feed::Bot]);
        assert_eq!(d.silence, Silence::Ignore);
        assert_eq!((d.w, d.cap), (0.6, 0.6));
    }

    #[test]
    fn missing_or_unusable_rate_is_no_answer() {
        let m = HeavyRateVsDevice::new();
        for cli in [
            None,
            Some(Value::Nil),
            Some(util::map([("heavy_hps", Value::from(0.0))])),
            Some(util::map([("heavy_hps", Value::from(-5.0))])),
            Some(util::map([("heavy_hps", Value::from("fast"))])),
            Some(util::map([("heavy_hps", Value::from(f64::NAN))])),
        ] {
            let out = m.run(&input(Some(DESKTOP), cli));
            assert_eq!(out.no, Some(NoOpinion::NoAnswer));
            assert!(out.ev.is_empty());
        }
    }

    #[test]
    fn desktop_band_is_closed_and_human() {
        for hps in [1.5e5, 2.7e6, 1.0e7] {
            assert_human(DESKTOP, hps);
        }
    }

    #[test]
    fn phone_and_tablet_use_the_mobile_band() {
        for ua in [PHONE, TABLET] {
            assert_human(ua, 3.0e4);
            assert_human(ua, 8.0e6);
            // Desktop-fast is above the mobile band.
            assert!(bot_str(ua, 2.0e7) > 0.4);
        }
        // The same rate is fine for a desktop.
        assert_human(DESKTOP, 2.0e6);
    }

    #[test]
    fn above_the_band_ramps_with_the_log_of_the_excess() {
        let just_over = bot_str(DESKTOP, 1.0e7 * 1.0001);
        assert!((just_over - ABOVE_BASE).abs() < 1e-3, "{just_over}");
        // Native single-thread code (2e7) is 0.4 + 0.6 * log10(2).
        let native = bot_str(DESKTOP, 2.0e7);
        assert!((native - 0.581).abs() < 1e-3, "{native}");
        // The ramp reaches 1.0 a decade above the band, where the impossible-rate rule starts.
        assert!((bot_str(DESKTOP, 5.0e7) - 0.819).abs() < 1e-3);
        assert!(bot_str(DESKTOP, 1.5e7) < bot_str(DESKTOP, 3.0e7));
    }

    #[test]
    fn below_the_band_is_no_evidence() {
        for (ua, hps) in [(DESKTOP, 1.0e5), (PHONE, 1.0e4)] {
            assert_eq!(with_hps(Some(ua), hps).no, Some(NoOpinion::Neutral));
        }
    }

    #[test]
    fn impossible_rate_needs_no_claim() {
        for ua in [Some(DESKTOP), Some(PHONE), None] {
            let out = with_hps(ua, 1.0e8);
            let e = one(&out);
            assert_eq!((e.dir, e.str), (Direction::Bot, 1.0));
        }
    }

    #[test]
    fn unknown_or_missing_agent_is_neutral() {
        assert_eq!(with_hps(None, 1.0e6).no, Some(NoOpinion::Neutral));
        assert_eq!(
            with_hps(Some("curl/8.0"), 1.0e6).no,
            Some(NoOpinion::Neutral)
        );
    }

    #[test]
    fn val_carries_rate_and_device() {
        for (ua, dev) in [(DESKTOP, "desktop"), (PHONE, "phone"), (TABLET, "tablet")] {
            let out = with_hps(Some(ua), 2.0e6);
            let e = one(&out);
            assert_eq!(util::get_num(&e.val, "heavy_hps"), Some(2.0e6));
            assert_eq!(util::get_str(&e.val, "dev"), Some(dev));
        }
    }

    #[test]
    fn hostile_input_does_not_panic() {
        let m = HeavyRateVsDevice::new();
        let big = "x".repeat(64 * 1024);
        for hps in [
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::MAX,
            f64::MIN,
        ] {
            for ua in [Some(DESKTOP), Some(big.as_str()), Some(""), None] {
                let out = m.run(&input(
                    ua,
                    Some(util::map([("heavy_hps", Value::from(hps))])),
                ));
                validate_output(m.decl(), &out).unwrap();
            }
        }
        for cli in [
            Value::from(i64::MIN),
            Value::from(i64::MAX),
            Value::from(big.as_str()),
        ] {
            validate_output(m.decl(), &m.run(&input(Some(DESKTOP), Some(cli)))).unwrap();
        }
    }
}
