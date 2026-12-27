//! `detomate-service replay`: run recorded visits through the engine again under another
//! configuration and report who would be treated differently. It only reads: the record lines
//! hold the inputs of every evaluation (`sig` and `cli`), so no visitor is measured again.
//!
//! The answer is bounded by what was recorded. A visit that was let through early has no later
//! measurements, so a stricter configuration can only say that it would have asked for more
//! (`open`). Network data is not looked up again: `sig` keeps the class it was recorded with.

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use detomate_core::{Decision, Engine, Funnel, GateSet};
use detomate_proto::{AsnClass, Scores, Signals, Stage, Value};
use serde::Deserialize;

use crate::config::{Config, NoScript};
use crate::flow::{BuildError, build_engine};
use crate::gates::build_gates;

/// What became of a visit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Passed,
    /// Asked for more than the record has: a puzzle that was never answered or never sent.
    Open,
    Refused,
}

impl Outcome {
    const ALL: [Self; 3] = [Self::Passed, Self::Open, Self::Refused];

    fn name(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Open => "open",
            Self::Refused => "refused",
        }
    }
}

/// One evaluated line of the record (the fields replay needs).
#[derive(Deserialize)]
struct Line {
    stage: Stage,
    run: String,
    src: String,
    dec: String,
    sig: Signals,
    #[serde(default)]
    cli: BTreeMap<String, Value>,
    ts: u64,
    scores: Scores,
    label: Option<String>,
}

/// The parts of a configuration that decide a visit.
struct Rules {
    engine: Engine,
    funnel: Funnel,
    gates: GateSet,
    heavy: bool,
    refuse_without_script: bool,
}

impl Rules {
    fn new(config: &Config) -> Result<Self, BuildError> {
        config.validate()?;
        Ok(Self {
            engine: build_engine(config, config.engine.clone())?,
            funnel: Funnel::new(&config.engine),
            gates: build_gates(&config.gates)?,
            heavy: config.heavy.enabled,
            refuse_without_script: config.guard.noscript == NoScript::Refuse,
        })
    }

    fn evaluate(&self, line: &Line) -> (Scores, Outcome) {
        // Only the no-script continuation of the check page is scored as unable to run script.
        let script_capable = line.src != "interstitial" || line.sig.caps.script;
        let out = self
            .engine
            .evaluate(line.stage, line.ts, &line.sig, &line.cli);
        let decision = self.funnel.decide(
            line.stage,
            &out.scores,
            out.strong,
            script_capable,
            &self.gates,
        );
        let gate = |index: Option<usize>| match index.and_then(|i| self.gates.get(i)) {
            Some(g) if g.name() == "allow" => Outcome::Passed,
            // Sent on to another check: neither let in nor turned away here.
            Some(g) if g.name() == "redirect" => Outcome::Open,
            _ => Outcome::Refused,
        };
        // As in the service: the heavy puzzle is sized from the solve rate, so without one the
        // visit is decided at once.
        let rate = line
            .cli
            .get("hash_rate_vs_device")
            .and_then(Value::as_map)
            .is_some_and(|m| m.iter().any(|(k, _)| k.as_str() == Some("hps")));
        let outcome = if !script_capable && self.refuse_without_script {
            Outcome::Refused
        } else {
            match decision {
                Decision::Pass { .. } => Outcome::Passed,
                Decision::Block => Outcome::Refused,
                Decision::Gate(i) => gate(Some(i)),
                Decision::Probe => Outcome::Open,
                Decision::Heavy if self.heavy && rate => Outcome::Open,
                Decision::Heavy if !self.funnel.may_refuse(&out.scores, script_capable) => {
                    Outcome::Passed
                }
                Decision::Heavy => gate(
                    (0..)
                        .map_while(|i| self.gates.get(i).map(|g| (g.cost(), i)))
                        .min()
                        .map(|(_, i)| i),
                ),
            }
        };
        (out.scores, outcome)
    }
}

