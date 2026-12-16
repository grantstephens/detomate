//! SCAFFOLD: replaced by the module's owner. Rules: docs/contracts/modules.md.

use detomate_core::Module;
use detomate_proto::{Feed, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion, Silence, Stage};

use crate::util;

pub struct TlsUaCoherence {
    decl: ModuleDecl,
}

impl TlsUaCoherence {
    pub fn new() -> Self {
        Self { decl: util::decl("tls_ua_coherence", Stage::Passive, &[], &[Feed::Bot], Silence::Ignore, 0.4, 0.5) }
    }
}

impl Default for TlsUaCoherence {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for TlsUaCoherence {
    fn decl(&self) -> &ModuleDecl {
        &self.decl
    }

    fn run(&self, _input: &ModuleInput) -> ModuleOutput {
        ModuleOutput::no_opinion(NoOpinion::Neutral)
    }
}
