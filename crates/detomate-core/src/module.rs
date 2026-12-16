//! The native in-process module interface and its registry.

use std::collections::BTreeSet;

use detomate_proto::{ModuleDecl, ModuleInput, ModuleOutput, Need, ValidationError, validate_decl};

/// A signal module compiled into the process.
pub trait Module: Send + Sync {
    /// The module's self-description. Must be stable for the process lifetime.
    fn decl(&self) -> &ModuleDecl;
    /// Compute evidence for one page load. The core validates the result.
    fn run(&self, input: &ModuleInput) -> ModuleOutput;
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RegistryError {
    #[error("module `{name}`: {source}")]
    Invalid {
        name: String,
        source: ValidationError,
    },
    #[error("duplicate module name `{0}`")]
    Duplicate(String),
}

/// Modules in declaration order, validated and unique by name.
pub(crate) fn register(modules: &[Box<dyn Module>]) -> Result<(), RegistryError> {
    let mut seen = BTreeSet::new();
    for m in modules {
        let d = m.decl();
        validate_decl(d).map_err(|source| RegistryError::Invalid {
            name: d.n.clone(),
            source,
        })?;
        if !seen.insert(d.n.as_str()) {
            return Err(RegistryError::Duplicate(d.n.clone()));
        }
    }
    Ok(())
}

pub(crate) fn need_label(n: Need) -> &'static str {
    match n {
        Need::ClientScript => "client script",
        Need::UdpEndpoint => "a UDP endpoint",
        Need::EdgeHeaders => "edge headers",
        Need::DirectSocket => "a direct socket",
    }
}