/// The score of one stage of a visit and what it did to the visit.
#[derive(Clone, Copy)]
struct Verdict {
    auto: f32,
    outcome: Outcome,
}

/// One evaluated stage, both sides of the comparison.
struct Step {
    stage: Stage,
    from: Verdict,
    to: Verdict,
    /// The findings counting against the visit under the candidate, largest first.
    why: Vec<String>,
    modules: Vec<String>,
}

/// What is kept of a visit: its lines are dropped as soon as they are evaluated.
#[derive(Default)]
struct Visit {
    label: Option<String>,
    class: Option<AsnClass>,
    ua: Option<String>,
    steps: Vec<Step>,
}

/// The first stage that settles the visit, else what the last one asked for.
fn settle(steps: &[Step], side: impl Fn(&Step) -> Verdict) -> (&Step, Verdict) {
    let step = steps
        .iter()
        .find(|s| side(s).outcome != Outcome::Open)
        .or_else(|| steps.last())
        .expect("a visit has at least one step");
    (step, side(step))
}

/// What the record says happened at this line.
fn recorded(line: &Line) -> Verdict {
    let outcome = match line.dec.as_str() {
        "allow" | "pass" => Outcome::Passed,
        "refuse" => Outcome::Refused,
        _ => Outcome::Open,
    };
    Verdict {
        auto: line.scores.auto,
        outcome,
    }
}

