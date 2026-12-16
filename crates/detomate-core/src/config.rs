//! Owner configuration: per-module settings, thresholds, block line.

use std::collections::BTreeMap;

use detomate_proto::{Caps, Mode, Stage};
use serde::{Deserialize, Serialize};

use crate::scorer::Params;

/// Owner setting for one module. A module with no entry runs in [`Mode::Record`].
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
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
    /// New signals ship record-only until measured on real traffic.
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
            Preset::Relaxed => (0.45, 0.90),
            Preset::Balanced => (0.40, 0.80),
            Preset::Strict => (0.35, 0.70),
        }
    }

    pub const ALL: [Preset; 3] = [Preset::Relaxed, Preset::Balanced, Preset::Strict];
}

/// The single dial: a preset word or explicit numbers.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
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

/// Default for [`Config::probe_margin`]. A clean client after the probe projects at about 0.415
/// (home phone and desktop, 0.427 for the strictest desktop load) against a `low` of 0.35 to 0.45,
/// so 0.07 puts the pass line at 0.42, 0.47 and 0.52 for strict, balanced and relaxed.
pub const DEFAULT_PROBE_MARGIN: f32 = 0.07;

/// Engine and funnel configuration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Per-module settings by module name.
    pub modules: BTreeMap<String, ModuleCfg>,
    /// Proxy-context constants (`k`, `b0`).
    pub proxy: Params,
    /// Thresholds on the automation score.
    pub threshold: Threshold,
    /// How far above `low` a client may score once it has paid the probe and still be let in.
    /// Evidence that a client looks human is small by design, so a clean client cannot get
    /// under `low` itself; this margin is the room between "clean after the probe" and `low`.
    /// Applies from [`Stage::Probe`] on; the passive stage uses `low` as is.
    pub probe_margin: f32,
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
            probe_margin: DEFAULT_PROBE_MARGIN,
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
    #[error(
        "probe margin must be finite and not negative, and `low + margin` must stay below `high` (got margin={margin}, low={low}, high={high})"
    )]
    ProbeMargin { margin: f32, low: f32, high: f32 },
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

    /// The pass line from [`Stage::Probe`] on: `low + probe_margin`.
    pub fn probe_low(&self) -> f32 {
        self.low() + self.probe_margin
    }

    /// Mode for a module; modules not in the config are record-only.
    pub fn mode_of(&self, name: &str) -> Mode {
        self.modules.get(name).map_or(Mode::Record, |m| m.mode)
    }

    pub fn check(&self) -> Result<(), ConfigError> {
        let (low, high) = (self.low(), self.high());
        // `low < 0.5` is what makes an unknown client (score 0.5) leave stage 1 for a probe.
        if !(low > 0.0 && low < 0.5 && high > low && high < 1.0) {
            return Err(ConfigError::Threshold { low, high });
        }
        if !(self.probe_margin.is_finite() && self.probe_margin >= 0.0 && self.probe_low() < high) {
            return Err(ConfigError::ProbeMargin {
                margin: self.probe_margin,
                low,
                high,
            });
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
