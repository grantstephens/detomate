//! The staged funnel: what to do with a client given its running scores.

use detomate_proto::{Scores, Stage};

use crate::{
    config::Config,
    gate::{GateCost, GateSet},
};

/// How much to trust a client that was let through.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trust {
    Full,
    /// The client could not be fully measured (no client script).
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

/// Thresholds and reach rules, copied from the [`Config`].
#[derive(Clone, Copy, Debug)]
pub struct Funnel {
    low: f32,
    /// The pass line from the probe stage on (`low` plus the probe margin).
    probe_low: f32,
    high: f32,
    block: Option<f32>,
    min_stage_to_skip: Stage,
}

impl Funnel {
    pub fn new(config: &Config) -> Self {
        Self {
            low: config.low(),
            probe_low: config.probe_low(),
            high: config.high(),
            block: config.block,
            min_stage_to_skip: config.min_stage_to_skip_to_gate,
        }
    }

    /// Decide for a client whose scores were computed at `stage`. A client passes below `low`
    /// at the passive stage and below `low + probe_margin` from the probe stage on. The decision
    /// only ever moves forward: `Probe` is never returned after the passive
    /// stage and `Heavy` only after the probe stage.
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
        // A client that paid the probe and still looks clean cannot score under `low`, so
        // from the probe stage on the pass line is `low + probe_margin`.
        let low = if stage >= Stage::Probe {
            self.probe_low
        } else {
            self.low
        };
        if strong && self.block.is_some_and(|b| s >= b) {
            return Decision::Block;
        }
        if s < low {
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
        let early = |stage_next: Decision| {
            if s < self.high {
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
