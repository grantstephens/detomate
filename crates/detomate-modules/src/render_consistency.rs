//! `render_consistency`: does the page agree with a dedicated Worker about the graphics stack and the
//! browser it runs on? The client (`cli["render_consistency"]`) reads the WebGL renderer and vendor and a
//! few `navigator` values twice, once on the page and once inside a same-origin Worker, and reports
//! whether a WebGL function on the page looks wrapped (`leak`). Rules: docs/contracts/render-and-transport.md,
//! slice W2; docs/contracts/modules.md, section 12.
//!
//! Why it works: stealth plugins rewrite the page's globals (the WebGL renderer string, `navigator`)
//! and nothing else. A Worker is a fresh realm and reports the truth, so the two disagree. A real
//! browser agrees with itself. The contract's measurements are in that document.
//!
//! The item feeds `[Bot]` only and is not a human-credit module: agreement is what every honest
//! browser shows, so rule 6 is a zero-strength datapoint.
//!
//! Known false-positive risk (documented, not suppressed by guessing): privacy modes that spoof
//! `navigator` values in only some realms (Firefox `resistFingerprinting`, Brave farbling). That is
//! why the navigator numbers and strings (`hc`, `lang`, `ua`) are the weakest rule and the strong
//! ones compare the WebGL strings and the platform string, which those modes leave consistent.
//! Known limit: a bot that patches the Worker realm too, or a patched browser build, passes.

use detomate_core::Module;
use detomate_proto::{
    Direction, Evidence, Feed, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion, Silence,
    Stage, Value,
};

use crate::util;

// UNVERIFIED: recalibrate from record-mode data. Every number is from one software-only machine
// (docs/contracts/render-and-transport.md, "Evidence"); no real GPU, Safari, Firefox or Brave was
// measured. Declared weight 0.2 and cap 0.2 (nats): the strongest rule is 0.18, which alone clears
// the post-probe pass line (0.15). The guard runs weight 1.0, cap 0.6, so the navigator rule, a
// known privacy-mode false positive, is kept at 0.1 to stay under that line there too.
const STR_RENDERER: f32 = 0.9;
const STR_VENDOR: f32 = 0.6;
const STR_PLATFORM: f32 = 0.7;
const STR_LEAK: f32 = 0.5;
const STR_NAVIGATOR: f32 = 0.1;
/// Strings are compared on their first this-many characters.
const MAX_STR: usize = 200;

pub struct RenderConsistency {
    decl: ModuleDecl,
}

impl RenderConsistency {
    pub fn new() -> Self {
        Self {
            decl: util::decl(
                "render_consistency",
                Stage::Probe,
                &[Need::ClientScript],
                &[Feed::Bot],
                Silence::Ignore,
                0.2,
                0.2,
            ),
        }
    }
}

impl Default for RenderConsistency {
    fn default() -> Self {
        Self::new()
    }
}

/// One realm's readings: strings trimmed and cut to [`MAX_STR`] characters, empty ones absent.
#[derive(Default)]
struct Side {
    renderer: Option<String>,
    vendor: Option<String>,
    plat: Option<String>,
    lang: Option<String>,
    ua: Option<String>,
    hc: Option<f64>,
}

fn text(v: &Value, key: &str) -> Option<String> {
    let s = util::get_str(v, key)?.trim();
    let end = s.char_indices().nth(MAX_STR).map_or(s.len(), |(i, _)| i);
    let s = &s[..end];
    (!s.is_empty()).then(|| s.to_owned())
}

impl Side {
    /// A side from a map; `None` when `v` is not one (a null worker, a wrong type).
    fn read(v: Option<&Value>) -> Option<Self> {
        let v = v.filter(|v| matches!(v, Value::Map(_)))?;
        Some(Self {
            renderer: text(v, "renderer"),
            vendor: text(v, "vendor"),
            plat: text(v, "plat"),
            lang: text(v, "lang"),
            ua: text(v, "ua"),
            hc: util::get_num(v, "hc"),
        })
    }
}

/// Compare one string field: `None` when either side lacks it, else whether it differs
/// (case-insensitively; both are already trimmed).
fn differs(a: &Option<String>, b: &Option<String>) -> Option<bool> {
    let (a, b) = (a.as_ref()?, b.as_ref()?);
    Some(a.to_lowercase() != b.to_lowercase())
}

