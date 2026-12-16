//! Startup report: what the owner should know before going live.

use std::fmt;

use detomate_proto::Mode;

use crate::{
    engine::Engine,
    gate::{GateCost, GateSet},
    module::need_label,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Report {
    pub warnings: Vec<String>,
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.warnings.is_empty() {
            return writeln!(f, "detomate: no warnings");
        }
        for w in &self.warnings {
            writeln!(f, "detomate: {w}")?;
        }
        Ok(())
    }
}

/// Lists, for the deployment capabilities in `Config::caps`: self-disabled modules and why,
/// record-only modules, configured gates without a non-visual route, a configuration that
/// leaves no-script clients only expensive gates, and config entries naming unknown modules.
pub fn startup_report(engine: &Engine, gates: &GateSet) -> Report {
    let cfg = engine.config();
    let mut warnings = Vec::new();

    for (d, unmet) in engine.self_disabled(&cfg.caps) {
        let needs: Vec<_> = unmet.into_iter().map(need_label).collect();
        warnings.push(format!(
            "module `{}` turned itself off: this deployment lacks {}",
            d.n,
            needs.join(", ")
        ));
    }
    for d in engine.decls() {
        if cfg.mode_of(&d.n) == Mode::Record {
            warnings.push(format!(
                "module `{}` is record-only: it runs but carries no weight",
                d.n
            ));
        }
    }
    for name in cfg.modules.keys() {
        if !engine.decls().any(|d| d.n == *name) {
            warnings.push(format!("config names unknown module `{name}`"));
        }
    }
    let configured = gates.configured();
    for g in configured {
        if !g.non_visual() {
            warnings.push(format!("gate `{}` has no non-visual route", g.name()));
        }
    }
    if !configured.is_empty() && configured.iter().all(|g| g.cost() >= GateCost::Medium) {
        warnings.push(
            "only medium or high cost gates are configured: clients without script cannot do \
             proof of work first, so they go straight to an expensive gate"
                .into(),
        );
    }
    Report { warnings }
}
