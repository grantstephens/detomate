//! Core output: three scores with reasons.

use rmpv::Value;
use serde::{Deserialize, Serialize};

use crate::module::{Direction, Feed, Mode, Stage};

/// One line of the reasons list.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reason {
    /// Module name.
    pub m: String,
    pub feed: Feed,
    pub dir: Direction,
    pub mode: Mode,
    /// Module's raw confidence, 0.0 to 1.0.
    pub str: f32,
    /// Effective signed contribution in nats. Zero in record mode.
    pub eff: f32,
    pub why: String,
    /// The item's [`Evidence::hard`](crate::module::Evidence::hard) flag.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hard: bool,
    /// Raw measured value. Present for record mode only; never persisted by the library.
    #[serde(default)]
    pub val: Option<Value>,
}

/// The three scores, each 0 to 1, with the signals that moved them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scores {
    pub v: u8,
    /// Verdict version: identifies the scoring constants and module set.
    pub ver: String,
    pub stage: Stage,
    pub bot: f32,
    pub proxy: f32,
    pub auto: f32,
    pub reasons: Vec<Reason>,
}
