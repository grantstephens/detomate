//! Country per address range from the five RIRs' delegation files. Owned by AsnGeoLayers agent "GeoAgent".
//! Contract: docs/contracts/service-protocol.md section "Network data layers".

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;

/// Inclusive `(start, end, country)` ranges, sorted by `start`, non-overlapping.
type Ranges<T> = Vec<(T, T, [u8; 2])>;

/// Country by registered address range (not geolocation, but per prefix rather than per ASN).
pub struct RirDelegations {
    v4: Ranges<u32>,
    v6: Ranges<u128>,
}

impl RirDelegations {
    /// Build from the text of delegation files (`delegated-*-extended-latest` format).
    pub fn from_texts<'a>(texts: impl IntoIterator<Item = &'a str>) -> Self {
        let mut v4: Ranges<u32> = Vec::new();
        let mut v6: Ranges<u128> = Vec::new();
        for text in texts {
            for line in text.lines() {
                parse_line(line, &mut v4, &mut v6);
            }
        }
        Self {
            v4: normalize(v4),
            v6: normalize(v6),
        }
    }

    /// Load every `delegated-*` file in `dir`. Error if the directory cannot be read or holds none.
    pub fn load_dir(dir: &Path) -> std::io::Result<Self> {
        let mut paths = Vec::new();
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let is_delegation = entry
                .file_name()
                .to_str()
                .is_some_and(|n| n.starts_with("delegated-"));
            if is_delegation && entry.file_type()?.is_file() {
                paths.push(entry.path());
            }
        }
        if paths.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("no delegated-* files in {}", dir.display()),
            ));
        }
        paths.sort();
        let mut texts = Vec::with_capacity(paths.len());
        for p in &paths {
            let bytes = std::fs::read(p)?;
            texts.push(String::from_utf8_lossy(&bytes).into_owned());
        }
        Ok(Self::from_texts(texts.iter().map(String::as_str)))
    }

    /// Uppercase ISO 3166 country code of the range holding `ip`, if registered.
    pub fn country(&self, ip: IpAddr) -> Option<String> {
        let cc = match ip.to_canonical() {
            IpAddr::V4(a) => find(&self.v4, u32::from(a)),
            IpAddr::V6(a) => find(&self.v6, u128::from(a)),
        }?;
        // Only ASCII uppercase letters are ever stored.
        Some(String::from_utf8_lossy(&cc).into_owned())
    }

    /// Number of ranges held.
    pub fn len(&self) -> usize {
        self.v4.len() + self.v6.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Combined country source: DB-IP Lite style CSV ranges first (geolocation grade), RIR
/// delegation ranges only where the CSV has no range for the address.
pub struct GeoDb {
    v4: Ranges<u32>,
    v6: Ranges<u128>,
    rir: RirDelegations,
}

impl GeoDb {
    /// `csv_texts`: lines `start_ip,end_ip,CC`; `rir_texts`: delegation file contents.
    pub fn from_texts<'a>(
        csv_texts: impl IntoIterator<Item = &'a str>,
        rir_texts: impl IntoIterator<Item = &'a str>,
    ) -> Self {
        let mut v4: Ranges<u32> = Vec::new();
        let mut v6: Ranges<u128> = Vec::new();
        for text in csv_texts {
            for line in text.lines() {
                parse_csv_line(line, &mut v4, &mut v6);
            }
        }
        Self {
            v4: normalize(v4),
            v6: normalize(v6),
            rir: RirDelegations::from_texts(rir_texts),
        }
    }

    /// Load every `*.csv` and every `delegated-*` file in `dir`. Error on I/O failure or when
    /// the directory holds neither.
    pub fn load_dir(dir: &Path) -> std::io::Result<Self> {
        let (mut csvs, mut rirs) = (Vec::new(), Vec::new());
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if !entry.file_type()?.is_file() && !entry.path().is_file() {
                continue;
            }
            if name.ends_with(".csv") {
                csvs.push(entry.path());
            } else if name.starts_with("delegated-") {
                rirs.push(entry.path());
            }
        }
        if csvs.is_empty() && rirs.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("no *.csv or delegated-* files in {}", dir.display()),
            ));
        }
        csvs.sort();
        rirs.sort();
        let read = |paths: &[std::path::PathBuf]| -> std::io::Result<Vec<String>> {
            paths
                .iter()
                .map(|p| Ok(String::from_utf8_lossy(&std::fs::read(p)?).into_owned()))
                .collect()
        };
        let (c, r) = (read(&csvs)?, read(&rirs)?);
        Ok(Self::from_texts(
            c.iter().map(String::as_str),
            r.iter().map(String::as_str),
        ))
    }

    /// Uppercase country code: CSV range if any, else the RIR range.
    pub fn country(&self, ip: IpAddr) -> Option<String> {
        let cc = match ip.to_canonical() {
            IpAddr::V4(a) => find(&self.v4, u32::from(a)),
            IpAddr::V6(a) => find(&self.v6, u128::from(a)),
        };
        match cc {
            Some(cc) => Some(String::from_utf8_lossy(&cc).into_owned()),
            None => self.rir.country(ip),
        }
    }

    /// Number of ranges held (both sources).
    pub fn len(&self) -> usize {
        self.v4.len() + self.v6.len() + self.rir.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Parse `start_ip,end_ip,CC`; skip anything malformed, mixed-family, reversed or `ZZ`.
fn parse_csv_line(line: &str, v4: &mut Ranges<u32>, v6: &mut Ranges<u128>) {
    let mut f = line.trim().split(',').map(|s| s.trim().trim_matches('"'));
    let (Some(a), Some(b), Some(cc)) = (f.next(), f.next(), f.next()) else {
        return;
    };
    let Some(cc) = parse_cc(cc) else { return };
    match (a.parse::<IpAddr>(), b.parse::<IpAddr>()) {
        (Ok(IpAddr::V4(a)), Ok(IpAddr::V4(b))) => {
            let (a, b) = (u32::from(a), u32::from(b));
            if a <= b {
                v4.push((a, b, cc));
            }
        }
        (Ok(IpAddr::V6(a)), Ok(IpAddr::V6(b))) => {
            let (a, b) = (u128::from(a), u128::from(b));
            if a <= b {
                v6.push((a, b, cc));
            }
        }
        _ => {}
    }
}

/// Parse one `registry|cc|type|start|value|date|status|...` row; ignore anything that is not a
/// usable allocated/assigned IPv4/IPv6 record.
fn parse_line(line: &str, v4: &mut Ranges<u32>, v6: &mut Ranges<u128>) {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return;
    }
    let mut f = line.split('|');
    let (_registry, cc, kind, start, value) =
        match (f.next(), f.next(), f.next(), f.next(), f.next()) {
            (Some(r), Some(c), Some(k), Some(s), Some(v)) => (r, c, k, s, v),
            _ => return,
        };
    let _date = f.next();
    match f.next() {
        Some("allocated" | "assigned") => {}
        _ => return,
    }
    let Some(cc) = parse_cc(cc) else { return };
    match kind {
        "ipv4" => {
            let Ok(start) = start.parse::<Ipv4Addr>() else {
                return;
            };
            let Ok(count) = value.parse::<u64>() else {
                return;
            };
            let start = u64::from(u32::from(start));
            if count == 0 {
                return;
            }
            let Some(end) = start.checked_add(count - 1) else {
                return;
            };
            let Ok(end) = u32::try_from(end) else { return };
            v4.push((start as u32, end, cc));
        }
        "ipv6" => {
            let Ok(start) = start.parse::<Ipv6Addr>() else {
                return;
            };
            let Ok(len) = value.parse::<u32>() else {
                return;
            };
            if len > 128 {
                return;
            }
            let host = u128::MAX.checked_shr(len).unwrap_or(0);
            let start = u128::from(start) & !host;
            v6.push((start, start | host, cc));
        }
        _ => {}
    }
}

