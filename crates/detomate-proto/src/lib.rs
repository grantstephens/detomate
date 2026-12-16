//! Wire types shared by the Detomate core, native modules, WASM modules and wrappers.
//!
//! Everything crosses the module boundary as one MessagePack **map** with short,
//! fixed field names (see [`codec`]). Unknown fields are ignored on decode so the
//! format can grow; every top-level message carries `v`, the protocol version.
//!
//! Normative scoring semantics live in `docs/contracts/scoring.md`.

pub mod codec;
pub mod module;
pub mod scores;
pub mod signals;
pub mod validate;

pub use rmpv::Value;

pub use codec::{CodecError, decode, encode};
pub use module::{
    Direction, Evidence, Feed, Mode, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion,
    Silence, Stage,
};
pub use scores::{Reason, Scores};
pub use signals::{AsnClass, Caps, Fetch, FetchKind, Hidden, NetMode, Signals};
pub use validate::{ValidationError, validate_decl, validate_output};

/// Current protocol version. Bump on any breaking change to a message.
pub const PROTO_VERSION: u8 = 1;

/// Largest accepted encoded module input.
pub const MAX_INPUT_BYTES: usize = 64 * 1024;
/// Largest accepted encoded module output.
pub const MAX_OUTPUT_BYTES: usize = 8 * 1024;
/// Most evidence items one module may return from one call: one per feed.
/// Together with the one-item-per-feed rule this makes `cap` a per-module,
/// per-score bound, not just a per-item one.
pub const MAX_EVIDENCE: usize = 2;
/// Longest reason text, in characters.
pub const MAX_REASON_CHARS: usize = 200;
/// Hard ceiling on any module's per-item cap, in nats. Config cannot exceed it.
pub const MAX_CAP: f32 = 1.5;
