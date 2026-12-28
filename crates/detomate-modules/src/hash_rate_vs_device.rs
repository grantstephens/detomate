//! `hash_rate_vs_device`: compares the measured single-threaded SHA-256 rate of
//! the stage-2 puzzle (`cli["hps"]`, injected by the service) with what the
//! claimed device class can plausibly do. Rules: docs/contracts/modules.md, section 4.
//!
//! `hps` is timed from challenge issue to answer, so it includes page load and network time and is
//! the conservative (low) reading.
//!
//! Known limits: a bot that claims a device class matching its real hardware (or one that
//! hashes slowly on purpose) passes; the bands are wide. Only a rate *above* the band accuses:
//! start-up and network time only make the measured rate read low.

use detomate_core::Module;
use detomate_proto::{
    Direction, Feed, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion, Silence, Stage, Value,
};

use crate::ua::{self, Device};
use crate::util;

// UNVERIFIED: recalibrate from record-mode data (M5)
/// At or above this rate (hashes/second) no browser can be the one hashing.
const IMPOSSIBLE: f64 = 5.0e8;
// UNVERIFIED: recalibrate from record-mode data (M5)
const DESKTOP_BAND: (f64, f64) = (2.0e5, 4.0e7);
// UNVERIFIED: recalibrate from record-mode data (M5)
const MOBILE_BAND: (f64, f64) = (5.0e4, 1.2e7);
// UNVERIFIED: recalibrate from record-mode data (M5)
const ABOVE_BASE: f32 = 0.4;
// UNVERIFIED: recalibrate from record-mode data (M5)
const ABOVE_SLOPE: f64 = 0.6;
// UNVERIFIED: recalibrate from record-mode data (M5)
const HUMAN_STR: f32 = 0.15;

pub struct HashRateVsDevice {
    decl: ModuleDecl,
}

impl HashRateVsDevice {
    pub fn new() -> Self {
        Self {
            decl: util::decl(
                "hash_rate_vs_device",
                Stage::Probe,
                &[Need::ClientScript],
                &[Feed::Bot],
                Silence::Mild,
                0.6,
                0.6,
            ),
        }
    }
}

impl Default for HashRateVsDevice {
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

impl Module for HashRateVsDevice {
    fn decl(&self) -> &ModuleDecl {
        &self.decl
    }

