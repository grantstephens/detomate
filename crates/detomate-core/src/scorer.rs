//! The scorer: a pure implementation of `docs/contracts/scoring.md`.
//!
//! Everything is computed in `f64` and rounded to `f32` only in the returned [`Scores`].

use detomate_proto::{
    Direction, Feed, MAX_CAP, Mode, ModuleDecl, ModuleOutput, NoOpinion, PROTO_VERSION, Reason,
    Scores, Silence, Stage,
};
use serde::{Deserialize, Serialize};

/// Verdict version carried by every output. Bump when any scoring constant
/// (default `k`, `b0`, the silence factors, `MAX_CAP`, the formula) changes.
/// "2": human-direction evidence counts only from human-credit modules.
pub const VERDICT_VERSION: &str = "2";

/// Appended to the `why` of a human-direction item that earned no credit.
pub const NO_CREDIT_NOTE: &str = " (no credit: not a human-credit module)";

/// Proxy-context constants.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Params {
    pub k: f64,
    pub b0: f64,
}

impl Default for Params {
    fn default() -> Self {
        Self { k: 0.5, b0: 0.5 }
    }
}

/// One module's contribution to a score: its decl, owner config and validated output.
#[derive(Clone, Copy, Debug)]
pub struct ScoreInput<'a> {
    pub decl: &'a ModuleDecl,
    pub mode: Mode,
    pub w: Option<f32>,
    pub cap: Option<f32>,
    /// Whether this module's human-direction evidence lowers the score (`Config::human_credit`).
    pub human_credit: bool,
    pub out: &'a ModuleOutput,
}

pub fn sigma(x: f64) -> f64 {
    1.0 / (1.0 + (-x).exp())
}

pub fn logit(p: f64) -> f64 {
    (p / (1.0 - p)).ln()
}

fn silence_factor(s: Silence) -> f64 {
    match s {
        Silence::Ignore => 0.0,
        Silence::Mild => 0.5,
        Silence::Strong => 1.0,
    }
}

/// Score validated module outputs. Inputs must be in module declaration order.
pub fn score<'a>(
    stage: Stage,
    params: Params,
    inputs: impl IntoIterator<Item = ScoreInput<'a>>,
) -> Scores {
    let (mut l_bot, mut l_proxy) = (0.0f64, 0.0f64);
    let mut reasons = Vec::new();
    for m in inputs {
        let w = f64::from(m.w.unwrap_or(m.decl.w));
        let cap = f64::from(m.cap.unwrap_or(m.decl.cap).min(MAX_CAP));
        let counts = m.mode == Mode::On;
        let mut add = |feed: Feed, eff: f64| match feed {
            Feed::Bot => l_bot += eff,
            Feed::Proxy => l_proxy += eff,
        };
        for e in &m.out.ev {
            let mag = (f64::from(e.str).clamp(0.0, 1.0) * w).min(cap);
            let credited = e.dir == Direction::Bot || m.human_credit;
            let c = if e.dir == Direction::Bot { mag } else { -mag };
            let eff = if counts && credited { c } else { 0.0 };
            add(e.feed, eff);
            let why = if credited {
                e.why.clone()
            } else {
                format!("{}{NO_CREDIT_NOTE}", e.why)
            };
            reasons.push(Reason {
                m: m.decl.n.clone(),
                feed: e.feed,
                dir: e.dir,
                mode: m.mode,
                str: e.str,
                eff: eff as f32,
                why,
                hard: e.hard,
                val: (m.mode == Mode::Record).then(|| e.val.clone()),
            });
        }
        if m.out.no == Some(NoOpinion::NoAnswer) {
            let f = silence_factor(m.decl.silence);
            let eff = if counts { f * w.min(cap) } else { 0.0 };
            let feed = m.decl.feeds[0];
            add(feed, eff);
            reasons.push(Reason {
                m: m.decl.n.clone(),
                feed,
                dir: Direction::Bot,
                mode: m.mode,
                str: f as f32,
                eff: eff as f32,
                why: "no answer".into(),
                hard: false,
                val: None,
            });
        }
    }
    let gate = sigma(l_bot - params.b0);
    let l_auto = l_bot + params.k * l_proxy.max(0.0) * gate;
    Scores {
        v: PROTO_VERSION,
        ver: VERDICT_VERSION.into(),
        stage,
        bot: sigma(l_bot) as f32,
        proxy: sigma(l_proxy) as f32,
        auto: sigma(l_auto) as f32,
        reasons,
    }
}
