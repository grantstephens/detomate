//! `resource_fetch_coherence`: does the client fetch the sub-resources a
//! rendering browser would fetch after the HTML?
//!
//! Only the interstitial page carries the sub-resource links, so the service sends `html_age_ms`
//! for interstitial loads only (a widget load answers `CouldNotAsk`).
//!
//! Known limit: this catches plain HTTP-library scrapers only; headless
//! browsers fetch everything.

use detomate_core::Module;
use detomate_proto::{
    Direction, Evidence, Feed, FetchKind, ModuleDecl, ModuleInput, ModuleOutput, NoOpinion,
    Silence, Stage,
};

use crate::util;

// UNVERIFIED: recalibrate from record-mode data (M5)
/// Only fetches at or before this many ms after the HTML count.
const WINDOW_MS: u32 = 10_000;
// UNVERIFIED: recalibrate from record-mode data (M5)
/// Below this HTML age it is too early to judge.
const MIN_AGE_MS: f64 = 3_000.0;
// UNVERIFIED: recalibrate from record-mode data (M5)
/// Strength: nothing fetched at all (mild: warm caches fetch nothing).
const STR_NO_FETCHES: f32 = 0.4;
// UNVERIFIED: recalibrate from record-mode data (M5)
/// Strength: images or fonts without CSS or script.
const STR_NO_CSS_SCRIPT: f32 = 0.3;
// UNVERIFIED: recalibrate from record-mode data (M5)
/// Strength of the human-direction item.
const STR_HUMAN: f32 = 0.25;
// UNVERIFIED: recalibrate from record-mode data (M5)
/// Distinct kinds needed (with CSS or script) for the human item.
const HUMAN_MIN_KINDS: u32 = 2;

pub struct ResourceFetchCoherence {
    decl: ModuleDecl,
}

impl ResourceFetchCoherence {
    pub fn new() -> Self {
        Self {
            decl: util::decl(
                "resource_fetch_coherence",
                Stage::Probe,
                &[],
                &[Feed::Bot],
                Silence::Ignore,
                0.4,
                0.5,
            ),
        }
    }
}

impl Default for ResourceFetchCoherence {
    fn default() -> Self {
        Self::new()
    }
}

/// Bit for each counted kind; `None` for kinds that are ignored.
fn kind_bit(k: FetchKind) -> Option<u8> {
    match k {
        FetchKind::Css => Some(1),
        FetchKind::Script => Some(2),
        FetchKind::Font => Some(4),
        FetchKind::Image => Some(8),
        FetchKind::Favicon => Some(16),
        FetchKind::Other => None,
    }
}

impl Module for ResourceFetchCoherence {
    fn decl(&self) -> &ModuleDecl {
        &self.decl
    }