    fn run(&self, input: &ModuleInput) -> ModuleOutput {
        let hps = match input.cli.as_ref().and_then(|c| util::get_num(c, "hps")) {
            Some(h) if h > 0.0 => h,
            _ => return ModuleOutput::no_opinion(NoOpinion::NoAnswer),
        };
        // A missing UA claims no device, but an impossible rate needs no claim to be damning.
        let ua = input.sig.ua.as_deref().map(ua::parse);
        let device = ua.map_or(Device::Unknown, |u| u.device);
        // The work the rate was measured over, as the service counted it; a datapoint only.
        let hashes = input
            .cli
            .as_ref()
            .and_then(|c| util::get_num(c, "hashes"))
            .filter(|h| *h > 0.0);
        let val = || {
            util::map([
                ("hps", Value::from(hps)),
                ("hashes", hashes.map_or(Value::Nil, Value::from)),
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
            return bot(1.0, "faster than any browser can hash");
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
            bot(s as f32, "hashes faster than claimed device")
        } else if hps < lower {
            // Slow is no evidence: the stage-2 solve is short and includes worker start-up, so
            // real phones read 4x-14x below their true rate (heavy-stage data, 4 loads).
            ModuleOutput::no_opinion(NoOpinion::Neutral)
        } else {
            ModuleOutput::evidence(vec![util::ev(
                val(),
                Direction::Human,
                Feed::Bot,
                HUMAN_STR,
                "hash rate fits claimed device",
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
        let mut i = ModuleInput::new(Stage::Probe, 0, sig);
        i.cli = cli;
        i
    }

    fn with_hps(ua: Option<&str>, hps: f64) -> ModuleOutput {
        let out =
            HashRateVsDevice::new().run(&input(ua, Some(util::map([("hps", Value::from(hps))]))));
        let m = HashRateVsDevice::new();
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

    fn assert_neutral(ua: &str, hps: f64) {
        let out = with_hps(Some(ua), hps);
        assert_eq!(out.no, Some(NoOpinion::Neutral), "{ua} {hps}");
        assert!(out.ev.is_empty());
    }

    fn assert_human(ua: &str, hps: f64) {
        let out = with_hps(Some(ua), hps);
        let e = one(&out);
        assert_eq!(e.dir, Direction::Human);
        assert_eq!(e.str, HUMAN_STR);
    }

    #[test]
    fn val_records_the_work_the_rate_was_measured_over() {
        let cli = util::map([("hps", Value::from(1.0e6)), ("hashes", Value::from(8192))]);
        let out = HashRateVsDevice::new().run(&input(Some(DESKTOP), Some(cli)));
        assert_eq!(util::get_num(&out.ev[0].val, "hashes"), Some(8192.0));
        let out = with_hps(Some(DESKTOP), 1.0e6);
        assert_eq!(util::get(&out.ev[0].val, "hashes"), Some(&Value::Nil));
    }

    #[test]
    fn decl_matches_contract() {
        let d = HashRateVsDevice::new();
        let d = d.decl();
        assert_eq!(d.n, "hash_rate_vs_device");
        assert_eq!(d.stage, Stage::Probe);
        assert_eq!(d.needs, vec![Need::ClientScript]);
        assert_eq!(d.feeds, vec![Feed::Bot]);
        assert_eq!(d.silence, Silence::Mild);
        assert_eq!((d.w, d.cap), (0.6, 0.6));
    }

    #[test]
    fn no_answer_cases() {
        let m = HashRateVsDevice::new();
        assert_eq!(
            m.run(&input(Some(DESKTOP), None)).no,
            Some(NoOpinion::NoAnswer)
        );
        assert_eq!(
            m.run(&input(Some(DESKTOP), Some(Value::Nil))).no,
            Some(NoOpinion::NoAnswer)
        );
        assert_eq!(
            m.run(&input(Some(DESKTOP), Some(util::map([])))).no,
            Some(NoOpinion::NoAnswer)
        );
        for hps in [
            Value::from("fast"),
            Value::F64(f64::NAN),
            Value::F64(f64::INFINITY),
            Value::from(0),
            Value::from(-5),
            Value::F64(-0.0),
        ] {
            let out = m.run(&input(Some(DESKTOP), Some(util::map([("hps", hps)]))));
            assert_eq!(out.no, Some(NoOpinion::NoAnswer));
        }
        // NoAnswer takes precedence over a missing UA.
        assert_eq!(m.run(&input(None, None)).no, Some(NoOpinion::NoAnswer));
    }

    #[test]
    fn neutral_cases() {
        // UA absent; an impossible rate still counts without a claim.
        assert_eq!(with_hps(None, 1.0e7).no, Some(NoOpinion::Neutral));
        assert!(with_hps(None, IMPOSSIBLE).no.is_none());
        assert!(with_hps(Some("curl/8.0"), IMPOSSIBLE).no.is_none());
        // Unknown device, not a browser.
        assert_eq!(
            with_hps(Some("curl/8.0"), 1.0e7).no,
            Some(NoOpinion::Neutral)
        );
        assert_eq!(with_hps(Some(""), 1.0e7).no, Some(NoOpinion::Neutral));
        // Browser family but unknown device: no band to compare with.
        let ua = "Mozilla/5.0 (Unknown) Chrome/120.0.0.0 Safari/537.36";
        assert_eq!(ua::parse(ua).device, Device::Unknown);
        assert_eq!(with_hps(Some(ua), 1.0e7).no, Some(NoOpinion::Neutral));
        assert_eq!(with_hps(Some(ua), 1.0e-3).no, Some(NoOpinion::Neutral));
    }

    #[test]
    fn impossible_boundary() {
        // Desktop: just below IMPOSSIBLE uses the band formula (capped at 1.0 anyway).
        let below = bot_str(DESKTOP, IMPOSSIBLE * (1.0 - 1e-9));
        assert_eq!(below, 1.0);
        let out = with_hps(Some(DESKTOP), IMPOSSIBLE * (1.0 - 1e-9));
        assert_eq!(one(&out).why, "hashes faster than claimed device");
        // At and above IMPOSSIBLE: the strongest finding, distinct why.
        for ua in [DESKTOP, PHONE, TABLET] {
            for hps in [IMPOSSIBLE, IMPOSSIBLE * 1.0001, 1.0e12, f64::MAX] {
                let out = with_hps(Some(ua), hps);
                let e = one(&out);
                assert_eq!((e.dir, e.str), (Direction::Bot, 1.0));
                assert_eq!(e.why, "faster than any browser can hash");
            }
        }
        // Unknown-device browser still gets the device-independent finding.
        let ua = "Mozilla/5.0 (Unknown) Chrome/120.0.0.0 Safari/537.36";
        let out = with_hps(Some(ua), IMPOSSIBLE);
        assert_eq!(one(&out).str, 1.0);
        assert_eq!(util::get_str(&one(&out).val, "dev"), Some("unknown"));
    }

    #[test]
    fn desktop_band_edges() {
        let (lo, hi) = DESKTOP_BAND;
        assert_eq!((lo, hi), (2.0e5, 4.0e7));
        assert_neutral(DESKTOP, lo * (1.0 - 1e-9));
        assert_human(DESKTOP, lo);
        assert_human(DESKTOP, 1.0e7);
        assert_human(DESKTOP, hi);
        let just_above = bot_str(DESKTOP, hi * (1.0 + 1e-9));
        assert!((just_above - 0.4).abs() < 1e-4, "{just_above}");
    }

    #[test]
    fn mobile_band_edges() {
        let (lo, hi) = MOBILE_BAND;
        assert_eq!((lo, hi), (5.0e4, 1.2e7));
        for ua in [PHONE, TABLET] {
            assert_neutral(ua, lo * (1.0 - 1e-9));
            assert_human(ua, lo);
            assert_human(ua, 1.0e6);
            assert_human(ua, hi);
            let just_above = bot_str(ua, hi * (1.0 + 1e-9));
            assert!((just_above - 0.4).abs() < 1e-4, "{just_above}");
        }
    }

    #[test]
    fn above_band_strength_scales_with_log_ratio() {
        // Desktop-class rate claimed by a phone: the key tell.
        let phone_at_desktop_top = bot_str(PHONE, 4.0e7);
        let expected = (0.4 + 0.6 * (4.0e7_f64 / 1.2e7).log10()) as f32;
        assert!((phone_at_desktop_top - expected).abs() < 1e-5);
        // Same rate is fine for a desktop.
        assert_human(DESKTOP, 4.0e7);
        // 10x over the upper edge -> 0.4 + 0.6 = 1.0, and never beyond.
        assert_eq!(bot_str(DESKTOP, 4.0e8), 1.0);
        assert_eq!(bot_str(PHONE, 1.2e8), 1.0);
        // Strictly increasing between edge and 10x.
        assert!(bot_str(DESKTOP, 1.0e8) < bot_str(DESKTOP, 2.0e8));
        assert!(bot_str(DESKTOP, 5.0e7) > 0.4);
    }

    #[test]
    fn below_band_is_neutral() {
        assert_neutral(DESKTOP, 1.0);
        assert_neutral(DESKTOP, f64::MIN_POSITIVE);
        assert_neutral(PHONE, 1.0e4);
        // A desktop-class rate is inside a phone's band too (only the upper edge is a tell).
        assert_human(PHONE, 1.0e6);
        // A phone-slow rate is below a desktop's band: no opinion, not an accusation.
        assert_neutral(DESKTOP, 1.0e5);
        // Real desktop hardware measured 0.7-1.4 MH/s in the WASM solver (harness run, M5).
        assert_human(DESKTOP, 7.0e5);
    }

    #[test]
    fn val_carries_rate_and_device() {
        for (ua, dev) in [(DESKTOP, "desktop"), (PHONE, "phone"), (TABLET, "tablet")] {
            let out = with_hps(Some(ua), 2.0e6);
            let e = one(&out);
            assert_eq!(util::get_num(&e.val, "hps"), Some(2.0e6));
            assert_eq!(util::get_str(&e.val, "dev"), Some(dev));
        }
    }

    #[test]
    fn integer_hps_is_accepted() {
        let m = HashRateVsDevice::new();
        let out = m.run(&input(
            Some(DESKTOP),
            Some(util::map([("hps", Value::from(2_000_000u64))])),
        ));
        assert_eq!(one(&out).dir, Direction::Human);
    }

    #[test]
    fn hostile_input_never_panics() {
        let m = HashRateVsDevice::new();
        let big = "A".repeat(64 * 1024);
        let uas = [
            None,
            Some(""),
            Some(big.as_str()),
            Some(DESKTOP),
            Some(PHONE),
            Some("\u{0}\u{ffff}é🙂"),
        ];
        let hps_values = [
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
        clis.extend(
            hps_values
                .into_iter()
                .map(|v| Some(util::map([("hps", v)]))),
        );
        for ua in uas {
            for cli in &clis {
                let out = m.run(&input(ua, cli.clone()));
                validate_output(m.decl(), &out).unwrap();
            }
        }
    }
}
