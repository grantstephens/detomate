//! `gl_signature`: per-visit randomness. The server asks each visit for 8 of 25 WebGL parameters and
//! 2 of 64 seeded shader scenes (`cli["gl_signature"].asked`); the client answers on the page and in
//! a Worker. Rules: docs/contracts/randomness.md, sections 5 and 6.
//!
//! Two rules: the two realms must agree on every asked parameter, and when five or more answered
//! parameters ALL equal the SwiftShader table (section 4b) the visitor's limits are a software
//! renderer's, which is a bot when `r` claims a hardware GPU. The scene hashes are only recorded
//! (`val`), to learn a reference per renderer later.
//!
//! The item feeds `[Bot]` only and is not a human-credit module: the datapoint of rule 3 has no
//! strength. UNVERIFIED on real GPUs: ANGLE on Vulkan may match several table entries on real
//! hardware; hence the five-reading minimum and the `record` default.

use std::collections::BTreeMap;

use detomate_core::Module;
use detomate_proto::{
    Direction, Evidence, Feed, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion, Silence,
    Stage, Value,
};

use crate::util;

// UNVERIFIED: recalibrate from record-mode data (see the module doc comment).
const STR_REALMS: f32 = 0.5;
const STR_SOFTWARE: f32 = 0.6;
const STR_NO_RENDERER: f32 = 0.5;
/// Fewest answered eligible readings that may form a signature.
const MIN_SIGNATURE: usize = 5;
/// `r` is cut to this many characters; readings to [`MAX_READING`] in `val`.
const MAX_R: usize = 200;
const MAX_READING: usize = 64;
/// Most asked indices read per list (the service asks 8 and 2).
const MAX_ASKED: usize = 64;

/// The SwiftShader values (contract 4b): (pool index, reading). 18 and 19 vary with the Chrome
/// version and are not part of it. A test keeps this equal to the document.
const SWIFTSHADER: [(u32, &str); 23] = [
    (0, "8192"),
    (1, "16384"),
    (2, "8192"),
    (3, "4096"),
    (4, "4096"),
    (5, "31"),
    (6, "16"),
    (7, "32"),
    (8, "32"),
    (9, "64"),
    (10, "1,1"),
    (11, "1,1023"),
    (12, "8192,8192"),
    (13, "4"),
    (14, "127,127,23"),
    (15, "127,127,23"),
    (16, "15,15,10"),
    (17, "31,30,0"),
    (20, "16"),
    (21, "2048"),
    (22, "2048"),
    (23, "8"),
    (24, "65536"),
];

const SOFTWARE_WORDS: [&str; 6] = [
    "swiftshader",
    "llvmpipe",
    "softpipe",
    "software",
    "basic render",
    "microsoft basic",
];

pub struct GlSignature {
    decl: ModuleDecl,
}

impl GlSignature {
    pub fn new() -> Self {
        Self {
            decl: util::decl(
                "gl_signature",
                Stage::Probe,
                &[Need::ClientScript],
                &[Feed::Bot],
                Silence::Ignore,
                0.4,
                0.6,
            ),
        }
    }
}

impl Default for GlSignature {
    fn default() -> Self {
        Self::new()
    }
}

/// Readings by index; entries that are not a decimal index with a string value are ignored.
type Readings = BTreeMap<u32, String>;

