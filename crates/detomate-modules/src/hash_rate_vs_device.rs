//! SCAFFOLD: replaced by the module's owner. Rules: docs/contracts/modules.md.

use detomate_core::Module;
use detomate_proto::{Feed, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion, Silence, Stage};

use crate::util;

pub struct HashRateVsDevice {
    decl: ModuleDecl,
}

impl HashRateVsDevice {
    pub fn new() -> Self {
        Self { decl: util::decl("hash_rate_vs_device", Stage::Probe, &[Need::ClientScript], &[Feed::Bot], Silence::Mild, 0.6, 0.6) }
    }
}

impl Default for HashRateVsDevice {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for HashRateVsDevice {
    fn decl(&self) -> &ModuleDecl {
        &self.decl
    }

    fn run(&self, _input: &ModuleInput) -> ModuleOutput {
        ModuleOutput::no_opinion(NoOpinion::Neutral)
    }
}
