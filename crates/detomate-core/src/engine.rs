//! The engine: runs modules for one page load and scores the results.

use std::{
    collections::BTreeMap,
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

use detomate_proto::{
    Caps, Mode, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion, Scores, Signals, Silence,
    Stage, Value, validate_output,
};

use crate::{
    config::{Config, ConfigError},
    module::{Module, RegistryError, register},
    scorer::{ScoreInput, score},
};

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum EngineError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error(transparent)]
    Registry(#[from] RegistryError),
}

/// Result of one evaluation.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub scores: Scores,
    /// A module in `On` mode with `Silence::Strong` got no answer: strong evidence on its own,
    /// which is what a block needs.
    pub strong: bool,
}

pub struct Engine {
    config: Config,
    modules: Vec<Box<dyn Module>>,
    rejected: AtomicU64,
}

/// Whether the capabilities cover a need.
pub(crate) fn met(need: Need, caps: &Caps) -> bool {
    match need {
        Need::ClientScript => caps.script,
        Need::UdpEndpoint => caps.udp,
        Need::EdgeHeaders => caps.edge,
        Need::DirectSocket => caps.direct,
    }
}

impl Engine {
    /// Validates the config and every module declaration; names must be unique.
    pub fn new(config: Config, modules: Vec<Box<dyn Module>>) -> Result<Self, EngineError> {
        config.check()?;
        register(&modules)?;
        Ok(Self {
            config,
            modules,
            rejected: AtomicU64::new(0),
        })
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Declarations in run order.
    pub fn decls(&self) -> impl Iterator<Item = &ModuleDecl> {
        self.modules.iter().map(|m| m.decl())
    }

    /// Module outputs dropped as malformed since startup.
    pub fn rejected(&self) -> u64 {
        self.rejected.load(Relaxed)
    }

    /// Modules (not switched off) whose needs `caps` does not meet, with the unmet needs.
    pub fn self_disabled(&self, caps: &Caps) -> Vec<(&ModuleDecl, Vec<Need>)> {
        self.decls()
            .filter(|d| self.config.mode_of(&d.n) != Mode::Off)
            .filter_map(|d| {
                let unmet: Vec<Need> = d.needs.iter().copied().filter(|n| !met(*n, caps)).collect();
                (!unmet.is_empty()).then_some((d, unmet))
            })
            .collect()
    }

    /// Run every module that is on or recording, is due at `stage` and has its needs met,
    /// then score. `client` holds each module's client-reported payload by module name.
    /// A malformed module result is dropped and counted, with no effect on the scores.
    pub fn evaluate(
        &self,
        stage: Stage,
        now_ms: u64,
        sig: &Signals,
        client: &BTreeMap<String, Value>,
    ) -> Outcome {
        let mut input = ModuleInput::new(stage, now_ms, sig.clone());
        let mut ran: Vec<(&ModuleDecl, Mode, ModuleOutput)> = Vec::new();
        for m in &self.modules {
            let d = m.decl();
            let mode = self.config.mode_of(&d.n);
            if mode == Mode::Off || d.stage > stage || !d.needs.iter().all(|n| met(*n, &sig.caps)) {
                continue;
            }
            input.cli = client.get(&d.n).cloned();
            let out = m.run(&input);
            if validate_output(d, &out).is_err() {
                self.rejected.fetch_add(1, Relaxed);
                continue;
            }
            ran.push((d, mode, out));
        }
        let strong = ran.iter().any(|(d, mode, out)| {
            *mode == Mode::On && d.silence == Silence::Strong && out.no == Some(NoOpinion::NoAnswer)
        });
        let inputs = ran.iter().map(|(d, mode, out)| {
            let cfg = self.config.modules.get(&d.n);
            ScoreInput {
                decl: d,
                mode: *mode,
                w: cfg.and_then(|c| c.w),
                cap: cfg.and_then(|c| c.cap),
                human_credit: self.config.human_credit(&d.n),
                out,
            }
        });
        Outcome {
            scores: score(stage, self.config.proxy, inputs),
            strong,
        }
    }
}