/// `navigator.platform` differs between the page and a worker. Two pairs are NOT a difference: WebKit's
/// desktop-class mode reports `MacIntel` in the page (with a Macintosh user agent) but the real device
/// in a worker. Seen as `iPad` on a real iPad Pro on BrowserStack (iPadOS 26); `iPhone` ("Request
/// Desktop Website") is the same mode, not yet measured. Only those exact page/worker pairs are excused.
fn platform_differs(page: &Option<String>, worker: &Option<String>) -> Option<bool> {
    let (p, w) = (page.as_ref()?, worker.as_ref()?);
    if p.eq_ignore_ascii_case("MacIntel")
        && (w.eq_ignore_ascii_case("iPad") || w.eq_ignore_ascii_case("iPhone"))
    {
        return Some(false);
    }
    differs(page, worker)
}

fn opt_str(s: &Option<String>) -> Value {
    s.as_deref().map_or(Value::Nil, Value::from)
}

fn opt_num(x: Option<f64>) -> Value {
    x.map_or(Value::Nil, Value::from)
}

impl Module for RenderConsistency {
    fn decl(&self) -> &ModuleDecl {
        &self.decl
    }

    fn run(&self, input: &ModuleInput) -> ModuleOutput {
        // `input.cli` is this module's own payload.
        let Some(c) = input.cli.as_ref() else {
            return ModuleOutput::no_opinion(NoOpinion::NoAnswer);
        };
        if !matches!(c, Value::Map(_)) {
            return ModuleOutput::no_opinion(NoOpinion::NoAnswer);
        }
        let page = Side::read(util::get(c, "page")).unwrap_or_default();
        let worker = Side::read(util::get(c, "worker"));
        let leak = matches!(util::get(c, "leak"), Some(Value::Boolean(true)));

        // Each rule: (fired, strength, why, name in `val`). `None` = not comparable.
        let mut comparable = false;
        let mut bot: Option<(f32, &str, &str)> = None;
        let mut fire = |s: f32, why: &'static str, name: &'static str| {
            if bot.is_none_or(|(best, _, _)| s > best) {
                bot = Some((s, why, name));
            }
        };
        if let Some(w) = &worker {
            let strings = [
                (
                    differs(&page.renderer, &w.renderer),
                    STR_RENDERER,
                    "WebGL renderer differs between the page and a worker",
                    "renderer",
                ),
                (
                    differs(&page.vendor, &w.vendor),
                    STR_VENDOR,
                    "WebGL vendor differs between the page and a worker",
                    "vendor",
                ),
                (
                    platform_differs(&page.plat, &w.plat),
                    STR_PLATFORM,
                    "navigator.platform differs between the page and a worker",
                    "plat",
                ),
            ];
            for (d, s, why, name) in strings {
                if let Some(d) = d {
                    comparable = true;
                    if d {
                        fire(s, why, name);
                    }
                }
            }
            let nav = [
                differs(&page.lang, &w.lang),
                differs(&page.ua, &w.ua),
                page.hc.zip(w.hc).map(|(a, b)| a != b),
            ];
            for d in nav.into_iter().flatten() {
                comparable = true;
                if d {
                    fire(
                        STR_NAVIGATOR,
                        "navigator values differ between the page and a worker",
                        "navigator",
                    );
                }
            }
        }
        if leak {
            fire(STR_LEAK, "WebGL function is wrapped", "leak");
        }

        // Only tampering rewrites the WebGL strings or the platform in one realm, or wraps a WebGL
        // function; the `navigator` rule stays soft, privacy modes spoof those.
        let hard = bot.is_some_and(|(_, _, name)| name != "navigator");
        let (dir, strength, why, mismatch) = match bot {
            Some((s, why, name)) => (Direction::Bot, s, why, Value::from(name)),
            None if comparable => (Direction::Human, 0.0, "page and worker agree", Value::Nil),
            None => return ModuleOutput::no_opinion(NoOpinion::NoAnswer),
        };

        let w = worker.as_ref();
        let val = util::map([
            ("page_renderer", opt_str(&page.renderer)),
            (
                "worker_renderer",
                opt_str(&w.and_then(|w| w.renderer.clone())),
            ),
            ("page_plat", opt_str(&page.plat)),
            ("worker_plat", opt_str(&w.and_then(|w| w.plat.clone()))),
            ("page_hc", opt_num(page.hc)),
            ("worker_hc", opt_num(w.and_then(|w| w.hc))),
            ("leak", Value::Boolean(leak)),
            ("worker", Value::Boolean(worker.is_some())),
            ("mismatch", mismatch),
        ]);
        ModuleOutput::evidence(vec![Evidence {
            val,
            dir,
            feed: Feed::Bot,
            str: strength,
            why: why.to_owned(),
            hard,
        }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use detomate_proto::Signals;
    use detomate_proto::validate::{validate_decl, validate_output};

    const WIN_RENDERER: &str =
        "ANGLE (Intel, Intel(R) Iris(TM) Plus Graphics OpenGL Engine, OpenGL 4.1)";
    const SWIFT: &str =
        "ANGLE (Google, Vulkan 1.3.0 (SwiftShader Device (Subzero)), SwiftShader driver)";

    /// A side with every field.
    fn side(renderer: &str, vendor: &str, plat: &str, hc: i64, lang: &str, ua: &str) -> Value {
        util::map([
            ("renderer", Value::from(renderer)),
            ("vendor", Value::from(vendor)),
            ("plat", Value::from(plat)),
            ("hc", Value::from(hc)),
            ("lang", Value::from(lang)),
            ("ua", Value::from(ua)),
        ])
    }

    fn honest() -> Value {
        side(SWIFT, "Google Inc.", "Linux x86_64", 6, "en-US", "UA/1")
    }

    fn payload(page: Value, worker: Option<Value>, leak: Option<bool>) -> Value {
        let mut p = vec![(Value::from("page"), page)];
        if let Some(w) = worker {
            p.push((Value::from("worker"), w));
        }
        if let Some(l) = leak {
            p.push((Value::from("leak"), Value::Boolean(l)));
        }
        p.push((Value::from("ms"), Value::from(12.5)));
        Value::Map(p)
    }

    fn run_cli(cli: Option<Value>) -> ModuleOutput {
        let m = RenderConsistency::new();
        let mut i = ModuleInput::new(Stage::Probe, 0, Signals::default());
        i.cli = cli;
        let out = m.run(&i);
        validate_output(m.decl(), &out).unwrap();
        out
    }

    /// `(direction, strength, why)` of the one item.
    fn judge(cli: Value) -> (Direction, f32, String) {
        let out = run_cli(Some(cli));
        assert_eq!(out.ev.len(), 1, "{out:?}");
        let e = &out.ev[0];
        assert_eq!(e.feed, Feed::Bot);
        (e.dir, e.str, e.why.clone())
    }

    fn no_answer(cli: Option<Value>) {
        let out = run_cli(cli);
        assert!(out.ev.is_empty(), "{out:?}");
        assert_eq!(out.no, Some(NoOpinion::NoAnswer));
    }

    fn val<'a>(out: &'a ModuleOutput, k: &str) -> &'a Value {
        util::get(&out.ev[0].val, k).unwrap_or_else(|| panic!("no {k}"))
    }

    /// The honest side with one field replaced (or removed with `None`).
    fn with(mut s: Value, key: &str, v: Option<Value>) -> Value {
        let Value::Map(m) = &mut s else {
            unreachable!()
        };
        m.retain(|(k, _)| k.as_str() != Some(key));
        if let Some(v) = v {
            m.push((Value::from(key), v));
        }
        s
    }

    #[test]
    fn decl_matches_contract() {
        let m = RenderConsistency::new();
        validate_decl(m.decl()).unwrap();
        let d = m.decl();
        assert_eq!(d.n, "render_consistency");
        assert_eq!(d.stage, Stage::Probe);
        assert_eq!(d.needs, vec![Need::ClientScript]);
        assert_eq!(d.feeds, vec![Feed::Bot]);
        assert_eq!(d.silence, Silence::Ignore);
        assert_eq!((d.w, d.cap), (0.2, 0.2));
    }

    #[test]
    fn rule_1_renderer_differs() {
        let page = with(honest(), "renderer", Some(Value::from(WIN_RENDERER)));
        let (dir, s, why) = judge(payload(page, Some(honest()), Some(false)));
        assert_eq!(
            (dir, s, why.as_str()),
            (
                Direction::Bot,
                0.9,
                "WebGL renderer differs between the page and a worker"
            )
        );
        // One character is enough.
        let page = with(honest(), "renderer", Some(Value::from(format!("{SWIFT}!"))));
        assert_eq!(judge(payload(page, Some(honest()), None)).1, 0.9);
    }

    #[test]
    fn rule_2_vendor_differs() {
        let page = with(honest(), "vendor", Some(Value::from("Intel Inc.")));
        let (dir, s, why) = judge(payload(page, Some(honest()), None));
        assert_eq!(
            (dir, s, why.as_str()),
            (
                Direction::Bot,
                0.6,
                "WebGL vendor differs between the page and a worker"
            )
        );
    }

    #[test]
    fn rule_3_platform_differs() {
        let page = with(honest(), "plat", Some(Value::from("Win32")));
        let (dir, s, why) = judge(payload(page, Some(honest()), None));
        assert_eq!(
            (dir, s, why.as_str()),
            (
                Direction::Bot,
                0.7,
                "navigator.platform differs between the page and a worker"
            )
        );
    }

    #[test]
    fn rule_3_ipados_desktop_class_safari_is_not_a_platform_difference() {
        // Real iPad Pro (iPadOS 26): the page says MacIntel, the worker says iPad.
        let page = with(honest(), "plat", Some(Value::from("MacIntel")));
        let worker = with(honest(), "plat", Some(Value::from("iPad")));
        let (dir, _, why) = judge(payload(page, Some(worker), None));
        assert_ne!(
            why,
            "navigator.platform differs between the page and a worker"
        );
        assert_ne!(dir, Direction::Bot);
        // An iPhone in "Request Desktop Website" mode is the same pair.
        let worker = with(honest(), "plat", Some(Value::from("iPhone")));
        let page = with(honest(), "plat", Some(Value::from("MacIntel")));
        assert_ne!(judge(payload(page, Some(worker), None)).0, Direction::Bot);
        // The excuse is only those exact pairs: another claimed platform on the page still counts, and so
        // does the reverse direction.
        for (p, w) in [
            ("Win32", "iPad"),
            ("iPad", "MacIntel"),
            ("MacIntel", "Linux armv8l"),
        ] {
            let page = with(honest(), "plat", Some(Value::from(p)));
            let worker = with(honest(), "plat", Some(Value::from(w)));
            let (dir, _, why) = judge(payload(page, Some(worker), None));
            assert_eq!(
                (dir, why.as_str()),
                (
                    Direction::Bot,
                    "navigator.platform differs between the page and a worker"
                ),
                "{p} vs {w}"
            );
        }
    }

    #[test]
    fn rule_4_a_wrapped_function_without_a_worker_or_with_an_agreeing_one() {
        for worker in [None, Some(honest())] {
            let (dir, s, why) = judge(payload(honest(), worker, Some(true)));
            assert_eq!(
                (dir, s, why.as_str()),
                (Direction::Bot, 0.5, "WebGL function is wrapped")
            );
        }
        // A null worker (timed out) does not hide the leak either.
        let cli = util::map([
            ("page", honest()),
            ("worker", Value::Nil),
            ("leak", Value::Boolean(true)),
        ]);
        assert_eq!(judge(cli).1, 0.5);
        // Only a boolean true is a leak.
        for junk in [
            Value::from(1),
            Value::from("true"),
            Value::Nil,
            Value::Boolean(false),
        ] {
            let cli = util::map([("page", honest()), ("worker", honest()), ("leak", junk)]);
            let (dir, s, _) = judge(cli);
            assert_eq!((dir, s), (Direction::Human, 0.0));
        }
    }

    #[test]
    fn rule_5_navigator_numbers_and_strings_differ_weakly() {
        for (key, v) in [
            ("hc", Value::from(4)),
            ("lang", Value::from("de-DE")),
            ("ua", Value::from("UA/2")),
        ] {
            let page = with(honest(), key, Some(v));
            let (dir, s, why) = judge(payload(page, Some(honest()), Some(false)));
            assert_eq!(
                (dir, s, why.as_str()),
                (
                    Direction::Bot,
                    0.1,
                    "navigator values differ between the page and a worker"
                ),
                "{key}"
            );
        }
        // Three differences are still one weak item.
        let page = side(SWIFT, "Google Inc.", "Linux x86_64", 4, "de", "UA/2");
        assert_eq!(judge(payload(page, Some(honest()), None)).1, 0.1);
    }

    #[test]
    fn the_strongest_applicable_rule_wins() {
        let nav = |p: Value| {
            let p = with(p, "hc", Some(Value::from(4)));
            with(p, "lang", Some(Value::from("fr")))
        };
        // Everything at once: the renderer.
        let all = with(
            with(nav(honest()), "plat", Some(Value::from("Win32"))),
            "vendor",
            Some(Value::from("x")),
        );
        let all = with(all, "renderer", Some(Value::from("y")));
        let (_, s, why) = judge(payload(all.clone(), Some(honest()), Some(true)));
        assert_eq!(s, 0.9);
        assert!(why.contains("renderer"));
        // Without the renderer: the platform (0.7) beats the vendor (0.6).
        let no_renderer = with(all, "renderer", Some(Value::from(SWIFT)));
        assert_eq!(
            judge(payload(no_renderer.clone(), Some(honest()), Some(true))).1,
            0.7
        );
        // Without the platform: the vendor (0.6) beats the leak (0.5).
        let no_plat = with(no_renderer, "plat", Some(Value::from("Linux x86_64")));
        assert_eq!(
            judge(payload(no_plat.clone(), Some(honest()), Some(true))).1,
            0.6
        );
        // Without the vendor: the leak (0.5) beats the navigator values (0.3).
        let no_vendor = with(no_plat, "vendor", Some(Value::from("Google Inc.")));
        assert_eq!(
            judge(payload(no_vendor.clone(), Some(honest()), Some(true))).1,
            0.5
        );
        assert_eq!(
            judge(payload(no_vendor, Some(honest()), Some(false))).1,
            0.1
        );
    }

    #[test]
    fn rule_6_agreement_is_a_zero_strength_human_datapoint() {
        let (dir, s, why) = judge(payload(honest(), Some(honest()), Some(false)));
        assert_eq!(
            (dir, s, why.as_str()),
            (Direction::Human, 0.0, "page and worker agree")
        );
        // Firefox and Safari: no `leak` key at all, the worker answers and equals the page.
        let (dir, s, _) = judge(payload(honest(), Some(honest()), None));
        assert_eq!((dir, s), (Direction::Human, 0.0));
        // One comparable field is enough to agree on; the rest may be missing.
        let page = util::map([("plat", Value::from("MacIntel"))]);
        let worker = util::map([("plat", Value::from("MacIntel")), ("hc", Value::from(8))]);
        let (dir, s, _) = judge(payload(page, Some(worker), None));
        assert_eq!((dir, s), (Direction::Human, 0.0));
    }

    #[test]
    fn case_and_surrounding_space_are_not_a_mismatch() {
        let page = side(
            "  angle (google, vulkan 1.3.0 (swiftshader device (subzero)), swiftshader driver)\n",
            "\tGOOGLE INC.",
            " linux X86_64 ",
            6,
            "EN-us",
            "ua/1  ",
        );
        let (dir, s, _) = judge(payload(page, Some(honest()), Some(false)));
        assert_eq!((dir, s), (Direction::Human, 0.0));
        // Inner space is data.
        let page = with(honest(), "plat", Some(Value::from("Linux  x86_64")));
        assert_eq!(judge(payload(page, Some(honest()), None)).1, 0.7);
        // An empty or blank string is absent, not a difference.
        let page = with(honest(), "renderer", Some(Value::from("   ")));
        let (dir, s, _) = judge(payload(page, Some(honest()), None));
        assert_eq!((dir, s), (Direction::Human, 0.0));
    }

    #[test]
    fn long_strings_are_compared_on_their_first_200_characters() {
        let same = "r".repeat(200);
        let a = with(honest(), "renderer", Some(Value::from(same.clone())));
        let b = with(honest(), "renderer", Some(Value::from(same.clone())));
        assert_eq!(judge(payload(a, Some(b), None)).0, Direction::Human);
        // The 200th character differs: a mismatch. The 201st does not count.
        let mut x = "r".repeat(199);
        x.push('a');
        let mut y = "r".repeat(199);
        y.push('b');
        let a = with(honest(), "renderer", Some(Value::from(x)));
        let b = with(honest(), "renderer", Some(Value::from(y)));
        assert_eq!(judge(payload(a, Some(b), None)).1, 0.9);
        let a = with(honest(), "renderer", Some(Value::from(format!("{same}a"))));
        let b = with(honest(), "renderer", Some(Value::from(format!("{same}b"))));
        let out = run_cli(Some(payload(a, Some(b), None)));
        assert_eq!(out.ev[0].dir, Direction::Human);
        assert_eq!(
            val(&out, "page_renderer").as_str().unwrap().chars().count(),
            200
        );
        // Multi-byte text is cut on a character boundary.
        let multi = "é".repeat(300);
        let a = with(honest(), "renderer", Some(Value::from(multi.clone())));
        let out = run_cli(Some(payload(a.clone(), Some(a), None)));
        assert_eq!(
            val(&out, "page_renderer").as_str().unwrap().chars().count(),
            200
        );
    }

    #[test]
    fn nothing_to_compare_is_no_answer() {
        no_answer(None);
        no_answer(Some(Value::from(3)));
        no_answer(Some(util::map([])));
        // Worker null (timed out or errored), absent (not attempted), or the page only.
        no_answer(Some(util::map([
            ("page", honest()),
            ("worker", Value::Nil),
        ])));
        no_answer(Some(util::map([("page", honest())])));
        no_answer(Some(payload(honest(), Some(Value::Nil), Some(false))));
        // A worker with no field the page also has.
        let page = util::map([("renderer", Value::from("a"))]);
        let worker = util::map([("plat", Value::from("b")), ("hc", Value::from(2))]);
        no_answer(Some(payload(page, Some(worker), Some(false))));
        // The page without WebGL against a worker with it: only the shared fields count.
        let page = with(honest(), "renderer", None);
        let page = with(page, "vendor", None);
        let (dir, s, _) = judge(payload(page, Some(honest()), None));
        assert_eq!((dir, s), (Direction::Human, 0.0));
        // Wrong types are absent.
        let junk = util::map([
            ("renderer", Value::from(7)),
            ("plat", Value::Nil),
            ("hc", Value::from("4")),
            ("lang", Value::from(true)),
        ]);
        no_answer(Some(payload(junk.clone(), Some(junk), None)));
        no_answer(Some(util::map([
            ("page", Value::from(1)),
            ("worker", Value::from("w")),
        ])));
    }

    #[test]
    fn val_carries_the_readings_and_the_rule_that_fired() {
        let page = side(WIN_RENDERER, "Google Inc.", "Win32", 4, "en-US", "UA/1");
        let out = run_cli(Some(payload(page, Some(honest()), Some(false))));
        assert_eq!(val(&out, "page_renderer").as_str(), Some(WIN_RENDERER));
        assert_eq!(val(&out, "worker_renderer").as_str(), Some(SWIFT));
        assert_eq!(val(&out, "page_plat").as_str(), Some("Win32"));
        assert_eq!(val(&out, "worker_plat").as_str(), Some("Linux x86_64"));
        assert_eq!(val(&out, "page_hc").as_f64(), Some(4.0));
        assert_eq!(val(&out, "worker_hc").as_f64(), Some(6.0));
        assert_eq!(val(&out, "leak"), &Value::Boolean(false));
        assert_eq!(val(&out, "worker"), &Value::Boolean(true));
        assert_eq!(val(&out, "mismatch").as_str(), Some("renderer"));

        let out = run_cli(Some(payload(honest(), Some(honest()), Some(false))));
        assert_eq!(val(&out, "mismatch"), &Value::Nil);

        // A leak with no worker: worker flag false, readings of the worker Nil.
        let out = run_cli(Some(payload(honest(), None, Some(true))));
        assert_eq!(val(&out, "worker"), &Value::Boolean(false));
        assert_eq!(val(&out, "worker_renderer"), &Value::Nil);
        assert_eq!(val(&out, "worker_hc"), &Value::Nil);
        assert_eq!(val(&out, "leak"), &Value::Boolean(true));
        assert_eq!(val(&out, "mismatch").as_str(), Some("leak"));
    }

    #[test]
    fn hostile_input_never_panics() {
        let huge = "x".repeat(64 * 1024);
        let hostile = [
            Value::Nil,
            Value::from(f64::NAN),
            Value::from(f64::INFINITY),
            Value::from(i64::MIN),
            Value::from(u64::MAX),
            Value::from(huge.clone()),
            Value::from(""),
            Value::Array(vec![Value::from(1); 1000]),
            Value::Map(vec![(Value::from(1), Value::from(2))]),
        ];
        for v in &hostile {
            for key in ["renderer", "vendor", "plat", "hc", "lang", "ua"] {
                let s = util::map([(key, v.clone())]);
                let _ = run_cli(Some(payload(s.clone(), Some(s), Some(true))));
            }
            let _ = run_cli(Some(util::map([
                ("page", v.clone()),
                ("worker", v.clone()),
                ("leak", v.clone()),
            ])));
            let _ = run_cli(Some(v.clone()));
        }
        // Non-finite and huge numbers are not readings.
        let s = |hc: Value| util::map([("hc", hc)]);
        no_answer(Some(payload(
            s(Value::from(f64::NAN)),
            Some(s(Value::from(f64::NAN))),
            None,
        )));
        let (dir, _, _) = judge(payload(
            s(Value::from(u64::MAX)),
            Some(s(Value::from(u64::MAX))),
            None,
        ));
        assert_eq!(dir, Direction::Human);
    }
}
