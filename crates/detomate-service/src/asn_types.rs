//! Network type per ASN from PeeringDB. Owned by "TypesAgent".
//! Contract: docs/contracts/service-protocol.md section "Network data layers".

use std::path::Path;

use detomate_proto::AsnClass;
use serde_json::Value;

/// What PeeringDB says an ASN is, reduced to the types that map to a class.
/// Declaration order is the precedence order (lower wins): ISP, Educational, Content, Enterprise.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Isp,
    Educational,
    Content,
    Enterprise,
}

impl Kind {
    fn from_type(name: &str) -> Option<Kind> {
        let name = name.trim();
        let is = |s: &str| name.eq_ignore_ascii_case(s);
        if is("Cable/DSL/ISP") {
            Some(Kind::Isp)
        } else if is("Educational/Research") {
            Some(Kind::Educational)
        } else if is("Content") {
            Some(Kind::Content)
        } else if is("Enterprise") {
            Some(Kind::Enterprise)
        } else {
            None
        }
    }
}

/// Description fragments that turn an ISP into a mobile network (case-insensitive).
const MOBILE_KEYWORDS: [&str; 5] = ["mobile", "wireless", "cellular", "lte", "gsm"];

fn contains_ignore_case(haystack: &str, needle: &str) -> bool {
    let (h, n) = (haystack.as_bytes(), needle.as_bytes());
    h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

/// ASN -> network class from a PeeringDB `net` dump.
pub struct AsnTypes {
    /// Sorted by ASN, unique. Only ASNs whose types map to something are kept.
    entries: Vec<(u32, Kind)>,
}

impl AsnTypes {
    /// Parse `{"data":[{"asn":N,"name":"..","info_type":"..","info_types":[..]},..]}`.
    /// Malformed entries are skipped; only invalid JSON or a missing `data` array is an error.
    pub fn from_peeringdb_json(text: &str) -> Result<Self, String> {
        let root: Value =
            serde_json::from_str(text).map_err(|e| format!("invalid PeeringDB JSON: {e}"))?;
        let data = root
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(|| "PeeringDB JSON has no \"data\" array".to_string())?;

        let mut entries: Vec<(u32, Kind)> = Vec::with_capacity(data.len());
        for item in data {
            let Some(asn) = item
                .get("asn")
                .and_then(Value::as_u64)
                .and_then(|a| u32::try_from(a).ok())
            else {
                continue;
            };
            if asn == 0 {
                continue;
            }
            if let Some(kind) = best_kind(item) {
                entries.push((asn, kind));
            }
        }
        // Duplicate ASNs: keep the highest-precedence kind.
        entries.sort_unstable();
        entries.dedup_by_key(|e| e.0);
        entries.shrink_to_fit();
        Ok(AsnTypes { entries })
    }

    /// Read and parse the file at `path`.
    pub fn load(path: &Path) -> std::io::Result<Self> {
        let bytes = std::fs::read(path)?;
        let text = String::from_utf8_lossy(&bytes);
        Self::from_peeringdb_json(&text)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
    }

    /// The class PeeringDB implies for `asn`, refined with the AS `description`
    /// (for the mobile override). `None` if PeeringDB does not know the ASN or its type maps to nothing.
    pub fn class_of(&self, asn: u32, description: &str) -> Option<AsnClass> {
        let i = self.entries.binary_search_by_key(&asn, |e| e.0).ok()?;
        Some(match self.entries[i].1 {
            Kind::Isp => {
                if MOBILE_KEYWORDS
                    .iter()
                    .any(|k| contains_ignore_case(description, k))
                {
                    AsnClass::Mobile
                } else {
                    AsnClass::Residential
                }
            }
            Kind::Educational => AsnClass::Education,
            // Clouds, CDNs and platforms: no one's home line. Evidence that adds to the score;
            // relays such as Apple's are matched by the VPN ranges first.
            Kind::Content => AsnClass::Hosting,
            Kind::Enterprise => AsnClass::Business,
        })
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Highest-precedence mapped type of one `net` object. `info_types` is used when it is a
/// non-empty list, otherwise the single `info_type`.
fn best_kind(item: &Value) -> Option<Kind> {
    if let Some(list) = item.get("info_types").and_then(Value::as_array)
        && !list.is_empty()
    {
        return list
            .iter()
            .filter_map(Value::as_str)
            .filter_map(Kind::from_type)
            .min();
    }
    item.get("info_type")
        .and_then(Value::as_str)
        .and_then(Kind::from_type)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db(data: &str) -> AsnTypes {
        AsnTypes::from_peeringdb_json(&format!(r#"{{"data":{data}}}"#)).unwrap()
    }

    #[test]
    fn maps_each_type() {
        let t = db(r#"[
            {"asn":1,"name":"a","info_type":"Cable/DSL/ISP","info_types":["Cable/DSL/ISP"]},
            {"asn":2,"name":"b","info_types":["Educational/Research"]},
            {"asn":3,"name":"c","info_types":["Content"]},
            {"asn":4,"name":"d","info_types":["Enterprise"]}
        ]"#);
        assert_eq!(t.len(), 4);
        assert_eq!(t.class_of(1, "x"), Some(AsnClass::Residential));
        assert_eq!(t.class_of(2, "x"), Some(AsnClass::Education));
        assert_eq!(t.class_of(3, "x"), Some(AsnClass::Hosting));
        assert_eq!(t.class_of(4, "x"), Some(AsnClass::Business));
        assert_eq!(t.class_of(5, "x"), None);
    }

    #[test]
    fn no_opinion_types_are_not_stored() {
        let t = db(r#"[
            {"asn":1,"info_types":["NSP"]},
            {"asn":2,"info_types":["Network Services"]},
            {"asn":3,"info_types":["Non-Profit"]},
            {"asn":4,"info_types":["Government"]},
            {"asn":5,"info_types":["Route Server"]},
            {"asn":6,"info_types":["Route Collector"]},
            {"asn":7,"info_types":[]},
            {"asn":8,"info_type":""},
            {"asn":9}
        ]"#);
        assert!(t.is_empty());
        assert_eq!(t.class_of(1, "mobile"), None);
    }

    #[test]
    fn mobile_override_only_for_isp() {
        let t = db(r#"[
            {"asn":1,"info_types":["Cable/DSL/ISP"]},
            {"asn":2,"info_types":["Content"]},
            {"asn":3,"info_types":["Enterprise"]}
        ]"#);
        for d in [
            "Acme MOBILE Ltd",
            "Foo Wireless",
            "X Cellular",
            "ACME-LTE",
            "gsm-net",
            "TMobile",
        ] {
            assert_eq!(t.class_of(1, d), Some(AsnClass::Mobile), "{d}");
        }
        assert_eq!(t.class_of(1, "a UK ISP Ltd"), Some(AsnClass::Residential));
        assert_eq!(t.class_of(1, ""), Some(AsnClass::Residential));
        assert_eq!(t.class_of(2, "mobile cloud"), Some(AsnClass::Hosting));
        assert_eq!(t.class_of(3, "mobile corp"), Some(AsnClass::Business));
    }

    #[test]
    fn precedence_isp_edu_content_enterprise() {
        let t = db(r#"[
            {"asn":1,"info_types":["Content","Cable/DSL/ISP","Enterprise"]},
            {"asn":2,"info_types":["Enterprise","Content","Educational/Research"]},
            {"asn":3,"info_types":["Enterprise","Content"]},
            {"asn":4,"info_types":["NSP","Enterprise"]},
            {"asn":5,"info_types":["Content","NSP"]}
        ]"#);
        assert_eq!(t.class_of(1, ""), Some(AsnClass::Residential));
        assert_eq!(t.class_of(2, ""), Some(AsnClass::Education));
        assert_eq!(t.class_of(3, ""), Some(AsnClass::Hosting));
        assert_eq!(t.class_of(4, ""), Some(AsnClass::Business));
        assert_eq!(t.class_of(5, ""), Some(AsnClass::Hosting));
    }

    #[test]
    fn info_type_used_only_when_list_missing() {
        let t = db(r#"[
            {"asn":1,"info_type":"Content"},
            {"asn":2,"info_type":"Content","info_types":null},
            {"asn":3,"info_type":"Content","info_types":[]},
            {"asn":4,"info_type":"Content","info_types":["Enterprise"]}
        ]"#);
        assert_eq!(t.class_of(1, ""), Some(AsnClass::Hosting));
        assert_eq!(t.class_of(2, ""), Some(AsnClass::Hosting));
        assert_eq!(t.class_of(3, ""), Some(AsnClass::Hosting));
        assert_eq!(t.class_of(4, ""), Some(AsnClass::Business));
    }

    #[test]
    fn duplicate_asn_keeps_highest_precedence() {
        let t = db(r#"[
            {"asn":7,"info_types":["Enterprise"]},
            {"asn":7,"info_types":["Cable/DSL/ISP"]},
            {"asn":7,"info_types":["Content"]}
        ]"#);
        assert_eq!(t.len(), 1);
        assert_eq!(t.class_of(7, ""), Some(AsnClass::Residential));
    }

    #[test]
    fn malformed_entries_are_skipped_not_fatal() {
        let t = db(r#"[
            null, 5, "x", {},
            {"asn":"64500","info_types":["Content"]},
            {"asn":-1,"info_types":["Content"]},
            {"asn":4294967296,"info_types":["Content"]},
            {"asn":99999999999999999999,"info_types":["Content"]},
            {"asn":1.5,"info_types":["Content"]},
            {"asn":0,"info_types":["Content"]},
            {"asn":10,"info_types":[1,null,"Content"]},
            {"asn":11,"info_types":"Content"},
            {"asn":4294967295,"info_types":["Enterprise"]}
        ]"#);
        assert_eq!(t.len(), 2);
        assert_eq!(t.class_of(10, ""), Some(AsnClass::Hosting));
        assert_eq!(t.class_of(u32::MAX, ""), Some(AsnClass::Business));
        assert_eq!(t.class_of(0, ""), None);
        assert_eq!(t.class_of(11, ""), None);
    }

    #[test]
    fn type_names_tolerate_case_and_whitespace() {
        let t = db(r#"[{"asn":1,"info_types":[" cable/dsl/isp "]}]"#);
        assert_eq!(t.class_of(1, ""), Some(AsnClass::Residential));
    }

    #[test]
    fn bad_documents_are_errors() {
        assert!(AsnTypes::from_peeringdb_json("").is_err());
        assert!(AsnTypes::from_peeringdb_json("not json").is_err());
        assert!(AsnTypes::from_peeringdb_json("[]").is_err());
        assert!(AsnTypes::from_peeringdb_json(r#"{"data":{}}"#).is_err());
        assert!(AsnTypes::from_peeringdb_json(r#"{"meta":{}}"#).is_err());
        assert!(
            AsnTypes::from_peeringdb_json(r#"{"data":[]}"#)
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn non_ascii_description_does_not_panic() {
        let t = db(r#"[{"asn":1,"info_types":["Cable/DSL/ISP"]}]"#);
        assert_eq!(
            t.class_of(1, "Ünïcödé Мобильный"),
            Some(AsnClass::Residential)
        );
        assert_eq!(t.class_of(1, "ÄÖ mobile"), Some(AsnClass::Mobile));
    }

    #[test]
    fn load_reads_file_lossily_and_reports_errors() {
        let dir = std::env::temp_dir().join(format!("detomate-asn-types-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ok = dir.join("net.json");
        let mut bytes = br#"{"data":[{"asn":1,"name":""#.to_vec();
        bytes.extend_from_slice(&[0xff, 0xfe]);
        bytes.extend_from_slice(br#"","info_types":["Content"]}]}"#);
        std::fs::write(&ok, bytes).unwrap();
        assert_eq!(
            AsnTypes::load(&ok).unwrap().class_of(1, ""),
            Some(AsnClass::Hosting)
        );

        let bad = dir.join("bad.json");
        std::fs::write(&bad, "garbage").unwrap();
        assert_eq!(
            AsnTypes::load(&bad).err().unwrap().kind(),
            std::io::ErrorKind::InvalidData
        );
        assert!(AsnTypes::load(&dir.join("missing.json")).is_err());
        std::fs::remove_dir_all(&dir).ok();
    }
}
