//! SCAFFOLD: replaced by the module's owner. Rules: docs/contracts/modules.md.

use detomate_core::Module;
use detomate_proto::{Feed, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion, Silence, Stage};

use crate::util;

pub struct AsnGeoRdns {
    decl: ModuleDecl,
}

impl AsnGeoRdns {
    pub fn new() -> Self {
        Self { decl: util::decl("asn_geo_rdns", Stage::Passive, &[], &[Feed::Proxy, Feed::Bot], Silence::Ignore, 0.6, 0.6) }
    }
}

impl Default for AsnGeoRdns {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for AsnGeoRdns {
    fn decl(&self) -> &ModuleDecl {
        &self.decl
    }

    fn run(&self, _input: &ModuleInput) -> ModuleOutput {
        ModuleOutput::no_opinion(NoOpinion::Neutral)
    }
}
