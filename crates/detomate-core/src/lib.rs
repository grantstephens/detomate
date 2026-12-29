//! The Detomate engine: run signal modules, score them per `docs/contracts/scoring.md`,
//! walk the staged funnel and hand off to a gate. Stores nothing about visitors.

pub mod config;
pub mod engine;
pub mod funnel;
pub mod gate;
pub mod mix;
pub mod module;
pub mod report;
pub mod scorer;

pub use config::{
    Config, ConfigError, DEFAULT_HUMAN_CREDIT_MODULES, DEFAULT_ON_MODULES,
    DEFAULT_PASSIVE_REFUSE_MIN_MODULES, DEFAULT_PROBE_PASS_BOT_NATS, ModuleCfg, Preset, Threshold,
};
pub use engine::{Engine, EngineError, Outcome};
pub use funnel::{Decision, Funnel, TOOL_UA_REASONS, Trust};
pub use gate::{Gate, GateAction, GateCost, GateRequest, GateSet, RefuseGate};
pub use mix::{Exit, MixSnapshot, StageMix};
pub use module::{Module, RegistryError};
pub use report::{Report, startup_report};
pub use scorer::{Params, VERDICT_VERSION};
