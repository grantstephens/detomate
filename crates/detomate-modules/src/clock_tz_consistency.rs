//! SCAFFOLD: replaced by the module's owner. Rules: docs/contracts/modules.md.

use detomate_core::Module;
use detomate_proto::{Feed, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion, Silence, Stage};

use crate::util;

pub struct ClockTzConsistency {
    decl: ModuleDecl,
}

impl ClockTzConsistency {
    pub fn new() -> Self {
        Self { decl: util::decl("clock_tz_consistency", Stage::Probe, &[Need::ClientScript], &[Feed::Bot, Feed::Proxy], Silence::Mild, 0.5, 0.5) }
    }
}

impl Default for ClockTzConsistency {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for ClockTzConsistency {
    fn decl(&self) -> &ModuleDecl {
        &self.decl
    }

    fn run(&self, _input: &ModuleInput) -> ModuleOutput {
        ModuleOutput::no_opinion(NoOpinion::Neutral)
    }
}