/// Two ASCII letters, uppercased; `ZZ` (and `*`, digits, anything else) is not a country.
fn parse_cc(cc: &str) -> Option<[u8; 2]> {
    let b = cc.as_bytes();
    if b.len() != 2 || !b.iter().all(u8::is_ascii_alphabetic) {
        return None;
    }
    let cc = [b[0].to_ascii_uppercase(), b[1].to_ascii_uppercase()];
    (cc != *b"ZZ").then_some(cc)
}

/// Sort by start and resolve overlaps (RIR files should not have any): earlier range wins, a
/// later one is clipped to what is left or dropped when fully covered.
fn normalize<T>(mut ranges: Ranges<T>) -> Ranges<T>
where
    T: Ord + Copy + Bounded,
{
    ranges.sort_unstable_by_key(|&(s, e, _)| (s, e));
    let mut out: Ranges<T> = Vec::with_capacity(ranges.len());
    for (mut s, e, cc) in ranges {
        if let Some(&(_, prev_end, _)) = out.last() {
            if s <= prev_end {
                if e <= prev_end {
                    continue;
                }
                // prev_end < e <= MAX, so the successor exists.
                s = prev_end.succ();
            }
        }
        out.push((s, e, cc));
    }
    out.shrink_to_fit();
    out
}

