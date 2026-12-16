//! SCAFFOLD: replaced by the module's owner. Rules: docs/contracts/modules.md.

use detomate_core::Module;
use detomate_proto::{Feed, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion, Silence, Stage};

use crate::util;

pub struct HiddenUrlTiming {
    decl: ModuleDecl,
}

impl HiddenUrlTiming {
    pub fn new() -> Self {
        Self { decl: util::decl("hidden_url_timing", Stage::Probe, &[], &[Feed::Bot], Silence::Mild, 0.6, 0.6) }
    }
}

impl Default for HiddenUrlTiming {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for HiddenUrlTiming {
    fn decl(&self) -> &ModuleDecl {
        &self.decl
    }

    fn run(&self, _input: &ModuleInput) -> ModuleOutput {
        ModuleOutput::no_opinion(NoOpinion::Neutral)
    }
}