    fn run(&self, input: &ModuleInput) -> ModuleOutput {
        let Some(age) = input
            .cli
            .as_ref()
            .and_then(|c| util::get_num(c, "html_age_ms"))
        else {
            return ModuleOutput::no_opinion(NoOpinion::CouldNotAsk);
        };
        if age < MIN_AGE_MS {
            return ModuleOutput::no_opinion(NoOpinion::Neutral);
        }

        let mut seen = 0u8;
        for f in &input.sig.fetches {
            if f.dt_ms <= WINDOW_MS {
                seen |= kind_bit(f.k).unwrap_or(0);
            }
        }
        let n = seen.count_ones();
        let has_page = seen & (1 | 2) != 0;
        let has_media = seen & (4 | 8) != 0;
        let val = util::map([("n", n.into()), ("age", age.into())]);

        let (dir, strength, why) = if n == 0 {
            (Direction::Bot, STR_NO_FETCHES, "no sub-resources fetched")
        } else if !has_page && has_media {
            (
                Direction::Bot,
                STR_NO_CSS_SCRIPT,
                "images or fonts without CSS or script",
            )
        } else if has_page && n >= HUMAN_MIN_KINDS {
            (Direction::Human, STR_HUMAN, "browser-like fetch pattern")
        } else {
            return ModuleOutput::no_opinion(NoOpinion::Neutral);
        };
        let e: Evidence = util::ev(val, dir, Feed::Bot, strength, why);
        ModuleOutput::evidence(vec![e])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use detomate_proto::{Fetch, Signals, Value, validate_decl, validate_output};

    fn f(k: FetchKind, dt_ms: u32) -> Fetch {
        Fetch { k, dt_ms }
    }

    fn input(age: Option<Value>, fetches: Vec<Fetch>) -> ModuleInput {
        let sig = Signals {
            fetches,
            ..Default::default()
        };
        let mut i = ModuleInput::new(Stage::Probe, 0, sig);
        i.cli = age.map(|a| util::map([("html_age_ms", a)]));
        i
    }

    fn run(i: &ModuleInput) -> ModuleOutput {
        let m = ResourceFetchCoherence::new();
        let o = m.run(i);
        validate_decl(m.decl()).unwrap();
        validate_output(m.decl(), &o).unwrap();
        o
    }

    fn only(o: &ModuleOutput) -> &Evidence {
        assert_eq!(o.ev.len(), 1, "{o:?}");
        &o.ev[0]
    }

    use FetchKind::*;

    #[test]
    fn absent_age_could_not_ask() {
        let o = run(&input(None, vec![]));
        assert_eq!(o.no, Some(NoOpinion::CouldNotAsk));
        // cli present but wrong type / missing key
        let mut i = input(None, vec![]);
        i.cli = Some(util::map([("html_age_ms", Value::from("x"))]));
        assert_eq!(run(&i).no, Some(NoOpinion::CouldNotAsk));
        i.cli = Some(util::map([("other", Value::from(5000))]));
        assert_eq!(run(&i).no, Some(NoOpinion::CouldNotAsk));
        i.cli = Some(Value::from(5000));
        assert_eq!(run(&i).no, Some(NoOpinion::CouldNotAsk));
    }

    #[test]
    fn too_early_is_neutral_boundary() {
        let o = run(&input(Some(Value::from(2_999)), vec![]));
        assert_eq!(o.no, Some(NoOpinion::Neutral));
        let o = run(&input(Some(Value::from(3_000)), vec![]));
        assert_eq!(only(&o).str, STR_NO_FETCHES);
    }

    #[test]
    fn nothing_fetched_is_mild_bot() {
        let o = run(&input(Some(Value::from(5_000)), vec![]));
        let e = only(&o);
        assert_eq!((e.dir, e.feed, e.str), (Direction::Bot, Feed::Bot, 0.4));
        assert_eq!(util::get_num(&e.val, "n"), Some(0.0));
        assert_eq!(util::get_num(&e.val, "age"), Some(5_000.0));
    }

    #[test]
    fn other_and_favicon_only() {
        // Other is ignored: counts as nothing fetched.
        let o = run(&input(Some(Value::from(5_000)), vec![f(Other, 10)]));
        assert_eq!(only(&o).str, 0.4);
        // Favicon alone adds nothing: neutral.
        let o = run(&input(Some(Value::from(5_000)), vec![f(Favicon, 10)]));
        assert_eq!(o.no, Some(NoOpinion::Neutral));
    }

    #[test]
    fn window_boundary() {
        let age = Some(Value::from(20_000));
        let o = run(&input(age.clone(), vec![f(Css, 10_000), f(Script, 10_000)]));
        assert_eq!(only(&o).dir, Direction::Human);
        let o = run(&input(age, vec![f(Css, 10_001), f(Script, 99_999)]));
        assert_eq!(only(&o).str, 0.4, "late fetches do not count");
    }

    #[test]
    fn media_without_css_or_script() {
        for k in [Image, Font] {
            let o = run(&input(Some(Value::from(5_000)), vec![f(k, 100)]));
            let e = only(&o);
            assert_eq!((e.dir, e.str), (Direction::Bot, 0.3));
        }
        let o = run(&input(
            Some(Value::from(5_000)),
            vec![f(Image, 1), f(Font, 1), f(Favicon, 1)],
        ));
        assert_eq!(only(&o).str, 0.3);
    }

    #[test]
    fn human_pattern() {
        let o = run(&input(
            Some(Value::from(5_000)),
            vec![f(Css, 50), f(Image, 80)],
        ));
        let e = only(&o);
        assert_eq!((e.dir, e.feed, e.str), (Direction::Human, Feed::Bot, 0.25));
        assert_eq!(util::get_num(&e.val, "n"), Some(2.0));
        // Duplicates of one kind are one kind.
        let o = run(&input(
            Some(Value::from(5_000)),
            vec![f(Css, 50), f(Css, 60)],
        ));
        assert_eq!(o.no, Some(NoOpinion::Neutral));
        // Script + favicon is two kinds with script present.
        let o = run(&input(
            Some(Value::from(5_000)),
            vec![f(Script, 50), f(Favicon, 60)],
        ));
        assert_eq!(only(&o).dir, Direction::Human);
    }

    #[test]
    fn hostile_input_does_not_panic() {
        let big = "a".repeat(64 * 1024);
        let ages = [
            Value::F64(f64::NAN),
            Value::F64(f64::INFINITY),
            Value::F64(f64::NEG_INFINITY),
            Value::from(i64::MIN),
            Value::from(i64::MAX),
            Value::from(u64::MAX),
            Value::from(""),
            Value::from(big.as_str()),
            Value::Nil,
            Value::Array(vec![Value::from(1)]),
        ];
        for a in ages {
            let fetches = vec![f(Css, u32::MAX), f(Image, 0), f(Other, u32::MAX)];
            run(&input(Some(a), fetches));
        }
        let mut i = input(None, vec![]);
        for cli in [Value::Nil, Value::from(big.as_str()), Value::Array(vec![])] {
            i.cli = Some(cli);
            run(&i);
        }
        let many = vec![f(Font, 5); 10_000];
        run(&input(Some(Value::from(9_000)), many));
    }
}
