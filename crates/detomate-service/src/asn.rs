//! IP -> ASN lookup. Owned by ServiceEdge. Contract: docs/contracts/service-protocol.md section "Edge".

use std::collections::HashMap;
use std::net::IpAddr;
use std::path::Path;

use detomate_proto::AsnClass;

use crate::asn_types::AsnTypes;
use crate::geo::GeoDb;
use crate::prefixes::PrefixSet;

/// What a lookup yields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AsnInfo {
    pub asn: u32,
    pub class: AsnClass,
    /// ISO 3166 country code, uppercase, if known.
    pub cc: Option<String>,
}

pub trait AsnDb: Send + Sync {
    fn lookup(&self, ip: IpAddr) -> Option<AsnInfo>;
}

/// Always `None`.
pub struct NullAsnDb;

impl AsnDb for NullAsnDb {
    fn lookup(&self, _ip: IpAddr) -> Option<AsnInfo> {
        None
    }
}

/// One AS record shared by a range; the country code is `[0, 0]` when unknown.
#[derive(Clone, Copy, Debug)]
struct Rec {
    asn: u32,
    class: AsnClass,
    cc: [u8; 2],
}

/// Inclusive `(start, end, record)` ranges sorted by `start`.
type Ranges<T> = Vec<(T, T, Rec)>;

/// Range database loaded from an iptoasn.com-style TSV
/// (`range_start  range_end  as_number  country_code  as_description`).
pub struct IpToAsnTsv {
    v4: Ranges<u32>,
    v6: Ranges<u128>,
    /// AS description by number (one per AS), for layers that refine the class.
    descriptions: HashMap<u32, String>,
}

impl IpToAsnTsv {
    /// Read and parse `path`. Only I/O errors fail; malformed lines are skipped.
    pub fn load(path: &Path) -> std::io::Result<Self> {
        let bytes = std::fs::read(path)?;
        Ok(Self::parse(&String::from_utf8_lossy(&bytes)))
    }

    /// Parse TSV text. Comments, blank lines, malformed lines, AS0 and `Not routed` rows are skipped.
    pub fn parse(tsv: &str) -> Self {
        let mut v4: Ranges<u32> = Vec::new();
        let mut v6: Ranges<u128> = Vec::new();
        // Descriptions repeat for every range of one AS; classify once per AS.
        let mut classes: HashMap<u32, AsnClass> = HashMap::new();
        let mut descriptions: HashMap<u32, String> = HashMap::new();
        for line in tsv.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut cols = line.split('\t');
            let (Some(start), Some(end), Some(asn), Some(cc)) =
                (cols.next(), cols.next(), cols.next(), cols.next())
            else {
                continue;
            };
            let desc = cols.next().unwrap_or("");
            let Ok(asn) = asn.trim().parse::<u32>() else {
                continue;
            };
            if asn == 0 || desc.trim().eq_ignore_ascii_case("not routed") {
                continue;
            }
            let (Ok(start), Ok(end)) =
                (start.trim().parse::<IpAddr>(), end.trim().parse::<IpAddr>())
            else {
                continue;
            };
            let class = *classes.entry(asn).or_insert_with(|| classify(desc));
            descriptions
                .entry(asn)
                .or_insert_with(|| desc.trim().to_owned());
            let rec = Rec {
                asn,
                class,
                cc: parse_cc(cc),
            };
            match (start, end) {
                (IpAddr::V4(s), IpAddr::V4(e)) if s <= e => v4.push((s.into(), e.into(), rec)),
                (IpAddr::V6(s), IpAddr::V6(e)) if s <= e => v6.push((s.into(), e.into(), rec)),
                _ => {}
            }
        }
        v4.sort_unstable_by_key(|r| r.0);
        v6.sort_unstable_by_key(|r| r.0);
        Self {
            v4,
            v6,
            descriptions,
        }
    }

    /// The AS description recorded for `asn`.
    pub fn description(&self, asn: u32) -> Option<&str> {
        self.descriptions.get(&asn).map(String::as_str)
    }
}