/// A visit whose outcome differs between the two sides.
#[derive(Debug)]
pub struct Change {
    pub run: String,
    pub group: String,
    pub ua: String,
    pub from: Outcome,
    pub to: Outcome,
    pub auto_from: f32,
    pub auto_to: f32,
    /// The findings counting against the visit under the candidate, largest first.
    pub why: Vec<String>,
    /// The modules behind all the findings counting against it, in name order.
    pub modules: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Report {
    /// Per group, visits by outcome before and after, indexed like [`Outcome::ALL`].
    pub groups: BTreeMap<String, ([usize; 3], [usize; 3])>,
    pub changes: Vec<Change>,
    pub lines: usize,
    /// Lines that are JSON but not an evaluation, or not JSON.
    pub skipped: usize,
    /// Without a base: lines whose score under the candidate differs from the recorded one.
    pub rescored: Option<usize>,
}

/// Who a visit is counted as: what the site reported about it, else the label it claimed, else
/// the class of its network.
fn group(visit: &Visit, reported: Option<&String>) -> String {
    if let Some(outcome) = reported {
        return format!("reported {outcome}");
    }
    match &visit.label {
        Some(label) if label.starts_with("test-") => "test".into(),
        Some(_) => "labelled person".into(),
        None => visit
            .class
            .and_then(|c| serde_json::to_value(c).ok())
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_else(|| "unknown".into()),
    }
}

/// Replay `record` (lines of JSON) under `candidate`. The other side of the comparison is `base`
/// replayed over the same lines, or without one what the record says happened.
pub fn replay<S: AsRef<str>>(
    candidate: &Config,
    base: Option<&Config>,
    record: impl IntoIterator<Item = S>,
) -> Result<Report, BuildError> {
    let candidate = Rules::new(candidate)?;
    let base = base.map(Rules::new).transpose()?;
    let mut report = Report {
        rescored: base.is_none().then_some(0),
        ..Report::default()
    };
    let mut order = Vec::new();
    let mut visits: HashMap<String, Visit> = HashMap::new();
    let mut reported: HashMap<String, String> = HashMap::new();
    for text in record {
        let text = text.as_ref();
        let Ok(line) = serde_json::from_str::<Line>(text) else {
            let v = serde_json::from_str::<serde_json::Value>(text).unwrap_or_default();
            match (
                v["stage"].as_str(),
                v["run"].as_str(),
                v["outcome"].as_str(),
            ) {
                (Some("outcome"), Some(run), Some(outcome)) => {
                    reported.insert(run.to_owned(), outcome.to_owned());
                }
                _ => report.skipped += 1,
            }
            continue;
        };
        report.lines += 1;
        let (scores, outcome) = candidate.evaluate(&line);
        if let Some(n) = &mut report.rescored {
            *n += usize::from((scores.auto - line.scores.auto).abs() > 1e-4);
        }
        let to = Verdict {
            auto: scores.auto,
            outcome,
        };
        let from = match &base {
            Some(rules) => {
                let (scores, outcome) = rules.evaluate(&line);
                Verdict {
                    auto: scores.auto,
                    outcome,
                }
            }
            None => recorded(&line),
        };
        let mut against: Vec<_> = scores.reasons.iter().filter(|r| r.eff > 0.0).collect();
        against.sort_by(|a, b| b.eff.total_cmp(&a.eff));
        let mut modules: Vec<String> = against.iter().map(|r| r.m.clone()).collect();
        modules.sort();
        modules.dedup();
        let step = Step {
            modules,
            stage: line.stage,
            from,
            to,
            why: against
                .iter()
                .take(3)
                .map(|r| format!("{} {:.2} {}", r.m, r.eff, r.why))
                .collect(),
        };
        let visit = visits.entry(line.run).or_insert_with_key(|run| {
            order.push(run.clone());
            Visit::default()
        });
        visit.label = visit.label.take().or(line.label);
        visit.class = visit.class.or(line.sig.asn_class);
        visit.ua = visit.ua.take().or(line.sig.ua);
        visit.steps.push(step);
    }
    for run in order {
        let mut visit = visits.remove(&run).expect("ordered runs are in the map");
        visit.steps.sort_by_key(|s| s.stage);
        let group = group(&visit, reported.get(&run));
        let (_, from) = settle(&visit.steps, |s| s.from);
        let (step, to) = settle(&visit.steps, |s| s.to);
        let counts = report.groups.entry(group.clone()).or_default();
        counts.0[from.outcome as usize] += 1;
        counts.1[to.outcome as usize] += 1;
        if from.outcome != to.outcome {
            report.changes.push(Change {
                group,
                ua: visit.ua.unwrap_or_default(),
                from: from.outcome,
                to: to.outcome,
                auto_from: from.auto,
                auto_to: to.auto,
                why: step.why.clone(),
                modules: step.modules.clone(),
                run,
            });
        }
    }
    Ok(report)
}

/// `text` (a configuration file) with each `dotted.key=value` of `sets` applied on top. A value
/// that is not TOML is taken as a string, so `engine.modules.gl_signature.mode=off` works.
pub fn with_overrides(text: &str, sets: &[String]) -> Result<Config, String> {
    let mut doc: toml::Table = toml::from_str(text).map_err(|e| e.to_string())?;
    for set in sets {
        let (key, value) = set
            .split_once('=')
            .ok_or_else(|| format!("{set}: expected key=value"))?;
        let value = toml::from_str::<toml::Table>(&format!("v = {value}"))
            .ok()
            .and_then(|mut t| t.remove("v"))
            .unwrap_or_else(|| toml::Value::String(value.to_owned()));
        let mut path = key.split('.').collect::<Vec<_>>();
        let last = path.pop().expect("split yields at least one part");
        let mut table = &mut doc;
        for part in path {
            table = table
                .entry(part)
                .or_insert_with(|| toml::Value::Table(toml::Table::new()))
                .as_table_mut()
                .ok_or_else(|| format!("{set}: {part} is not a table"))?;
        }
        table.insert(last.to_owned(), value);
    }
    let text = toml::to_string(&doc).map_err(|e| e.to_string())?;
    let config = Config::from_toml(&text).map_err(|e| format!("after --set: {e}"))?;
    // Some tables ignore keys they do not know: a typo would report "nothing changes".
    let kept = toml::Value::try_from(&config).map_err(|e| e.to_string())?;
    for set in sets {
        let key = set.split_once('=').map_or(set.as_str(), |(key, _)| key);
        if key
            .split('.')
            .try_fold(&kept, |v, part| v.get(part))
            .is_none()
        {
            return Err(format!("{set}: no such setting"));
        }
        if let Some(name) = key
            .strip_prefix("engine.modules.")
            .and_then(|k| k.split('.').next())
            && !detomate_modules::all().iter().any(|m| m.decl().n == name)
        {
            return Err(format!("{set}: no module named {name}"));
        }
    }
    Ok(config)
}

/// How many kinds of change the summary lists.
const KINDS: usize = 12;

impl Report {
    /// The report as text, listing at most `show` changed visits.
    pub fn render(&self, show: usize) -> String {
        let mut out = String::new();
        let visits: usize = self
            .groups
            .values()
            .map(|(b, _)| b.iter().sum::<usize>())
            .sum();
        let _ = write!(
            out,
            "{visits} visits, {} evaluation lines ({} other lines skipped)",
            self.lines, self.skipped
        );
        if let Some(n) = self.rescored {
            let _ = write!(out, ", {n} lines score differently from the record");
        }
        out.push('\n');
        let _ = write!(out, "\n{:<22}{:>8}", "visits (before > after)", "total");
        for o in Outcome::ALL {
            let _ = write!(out, "{:>18}", o.name());
        }
        out.push('\n');
        let mut total = ([0; 3], [0; 3]);
        for (name, (before, after)) in &self.groups {
            for o in Outcome::ALL {
                total.0[o as usize] += before[o as usize];
                total.1[o as usize] += after[o as usize];
            }
            row(&mut out, name, before, after);
        }
        row(&mut out, "all", &total.0, &total.1);
        let _ = writeln!(out, "\n{} visits change", self.changes.len());
        let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
        for c in &self.changes {
            let against = if c.modules.is_empty() {
                "nothing".to_owned()
            } else {
                c.modules.join(" + ")
            };
            let key = format!(
                "{} > {}, {}, against them: {against}",
                c.from.name(),
                c.to.name(),
                c.group
            );
            *kinds.entry(key).or_default() += 1;
        }
        let mut kinds: Vec<_> = kinds.into_iter().collect();
        kinds.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        for (kind, n) in kinds.iter().take(KINDS) {
            let _ = writeln!(out, "{n:>8}  {kind}");
        }
        if kinds.len() > KINDS {
            let _ = writeln!(out, "          and {} smaller kinds", kinds.len() - KINDS);
        }
        for c in self.changes.iter().take(show) {
            let _ = writeln!(
                out,
                "\n{}  {}  {} > {}  score {:.2} > {:.2}\n  {}",
                c.run,
                c.group,
                c.from.name(),
                c.to.name(),
                c.auto_from,
                c.auto_to,
                c.ua.chars().take(110).collect::<String>()
            );
            for why in &c.why {
                let _ = writeln!(out, "    {why}");
            }
        }
        out
    }
}

fn row(out: &mut String, name: &str, before: &[usize; 3], after: &[usize; 3]) {
    let _ = write!(out, "{name:<22}{:>8}", before.iter().sum::<usize>());
    for o in Outcome::ALL {
        let cell = format!("{} > {}", before[o as usize], after[o as usize]);
        let _ = write!(out, "{cell:>18}");
    }
    out.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guard(high: f32) -> Config {
        Config::from_toml(&format!(
            "[engine]\n\
             threshold = {{ explicit = {{ low = 0.3, high = {high} }} }}\n\
             passive_refuse_min_modules = 1\n\
             min_stage_to_skip_to_gate = \"passive\"\n\
             [engine.modules.tls_ua_coherence]\n\
             mode = \"on\"\n"
        ))
        .expect("a valid test config")
    }

    fn line(run: &str, ua: &str, dec: &str, label: &str) -> String {
        serde_json::json!({
            "ts": 1, "stage": "passive", "run": run, "src": "guard", "dec": dec,
            "sig": { "ua": ua },
            "scores": { "v": 1, "ver": "2", "stage": "passive", "bot": 0.5, "proxy": 0.5,
                        "auto": 0.5, "reasons": [] },
            "label": (!label.is_empty()).then_some(label),
        })
        .to_string()
    }

    #[test]
    fn a_looser_line_stops_refusing_and_says_who_changes() {
        let record = [
            line("tool", "curl/8.5.0", "refuse", ""),
            line(
                "person",
                "Mozilla/5.0 Firefox/140.0",
                "challenge",
                "human-desktop",
            ),
            r#"{"ts":2,"stage":"outcome","run":"tool","outcome":"abuse"}"#.into(),
            "not json".into(),
        ];
        let strict = guard(0.5);
        let loose = guard(0.999);
        let report = replay(&loose, Some(&strict), &record).unwrap();
        assert_eq!((report.lines, report.skipped), (2, 1));
        assert_eq!(report.groups["reported abuse"], ([0, 0, 1], [0, 1, 0]));
        assert_eq!(report.groups["labelled person"], ([0, 1, 0], [0, 1, 0]));
        let [change] = &report.changes[..] else {
            panic!("one visit changes: {:?}", report.changes);
        };
        assert_eq!(
            (change.run.as_str(), change.from, change.to),
            ("tool", Outcome::Refused, Outcome::Open)
        );
    }

    #[test]
    fn the_heavy_puzzle_needs_a_measured_solve_rate() {
        let probe = |run: &str, cli: serde_json::Value| {
            let mut v: serde_json::Value =
                serde_json::from_str(&line(run, "curl/8.5.0", "pass", "")).unwrap();
            v["stage"] = "probe".into();
            v["cli"] = cli;
            v.to_string()
        };
        let record = [
            probe("unmeasured", serde_json::json!({})),
            probe(
                "measured",
                serde_json::json!({ "hash_rate_vs_device": { "hps": 1.0e6 } }),
            ),
        ];
        // Under the line but with evidence against it: the heavy stage is all that is left.
        let report = replay(&guard(0.9), None, &record).unwrap();
        let [change] = &report.changes[..] else {
            panic!("one visit changes: {:?}", report.changes);
        };
        assert_eq!(
            (change.run.as_str(), change.to),
            ("measured", Outcome::Open)
        );
    }

    #[test]
    fn a_redirect_gate_is_not_a_refusal() {
        let mut rules = guard(0.5);
        rules.gates = toml::from_str::<Config>(
            "[[gates]]\nkind = \"redirect\"\nurl = \"https://gate.example/\"\n",
        )
        .unwrap()
        .gates;
        let record = [line("tool", "curl/8.5.0", "challenge", "")];
        let report = replay(&rules, None, &record).unwrap();
        assert!(report.changes.is_empty(), "{:?}", report.changes);
    }

    #[test]
    fn an_override_changes_one_setting_and_keeps_the_rest() {
        let file = "[engine]\nprobe_pass_bot_nats = 0.2\n";
        let c = with_overrides(
            file,
            &[
                "engine.modules.tls_ua_coherence.mode=on".into(),
                "engine.modules.tls_ua_coherence.w=1.5".into(),
            ],
        )
        .unwrap();
        assert_eq!(c.engine.probe_pass_bot_nats, 0.2);
        assert_eq!(
            c.engine.mode_of("tls_ua_coherence"),
            detomate_proto::Mode::On
        );
        assert_eq!(c.engine.modules["tls_ua_coherence"].w, Some(1.5));
        for typo in ["engine.no_such_key=1", "engine.modules.gl_signatur.mode=on"] {
            assert!(with_overrides(file, &[typo.into()]).is_err(), "{typo}");
        }
    }

    #[test]
    fn without_a_base_the_record_is_the_other_side() {
        let record = [line("tool", "curl/8.5.0", "allow", "")];
        let report = replay(&guard(0.5), None, &record).unwrap();
        let [change] = &report.changes[..] else {
            panic!("one visit changes: {:?}", report.changes);
        };
        assert_eq!(
            (change.from, change.to),
            (Outcome::Passed, Outcome::Refused)
        );
        assert!(!change.why.is_empty());
    }
}
