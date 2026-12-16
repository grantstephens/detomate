//! Conformance fixtures: fixed inputs and expected outputs.
//!
//! * `conformance/wire/*.json`  - message encode/decode and validation (every wrapper/module author).
//! * `conformance/score/*.json` - scorer behaviour per `docs/contracts/scoring.md` (every scorer).
//! * `conformance/pow/heavy.json` - the `sha256-romix` vector of `docs/contracts/heavy-stage.md`;
//!   checked against an independent reference in `detomate-pow`'s tests (and by any other
//!   implementation of the puzzle, e.g. the wasm build).
//!
//! Set `DETOMATE_BLESS=1` to (re)write the `hex` field of wire fixtures from their `json`.

pub mod score;
pub mod wire;

use std::path::{Path, PathBuf};

/// Root of the fixture tree in this repository.
pub fn fixture_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance")
}

pub(crate) fn json_files(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    v.sort();
    v
}
