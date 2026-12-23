//! Score fixtures: what a scorer must produce for given module results.
//! The scorer is handed already-validated module outputs, so the scorer is
//! tested in isolation from modules and the runtime.

use std::path::Path;

use detomate_proto::{Mode, ModuleDecl, ModuleOutput, Scores};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CaseModule {
    pub decl: ModuleDecl,
    pub mode: Mode,
    /// Owner weight override.
    #[serde(default)]
    pub w: Option<f32>,
    /// Owner cap override.
    #[serde(default)]
    pub cap: Option<f32>,
    /// Whether the owner lists this module in `human_credit_modules`: only then does its
    /// human-direction evidence lower the score. Default: it does not.
    #[serde(default)]
    pub human_credit: bool,
    pub out: ModuleOutput,
}

/// Proxy-context constants; defaults are those in the scoring contract.
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub struct Params {
    pub k: f64,
    pub b0: f64,
}

impl Default for Params {
    fn default() -> Self {
        Self { k: 0.5, b0: 0.5 }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExpectReason {
    pub m: String,
    pub eff: f64,
    #[serde(default)]
    pub hard: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Expect {
    /// Verdict version the scorer must report (`docs/contracts/scoring.md`, invariant 5).
    pub ver: String,
    pub bot: f64,
    pub proxy: f64,
    pub auto: f64,
    pub reasons: Vec<ExpectReason>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScoreCase {
    pub name: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub params: Params,
    pub modules: Vec<CaseModule>,
    pub expect: Expect,
    /// Absolute tolerance on every number.
    #[serde(default = "default_tol")]
    pub tol: f64,
}

fn default_tol() -> f64 {
    1e-4
}

/// Implemented by `detomate-core`'s scorer and by any wrapper under test.
pub trait Scorer {
    fn score(&self, case: &ScoreCase) -> Result<Scores, String>;
}

fn close(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

pub fn check_case(case: &ScoreCase, got: &Scores) -> Result<(), String> {
    let e = &case.expect;
    if got.ver != e.ver {
        return Err(format!("ver: expected {}, got {}", e.ver, got.ver));
    }
    for (label, g, x) in [
        ("bot", got.bot as f64, e.bot),
        ("proxy", got.proxy as f64, e.proxy),
        ("auto", got.auto as f64, e.auto),
    ] {
        if !close(g, x, case.tol) {
            return Err(format!("{label}: expected {x}, got {g}"));
        }
    }
    if got.reasons.len() != e.reasons.len() {
        return Err(format!(
            "expected {} reasons, got {}",
            e.reasons.len(),
            got.reasons.len()
        ));
    }
    for (i, (g, x)) in got.reasons.iter().zip(&e.reasons).enumerate() {
        if g.m != x.m || !close(g.eff as f64, x.eff, case.tol) || g.hard != x.hard {
            return Err(format!(
                "reason {i}: expected {}:{} (hard {}), got {}:{} (hard {})",
                x.m, x.eff, x.hard, g.m, g.eff, g.hard
            ));
        }
    }
    Ok(())
}

/// Run every score fixture in `dir` through `scorer`; returns failures.
pub fn run_score_cases(dir: &Path, scorer: &dyn Scorer) -> Vec<String> {
    let mut fails = Vec::new();
    for p in crate::json_files(dir) {
        let case: ScoreCase = match serde_json::from_str(&std::fs::read_to_string(&p).unwrap()) {
            Ok(c) => c,
            Err(e) => {
                fails.push(format!("{}: {e}", p.display()));
                continue;
            }
        };
        match scorer.score(&case).and_then(|s| check_case(&case, &s)) {
            Ok(()) => {}
            Err(e) => fails.push(format!("{} ({}): {e}", p.display(), case.name)),
        }
    }
    fails
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Score fixtures must at least parse and have internally consistent shapes.
    #[test]
    fn score_fixtures_parse() {
        for p in crate::json_files(&crate::fixture_root().join("score")) {
            let c: ScoreCase = serde_json::from_str(&std::fs::read_to_string(&p).unwrap())
                .unwrap_or_else(|e| panic!("{}: {e}", p.display()));
            for m in &c.modules {
                detomate_proto::validate_decl(&m.decl)
                    .unwrap_or_else(|e| panic!("{}: {e}", c.name));
                detomate_proto::validate_output(&m.decl, &m.out)
                    .unwrap_or_else(|e| panic!("{}: {e}", c.name));
            }
        }
    }
}
