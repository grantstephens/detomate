//! Sets of address prefixes (hosting ranges, VPN ranges). Owned by "PrefixAgent".
//! Contract: docs/contracts/service-protocol.md section "Network data layers".

use std::net::IpAddr;
use std::path::Path;

/// A set of CIDR prefixes with fast membership tests.
///
/// Prefixes are stored as sorted, non-overlapping, non-adjacent inclusive
/// ranges (one list per address family), so a lookup is one binary search.
pub struct PrefixSet {
    v4: Vec<(u32, u32)>,
    v6: Vec<(u128, u128)>,
}

/// Sort and merge overlapping or touching inclusive ranges in place.
fn merge<T>(ranges: &mut Vec<(T, T)>)
where
    T: Copy + Ord + std::ops::Add<Output = T> + From<u8>,
{
    if ranges.len() < 2 {
        return;
    }
    ranges.sort_unstable();
    let one = T::from(1u8);
    let mut out = 0;
    for i in 1..ranges.len() {
        let (start, end) = ranges[i];
        let cur_end = ranges[out].1;
        // `cur_end + 1` cannot overflow when `start > cur_end` is false only
        // for cur_end == MAX, in which case `start <= cur_end` already holds.
        if start <= cur_end || start == cur_end + one {
            if end > cur_end {
                ranges[out].1 = end;
            }
        } else {
            out += 1;
            ranges[out] = (start, end);
        }
    }
    ranges.truncate(out + 1);
}

fn contains_in<T: Copy + Ord>(ranges: &[(T, T)], x: T) -> bool {
    // First range whose start is > x; the candidate is the one before it.
    let i = ranges.partition_point(|&(start, _)| start <= x);
    i > 0 && x <= ranges[i - 1].1
}

/// Parse one line into an inclusive range. `None` for anything unusable.
fn parse_line(line: &str) -> Option<Range> {
    let line = line.split('#').next().unwrap_or("");
    // A CSV row (Apple's egress list: `172.224.224.0/27,GB,GB-ENG,London,`) starts with its prefix.
    let token = line.split_whitespace().next()?.split(',').next()?;
    let (addr, len) = match token.split_once('/') {
        Some((a, l)) => (a, Some(l.parse::<u8>().ok()?)),
        None => (token, None),
    };
    match addr.parse::<IpAddr>().ok()? {
        IpAddr::V4(a) => {
            let len = len.unwrap_or(32);
            if len > 32 {
                return None;
            }
            let mask = if len == 0 { 0 } else { u32::MAX << (32 - len) };
            let start = u32::from(a) & mask;
            Some(Range::V4(start, start | !mask))
        }
        IpAddr::V6(a) => {
            let len = len.unwrap_or(128);
            if len > 128 {
                return None;
            }
            let mask = if len == 0 {
                0
            } else {
                u128::MAX << (128 - len)
            };
            let start = u128::from(a) & mask;
            Some(Range::V6(start, start | !mask))
        }
    }
}

enum Range {
    V4(u32, u32),
    V6(u128, u128),
}

