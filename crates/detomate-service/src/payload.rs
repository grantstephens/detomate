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
    ("render_consistency", &["page", "worker", "leak", "ms"], &[]),
    ("heavy_rate_vs_device", &[], &["heavy_hps"]),
    (
        "upload_vs_network",
        &[],
        &[
            "bytes", "ms", "chunks", "cli_ms", "ms_adj", "rtt_ms", "detail",
        ],
    ),
];

/// Per module and key: the only sub-keys a client may report inside that key's map.
const NESTED: &[(&str, &str, &[&str])] = &[
    (
        "render_consistency",
        "page",
        &["renderer", "vendor", "plat", "hc", "lang", "ua"],
    ),
    (
        "render_consistency",
        "worker",
        &["renderer", "vendor", "plat", "hc", "lang", "ua"],
    ),
];

/// A declared key's value cut down to its sub-keys, when the schema names them.
fn trim_nested(module: &str, key: &str, v: &Value) -> Value {
    let Some((_, _, allowed)) = NESTED.iter().find(|(m, k, _)| *m == module && *k == key) else {
        return v.clone();
    };
    match v {
        Value::Map(m) => Value::Map(
            m.iter()
                .filter(|(k, _)| k.as_str().is_some_and(|k| allowed.contains(&k)))
                .cloned()
                .collect(),
        ),
        _ => v.clone(),
    }
}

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
                .filter_map(|(k, v)| {
                    let key = k.as_str().filter(|key| declared(name, key))?;
                    Some((k.clone(), trim_nested(name, key, v)))
                })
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

    #[test]
    fn render_consistency_keeps_its_declared_keys_and_sub_keys_only() {
        let side = |extra: &str| {
            Value::Map(vec![
                ("renderer".into(), "r".into()),
                ("plat".into(), "Linux".into()),
                (extra.into(), "x".into()),
            ])
        };
        let cli = BTreeMap::from([(
            "render_consistency".to_owned(),
            Value::Map(vec![
                ("page".into(), side("canvas_hash")),
                ("worker".into(), side("fonts")),
                ("worker2".into(), Value::Nil),
                ("leak".into(), Value::Boolean(true)),
                ("ms".into(), 12.5.into()),
            ]),
        )]);
        let t = trim_cli(&cli);
        let Value::Map(m) = &t["render_consistency"] else {
            panic!()
        };
        let keys: Vec<_> = m.iter().map(|(k, _)| k.as_str().unwrap()).collect();
        assert_eq!(keys, ["page", "worker", "leak", "ms"]);
        for (_, v) in m.iter().take(2) {
            let Value::Map(side) = v else { panic!() };
            let inner: Vec<_> = side.iter().map(|(k, _)| k.as_str().unwrap()).collect();
            assert_eq!(inner, ["renderer", "plat"]);
        }
        // `worker: null` (the Worker failed) stays null.
        let cli = BTreeMap::from([(
            "render_consistency".to_owned(),
            Value::Map(vec![("worker".into(), Value::Nil)]),
        )]);
        let Value::Map(m) = &trim_cli(&cli)["render_consistency"] else {
            panic!()
        };
        assert_eq!(m[0].1, Value::Nil);
    }
}
