//! Gates that can be declared in the config file. Anything cleverer (SMS, e-mail, captcha) is a
//! custom `detomate_core::Gate` handed to `app::build` by an embedding program.

use detomate_core::{Gate, GateAction, GateCost, GateRequest, GateSet};
use serde::{Deserialize, Serialize};

use crate::config::ConfigError;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GateKind {
    /// Lets everyone who reaches the gate in. For record mode and demos only: with every module
    /// in record mode nobody scores low, so without this nobody would get through.
    Allow,
    /// Sends the client to `url` with a signed `detomate_token` appended.
    Redirect,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CostCfg {
    Free,
    Low,
    Medium,
    High,
}

impl From<CostCfg> for GateCost {
    fn from(c: CostCfg) -> Self {
        match c {
            CostCfg::Free => GateCost::Free,
            CostCfg::Low => GateCost::Low,
            CostCfg::Medium => GateCost::Medium,
            CostCfg::High => GateCost::High,
        }
    }
}

/// One `[[gates]]` entry.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GateCfg {
    pub kind: GateKind,
    /// Required for `redirect`; an `http(s)` URL.
    #[serde(default)]
    pub url: Option<String>,
    /// Default `free`.
    #[serde(default)]
    pub cost: Option<CostCfg>,
    /// Whether the gate has a route that needs no vision. Default `true` for `allow`, `false` for `redirect`.
    #[serde(default)]
    pub non_visual: Option<bool>,
}

struct Configured {
    name: &'static str,
    cost: GateCost,
    non_visual: bool,
    action: GateAction,
    url: Option<String>,
}

impl Gate for Configured {
    fn name(&self) -> &str {
        self.name
    }

    fn cost(&self) -> GateCost {
        self.cost
    }

    fn non_visual(&self) -> bool {
        self.non_visual
    }

    fn handle(&self, _req: &GateRequest) -> GateAction {
        match &self.url {
            Some(url) => GateAction::Redirect(url.clone()),
            None => {
                self.action.clone()
            }
        }
    }
}

/// Build the gate set; empty config yields the refuse-only default.
pub fn build_gates(cfgs: &[GateCfg]) -> Result<GateSet, ConfigError> {
    let mut gates: Vec<Box<dyn Gate>> = Vec::new();
    for g in cfgs {
        let cost = g.cost.unwrap_or(CostCfg::Free).into();
        gates.push(Box::new(match g.kind {
            GateKind::Allow => Configured {
                name: "allow",
                cost,
                non_visual: g.non_visual.unwrap_or(true),
                action: GateAction::Allow,
                url: None,
            },
            GateKind::Redirect => {
                let url = g
                    .url
                    .clone()
                    .filter(|u| u.starts_with("https://") || u.starts_with("http://"))
                    .ok_or_else(|| {
                        ConfigError::Invalid("a redirect gate needs an http(s) `url`".into())
                    })?;
                Configured {
                    name: "redirect",
                    cost,
                    non_visual: g.non_visual.unwrap_or(false),
                    action: GateAction::Refuse,
                    url: Some(url),
                }
            }
        }));
    }
    Ok(GateSet::new(gates))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg(kind: GateKind, url: Option<&str>) -> GateCfg {
        GateCfg {
            kind,
            url: url.map(Into::into),
            cost: None,
            non_visual: None,
        }
    }

    #[test]
    fn empty_is_the_refuse_default_and_redirect_needs_an_http_url() {
        assert_eq!(build_gates(&[]).unwrap().configured().len(), 0);
        for bad in [
            None,
            Some("javascript:alert(1)"),
            Some("/relative"),
            Some(""),
        ] {
            assert!(
                build_gates(&[cfg(GateKind::Redirect, bad)]).is_err(),
                "{bad:?}"
            );
        }
        let set = build_gates(&[cfg(GateKind::Redirect, Some("https://gate.example/x"))]).unwrap();
        assert_eq!(set.configured().len(), 1);
        assert!(!set.configured()[0].non_visual());
    }
}
