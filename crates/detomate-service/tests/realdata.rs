//! The network data layers against the real downloaded data (`demo/data/fetch.sh`).
//! Skipped when the files are absent, so the suite stays hermetic; run `demo/data/fetch.sh`
//! first to exercise it.

use std::net::IpAddr;
use std::path::PathBuf;

use detomate_proto::AsnClass;
use detomate_service::asn::{AsnDb, IpToAsnTsv, LayeredDb};
use detomate_service::asn_types::AsnTypes;
use detomate_service::geo::GeoDb;
use detomate_service::prefixes::PrefixSet;

fn data() -> Option<PathBuf> {
    let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../demo/data");
    [
        "ip2asn-combined.tsv",
        "peeringdb-net.json",
        "geo",
        "hosting",
        "vpn",
    ]
    .iter()
    .all(|f| d.join(f).exists())
    .then_some(d)
}

fn first_address_of(tsv: &str, asn: u32) -> IpAddr {
    tsv.lines()
        .find_map(|l| {
            let c: Vec<_> = l.split('\t').collect();
            (c.len() >= 3 && c[2] == asn.to_string()).then(|| c[0].parse().unwrap())
        })
        .unwrap_or_else(|| panic!("AS{asn} not in the table"))
}

#[test]
fn addresses_we_have_seen_read_correctly() {
    let Some(d) = data() else {
        eprintln!("skipped: run demo/data/fetch.sh");
        return;
    };
    let tsv = std::fs::read_to_string(d.join("ip2asn-combined.tsv")).unwrap();
    let db = LayeredDb {
        base: IpToAsnTsv::parse(&tsv),
        geo: Some(GeoDb::load_dir(&d.join("geo")).unwrap()),
        types: Some(AsnTypes::load(&d.join("peeringdb-net.json")).unwrap()),
        hosting: Some(PrefixSet::load_dir(&d.join("hosting")).unwrap()),
        vpn: Some(PrefixSet::load_dir(&d.join("vpn")).unwrap()),
    };
    let look = |ip: &str| {
        db.lookup(ip.parse().unwrap())
            .unwrap_or_else(|| panic!("{ip}: no record"))
    };

    // A broadband range announced by a Lithuanian-registered ASN, used in the UK: the country is the
    // address's, not the ASN's.
    let lumina = look("82.39.66.1");
    assert_eq!(
        (lumina.asn, lumina.class, lumina.cc.as_deref()),
        (215294, AsnClass::Residential, Some("GB"))
    );
    // A UK home ISP (BT): "Ltd" in the name no longer makes it a business.
    let zen = db.lookup(first_address_of(&tsv, 2856)).unwrap();
    assert_eq!(
        (zen.asn, zen.class, zen.cc.as_deref()),
        (2856, AsnClass::Residential, Some("GB"))
    );
    // Cloud ranges by prefix, even where the ASN's PeeringDB type says Enterprise (Amazon).
    for (ip, asn) in [
        ("52.95.110.1", 16509),
        ("34.102.136.180", 396982),
        ("104.16.0.1", 13335),
    ] {
        let r = look(ip);
        assert_eq!((r.asn, r.class), (asn, AsnClass::Hosting), "{ip}");
    }
    // Every provider list `fetch.sh` pulls must be there and must make its own addresses hosting. A
    // missing file means that provider's ranges quietly stopped counting (Azure was once absent, so a
    // CI runner on Microsoft's network read as an ordinary address): run demo/data/fetch.sh again.
    for file in [
        "azure.txt",
        "oracle.txt",
        "github-actions.txt",
        "digitalocean.csv",
        "linode.csv",
    ] {
        let text = std::fs::read_to_string(d.join("hosting").join(file))
            .unwrap_or_else(|_| panic!("hosting/{file} is missing: run demo/data/fetch.sh"));
        // Some listed prefixes are not announced (no ASN row): check the first few that are.
        let seen: Vec<_> = text
            .lines()
            .filter(|l| !l.starts_with('#'))
            .filter_map(|l| {
                let p = l.split(',').next()?.split('/').next()?;
                p.contains('.').then(|| p.parse::<IpAddr>().ok()).flatten()
            })
            .filter_map(|ip| db.lookup(ip).map(|r| (ip, r)))
            .take(5)
            .collect();
        assert!(!seen.is_empty(), "hosting/{file}: no prefix has an ASN row");
        for (ip, r) in seen {
            assert_eq!(r.class, AsnClass::Hosting, "{file}: {ip} (AS{})", r.asn);
        }
    }
    // PeeringDB calls Cloudflare a Content network, which fronts real people on relays: outside the
    // published ranges that is no evidence either way.
    let resolver = look("1.0.0.1");
    assert_eq!((resolver.asn, resolver.class), (13335, AsnClass::Unknown));
    // A VPN provider's range is its own class: proxy evidence, not bot evidence.
    let vpn_ip = std::fs::read_to_string(d.join("vpn/x4bnet-vpn.txt"))
        .ok()
        .and_then(|t| {
            t.lines().find_map(|l| {
                l.split('/')
                    .next()
                    .filter(|a| a.contains('.'))
                    .and_then(|a| a.parse::<IpAddr>().ok())
            })
        });
    if let Some(ip) = vpn_ip {
        let c = db.lookup(ip).map(|r| r.class);
        assert!(
            matches!(c, Some(AsnClass::Vpn | AsnClass::Hosting)),
            "{ip}: {c:?}"
        );
    }
}
