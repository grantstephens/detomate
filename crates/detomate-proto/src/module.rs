//! Module declaration, input and output messages.

use rmpv::Value;
use serde::{Deserialize, Serialize};

use crate::{PROTO_VERSION, signals::Signals};

/// Which score a piece of evidence feeds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Feed {
    Bot,
    Proxy,
}

/// Which way a piece of evidence points.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Toward automated / proxied.
    Bot,
    /// Toward a normal human client / direct connection.
    Human,
}

/// What a module needs in order to run. An unmet need turns the module off
/// quietly, with the reason recorded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Need {
    ClientScript,
    UdpEndpoint,
    EdgeHeaders,
    DirectSocket,
}

/// What it means when a module asked and got nothing back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Silence {
    Ignore,
    Mild,
    Strong,
}

/// Per-module owner setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Off,
    /// Runs and appears in reasons, carries zero weight.
    Record,
    On,
}

/// Funnel stage. A module declares the earliest stage it can run in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Passive,
    Probe,
    Heavy,
}

/// A module's self-description. Loaded once at startup.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModuleDecl {
    pub v: u8,
    /// Unique name, `[a-z0-9_]{1,64}`.
    pub n: String,
    /// Module's own version string.
    pub ver: String,
    #[serde(default)]
    pub needs: Vec<Need>,
    /// Scores this module may feed. The first entry is the primary feed
    /// (where silence evidence lands).
    pub feeds: Vec<Feed>,
    pub silence: Silence,
    /// Earliest stage in which the module runs.
    pub stage: Stage,
    /// Default weight: multiplies the raw `str` of each evidence item (nats at str = 1).
    pub w: f32,
    /// Default per-item cap in nats.
    pub cap: f32,
}

/// What the core hands a module for one page load.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModuleInput {
    pub v: u8,
    pub stage: Stage,
    /// Server wall clock, unix milliseconds.
    pub now_ms: u64,
    /// Server-observed facts. Absent fields are `None`.
    pub sig: Signals,
    /// This module's client-reported payload, if the client reported one.
    /// `None` means the client did not report (see [`Evidence`] / [`NoOpinion`]).
    #[serde(default)]
    pub cli: Option<Value>,
}

impl ModuleInput {
    pub fn new(stage: Stage, now_ms: u64, sig: Signals) -> Self {
        Self {
            v: PROTO_VERSION,
            stage,
            now_ms,
            sig,
            cli: None,
        }
    }
}

/// Why a module has no evidence to give.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NoOpinion {
    /// The module could not ask (no UDP endpoint, no script). Always ignored.
    CouldNotAsk,
    /// The module asked and got nothing. Follows `ModuleDecl::silence`.
    NoAnswer,
    /// Nothing notable. Ignored; not the same as "looks human".
    Neutral,
}

/// One piece of evidence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Evidence {
    /// What was measured.
    pub val: Value,
    pub dir: Direction,
    pub feed: Feed,
    /// The module's own confidence, 0.0 to 1.0. The core multiplies by weight
    /// and caps the result.
    pub str: f32,
    /// Short reason text for the reasons list.
    pub why: String,
    /// A real person's unmodified browser cannot produce this. An owner may require such a
    /// finding before anything is refused (`docs/contracts/scoring.md`, "Hard evidence").
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hard: bool,
}

/// A module's result for one call. Exactly one of `ev` (non-empty) or `no` is set.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModuleOutput {
    pub v: u8,
    #[serde(default)]
    pub ev: Vec<Evidence>,
    #[serde(default)]
    pub no: Option<NoOpinion>,
}

impl ModuleOutput {
    pub fn evidence(ev: Vec<Evidence>) -> Self {
        Self {
            v: PROTO_VERSION,
            ev,
            no: None,
        }
    }

    pub fn no_opinion(kind: NoOpinion) -> Self {
        Self {
            v: PROTO_VERSION,
            ev: Vec::new(),
            no: Some(kind),
        }
    }
}