/// Successor for the two address integer widths.
trait Bounded {
    fn succ(self) -> Self;
}

impl Bounded for u32 {
    fn succ(self) -> Self {
        self.saturating_add(1)
    }
}

impl Bounded for u128 {
    fn succ(self) -> Self {
        self.saturating_add(1)
    }
}

fn find<T: Ord + Copy>(ranges: &Ranges<T>, ip: T) -> Option<[u8; 2]> {
    let i = ranges.partition_point(|&(start, _, _)| start <= ip);
    let &(_, end, cc) = ranges.get(i.checked_sub(1)?)?;
    (ip <= end).then_some(cc)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
# comment
2|ripencc|1797375599|261535|19700101|20261215|+0100
ripencc|*|ipv4|*|101524|summary
ripencc|*|asn|*|48687|summary
ripencc|GB|ipv4|198.18.0.0|65536|20010101|allocated|abc
ripencc|PS|ipv4|1.178.112.0|4096|20071126|allocated|abc
ripencc|DE|ipv4|10.0.0.0|768|20071126|assigned|abc
ripencc|FR|ipv4|20.0.0.0|256|20071126|reserved|abc
ripencc|ZZ|ipv4|30.0.0.0|256|20071126|allocated|abc
ripencc|GB|asn|3333|1|20071126|allocated|abc
ripencc|GB|ipv6|2a00:1450::|32|20071126|allocated|abc
ripencc|se|ipv6|2001:db8::|48|20071126|assigned|abc
";

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn cc(db: &RirDelegations, s: &str) -> Option<String> {
        db.country(ip(s))
    }

    #[test]
    fn ipv4_boundaries() {
        let db = RirDelegations::from_texts([SAMPLE]);
        assert_eq!(cc(&db, "198.18.48.1").as_deref(), Some("GB"));
        assert_eq!(cc(&db, "198.18.0.0").as_deref(), Some("GB"));
        assert_eq!(cc(&db, "198.18.255.255").as_deref(), Some("GB"));
        assert_eq!(cc(&db, "83.215.255.255"), None);
        assert_eq!(cc(&db, "83.217.0.0"), None);
        assert_eq!(cc(&db, "1.178.112.0").as_deref(), Some("PS"));
        assert_eq!(cc(&db, "1.178.127.255").as_deref(), Some("PS"));
        assert_eq!(cc(&db, "1.178.128.0"), None);
    }

    #[test]
    fn non_cidr_ipv4_count() {
        // 768 addresses: 10.0.0.0 - 10.0.2.255
        let db = RirDelegations::from_texts([SAMPLE]);
        assert_eq!(cc(&db, "10.0.2.255").as_deref(), Some("DE"));
        assert_eq!(cc(&db, "10.0.3.0"), None);
    }

    #[test]
    fn ipv6_boundaries_and_lowercase_cc() {
        let db = RirDelegations::from_texts([SAMPLE]);
        assert_eq!(cc(&db, "2a00:1450:4009::1").as_deref(), Some("GB"));
        assert_eq!(cc(&db, "2a00:1450::").as_deref(), Some("GB"));
        assert_eq!(
            cc(&db, "2a00:1450:ffff:ffff:ffff:ffff:ffff:ffff").as_deref(),
            Some("GB")
        );
        assert_eq!(cc(&db, "2a00:1451::"), None);
        assert_eq!(cc(&db, "2a00:144f:ffff::"), None);
        assert_eq!(cc(&db, "2001:db8:0:ffff::1").as_deref(), Some("SE"));
        assert_eq!(cc(&db, "2001:db8:1::"), None);
    }

    #[test]
    fn skips_non_allocated_summary_zz_and_asn_rows() {
        let db = RirDelegations::from_texts([SAMPLE]);
        assert_eq!(cc(&db, "20.0.0.1"), None); // reserved
        assert_eq!(cc(&db, "30.0.0.1"), None); // ZZ
        assert_eq!(db.len(), 5); // GB v4, PS v4, DE v4, GB v6, SE v6
        assert!(!db.is_empty());
    }

    #[test]
    fn ipv4_mapped_ipv6_uses_v4_table() {
        let db = RirDelegations::from_texts([SAMPLE]);
        assert_eq!(cc(&db, "::ffff:198.18.48.1").as_deref(), Some("GB"));
    }

    #[test]
    fn address_space_edges() {
        let db = RirDelegations::from_texts(["r|AU|ipv4|0.0.0.0|256|d|allocated\n\
             r|NZ|ipv4|255.255.255.0|256|d|allocated\n\
             r|JP|ipv6|::|1|d|allocated\n\
             r|US|ipv6|8000::|1|d|allocated\n"]);
        assert_eq!(cc(&db, "0.0.0.0").as_deref(), Some("AU"));
        assert_eq!(cc(&db, "255.255.255.255").as_deref(), Some("NZ"));
        assert_eq!(cc(&db, "::1").as_deref(), Some("JP"));
        assert_eq!(
            cc(&db, "ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff").as_deref(),
            Some("US")
        );
    }

    #[test]
    fn prefix_length_extremes() {
        let db = RirDelegations::from_texts(["r|DE|ipv6|2001:db8::1|128|d|allocated\n\
             r|XX|ipv6|2003::|129|d|allocated\n"]);
        assert_eq!(db.len(), 1); // /129 dropped
        assert_eq!(cc(&db, "2001:db8::1").as_deref(), Some("DE"));
        assert_eq!(cc(&db, "2001:db8::").as_deref(), None);
        assert_eq!(cc(&db, "2001:db8::2").as_deref(), None);

        // /0 covers everything (host bits of the start are masked off) and swallows nested rows.
        let db = RirDelegations::from_texts(["r|DE|ipv6|2001:db8::1|128|d|allocated\n\
             r|FR|ipv6|2002::|0|d|allocated\n"]);
        assert_eq!(db.len(), 1);
        assert_eq!(cc(&db, "2001:db8::1").as_deref(), Some("FR"));
        assert_eq!(cc(&db, "ffff::").as_deref(), Some("FR"));
    }

    #[test]
    fn overlap_first_wins_and_clips() {
        let db = RirDelegations::from_texts(["r|AA|ipv4|10.0.0.0|256|d|allocated\n\
             r|BB|ipv4|10.0.0.64|16|d|allocated\n\
             r|CC|ipv4|10.0.0.128|256|d|allocated\n"]);
        assert_eq!(cc(&db, "10.0.0.70").as_deref(), Some("AA"));
        assert_eq!(cc(&db, "10.0.0.255").as_deref(), Some("AA"));
        assert_eq!(cc(&db, "10.0.1.0").as_deref(), Some("CC"));
        assert_eq!(cc(&db, "10.0.1.127").as_deref(), Some("CC"));
        assert_eq!(cc(&db, "10.0.1.128"), None);
    }

    #[test]
    fn unsorted_input_and_multiple_texts() {
        let a = "r|AA|ipv4|50.0.0.0|256|d|allocated\n";
        let b = "r|BB|ipv4|40.0.0.0|256|d|allocated\n";
        let db = RirDelegations::from_texts([a, b]);
        assert_eq!(cc(&db, "40.0.0.9").as_deref(), Some("BB"));
        assert_eq!(cc(&db, "50.0.0.9").as_deref(), Some("AA"));
    }

    #[test]
    fn malformed_input_is_ignored() {
        let junk = "\
|||||
a|b
ripencc|GB|ipv4|not-an-ip|256|d|allocated
ripencc|GB|ipv4|1.2.3.4|abc|d|allocated
ripencc|GB|ipv4|1.2.3.4|-5|d|allocated
ripencc|GB|ipv4|1.2.3.4|0|d|allocated
ripencc|GB|ipv4|1.2.3.4|99999999999999999999999|d|allocated
ripencc|GB|ipv4|255.255.255.0|257|d|allocated
ripencc|GB|ipv4|1.2.3.4|256|d
ripencc|GB|ipv4|1.2.3.4|256|d|
ripencc|GBR|ipv4|1.2.3.4|256|d|allocated
ripencc|1B|ipv4|1.2.3.4|256|d|allocated
ripencc|G|ipv4|1.2.3.4|256|d|allocated
ripencc|GB|ipv6|zzzz::|32|d|allocated
ripencc|GB|ipv6|2001::|-1|d|allocated
ripencc|GB|ipv6|2001::|99999999999|d|allocated
ripencc|GB|unknown|1.2.3.4|256|d|allocated
\u{feff}\u{0}\u{fffd}|\u{fffd}|ipv4
";
        let db = RirDelegations::from_texts([junk, ""]);
        assert!(db.is_empty());
        assert_eq!(cc(&db, "1.2.3.5"), None);
    }

    #[test]
    fn crlf_and_trailing_fields() {
        let db = RirDelegations::from_texts(["r|gb|ipv4|9.9.9.0|256|d|allocated|id|extra\r\n"]);
        assert_eq!(cc(&db, "9.9.9.200").as_deref(), Some("GB"));
    }

    const CSV: &str = "\
198.18.48.0,198.18.55.255,GB
0.0.0.0,0.0.0.255,AU
255.255.255.0,255.255.255.255,NZ
10.0.0.0,10.0.0.255,ZZ
bad line
1.2.3.4,1.2.3.1,US
1.2.3.4,::1,US
\"2001:db8::\",\"2001:db8::ffff\",\"SE\"
:: ,::,JP
ffff:ffff:ffff:ffff:ffff:ffff:ffff:ff00,ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff,US
";

    #[test]
    fn geodb_csv_parsing_and_boundaries() {
        let db = GeoDb::from_texts([CSV], []);
        assert_eq!(db.len(), 6);
        let c = |s: &str| db.country(ip(s)).as_deref().map(str::to_owned);
        assert_eq!(c("198.18.48.0").as_deref(), Some("GB"));
        assert_eq!(c("198.18.55.255").as_deref(), Some("GB"));
        assert_eq!(c("198.18.56.0"), None);
        assert_eq!(c("0.0.0.0").as_deref(), Some("AU"));
        assert_eq!(c("255.255.255.255").as_deref(), Some("NZ"));
        assert_eq!(c("10.0.0.1"), None); // ZZ
        assert_eq!(c("2001:db8::ffff").as_deref(), Some("SE"));
        assert_eq!(c("2001:db8::1:0"), None);
        assert_eq!(c("::").as_deref(), Some("JP"));
        assert_eq!(
            c("ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff").as_deref(),
            Some("US")
        );
    }

    #[test]
    fn geodb_csv_beats_rir_and_rir_fills_gaps() {
        let rir = "ripencc|AT|ipv4|198.18.32.0|8192|20040225|allocated|x\n\
                   ripencc|FR|ipv6|2a00::|32|20040225|allocated|x\n";
        let db = GeoDb::from_texts(["198.18.48.0,198.18.55.255,GB\n"], [rir]);
        assert_eq!(cc_of(&db, "198.18.48.1").as_deref(), Some("GB"));
        assert_eq!(cc_of(&db, "198.18.40.1").as_deref(), Some("AT"));
        assert_eq!(cc_of(&db, "198.18.56.0").as_deref(), Some("AT"));
        assert_eq!(cc_of(&db, "198.18.64.0"), None);
        assert_eq!(cc_of(&db, "2a00::1").as_deref(), Some("FR"));
        assert_eq!(cc_of(&db, "::ffff:198.18.48.1").as_deref(), Some("GB"));
    }

    #[test]
    fn geodb_overlapping_csv_and_load_dir() {
        let db = GeoDb::from_texts(["1.0.0.0,1.0.0.99,AA\n1.0.0.50,1.0.0.199,BB\n"], []);
        assert_eq!(cc_of(&db, "1.0.0.60").as_deref(), Some("AA"));
        assert_eq!(cc_of(&db, "1.0.0.199").as_deref(), Some("BB"));
        assert_eq!(cc_of(&db, "1.0.0.200"), None);

        let dir = std::env::temp_dir().join(format!("detomate-geodb-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(GeoDb::load_dir(&dir).is_err());
        std::fs::write(dir.join("x.txt"), "1.0.0.0,1.0.0.9,AA\n").unwrap();
        assert!(GeoDb::load_dir(&dir).is_err());
        std::fs::write(dir.join("a.csv"), b"9.9.9.0,9.9.9.255,US\n\xff\n").unwrap();
        std::fs::write(
            dir.join("delegated-x"),
            "r|AU|ipv4|1.1.1.0|256|d|allocated\n",
        )
        .unwrap();
        let db = GeoDb::load_dir(&dir).unwrap();
        assert_eq!(cc_of(&db, "9.9.9.9").as_deref(), Some("US"));
        assert_eq!(cc_of(&db, "1.1.1.1").as_deref(), Some("AU"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn cc_of(db: &GeoDb, s: &str) -> Option<String> {
        db.country(ip(s))
    }

    #[test]
    fn empty_db() {
        let db = RirDelegations::from_texts(std::iter::empty());
        assert!(db.is_empty());
        assert_eq!(cc(&db, "8.8.8.8"), None);
        assert_eq!(cc(&db, "::1"), None);
    }

    #[test]
    fn load_dir_reads_delegated_files_lossily() {
        let dir = std::env::temp_dir().join(format!("detomate-geo-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut bytes = b"r|GB|ipv4|9.9.9.0|256|d|allocated\n".to_vec();
        bytes.extend_from_slice(b"\xff\xfe garbage line\n");
        std::fs::write(dir.join("delegated-ripencc-extended-latest"), bytes).unwrap();
        std::fs::write(
            dir.join("delegated-apnic-extended-latest"),
            "r|AU|ipv4|1.1.1.0|256|d|allocated\n",
        )
        .unwrap();
        std::fs::write(dir.join("other.txt"), "r|US|ipv4|8.8.8.0|256|d|allocated\n").unwrap();

        let db = RirDelegations::load_dir(&dir).unwrap();
        assert_eq!(cc(&db, "9.9.9.9").as_deref(), Some("GB"));
        assert_eq!(cc(&db, "1.1.1.1").as_deref(), Some("AU"));
        assert_eq!(cc(&db, "8.8.8.8"), None);
        assert_eq!(db.len(), 2);

        std::fs::remove_file(dir.join("delegated-ripencc-extended-latest")).unwrap();
        std::fs::remove_file(dir.join("delegated-apnic-extended-latest")).unwrap();
        assert!(RirDelegations::load_dir(&dir).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(RirDelegations::load_dir(&dir).is_err());
    }
}
