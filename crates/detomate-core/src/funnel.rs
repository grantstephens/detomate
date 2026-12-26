//! The staged funnel: what to do with a client given its running scores.

use detomate_proto::{Feed, Scores, Stage};

use crate::{
    config::Config,
    gate::{GateCost, GateSet},
};

/// How much to trust a client that was let through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trust {
    Full,
    /// The client could not be fully measured (no client script), or it looks suspect on soft
    /// evidence only and has paid every stage.
    Low,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Pass {
        trust: Trust,
    },
    /// Run stage 2: cheap probe plus small proof of work.
    Probe,
    /// Run stage 3: the heavy puzzle.
    Heavy,
    /// Send to the gate at this index in the [`GateSet`].
    Gate(usize),
    Block,
}

/// The `why` of a bot-direction item that names a known tool in the user agent (a self-declared
/// HTTP library, a headless browser). Such an item is its own corroboration at the passive
/// stage: nobody has to be asked twice about `curl`.
pub const TOOL_UA_REASONS: &[&str] = &["self-declared HTTP library", "headless browser user agent"];

/// Thresholds and reach rules, copied from the [`Config`].
#[derive(Clone, Copy, Debug)]
pub struct Funnel {
    low: f32,
    /// From the probe stage on, pass when the positive bot evidence sums to at most this (nats).
    probe_pass_bot_nats: f64,
    /// Distinct modules with positive bot evidence needed to refuse at the passive stage.
    passive_refuse_min_modules: usize,
    refuse_needs_hard: bool,
    high: f32,
    block: Option<f32>,
    min_stage_to_skip: Stage,
}

/// Sum of the positive effective contributions on the bot feed (`L_bot_pos`, nats).
fn bot_evidence(scores: &Scores) -> f64 {
    scores
        .reasons
        .iter()
        .filter(|r| r.feed == Feed::Bot && r.eff > 0.0)
        .map(|r| f64::from(r.eff))
        .sum()
}

/// How many independent sources put positive evidence on the bot feed: distinct modules, plus
/// one when a known-tool user agent is among the reasons.
fn corroboration(scores: &Scores) -> usize {
    let mut modules: Vec<&str> = Vec::new();
    let mut tool = false;
    for r in scores
        .reasons
        .iter()
        .filter(|r| r.feed == Feed::Bot && r.eff > 0.0)
    {
        if !modules.contains(&r.m.as_str()) {
            modules.push(&r.m);
        }
        tool |= TOOL_UA_REASONS.contains(&r.why.as_str());
    }
    modules.len() + usize::from(tool)
}

impl Funnel {
    pub fn new(config: &Config) -> Self {
        Self {
            low: config.low(),
            probe_pass_bot_nats: f64::from(config.probe_pass_bot_nats),
            passive_refuse_min_modules: config.passive_refuse_min_modules as usize,
            refuse_needs_hard: config.refuse_needs_hard,
            high: config.high(),
            block: config.block,
            min_stage_to_skip: config.min_stage_to_skip_to_gate,
        }
    }

    /// Whether this client may be gated or blocked at all. A client that cannot run script always
    /// may (the owner's explicit no-script policy). Otherwise its score must have reached `high`,
    /// and with `refuse_needs_hard` some `hard` reason must also count against it on the bot feed
    /// (a record-mode item has `eff = 0` and does not).
    pub fn may_refuse(&self, scores: &Scores, script_capable: bool) -> bool {
        !script_capable
            || scores.auto >= self.high
                && (!self.refuse_needs_hard
                    || scores
                        .reasons
                        .iter()
                        .any(|r| r.hard && r.feed == Feed::Bot && r.eff > 0.0))
    }

    /// Decide for a client whose scores were computed at `stage`. A client passes below `low`
    /// at the passive stage, and from the probe stage on when the positive bot evidence against it
    /// is at most `probe_pass_bot_nats`. At the passive stage a score at or above `high` refuses
    /// only with `passive_refuse_min_modules` corroborating modules, else the client is probed.
    /// The decision only ever moves forward: `Probe` is never returned after the passive
    /// stage and `Heavy` only after the probe stage. Where [`Funnel::may_refuse`] is false, a
    /// client that does not pass is probed, then given the heavy puzzle, then passed with
    /// [`Trust::Low`].
    ///
    /// Gate choice is the cheapest reachable gate, first in config order on ties.
    /// A client that cannot run script reaches every gate (no puzzle is possible);
    /// otherwise gates costing `Medium` or more wait for [`Stage::Heavy`] and cheaper
    /// ones for `min_stage_to_skip_to_gate`.
    pub fn decide(
        &self,
        stage: Stage,
        scores: &Scores,
        strong: bool,
        script_capable: bool,
        gates: &GateSet,
    ) -> Decision {
        let s = scores.auto;
        let may_refuse = self.may_refuse(scores, script_capable);
        if may_refuse && strong && self.block.is_some_and(|b| s >= b) {
            return Decision::Block;
        }
        // Evidence that a client looks human is small by design, so a client that paid the probe
        // and looks clean cannot score under `low`: from the probe stage on the question is
        // whether anything accuses it.
        let clean = if stage >= Stage::Probe {
            bot_evidence(scores) <= self.probe_pass_bot_nats
        } else {
            s < self.low
        };
        if clean {
            let trust = if script_capable {
                Trust::Full
            } else {
                Trust::Low
            };
            return Decision::Pass { trust };
        }
        if !script_capable {
            return Decision::Gate(cheapest(gates, |_| true).expect("a gate set is never empty"));
        }
        if !may_refuse {
            return match stage {
                Stage::Passive => Decision::Probe,
                Stage::Probe => Decision::Heavy,
                Stage::Heavy => Decision::Pass { trust: Trust::Low },
            };
        }
        // From here a script-capable client is at or above `high`.
        let early = |stage_next: Decision| {
            if stage == Stage::Passive && corroboration(scores) < self.passive_refuse_min_modules {
                return stage_next;
            }
            let reach = |c: GateCost| self.reachable(stage, c);
            cheapest(gates, reach).map_or(stage_next, Decision::Gate)
        };
        match stage {
            Stage::Passive => early(Decision::Probe),
            Stage::Probe => early(Decision::Heavy),
            Stage::Heavy => Decision::Gate(
                cheapest(gates, |c| self.reachable(stage, c))
                    .expect("every gate is reachable at the heavy stage"),
            ),
        }
    }

    fn reachable(&self, stage: Stage, cost: GateCost) -> bool {
        if cost >= GateCost::Medium {
            stage == Stage::Heavy
        } else {
            stage >= self.min_stage_to_skip
        }
    }
}

fn cheapest(gates: &GateSet, reach: impl Fn(GateCost) -> bool) -> Option<usize> {
    gates
        .costs()
        .filter(|&(_, c)| reach(c))
        .min_by_key(|&(i, c)| (c, i))
        .map(|(i, _)| i)
}
