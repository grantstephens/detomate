//! Small builders and payload readers shared by the modules.

use detomate_proto::{
    AsnClass, Direction, Evidence, Feed, ModuleDecl, Need, PROTO_VERSION, Silence, Stage, Value,
};

/// The class of the address as a lowercase word, `unknown` when there is none.
pub fn class_name(c: Option<AsnClass>) -> &'static str {
    match c {
        Some(AsnClass::Residential) => "residential",
        Some(AsnClass::Mobile) => "mobile",
        Some(AsnClass::Business) => "business",
        Some(AsnClass::Education) => "education",
        Some(AsnClass::Hosting) => "hosting",
        Some(AsnClass::Vpn) => "vpn",
        Some(AsnClass::Unknown) | None => "unknown",
    }
}

/// Whether the address belongs to a residential or mobile access network, the only classes the
/// line-speed rules of `latency_probe` and `upload_vs_network` speak for.
pub fn is_access_line(c: Option<AsnClass>) -> bool {
    matches!(c, Some(AsnClass::Residential | AsnClass::Mobile))
}

/// Build a declaration (`v` and `ver` filled in).
pub fn decl(
    name: &str,
    stage: Stage,
    needs: &[Need],
    feeds: &[Feed],
    silence: Silence,
    w: f32,
    cap: f32,
) -> ModuleDecl {
    ModuleDecl {
        v: PROTO_VERSION,
        n: name.to_string(),
        ver: "1".to_string(),
        needs: needs.to_vec(),
        feeds: feeds.to_vec(),
        silence,
        stage,
        w,
        cap,
    }
}

/// Build one evidence item.
pub fn ev(val: Value, dir: Direction, feed: Feed, strength: f32, why: &str) -> Evidence {
    Evidence {
        val,
        dir,
        feed,
        str: strength,
        why: why.to_string(),
        hard: false,
    }
}

/// Build a MessagePack map value from `(key, value)` pairs.
pub fn map<const N: usize>(pairs: [(&str, Value); N]) -> Value {
    Value::Map(
        pairs
            .into_iter()
            .map(|(k, v)| (Value::from(k), v))
            .collect(),
    )
}

/// Look up `key` in a MessagePack map. `None` if `v` is not a map or has no such key.
pub fn get<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Map(m) => m
            .iter()
            .find(|(k, _)| k.as_str() == Some(key))
            .map(|(_, v)| v),
        _ => None,
    }
}

/// A finite number from an int or float value.
pub fn num(v: &Value) -> Option<f64> {
    let x = match v {
        Value::F64(f) => *f,
        Value::F32(f) => f64::from(*f),
        Value::Integer(i) => i.as_f64()?,
        _ => return None,
    };
    x.is_finite().then_some(x)
}

/// `get` then `num`.
pub fn get_num(v: &Value, key: &str) -> Option<f64> {
    get(v, key).and_then(num)
}

/// `get` then string.
pub fn get_str<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    get(v, key).and_then(Value::as_str)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readers_are_total() {
        let m = map([
            ("a", Value::from(3)),
            ("b", Value::from(1.5)),
            ("s", Value::from("x")),
        ]);
        assert_eq!(get_num(&m, "a"), Some(3.0));
        assert_eq!(get_num(&m, "b"), Some(1.5));
        assert_eq!(get_num(&m, "s"), None);
        assert_eq!(get_num(&m, "missing"), None);
        assert_eq!(get_str(&m, "s"), Some("x"));
        assert_eq!(get(&Value::Nil, "a"), None);
        assert_eq!(num(&Value::F64(f64::NAN)), None);
        assert_eq!(num(&Value::F64(f64::INFINITY)), None);
        assert!(num(&Value::from(u64::MAX)).is_some());
    }
}