fn parse_cc(cc: &str) -> [u8; 2] {
    match cc.trim().as_bytes() {
        [a, b] if a.is_ascii_alphabetic() && b.is_ascii_alphabetic() => {
            [a.to_ascii_uppercase(), b.to_ascii_uppercase()]
        }
        _ => [0, 0],
    }
}

fn find<T: Ord + Copy>(ranges: &Ranges<T>, ip: T) -> Option<Rec> {
    let idx = ranges.partition_point(|r| r.0 <= ip).checked_sub(1)?;
    let (_, end, rec) = ranges[idx];
    (ip <= end).then_some(rec)
}

impl AsnDb for IpToAsnTsv {
    fn lookup(&self, ip: IpAddr) -> Option<AsnInfo> {
        let rec = match ip.to_canonical() {
            IpAddr::V4(a) => find(&self.v4, u32::from(a)),
            IpAddr::V6(a) => find(&self.v6, u128::from(a)),
        }?;
        let cc = (rec.cc != [0, 0]).then(|| rec.cc.iter().map(|&b| b as char).collect());
        Some(AsnInfo {
            asn: rec.asn,
            class: rec.class,
            cc,
        })
    }
}

/// The service's address database: the iptoasn ranges, refined by optional layers (see the
/// contract section "Network data layers"). First match wins for the class: hosting prefix,
/// VPN prefix, PeeringDB type, then the description keywords. The country comes only from the
/// RIR delegation layer: the iptoasn country is the ASN's, not the address's.
pub struct LayeredDb {
    pub base: IpToAsnTsv,
    pub geo: Option<GeoDb>,
    pub types: Option<AsnTypes>,
    pub hosting: Option<PrefixSet>,
    pub vpn: Option<PrefixSet>,
}

impl AsnDb for LayeredDb {
    fn lookup(&self, ip: IpAddr) -> Option<AsnInfo> {
        let base = self.base.lookup(ip)?;
        let ip = ip.to_canonical();
        let class = if CLOUD_ASNS.contains(&base.asn)
            || self.hosting.as_ref().is_some_and(|s| s.contains(ip))
        {
            AsnClass::Hosting
        } else if self.vpn.as_ref().is_some_and(|s| s.contains(ip)) {
            AsnClass::Vpn
        } else {
            self.types
                .as_ref()
                .and_then(|t| t.class_of(base.asn, self.base.description(base.asn).unwrap_or("")))
                .unwrap_or(base.class)
        };
        Some(AsnInfo {
            asn: base.asn,
            class,
            cc: self.geo.as_ref().and_then(|g| g.country(ip)),
        })
    }
}

/// Cloud providers that publish no range list and that PeeringDB calls content networks (which
/// maps to unknown): Alibaba, Tencent, a China Telecom data centre, Huawei Cloud.
const CLOUD_ASNS: &[u32] = &[37963, 45090, 45102, 132203, 134756, 136907];

// UNVERIFIED: heuristic keyword lists, tune against real data.
const HOSTING: &[&str] = &[
    "hosting",
    "cloud",
    "datacenter",
    "data center",
    "server",
    "vps",
    "colo",
    "amazon",
    "aws",
    "google",
    "microsoft",
    "azure",
    "digitalocean",
    "linode",
    "vultr",
    "ovh",
    "hetzner",
    "contabo",
    "scaleway",
    "oracle",
    "alibaba",
    "tencent",
];

/// Words that start with "colo" and have nothing to do with colocation: Colombia, Colorado,
/// Cologne, Colonial, "cable color".
const NOT_COLO: &[&str] = &[
    "colomb", "colomsat", "color", "colour", "colon", "cologne", "cologua",
];
const MOBILE: &[&str] = &["mobile", "wireless", "cellular", "lte", "gsm"];
const EDUCATION: &[&str] = &["university", "college", "school", "edu"];
const RESIDENTIAL: &[&str] = &[
    "broadband",
    "cable",
    "telecom",
    "dsl",
    "fiber",
    "fibre",
    "internet service",
];
const BUSINESS: &[&str] = &["corp", "inc", "ltd", "llc", "gmbh"];

