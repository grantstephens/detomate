//! Detomate standalone service. Wire protocol: `docs/contracts/service-protocol.md`.

pub mod app;
pub mod asn;
pub mod asn_types;
pub mod config;
pub mod flow;
pub mod gates;
pub mod geo;
pub mod healthcheck;
pub mod observe;
pub mod payload;
pub mod prefixes;
pub mod record;
pub mod replay;
pub mod signals;
pub mod storage;
pub mod turnstile;
