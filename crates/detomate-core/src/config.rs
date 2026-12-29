//! Owner configuration: per-module settings, thresholds, block line.

use std::collections::BTreeMap;

use detomate_proto::{Caps, Mode, Stage};
use serde::{Deserialize, Serialize};

use crate::scorer::Params;

/// Owner setting for one module. A module with no entry runs as [`Config::mode_of`] says.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleCfg {
    pub mode: Mode,
    /// Weight override. `None` keeps the module's declared weight.
    #[serde(default)]
    pub w: Option<f32>,
    /// Per-item cap override in nats, clamped to `MAX_CAP` by the scorer. `None` keeps the declared cap.
    #[serde(default)]
    pub cap: Option<f32>,
}

impl Default for ModuleCfg {
    /// Record-only, as for a module that is not in [`DEFAULT_ON_MODULES`].
    fn default() -> Self {
        Self {
            mode: Mode::Record,
            w: None,
            cap: None,
        }
    }
}

/// Threshold preset. Presets move only the thresholds, never module settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Preset {
    Relaxed,
    Balanced,
    Strict,
}

impl Preset {
    /// `(low, high)` thresholds on the automation score.
    pub const fn thresholds(self) -> (f32, f32) {
        match self {
            Preset::Relaxed => (0.45, 0.75),
            Preset::Balanced => (0.40, 0.64),
            Preset::Strict => (0.35, 0.57),
        }
    }

    pub const ALL: [Preset; 3] = [Preset::Relaxed, Preset::Balanced, Preset::Strict];
}

/// The single dial: a preset word or explicit numbers.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Threshold {
    Preset(Preset),
    Explicit { low: f32, high: f32 },
}

impl Threshold {
    pub fn low(self) -> f32 {
        match self {
            Threshold::Preset(p) => p.thresholds().0,
            Threshold::Explicit { low, .. } => low,
        }
    }

    pub fn high(self) -> f32 {
        match self {
            Threshold::Preset(p) => p.thresholds().1,
            Threshold::Explicit { high, .. } => high,
        }
    }
}

/// Modules that count toward the score without a config entry: those whose evidence held up on real
/// traffic. Every other module, new ones included, is record-only until it is measured.
pub const DEFAULT_ON_MODULES: [&str; 11] = [
    "asn_geo_rdns",
    "tls_ua_coherence",
    "resource_fetch_coherence",
    "hash_rate_vs_device",
    "clock_tz_consistency",
    "hidden_url_timing",
    "heavy_rate_vs_device",
    "hardware_probes",
    "render_consistency",
    "gl_signature",
    "latency_probe",
];

/// Default for [`Config::probe_pass_bot_nats`]: from the probe stage on, a client passes when the
/// positive bot evidence against it sums to no more than this. A real browser that paid the probe
/// and tripped nothing sits at 0; 0.15 nats leaves room for one faint tell (a 0.2 strength item
/// at weight 0.6 is 0.12) and stays far below the 0.24 nats of a lone known-tool user agent.
pub const DEFAULT_PROBE_PASS_BOT_NATS: f32 = 0.15;

/// Default for [`Config::passive_refuse_min_modules`].
pub const DEFAULT_PASSIVE_REFUSE_MIN_MODULES: u32 = 2;

/// Default for [`Config::human_credit_modules`]: only facts that are costly to fake (a mobile GPU
/// and ARM floating point behind a phone user agent) lower the bot score.
pub const DEFAULT_HUMAN_CREDIT_MODULES: [&str; 1] = ["hardware_probes"];

