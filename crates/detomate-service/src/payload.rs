//! What a module's payload may hold. A module is declared with a name, not with its payload keys,
//! so the keys live here: the ones a client may report and the ones only the service injects.
//! Anything else in a client payload is dropped before it is kept, scored or recorded.
//! Contract: `docs/contracts/service-protocol.md`, section "Payload schema".

use std::collections::BTreeMap;

use detomate_proto::Value;

/// Most bytes (as JSON) retained of one module's client payload; a bigger one is dropped whole.
pub const MAX_MODULE_BYTES: usize = 4096;

/// Per module: `(name, keys a client may report, keys only the service injects)`.
const SCHEMA: &[(&str, &[&str], &[&str])] = &[
    ("asn_geo_rdns", &[], &[]),
    ("tls_ua_coherence", &[], &[]),
    ("hidden_url_timing", &[], &[]),
    ("resource_fetch_coherence", &[], &["html_age_ms"]),
    ("hash_rate_vs_device", &[], &["hps", "hashes"]),
    (
        "clock_tz_consistency",
        &["ts0", "ts1", "p0", "p1", "res", "tz"],
        &["srv_dt_ms"],
    ),
    ("latency_probe", &["rtts"], &["srv_rtts"]),
    (
        "hardware_probes",
        &["nan", "gl", "chase", "cores", "touch", "mem", "ms"],
        &[],
    ),
    ("heavy_rate_vs_device", &[], &["heavy_hps"]),
    (
        "upload_vs_network",
        &[],
        &[
            "bytes", "ms", "chunks", "cli_ms", "ms_adj", "rtt_ms", "detail",
        ],
    ),
];

/// The keys a client may report for `module`; `None` when the module takes nothing from a client.
pub fn client_keys(module: &str) -> Option<&'static [&'static str]> {
    SCHEMA
        .iter()
        .find(|(n, c, _)| *n == module && !c.is_empty())
        .map(|(_, c, _)| *c)
}

/// Whether `key` is part of `module`'s schema, client or server side.
fn declared(module: &str, key: &str) -> bool {
    SCHEMA
        .iter()
        .any(|(n, c, s)| *n == module && (c.contains(&key) || s.contains(&key)))
}

/// `cli` cut down to the declared keys of each module, for the record. Unknown modules and
/// undeclared keys are dropped; a module left with no key is dropped.
pub fn trim_cli(cli: &BTreeMap<String, Value>) -> BTreeMap<String, Value> {
    cli.iter()
        .filter_map(|(name, v)| {
            let Value::Map(m) = v else { return None };
            let kept: Vec<(Value, Value)> = m
                .iter()
                .filter(|(k, _)| k.as_str().is_some_and(|k| declared(name, k)))
                .cloned()
                .collect();
            (!kept.is_empty()).then(|| (name.clone(), Value::Map(kept)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_engine_module_has_a_schema_entry() {
        for m in detomate_modules::all() {
            let name = &m.decl().n;
            assert!(
                SCHEMA.iter().any(|(n, _, _)| n == name),
                "{name} has no entry in payload::SCHEMA"
            );
        }
    }

    #[test]
    fn trim_keeps_declared_keys_only() {
        let cli = BTreeMap::from([
            (
                "latency_probe".to_owned(),
                Value::Map(vec![
                    ("rtts".into(), Value::Array(vec![1.into()])),
                    ("srv_rtts".into(), Value::Array(vec![])),
                    ("junk".into(), "x".into()),
                ]),
            ),
            (
                "unknown".to_owned(),
                Value::Map(vec![("a".into(), 1.into())]),
            ),
            (
                "hash_rate_vs_device".to_owned(),
                Value::Map(vec![("nope".into(), 1.into())]),
            ),
        ]);
        let t = trim_cli(&cli);
        assert_eq!(t.len(), 1);
        let Value::Map(m) = &t["latency_probe"] else {
            panic!()
        };
        assert_eq!(m.len(), 2);
        assert!(m.iter().all(|(k, _)| k.as_str() != Some("junk")));
    }
}