/// Whether a lowercase AS description names a hosting network. Most keywords count anywhere
/// ("BlueVPS", "eServer"); four short ones also sit inside ordinary names, so they need more.
fn names_hosting(d: &str) -> bool {
    let letter = |c: char| c.is_ascii_alphabetic();
    HOSTING.iter().any(|w| {
        d.match_indices(w).any(|(i, _)| {
            let starts = !d[..i].ends_with(letter);
            let ends = !d[i + w.len()..].starts_with(letter);
            match *w {
                "aws" | "ovh" => starts && ends,
                "amazon" => ends,
                "colo" => !NOT_COLO.iter().any(|n| d[i..].starts_with(n)),
                _ => true,
            }
        })
    })
}

/// Heuristic class from an AS description: case-insensitive substring match (with the limits
/// of [`names_hosting`]), first hit in the order Hosting, Mobile, Education, Residential,
/// Business wins.
pub fn classify(description: &str) -> AsnClass {
    let d = description.to_lowercase();
    let hit = |words: &[&str]| words.iter().any(|w| d.contains(w));
    if names_hosting(&d) {
        AsnClass::Hosting
    } else if hit(MOBILE) {
        AsnClass::Mobile
    } else if hit(EDUCATION) {
        AsnClass::Education
    } else if hit(RESIDENTIAL) {
        AsnClass::Residential
    } else if hit(BUSINESS) {
        AsnClass::Business
    } else {
        AsnClass::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TSV: &str = "# comment line\n\
\n\
0.0.0.0\t0.255.255.255\t0\tNone\tNot routed\n\
1.0.0.0\t1.0.0.255\t13335\tAU\tACMENET - Acme Networks, Inc.\n\
1.0.1.0\t1.0.3.255\t0\tNone\tNot routed\n\
1.0.4.0\t1.0.7.255\t56203\tau\tGTELECOM-AS-AP Gtelecom Pty Ltd\n\
garbage line without tabs\n\
1.2.3.4\tnot-an-ip\t5\tUS\tbroken end\n\
9.9.9.9\t9.9.9.1\t5\tUS\treversed range\n\
2.0.0.0\t2.0.0.255\tnotanumber\tUS\tbad asn\n\
2.0.1.0\t2.0.1.255\t64500\tXXX\tBad Country Digital Inc\n\
2.0.2.0\t2.0.2.255\t64501\tNone\tNo Country\n\
2001:db8::\t2001:db8:ffff:ffff:ffff:ffff:ffff:ffff\t64496\tDE\tExample Mobile GmbH\n\
2001:db9::\t2001:db9::ffff\t0\tNone\tNot routed\n\
::1\t10.0.0.1\t7\tUS\tmixed families\n\
3.0.0.0\t3.0.0.255\t7\n\
\u{0}\u{1}\t\t\t\t\n";

    fn db() -> IpToAsnTsv {
        IpToAsnTsv::parse(TSV)
    }

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn v4_lookup_and_boundaries() {
        let db = db();
        let first = db.lookup(ip("1.0.0.0")).unwrap();
        assert_eq!(first.asn, 13335);
        assert_eq!(first.class, AsnClass::Business);
        assert_eq!(first.cc.as_deref(), Some("AU"));
        assert_eq!(db.lookup(ip("1.0.0.255")).unwrap().asn, 13335);
        assert_eq!(db.lookup(ip("0.255.255.255")), None);
        assert_eq!(db.lookup(ip("1.0.1.0")), None);
        let next = db.lookup(ip("1.0.4.0")).unwrap();
        assert_eq!(
            (next.asn, next.class, next.cc.as_deref()),
            (56203, AsnClass::Residential, Some("AU"))
        );
        assert_eq!(db.lookup(ip("1.0.7.255")).unwrap().asn, 56203);
        assert_eq!(db.lookup(ip("1.0.8.0")), None);
        assert_eq!(db.lookup(ip("255.255.255.255")), None);
    }

    #[test]
    fn v6_lookup_and_boundaries() {
        let db = db();
        let first = db.lookup(ip("2001:db8::")).unwrap();
        assert_eq!(
            (first.asn, first.class, first.cc.as_deref()),
            (64496, AsnClass::Mobile, Some("DE"))
        );
        assert_eq!(
            db.lookup(ip("2001:db8:ffff:ffff:ffff:ffff:ffff:ffff"))
                .unwrap()
                .asn,
            64496
        );
        assert_eq!(
            db.lookup(ip("2001:db7:ffff:ffff:ffff:ffff:ffff:ffff")),
            None
        );
        assert_eq!(db.lookup(ip("2001:db9::")), None);
        assert_eq!(db.lookup(ip("::")), None);
    }

    #[test]
    fn mapped_v4_hits_the_v4_table() {
        assert_eq!(db().lookup(ip("::ffff:1.0.0.7")).unwrap().asn, 13335);
    }

    #[test]
    fn bad_rows_are_skipped_and_missing_cc_is_none() {
        let db = db();
        assert_eq!(db.lookup(ip("1.2.3.4")), None);
        assert_eq!(db.lookup(ip("9.9.9.5")), None);
        assert_eq!(db.lookup(ip("2.0.0.1")), None);
        assert_eq!(db.lookup(ip("3.0.0.1")), None);
        assert_eq!(db.lookup(ip("10.0.0.0")), None);
        assert_eq!(db.lookup(ip("2.0.1.1")).unwrap().cc, None);
        assert_eq!(db.lookup(ip("2.0.1.1")).unwrap().class, AsnClass::Business);
        assert_eq!(db.lookup(ip("2.0.2.1")).unwrap().cc, None);
    }

    #[test]
    fn unsorted_input_is_sorted() {
        let db = IpToAsnTsv::parse("5.0.0.0\t5.0.0.255\t2\tUS\tb\n4.0.0.0\t4.0.0.255\t1\tUS\ta\n");
        assert_eq!(db.lookup(ip("4.0.0.9")).unwrap().asn, 1);
        assert_eq!(db.lookup(ip("5.0.0.9")).unwrap().asn, 2);
    }

    #[test]
    fn load_reads_file_and_reports_io_errors() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("ip2asn.tsv");
        let mut bytes = TSV.as_bytes().to_vec();
        bytes.extend_from_slice(b"\xff\xfe invalid utf-8\n");
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(
            IpToAsnTsv::load(&path)
                .unwrap()
                .lookup(ip("1.0.0.1"))
                .unwrap()
                .asn,
            13335
        );
        assert!(IpToAsnTsv::load(&dir.path().join("missing.tsv")).is_err());
    }

    #[test]
    fn empty_database_finds_nothing() {
        assert_eq!(IpToAsnTsv::parse("").lookup(ip("1.1.1.1")), None);
        assert_eq!(NullAsnDb.lookup(ip("1.1.1.1")), None);
    }

    #[test]
    fn classify_table() {
        let cases = [
            ("Acme Web Hosting", AsnClass::Hosting),
            ("AMAZON-02", AsnClass::Hosting),
            ("Hetzner Online GmbH", AsnClass::Hosting),
            ("Some Data Center Ltd", AsnClass::Hosting),
            ("Foo Mobile Network", AsnClass::Mobile),
            ("Bar Wireless", AsnClass::Mobile),
            ("Cellular One", AsnClass::Mobile),
            ("Univ LTE Carrier", AsnClass::Mobile),
            ("Oxford University", AsnClass::Education),
            ("Springfield School District", AsnClass::Education),
            ("Acme Broadband", AsnClass::Residential),
            ("Regional Telecom", AsnClass::Residential),
            ("Fibre Home", AsnClass::Residential),
            ("Local Internet Service Provider", AsnClass::Residential),
            ("Widgets Corp", AsnClass::Business),
            ("Foo GmbH", AsnClass::Business),
            ("Plain Name", AsnClass::Unknown),
            ("", AsnClass::Unknown),
        ];
        for (desc, want) in cases {
            assert_eq!(classify(desc), want, "{desc}");
        }
    }

    #[test]
    fn short_hosting_keywords_do_not_match_inside_ordinary_names() {
        // Real iptoasn descriptions that contain "colo", "aws", "ovh" or "amazon" by accident.
        for desc in [
            "AS3816 - COLOMBIA TELECOMUNICACIONES S.A. ESP BIC",
            "AS10620 - Telmex Colombia S.A.",
            "AS271825 - BANCO AGRARIO DE COLOMBIA S.A.",
            "BANCOLOMBIA S.A",
            "UCH-CENTRAL - University of Colorado Hospital",
            "AS52388 - Video Cable Color S.A.",
            "COLONIALNET-IU20 - Colonial IU 20",
            "Cologne-Frankfurt FactSet GmbH",
            "PSM-AS Pulawska Spoldzielnia Mieszkaniowa",
            "LAWSON-SOFTWARE - Lawson Software",
            "COVH-AS-AP - CITY OF VICTOR HARBOR",
            "AS267242 - AMAZONIA TELECOMUNICACOES LTDA",
        ] {
            assert_ne!(classify(desc), AsnClass::Hosting, "{desc}");
        }
        for desc in [
            "AS-COLOCROSSING - HostPapa",
            "DE-FIRSTCOLO firstcolo GmbH",
            "COLOGIX - Cologix, Inc",
            "COLOUP - ColoUp",
            "DATABANK-ZCOLO - zColo",
            "AMAZON-02 - Amazon.com, Inc.",
            "AWS-EXAMPLE",
            "OVH SAS",
            "AdminVPS AdminVPS OOO",
            "ESERVER-AS-AP - eServer",
        ] {
            assert_eq!(classify(desc), AsnClass::Hosting, "{desc}");
        }
    }

    #[test]
    fn classify_precedence() {
        assert_eq!(classify("Mobile Cloud Hosting"), AsnClass::Hosting);
        assert_eq!(classify("University Mobile"), AsnClass::Mobile);
        assert_eq!(classify("University Broadband"), AsnClass::Education);
        assert_eq!(classify("Telecom Corp"), AsnClass::Residential);
        assert_eq!(classify("Cloud Corp"), AsnClass::Hosting);
    }

    #[test]
    fn a_listed_cloud_asn_is_hosting_without_a_range_list() {
        let layered = LayeredDb {
            base: IpToAsnTsv::parse("43.128.0.0\t43.128.0.255\t132203\tSG\tTENCENT-NET-AP-CN\n"),
            geo: None,
            types: AsnTypes::from_peeringdb_json(
                r#"{"data":[{"asn":132203,"info_types":["Content"]}]}"#,
            )
            .ok(),
            hosting: None,
            vpn: None,
        };
        assert_eq!(
            layered.lookup(ip("43.128.0.9")).unwrap().class,
            AsnClass::Hosting
        );
    }

    #[test]
    fn apple_private_relay_ranges_are_a_vpn_class_ahead_of_the_asn_keywords() {
        // Apple's egress list as published: prefix first, then country, region, city.
        let apple =
            "172.224.224.0/27,GB,GB-ENG,London,\n2a02:26f7:b3c0:4000::/64,GB,GB-ENG,London,\n";
        let layered = LayeredDb {
            base: IpToAsnTsv::parse(
                "172.224.224.0\t172.224.224.255\t714\tUS\tAPPLE-ENGINEERING\n\
                 2a02:26f7::\t2a02:26f7:ffff:ffff:ffff:ffff:ffff:ffff\t714\tUS\tAPPLE-ENGINEERING\n",
            ),
            geo: None,
            types: None,
            hosting: None,
            vpn: Some(PrefixSet::from_texts([apple])),
        };
        for (addr, class) in [
            ("172.224.224.9", AsnClass::Vpn),
            ("2a02:26f7:b3c0:4000::7", AsnClass::Vpn),
        ] {
            assert_eq!(layered.lookup(ip(addr)).unwrap().class, class, "{addr}");
        }
        // Same ASN, outside the published ranges: no relay claim.
        assert_ne!(
            layered.lookup(ip("172.224.224.200")).unwrap().class,
            AsnClass::Vpn
        );
    }
}
