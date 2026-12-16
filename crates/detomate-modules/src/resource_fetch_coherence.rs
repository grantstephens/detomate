//! SCAFFOLD: replaced by the module's owner. Rules: docs/contracts/modules.md.

use detomate_core::Module;
use detomate_proto::{Feed, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion, Silence, Stage};

use crate::util;

pub struct ResourceFetchCoherence {
    decl: ModuleDecl,
}

impl ResourceFetchCoherence {
    pub fn new() -> Self {
        Self { decl: util::decl("resource_fetch_coherence", Stage::Probe, &[], &[Feed::Bot], Silence::Ignore, 0.4, 0.5) }
    }
}

impl Default for ResourceFetchCoherence {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for ResourceFetchCoherence {
    fn decl(&self) -> &ModuleDecl {
        &self.decl
    }

    fn run(&self, _input: &ModuleInput) -> ModuleOutput {
        ModuleOutput::no_opinion(NoOpinion::Neutral)
    }
}
