//! What a module's payload may hold. A module is declared with a name, not with its payload keys,
//! so the keys live here: the ones a client may report and the ones only the service injects.
//! Anything else in a client payload is dropped before it is kept, scored or recorded.
//! Contract: `docs/contracts/service-protocol.md`, section "Payload schema".

use std::collections::BTreeMap;

use detomate_proto::Value;
use serde_json::json;

use crate::observe::Profile;

/// Most bytes (as JSON) retained of one module's client payload; a bigger one is dropped whole.
pub const MAX_MODULE_BYTES: usize = 4096;

/// Per module: `(name, keys a client may report, keys only the service injects)`.
const SCHEMA: &[(&str, &[&str], &[&str])] = &[
    ("asn_geo_rdns", &[], &[]),
    (
        "widget_frame",
        &[],
        &["stamp", "age_ms", "same_ip", "same_asn"],
    ),
    ("tls_ua_coherence", &[], &[]),
    ("hidden_url_timing", &[], &[]),
    ("resource_fetch_coherence", &[], &["html_age_ms"]),
    ("hash_rate_vs_device", &[], &["hps", "hashes"]),
    (
        "clock_tz_consistency",
        &["ts0", "ts1", "p0", "p1", "res", "tz"],
        &["srv_dt_ms"],
    ),
    ("latency_probe", &["rtts", "nav", "navp"], &["srv_rtts"]),
    (
        "hardware_probes",
        &["nan", "gl", "chase", "cores", "touch", "mem", "ms", "wd"],
        &[],
    ),
    ("render_consistency", &["page", "worker", "leak", "ms"], &[]),
    ("gl_signature", &["r", "page", "worker"], &["asked"]),
    ("heavy_rate_vs_device", &[], &["heavy_hps"]),
    (
        "upload_vs_network",
        &[],
        &[
            "bytes",
            "ms",
            "chunks",
            "cli_ms",
            "ms_adj",
            "rtt_ms",
            "detail",
            "up_asked",
            "up_spent_ms",
            "up_budget_ms",
            "up_elsewhere",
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
    ("gl_signature", "page", &["g", "s"]),
    ("gl_signature", "worker", &["g", "s"]),
];

/// The module whose payload depends on the load's [`Profile`].
const GL_SIGNATURE: &str = "gl_signature";
/// Most characters kept of `gl_signature.r`.
const GL_RENDERER_CHARS: usize = 200;
/// Most characters of one `g` reading.
const GL_READING_CHARS: usize = 32;

/// What a load's profile does to its `gl_signature` payload: with a profile, the client part is
/// cut down to what was asked and the server key `asked` is added; without one, the payload is
/// dropped (nothing was asked, so nothing is evidence).
pub fn apply_profile(
    payload: &mut BTreeMap<String, serde_json::Map<String, serde_json::Value>>,
    profile: Option<&Profile>,
) {
    let Some(profile) = profile else {
        payload.remove(GL_SIGNATURE);
        return;
    };
    let Some(m) = payload.get_mut(GL_SIGNATURE) else {
        return;
    };
    let mut kept = serde_json::Map::new();
    if let Some(r) = m.get("r").and_then(|r| r.as_str()) {
        kept.insert(
            "r".into(),
            r.chars().take(GL_RENDERER_CHARS).collect::<String>().into(),
        );
    }
    for side in ["page", "worker"] {
        if let Some(serde_json::Value::Object(o)) = m.get(side) {
            let mut out = serde_json::Map::new();
            if let Some(g) = asked_readings(o.get("g"), &profile.g, |v| {
                v.chars().count() <= GL_READING_CHARS
            }) {
                out.insert("g".into(), g);
            }
            if let Some(s) = asked_readings(o.get("s"), &profile.s, is_scene_hash) {
                out.insert("s".into(), s);
            }
            kept.insert(side.into(), serde_json::Value::Object(out));
        }
    }
    kept.insert("asked".into(), json!({"g": profile.g, "s": profile.s}));
    *m = kept;
}

/// The entries of the object `v` whose key is a decimal index in `asked` and whose string value
/// passes `valid`. `None` when `v` is not an object.
fn asked_readings(
    v: Option<&serde_json::Value>,
    asked: &[u8],
    valid: impl Fn(&str) -> bool,
) -> Option<serde_json::Value> {
    let serde_json::Value::Object(o) = v? else {
        return None;
    };
    Some(serde_json::Value::Object(
        o.iter()
            .filter(|(k, v)| {
                asked.iter().any(|i| i.to_string() == **k) && v.as_str().is_some_and(&valid)
            })
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
    ))
}

/// 8 lowercase hex characters: a scene's pixel hash.
fn is_scene_hash(v: &str) -> bool {
    v.len() == 8 && v.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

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

    fn gl(m: serde_json::Value) -> BTreeMap<String, serde_json::Map<String, serde_json::Value>> {
        let serde_json::Value::Object(m) = m else {
            panic!()
        };
        BTreeMap::from([(GL_SIGNATURE.to_owned(), m)])
    }

    #[test]
    fn apply_profile_keeps_asked_readings_and_adds_asked() {
        let profile = Profile {
            g: vec![0, 5],
            s: vec![7],
        };
        let mut p = gl(json!({
            "r": "x".repeat(250),
            "page": {"g": {"0": "8192", "1": "2", "05": "3", "5": "y".repeat(33)}, "s": {"7": "d88c0103", "8": "d88c0103"}, "o": 1},
            "worker": null,
            "junk": 1,
        }));
        apply_profile(&mut p, Some(&profile));
        assert_eq!(
            serde_json::Value::Object(p[GL_SIGNATURE].clone()),
            json!({
                "r": "x".repeat(200),
                "page": {"g": {"0": "8192"}, "s": {"7": "d88c0103"}},
                "asked": {"g": [0, 5], "s": [7]},
            })
        );
        // Scene hashes: exactly 8 lowercase hex characters.
        for bad in ["D88C0103", "d88c010", "d88c01034", "d88c010g", "", "ÿÿÿÿ"] {
            let mut p = gl(json!({"page": {"s": {"7": bad}}}));
            apply_profile(&mut p, Some(&profile));
            assert_eq!(p[GL_SIGNATURE]["page"]["s"], json!({}), "{bad:?}");
        }
    }

    #[test]
    fn apply_profile_without_a_profile_drops_the_module_and_leaves_others() {
        let mut p = gl(json!({"page": {"g": {"0": "1"}}}));
        p.insert("latency_probe".into(), serde_json::Map::new());
        apply_profile(&mut p, None);
        assert!(!p.contains_key(GL_SIGNATURE));
        assert!(p.contains_key("latency_probe"));
        // A load with a profile and no `gl_signature` payload gets none made up.
        let mut p = BTreeMap::new();
        apply_profile(&mut p, Some(&Profile::random()));
        assert!(p.is_empty());
    }

    #[test]
    fn trim_cli_keeps_only_g_and_s_inside_gl_signature_sides() {
        let cli = BTreeMap::from([(
            GL_SIGNATURE.to_owned(),
            Value::Map(vec![
                (
                    "page".into(),
                    Value::Map(vec![("g".into(), 1.into()), ("x".into(), 1.into())]),
                ),
                ("asked".into(), Value::Nil),
                ("junk".into(), Value::Nil),
            ]),
        )]);
        let Value::Map(m) = &trim_cli(&cli)[GL_SIGNATURE] else {
            panic!()
        };
        let keys: Vec<_> = m.iter().map(|(k, _)| k.as_str().unwrap()).collect();
        assert_eq!(keys, ["page", "asked"]);
        let Value::Map(page) = &m[0].1 else { panic!() };
        assert_eq!(page.len(), 1);
    }

    #[test]
    fn profiles_are_distinct_ascending_and_in_range() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..50 {
            let p = Profile::random();
            assert_eq!((p.g.len(), p.s.len()), (8, 2));
            assert!(p.g.windows(2).all(|w| w[0] < w[1]) && p.g.iter().all(|&x| x < 25));
            assert!(p.s.windows(2).all(|w| w[0] < w[1]) && p.s.iter().all(|&x| x < 64));
            seen.insert(p);
        }
        assert!(seen.len() > 1);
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
