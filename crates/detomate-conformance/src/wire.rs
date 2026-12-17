//! Wire fixtures.
//!
//! ```json
//! { "name": "...", "kind": "decl|input|output",
//!   "json": { ... },                 // the message, as JSON
//!   "hex":  "81a1...",               // canonical MessagePack (named maps)
//!   "decl": { ... },                 // output only: the declaration to validate against
//!   "error": "UndeclaredFeed" }      // optional: expected ValidationError variant name
//! ```
//! A conforming implementation decodes `hex` to the same message as `json`, and
//! reports `error` (by variant name) when validating, or accepts when `error` is absent.

use std::path::Path;

use detomate_proto::{
    MAX_INPUT_BYTES, MAX_OUTPUT_BYTES, ModuleDecl, ModuleInput, ModuleOutput, decode, encode,
    validate_decl, validate_output,
};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
pub struct WireCase {
    pub name: String,
    pub kind: String,
    pub json: serde_json::Value,
    #[serde(default)]
    pub hex: String,
    #[serde(default)]
    pub decl: Option<serde_json::Value>,
    #[serde(default)]
    pub error: Option<String>,
}

fn variant(e: &impl std::fmt::Debug) -> String {
    let s = format!("{e:?}");
    s.split(['(', ' ', '{']).next().unwrap_or("").to_string()
}

fn check<T>(c: &WireCase, bytes: &[u8], max: usize) -> Result<T, String>
where
    T: serde::de::DeserializeOwned + Serialize + PartialEq + std::fmt::Debug,
{
    let from_json: T = serde_json::from_value(c.json.clone()).map_err(|e| format!("json: {e}"))?;
    let from_hex: T = decode(bytes, max).map_err(|e| format!("hex: {e}"))?;
    if from_json != from_hex {
        return Err(format!(
            "json and hex decode differently:\n json {from_json:?}\n hex  {from_hex:?}"
        ));
    }
    Ok(from_hex)
}

fn run_case(c: &mut WireCase, bless: bool) -> Result<(), String> {
    if bless {
        c.hex = match c.kind.as_str() {
            "decl" => hex::encode(
                encode(
                    &serde_json::from_value::<ModuleDecl>(c.json.clone())
                        .map_err(|e| e.to_string())?,
                )
                .map_err(|e| e.to_string())?,
            ),
            "input" => hex::encode(
                encode(
                    &serde_json::from_value::<ModuleInput>(c.json.clone())
                        .map_err(|e| e.to_string())?,
                )
                .map_err(|e| e.to_string())?,
            ),
            "output" => hex::encode(
                encode(
                    &serde_json::from_value::<ModuleOutput>(c.json.clone())
                        .map_err(|e| e.to_string())?,
                )
                .map_err(|e| e.to_string())?,
            ),
            k => return Err(format!("unknown kind {k}")),
        };
    }
    let bytes = hex::decode(&c.hex).map_err(|e| format!("hex: {e}"))?;
    let got: Option<String> = match c.kind.as_str() {
        "decl" => {
            let d: ModuleDecl = check(c, &bytes, MAX_INPUT_BYTES)?;
            validate_decl(&d).err().map(|e| variant(&e))
        }
        "input" => {
            check::<ModuleInput>(c, &bytes, MAX_INPUT_BYTES)?;
            None
        }
        "output" => {
            let o: ModuleOutput = check(c, &bytes, MAX_OUTPUT_BYTES)?;
            let decl: ModuleDecl =
                serde_json::from_value(c.decl.clone().ok_or("output case needs decl")?)
                    .map_err(|e| format!("decl: {e}"))?;
            validate_output(&decl, &o).err().map(|e| variant(&e))
        }
        k => return Err(format!("unknown kind {k}")),
    };
    if got != c.error {
        return Err(format!("validation: expected {:?}, got {:?}", c.error, got));
    }
    Ok(())
}

/// Run every wire fixture in `dir`; returns failures as `file: message`.
pub fn run_wire_cases(dir: &Path) -> Vec<String> {
    let bless = std::env::var_os("DETOMATE_BLESS").is_some();
    let mut fails = Vec::new();
    for p in crate::json_files(dir) {
        let raw = std::fs::read_to_string(&p).unwrap();
        let mut c: WireCase = match serde_json::from_str(&raw) {
            Ok(c) => c,
            Err(e) => {
                fails.push(format!("{}: {e}", p.display()));
                continue;
            }
        };
        if let Err(e) = run_case(&mut c, bless) {
            fails.push(format!("{} ({}): {e}", p.display(), c.name));
        } else if bless {
            std::fs::write(&p, serde_json::to_string_pretty(&c).unwrap() + "\n").unwrap();
        }
    }
    fails
}

#[cfg(test)]
mod tests {
    #[test]
    fn wire_fixtures_pass() {
        let fails = super::run_wire_cases(&crate::fixture_root().join("wire"));
        assert!(fails.is_empty(), "{}", fails.join("\n"));
    }
}