fn cut(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// The asked indices of one list (`asked.g` or `asked.s`).
fn asked(c: &Value, key: &str) -> Vec<u32> {
    let Some(Value::Array(a)) = util::get(c, "asked").and_then(|a| util::get(a, key)) else {
        return Vec::new();
    };
    a.iter()
        .take(MAX_ASKED)
        .filter_map(|v| v.as_u64().and_then(|n| u32::try_from(n).ok()))
        .collect()
}

/// One realm's readings of `key` (`g` or `s`) limited to the asked indices.
fn readings(realm: Option<&Value>, key: &str, asked: &[u32]) -> Readings {
    let mut out = Readings::new();
    let Some(Value::Map(m)) = realm.and_then(|r| util::get(r, key)) else {
        return out;
    };
    for (k, v) in m {
        let (Some(i), Some(v)) = (k.as_str().and_then(|k| k.parse::<u32>().ok()), v.as_str())
        else {
            continue;
        };
        if asked.contains(&i) {
            out.insert(i, cut(v, MAX_READING));
        }
    }
    out
}

fn to_map(r: &Readings) -> Value {
    Value::Map(
        r.iter()
            .map(|(i, v)| (Value::from(i.to_string()), Value::from(v.as_str())))
            .collect(),
    )
}

fn ints(a: &[u32]) -> Value {
    Value::Array(a.iter().map(|&i| Value::from(i64::from(i))).collect())
}

/// Indices read by both realms with different values.
fn mismatches(a: &Readings, b: &Readings) -> usize {
    a.iter()
        .filter(|(i, v)| b.get(i).is_some_and(|w| w != *v))
        .count()
}

impl Module for GlSignature {
    fn decl(&self) -> &ModuleDecl {
        &self.decl
    }

    fn run(&self, input: &ModuleInput) -> ModuleOutput {
        let Some(c) = input.cli.as_ref().filter(|c| matches!(c, Value::Map(_))) else {
            return ModuleOutput::no_opinion(NoOpinion::NoAnswer);
        };
        let (ask_g, ask_s) = (asked(c, "g"), asked(c, "s"));
        let page = util::get(c, "page");
        let worker = util::get(c, "worker");
        let (pg, ps) = (readings(page, "g", &ask_g), readings(page, "s", &ask_s));
        if pg.is_empty() {
            return ModuleOutput::no_opinion(NoOpinion::NoAnswer);
        }
        let (wg, ws) = (readings(worker, "g", &ask_g), readings(worker, "s", &ask_s));
        let r = util::get_str(c, "r").map_or_else(String::new, |r| cut(r.trim(), MAX_R));

        let parameter_mm = mismatches(&pg, &wg);
        // Scene mismatches are counted for the record only: canvas noise differs per realm.
        let mm = parameter_mm + mismatches(&ps, &ws);
        let n = SWIFTSHADER
            .iter()
            .filter(|(i, _)| pg.contains_key(i))
            .count();
        let m = SWIFTSHADER
            .iter()
            .filter(|(i, v)| pg.get(i).is_some_and(|x| x == v))
            .count();

        let lower = r.to_lowercase();
        let (dir, strength, why) = if parameter_mm > 0 {
            (
                Direction::Bot,
                STR_REALMS,
                "WebGL readings differ between the page and a worker",
            )
        } else if n >= MIN_SIGNATURE && m == n {
            if SOFTWARE_WORDS.iter().any(|w| lower.contains(w)) {
                (Direction::Human, 0.0, "software renderer, as it says")
            } else if r.is_empty() {
                (
                    Direction::Bot,
                    STR_NO_RENDERER,
                    "its WebGL limits are a software renderer's and it gave no renderer",
                )
            } else {
                (
                    Direction::Bot,
                    STR_SOFTWARE,
                    "claims a hardware GPU but its WebGL limits are a software renderer's",
                )
            }
        } else {
            (Direction::Human, 0.0, "WebGL readings measured")
        };

        let count = |x: usize| Value::from(i64::try_from(x).unwrap_or(i64::MAX));
        let val = util::map([
            ("r", Value::from(r.as_str())),
            ("n", count(n)),
            ("m", count(m)),
            ("mm", count(mm)),
            ("asked_g", ints(&ask_g)),
            ("asked_s", ints(&ask_s)),
            ("g", to_map(&pg)),
            ("s", to_map(&ps)),
            ("ws", to_map(&ws)),
        ]);
        ModuleOutput::evidence(vec![Evidence {
            val,
            dir,
            feed: Feed::Bot,
            str: strength,
            why: why.to_owned(),
            // A context limit read two ways takes tampering.
            hard: parameter_mm > 0,
        }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use detomate_proto::Signals;
    use detomate_proto::validate::{validate_decl, validate_output};

    const SWIFT_R: &str =
        "ANGLE (Google, Vulkan 1.3.0 (SwiftShader Device (Subzero)), SwiftShader driver)";
    const GPU_R: &str = "ANGLE (NVIDIA, NVIDIA GeForce RTX 3060, OpenGL 4.5)";
    /// Eight asked parameters, all eligible.
    const ASK: [u32; 8] = [0, 1, 2, 3, 4, 5, 6, 7];

    fn table(i: u32) -> &'static str {
        SWIFTSHADER.iter().find(|(k, _)| *k == i).unwrap().1
    }

    fn strs(pairs: &[(u32, &str)]) -> Value {
        Value::Map(
            pairs
                .iter()
                .map(|(i, v)| (Value::from(i.to_string()), Value::from(*v)))
                .collect(),
        )
    }

    fn realm(g: &[(u32, &str)], s: &[(u32, &str)]) -> Value {
        util::map([("g", strs(g)), ("s", strs(s))])
    }

    /// The table's readings for `idx`.
    fn soft(idx: &[u32]) -> Vec<(u32, &'static str)> {
        idx.iter().map(|&i| (i, table(i))).collect()
    }

    fn payload(r: &str, ask_g: &[u32], page: Value, worker: Option<Value>) -> Value {
        let mut p = vec![
            (Value::from("r"), Value::from(r)),
            (
                Value::from("asked"),
                util::map([("g", ints(ask_g)), ("s", ints(&[7, 40]))]),
            ),
            (Value::from("page"), page),
        ];
        if let Some(w) = worker {
            p.push((Value::from("worker"), w));
        }
        Value::Map(p)
    }

    fn run_cli(cli: Option<Value>) -> ModuleOutput {
        let m = GlSignature::new();
        let mut i = ModuleInput::new(Stage::Probe, 0, Signals::default());
        i.cli = cli;
        let out = m.run(&i);
        validate_output(m.decl(), &out).unwrap();
        out
    }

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

    #[test]
    fn decl_matches_contract() {
        let m = GlSignature::new();
        validate_decl(m.decl()).unwrap();
        let d = m.decl();
        assert_eq!(d.n, "gl_signature");
        assert_eq!(d.stage, Stage::Probe);
        assert_eq!(d.needs, vec![Need::ClientScript]);
        assert_eq!(d.feeds, vec![Feed::Bot]);
        assert_eq!(d.silence, Silence::Ignore);
        assert_eq!((d.w, d.cap), (0.4, 0.6));
        assert!(!detomate_core::Config::default().human_credit("gl_signature"));
    }

    #[test]
    fn rule_1_realms_differ() {
        let g = soft(&ASK);
        // A differing parameter (page real, worker different).
        let mut wg = g.clone();
        wg[3].1 = "2048";
        let (dir, s, why) = judge(payload(GPU_R, &ASK, realm(&g, &[]), Some(realm(&wg, &[]))));
        assert_eq!(
            (dir, s, why.as_str()),
            (
                Direction::Bot,
                0.5,
                "WebGL readings differ between the page and a worker"
            )
        );
        // A differing scene alone is recorded, not scored.
        let mut off = g.clone();
        off[0].1 = "16384";
        let out = run_cli(Some(payload(
            GPU_R,
            &ASK,
            realm(&off, &[(7, "d88c0103")]),
            Some(realm(&off, &[(7, "d88c0104")])),
        )));
        assert_eq!((out.ev[0].dir, out.ev[0].str), (Direction::Human, 0.0));
        assert_eq!(val(&out, "mm").as_i64(), Some(1));
        // Rule 1 beats rule 2; `mm` counts every mismatch.
        let out = run_cli(Some(payload(
            GPU_R,
            &ASK,
            realm(&g, &[(7, "aaaaaaaa")]),
            Some(realm(&wg, &[(7, "bbbbbbbb")])),
        )));
        assert_eq!(out.ev[0].str, 0.5);
        assert_eq!(val(&out, "mm").as_i64(), Some(2));
    }

    #[test]
    fn rule_1_ignores_unasked_and_unshared() {
        // Index 9 was not asked: a difference there is not read. Index 4 is only on the page.
        let page = realm(&[(0, "8192"), (4, "4096"), (9, "1")], &[]);
        let worker = realm(&[(0, "8192"), (9, "2")], &[]);
        let (dir, s, _) = judge(payload(GPU_R, &ASK, page, Some(worker)));
        assert_eq!((dir, s), (Direction::Human, 0.0));
    }

    #[test]
    fn rule_2_software_signature() {
        let g = soft(&ASK);
        // (r, answered, strength, direction, why)
        #[allow(clippy::type_complexity)]
        let cases: [(&str, &[(u32, &str)], f32, Direction, &str); 4] = [
            (
                GPU_R,
                &g,
                0.6,
                Direction::Bot,
                "claims a hardware GPU but its WebGL limits are a software renderer's",
            ),
            (
                "",
                &g,
                0.5,
                Direction::Bot,
                "its WebGL limits are a software renderer's and it gave no renderer",
            ),
            (
                SWIFT_R,
                &g,
                0.0,
                Direction::Human,
                "software renderer, as it says",
            ),
            (
                "Microsoft Basic Render Driver",
                &g[..5],
                0.0,
                Direction::Human,
                "software renderer, as it says",
            ),
        ];
        for (r, answered, s, dir, why) in cases {
            let got = judge(payload(r, &ASK, realm(answered, &[]), None));
            assert_eq!(got, (dir, s, why.to_owned()), "r={r:?}");
        }
    }

    #[test]
    fn rule_2_boundaries() {
        let g = soft(&ASK);
        // Four readings are too few, five are enough.
        assert_eq!(
            judge(payload(GPU_R, &ASK, realm(&g[..4], &[]), None)).1,
            0.0
        );
        assert_eq!(
            judge(payload(GPU_R, &ASK, realm(&g[..5], &[]), None)).1,
            0.6
        );
        // One reading off the table is a human datapoint, however many match.
        let mut off = g.clone();
        off[0].1 = "16384";
        let (dir, s, why) = judge(payload(GPU_R, &ASK, realm(&off, &[]), None));
        assert_eq!(
            (dir, s, why.as_str()),
            (Direction::Human, 0.0, "WebGL readings measured")
        );
        // Ineligible indices (18, 19) are neither counted nor compared.
        let ask = [0, 1, 2, 3, 4, 18, 19];
        let mut mix = soft(&[0, 1, 2, 3]);
        mix.extend([(4, "4096"), (18, "77"), (19, "deadbeef")]);
        let out = run_cli(Some(payload(GPU_R, &ask, realm(&mix, &[]), None)));
        assert_eq!(out.ev[0].str, 0.6);
        assert_eq!(val(&out, "n").as_i64(), Some(5));
    }

    #[test]
    fn rule_3_datapoint_and_val() {
        let g = [(0, "8192"), (1, "16384"), (2, "4096")];
        let out = run_cli(Some(payload(
            GPU_R,
            &ASK,
            realm(&g, &[(7, "d88c0103"), (99, "x")]),
            Some(realm(&g, &[(40, "0cc6c156")])),
        )));
        let e = &out.ev[0];
        assert_eq!((e.dir, e.str), (Direction::Human, 0.0));
        assert_eq!(val(&out, "r").as_str(), Some(GPU_R));
        assert_eq!(val(&out, "n").as_i64(), Some(3));
        assert_eq!(val(&out, "m").as_i64(), Some(2));
        assert_eq!(val(&out, "mm").as_i64(), Some(0));
        assert_eq!(util::get_str(val(&out, "g"), "2"), Some("4096"));
        // Unasked scene 99 is dropped; the worker's scene is kept.
        assert!(util::get(val(&out, "s"), "99").is_none());
        assert_eq!(util::get_str(val(&out, "s"), "7"), Some("d88c0103"));
        assert_eq!(util::get_str(val(&out, "ws"), "40"), Some("0cc6c156"));
        assert!(matches!(val(&out, "asked_g"), Value::Array(a) if a.len() == 8));
        assert!(matches!(val(&out, "asked_s"), Value::Array(a) if a.len() == 2));
    }

    #[test]
    fn no_answer_cases() {
        let g = soft(&ASK);
        no_answer(None);
        no_answer(Some(Value::Nil));
        no_answer(Some(Value::from("x")));
        no_answer(Some(Value::Map(vec![])));
        // Only scenes, no parameter reading.
        no_answer(Some(payload(
            GPU_R,
            &ASK,
            realm(&[], &[(7, "d88c0103")]),
            None,
        )));
        // Readings, but nothing asked (no `asked` injected).
        let no_asked = util::map([("r", Value::from(GPU_R)), ("page", realm(&g, &[]))]);
        no_answer(Some(no_asked));
        // Readings that were not asked.
        no_answer(Some(payload(GPU_R, &[9], realm(&g, &[]), None)));
    }

    #[test]
    fn hostile_input_never_panics() {
        let huge = "é".repeat(64 * 1024);
        let bad = [
            Value::Nil,
            Value::from(f64::NAN),
            Value::from(i64::MIN),
            Value::from(huge.as_str()),
            Value::Array(vec![Value::Nil; 10]),
            Value::Map(vec![(Value::from(1), Value::from(2))]),
        ];
        for b in &bad {
            let fields = [
                util::map([("r", b.clone())]),
                util::map([("asked", b.clone())]),
                util::map([("asked", util::map([("g", b.clone()), ("s", b.clone())]))]),
                util::map([("page", b.clone()), ("worker", b.clone())]),
                util::map([("page", util::map([("g", b.clone()), ("s", b.clone())]))]),
                util::map([
                    (
                        "asked",
                        util::map([("g", Value::Array(vec![b.clone(), Value::from(0)]))]),
                    ),
                    (
                        "page",
                        util::map([("g", Value::Map(vec![(Value::from("0"), b.clone())]))]),
                    ),
                    ("worker", b.clone()),
                ]),
            ];
            for f in fields {
                run_cli(Some(f));
            }
        }
        // Huge and non-hex values and keys, no `asked`.
        let big = payload(
            &huge,
            &ASK,
            realm(&[(0, huge.as_str())], &[(7, "not hex!")]),
            Some(realm(&[(0, "x")], &[])),
        );
        let out = run_cli(Some(big));
        assert_eq!(out.ev[0].str, 0.5);
        let g = Value::Map(vec![
            (Value::from("-1"), Value::from("1")),
            (Value::from("zz"), Value::from("1")),
        ]);
        no_answer(Some(payload(GPU_R, &ASK, util::map([("g", g)]), None)));
    }

    /// The table in the code is the table in section 4b of the contract.
    #[test]
    fn table_equals_contract() {
        let doc = include_str!("../../../docs/contracts/randomness.md");
        let sec = doc.split("## 4b.").nth(1).expect("section 4b");
        let sec = sec.split("\n## ").next().unwrap();
        let mut parsed = Vec::new();
        for line in sec.lines().filter(|l| l.starts_with("| ")) {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            for pair in cells[1..cells.len() - 1].chunks(2) {
                if let Ok(i) = pair[0].parse::<u32>() {
                    parsed.push((i, pair[1].trim_matches('`').to_owned()));
                }
            }
        }
        parsed.sort();
        let code: Vec<(u32, String)> = SWIFTSHADER
            .iter()
            .map(|&(i, v)| (i, v.to_owned()))
            .collect();
        assert_eq!(parsed, code);
    }
}