impl PrefixSet {
    /// Build from CIDR list texts (one prefix per line, `#` comments, blanks ignored, bad lines skipped).
    pub fn from_texts<'a>(texts: impl IntoIterator<Item = &'a str>) -> Self {
        let mut v4 = Vec::new();
        let mut v6 = Vec::new();
        for text in texts {
            for line in text.lines() {
                match parse_line(line) {
                    Some(Range::V4(s, e)) => v4.push((s, e)),
                    Some(Range::V6(s, e)) => v6.push((s, e)),
                    None => {}
                }
            }
        }
        merge(&mut v4);
        merge(&mut v6);
        v4.shrink_to_fit();
        v6.shrink_to_fit();
        Self { v4, v6 }
    }

    /// Load every `*.txt` and `*.csv` file in `dir`: one prefix per line, and for a CSV file the
    /// first column (Apple's published iCloud Private Relay egress list,
    /// `https://mask-api.icloud.com/egress-ip-ranges.csv`, has the form `prefix,country,region,city,`).
    /// A missing directory is an I/O error; an empty one is an empty set.
    pub fn load_dir(dir: &Path) -> std::io::Result<Self> {
        let mut texts = Vec::new();
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            let listed = path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("txt") || e.eq_ignore_ascii_case("csv"));
            if listed && path.is_file() {
                texts.push(String::from_utf8_lossy(&std::fs::read(&path)?).into_owned());
            }
        }
        Ok(Self::from_texts(texts.iter().map(String::as_str)))
    }

    pub fn contains(&self, ip: IpAddr) -> bool {
        match ip {
            IpAddr::V4(a) => contains_in(&self.v4, u32::from(a)),
            IpAddr::V6(a) => match a.to_ipv4_mapped() {
                Some(m) => contains_in(&self.v4, u32::from(m)),
                None => contains_in(&self.v6, u128::from(a)),
            },
        }
    }

    /// Number of (merged) prefixes held.
    pub fn len(&self) -> usize {
        self.v4.len() + self.v6.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    fn set(text: &str) -> PrefixSet {
        PrefixSet::from_texts([text])
    }

    #[test]
    fn v4_boundaries() {
        let s = set("10.0.0.0/24\n");
        assert!(!s.contains(ip("9.255.255.255")));
        assert!(s.contains(ip("10.0.0.0")));
        assert!(s.contains(ip("10.0.0.255")));
        assert!(!s.contains(ip("10.0.1.0")));
        assert_eq!(s.len(), 1);
    }

    #[test]
    fn v6_boundaries() {
        let s = set("2001:db8::/32\n");
        assert!(!s.contains(ip("2001:db7:ffff:ffff:ffff:ffff:ffff:ffff")));
        assert!(s.contains(ip("2001:db8::")));
        assert!(s.contains(ip("2001:db8:ffff:ffff:ffff:ffff:ffff:ffff")));
        assert!(!s.contains(ip("2001:db9::")));
        // Families do not leak into each other.
        assert!(!s.contains(ip("32.1.13.184")));
    }

    #[test]
    fn host_bits_are_masked() {
        let s = set("198.51.100.77/24\n2001:db8::1234/64\n");
        assert!(s.contains(ip("198.51.100.0")));
        assert!(s.contains(ip("198.51.100.255")));
        assert!(s.contains(ip("2001:db8::")));
        assert!(s.contains(ip("2001:db8:0:0:ffff::1")));
        assert!(!s.contains(ip("2001:db8:0:1::")));
    }

    #[test]
    fn merges_overlapping_nested_and_adjacent() {
        let s = set(
            "10.0.0.0/25\n10.0.0.128/25\n10.0.0.0/24\n10.0.1.0/24\n10.0.3.0/24\n10.0.0.64/26\n",
        );
        // /24 + /24 adjacent merge into 10.0.0.0-10.0.1.255; 10.0.3.0/24 stays apart.
        assert_eq!(s.len(), 2);
        assert!(s.contains(ip("10.0.1.255")));
        assert!(!s.contains(ip("10.0.2.0")));
        assert!(s.contains(ip("10.0.3.0")));
        assert!(!s.contains(ip("10.0.4.0")));
    }

    #[test]
    fn merges_across_texts_and_orders() {
        let s = PrefixSet::from_texts([
            "10.0.1.0/24\n",
            "10.0.0.0/24\n2001:db8::/33\n2001:db8:8000::/33\n",
        ]);
        assert_eq!(s.len(), 2);
        assert!(s.contains(ip("10.0.0.0")));
        assert!(s.contains(ip("10.0.1.255")));
        assert!(s.contains(ip("2001:db8:ffff::1")));
    }

    #[test]
    fn extreme_ranges_do_not_overflow() {
        let s = set("0.0.0.0/1\n128.0.0.0/1\n255.255.255.255/32\n::/0\n");
        assert!(s.contains(ip("0.0.0.0")));
        assert!(s.contains(ip("255.255.255.255")));
        assert!(s.contains(ip("::")));
        assert!(s.contains(ip("ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff")));
        assert_eq!(s.len(), 2);
        let t = set("255.255.255.255/32\n255.255.255.0/24\n");
        assert_eq!(t.len(), 1);
        assert!(t.contains(ip("255.255.255.0")));
        assert!(!t.contains(ip("255.255.254.255")));
    }

    #[test]
    fn slash_zero_and_host_routes() {
        let s = set("0.0.0.0/0\n");
        assert!(s.contains(ip("1.2.3.4")));
        assert!(s.contains(ip("255.255.255.255")));
        assert!(!s.contains(ip("2001:db8::1")));
        let h = set("1.2.3.4/32\n2001:db8::1/128\n9.9.9.9\n");
        assert!(h.contains(ip("1.2.3.4")));
        assert!(!h.contains(ip("1.2.3.5")));
        assert!(h.contains(ip("2001:db8::1")));
        assert!(!h.contains(ip("2001:db8::2")));
        assert!(h.contains(ip("9.9.9.9")));
    }

    #[test]
    fn comments_blanks_and_garbage_are_skipped() {
        let text = "# header\n\n   \n1.1.1.0/24 # cloudflare\n  2.2.2.0/24  \r\n\
                    garbage\n1.2.3.4/33\n1.2.3.4/-1\n1.2.3.4/\n/24\n::1/129\n300.1.1.1/8\n\
                    99999999999999999999/8\n1.1.1.1/999999999999\n3.3.3.0/24 extra columns\n\
                    ###\n#4.4.4.0/24\n";
        let s = set(text);
        assert_eq!(s.len(), 3);
        assert!(s.contains(ip("1.1.1.1")));
        assert!(s.contains(ip("2.2.2.2")));
        assert!(s.contains(ip("3.3.3.3")));
        assert!(!s.contains(ip("4.4.4.4")));
        assert!(!s.contains(ip("1.2.3.4")));
    }

    #[test]
    fn ipv4_mapped_ipv6_matches_ipv4_set() {
        let s = set("1.1.1.0/24\n");
        assert!(s.contains(ip("::ffff:1.1.1.1")));
        assert!(!s.contains(ip("::ffff:1.1.2.1")));
    }

    #[test]
    fn empty_set() {
        let s = PrefixSet::from_texts(std::iter::empty());
        assert!(s.is_empty());
        assert!(!s.contains(ip("1.1.1.1")));
        assert!(!s.contains(ip("::1")));
    }

    #[test]
    fn load_dir_reads_txt_and_csv_and_tolerates_bad_bytes() {
        let dir = std::env::temp_dir().join(format!("detomate-prefixes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub.txt")).unwrap();
        std::fs::write(dir.join("a.txt"), b"10.0.0.0/8\n").unwrap();
        std::fs::write(dir.join("b.TXT"), b"\xff\xfe junk\n2001:db8::/32\n").unwrap();
        std::fs::write(dir.join("c.csv"), b"11.0.0.0/8\n").unwrap();
        let s = PrefixSet::load_dir(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        // 10/8 and 11/8 touch and merge into one range.
        assert_eq!(s.len(), 2);
        assert!(s.contains(ip("10.1.2.3")));
        assert!(s.contains(ip("2001:db8::1")));
        assert!(s.contains(ip("11.1.2.3")));
    }

    #[test]
    fn apple_egress_csv_rows_give_their_prefixes_and_junk_is_ignored() {
        // The published file: `prefix,country,region,city,` per line, IPv4 and IPv6 mixed.
        let csv = "172.224.224.0/27,GB,GB-ENG,London,\n\
                   2a02:26f7:b3c0:4000::/64,GB,GB-ENG,London,\n\
                   \n\
                   prefix,country,region,city\n\
                   not-an-address,GB,x,y,\n\
                   300.1.1.0/24,GB,x,y,\n\
                   172.224.226.0/33,GB,x,y,\n\
                   # a comment\n\
                   104.28.0.9/24,DE,DE-BE,Berlin,\n";
        let s = PrefixSet::from_texts([csv]);
        assert_eq!(s.len(), 3);
        assert!(s.contains(ip("172.224.224.31")));
        assert!(!s.contains(ip("172.224.224.32")));
        assert!(s.contains(ip("2a02:26f7:b3c0:4000:ffff::1")));
        assert!(!s.contains(ip("2a02:26f7:b3c0:4001::")));
        // Host bits are masked, as for any prefix.
        assert!(s.contains(ip("104.28.0.200")));
        assert!(!s.contains(ip("172.224.226.1")));
    }

    #[test]
    fn load_dir_missing_is_error_and_empty_is_empty() {
        let dir =
            std::env::temp_dir().join(format!("detomate-prefixes-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(PrefixSet::load_dir(&dir).is_err());
        std::fs::create_dir_all(&dir).unwrap();
        let s = PrefixSet::load_dir(&dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(s.is_empty());
    }
}