/// Engine and funnel configuration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Per-module settings by module name.
    pub modules: BTreeMap<String, ModuleCfg>,
    /// Proxy-context constants (`k`, `b0`).
    pub proxy: Params,
    /// Thresholds on the automation score.
    pub threshold: Threshold,
    /// From [`Stage::Probe`] on, a client passes when the sum of the positive bot-feed evidence
    /// against it (`L_bot_pos`, nats) is at most this. The passive stage keeps the `low` line.
    pub probe_pass_bot_nats: f32,
    /// At [`Stage::Passive`], a score at or above `high` refuses only when at least this many
    /// distinct modules contributed positive bot evidence (a known-tool user agent counts as
    /// its own extra module); otherwise the visitor is challenged. 0 and 1 mean no corroboration.
    pub passive_refuse_min_modules: u32,
    /// Modules whose human-direction evidence lowers the score. For every other module the
    /// human-direction items stay in the reasons with `eff = 0`: a bot driving a real browser
    /// passes the same checks a person does, so passing them proves nothing.
    pub human_credit_modules: Vec<String>,
    /// A client that can run script is gated or blocked only at a score of `high` or more; below
    /// it, a client that does not pass goes on up the funnel and passes with low trust after the
    /// heavy stage. When this is also set, some bot-feed reason with `eff > 0` must be `hard`
    /// too. Off by default: the threshold decides.
    pub refuse_needs_hard: bool,
    /// Optional block line above `high`. Blocks only with strong evidence on its own.
    pub block: Option<f32>,
    /// Earliest stage from which a client may skip straight to a cheap gate.
    /// The default keeps passive signals alone from skipping to a gate.
    pub min_stage_to_skip_to_gate: Stage,
    /// What this deployment provides; used by the startup report only.
    /// Per request, `Signals::caps` decides which modules run.
    pub caps: Caps,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            modules: BTreeMap::new(),
            proxy: Params::default(),
            threshold: Threshold::Preset(Preset::Balanced),
            probe_pass_bot_nats: DEFAULT_PROBE_PASS_BOT_NATS,
            passive_refuse_min_modules: DEFAULT_PASSIVE_REFUSE_MIN_MODULES,
            human_credit_modules: DEFAULT_HUMAN_CREDIT_MODULES.map(String::from).into(),
            refuse_needs_hard: false,
            block: None,
            min_stage_to_skip_to_gate: Stage::Probe,
            caps: Caps::default(),
        }
    }
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum ConfigError {
    #[error(
        "thresholds must satisfy 0 < low < 0.5 and low < high < 1 (got low={low}, high={high})"
    )]
    Threshold { low: f32, high: f32 },
    #[error("probe_pass_bot_nats must be finite and not negative (got {0})")]
    ProbePass(f32),
    #[error("block line must be finite, at least `high` and at most 1 (got {0})")]
    Block(f32),
    #[error("proxy constants k and b0 must be finite and k must not be negative")]
    Proxy,
    #[error("module `{0}`: weight and cap must be finite and not negative")]
    Module(String),
}

impl Config {
    pub fn low(&self) -> f32 {
        self.threshold.low()
    }

    pub fn high(&self) -> f32 {
        self.threshold.high()
    }

    /// Whether human-direction evidence from this module lowers the score.
    pub fn human_credit(&self, name: &str) -> bool {
        self.human_credit_modules.iter().any(|m| m == name)
    }

    /// Mode for a module: its config entry, else on for [`DEFAULT_ON_MODULES`] and record-only for
    /// the rest.
    pub fn mode_of(&self, name: &str) -> Mode {
        match self.modules.get(name) {
            Some(m) => m.mode,
            None if DEFAULT_ON_MODULES.contains(&name) => Mode::On,
            None => Mode::Record,
        }
    }

    pub fn check(&self) -> Result<(), ConfigError> {
        let (low, high) = (self.low(), self.high());
        // `low < 0.5` is what makes an unknown client (score 0.5) leave stage 1 for a probe.
        if !(low > 0.0 && low < 0.5 && high > low && high < 1.0) {
            return Err(ConfigError::Threshold { low, high });
        }
        if !(self.probe_pass_bot_nats.is_finite() && self.probe_pass_bot_nats >= 0.0) {
            return Err(ConfigError::ProbePass(self.probe_pass_bot_nats));
        }
        if let Some(b) = self.block
            && !(b.is_finite() && b >= high && b <= 1.0)
        {
            return Err(ConfigError::Block(b));
        }
        if !(self.proxy.k.is_finite() && self.proxy.b0.is_finite() && self.proxy.k >= 0.0) {
            return Err(ConfigError::Proxy);
        }
        let ok = |x: Option<f32>| x.is_none_or(|x| x.is_finite() && x >= 0.0);
        for (name, m) in &self.modules {
            if !ok(m.w) || !ok(m.cap) {
                return Err(ConfigError::Module(name.clone()));
            }
        }
        Ok(())
    }
}
