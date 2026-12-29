//! `widget_frame`: did the widget's `start` come from the frame document it claims to run in,
//! fetched just now and over the same network?
//!
//! The service signs a stamp into every frame it serves and checks it at `start`; this module
//! judges what that check found. Automation that serves the frame from a cache, or fetches it
//! and calls the API through different proxies, shows up here. Contract:
//! `docs/contracts/shadow.md`, section 3.
//!
//! Known limit: automation that loads the frame normally over the address it calls from passes.

use detomate_core::Module;
use detomate_proto::{
    Direction, Feed, ModuleDecl, ModuleInput, ModuleOutput, NoOpinion, Silence, Stage, Value,
};

use crate::util;

// UNVERIFIED: recalibrate from record-mode data (M5)
/// A frame older than this at `start` is stale: `frame.js` starts as soon as it has loaded.
const STALE_MS: f64 = 60_000.0;
// UNVERIFIED: recalibrate from record-mode data (M5)
const STR_INVALID: f32 = 0.6;
// UNVERIFIED: recalibrate from record-mode data (M5)
const STR_MISSING: f32 = 0.5;
// UNVERIFIED: recalibrate from record-mode data (M5)
const STR_OTHER_NETWORK: f32 = 0.5;
// UNVERIFIED: recalibrate from record-mode data (M5)
const STR_STALE: f32 = 0.4;

pub struct WidgetFrame {
    decl: ModuleDecl,
}

impl WidgetFrame {
    pub fn new() -> Self {
        Self {
            decl: util::decl(
                "widget_frame",
                Stage::Passive,
                &[],
                &[Feed::Bot],
                Silence::Ignore,
                0.4,
                0.4,
            ),
        }
    }
}

impl Default for WidgetFrame {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for WidgetFrame {
    fn decl(&self) -> &ModuleDecl {
        &self.decl
    }

    fn run(&self, input: &ModuleInput) -> ModuleOutput {
        let cli = input.cli.as_ref();
        let flag = |key| cli.and_then(|c| util::get(c, key)).and_then(Value::as_bool);
        let age = cli.and_then(|c| util::get_num(c, "age_ms"));
        let (strength, why) = match cli.and_then(|c| util::get_str(c, "stamp")) {
            Some("missing") => (STR_MISSING, "started without its frame stamp"),
            Some("invalid") => (STR_INVALID, "frame stamp not issued by this service"),
            Some("ok") if flag("same_asn") == Some(false) => (
                STR_OTHER_NETWORK,
                "frame was fetched over a different network",
            ),
            Some("ok") if age.is_some_and(|a| a > STALE_MS) => {
                (STR_STALE, "frame was fetched long before the start")
            }
            Some("ok") => return ModuleOutput::no_opinion(NoOpinion::Neutral),
            _ => return ModuleOutput::no_opinion(NoOpinion::CouldNotAsk),
        };
        let val = util::map([
            ("age", age.map_or(Value::Nil, Value::from)),
            ("ip", flag("same_ip").map_or(Value::Nil, Value::from)),
        ]);
        ModuleOutput::evidence(vec![util::ev(
            val,
            Direction::Bot,
            Feed::Bot,
            strength,
            why,
        )])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use detomate_proto::Signals;

    fn run(cli: Option<Value>) -> ModuleOutput {
        let mut input = ModuleInput::new(Stage::Passive, 0, Signals::default());
        input.cli = cli;
        WidgetFrame::new().run(&input)
    }

    fn ok(age: u64, same_asn: Option<bool>) -> Value {
        util::map([
            ("stamp", "ok".into()),
            ("age_ms", age.into()),
            ("same_ip", false.into()),
            ("same_asn", same_asn.map_or(Value::Nil, Value::from)),
        ])
    }

    #[test]
    fn says_nothing_without_a_widget_and_nothing_against_a_fresh_frame() {
        assert_eq!(run(None).no, Some(NoOpinion::CouldNotAsk));
        // A new address on the same network is not held against anyone, nor an unknown network.
        for same_asn in [Some(true), None] {
            assert_eq!(run(Some(ok(900, same_asn))).no, Some(NoOpinion::Neutral));
        }
    }

    #[test]
    fn counts_a_missing_forged_stale_or_foreign_frame() {
        let why = |cli| run(Some(cli)).ev[0].why.clone();
        assert_eq!(
            why(util::map([("stamp", "missing".into())])),
            "started without its frame stamp"
        );
        assert_eq!(
            why(util::map([("stamp", "invalid".into())])),
            "frame stamp not issued by this service"
        );
        assert_eq!(
            why(ok(900, Some(false))),
            "frame was fetched over a different network"
        );
        assert_eq!(
            why(ok(60_001, Some(true))),
            "frame was fetched long before the start"
        );
    }
}
