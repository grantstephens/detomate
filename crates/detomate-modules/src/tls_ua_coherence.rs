//! `tls_ua_coherence`: does the TLS handshake shape match what the user agent claims?
//!
//! Reads only `sig.ja4` and `sig.ua`. There is no list of known fingerprints:
//! the module checks internal coherence between the claimed client and the
//! handshake (ALPN, SNI, protocol version). It is a weak, passive signal; a
//! forged UA plus a browser-shaped handshake passes.

use detomate_core::{Module, TOOL_UA_REASONS};
use detomate_proto::{
    Direction, Feed, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion, Silence, Stage, Value,
};

use crate::ua::{self, Family};
use crate::util;

/// The two findings that name a known tool. The funnel counts them as a corroborating module of
/// their own (`detomate_core::TOOL_UA_REASONS`), so these strings are part of the contract.
const WHY_LIBRARY: &str = TOOL_UA_REASONS[0];
const WHY_HEADLESS: &str = TOOL_UA_REASONS[1];

// UNVERIFIED: recalibrate from record-mode data (M5)
const STR_LIBRARY: f32 = 0.6;
// UNVERIFIED: recalibrate from record-mode data (M5). Seen as 100% of stock automation
// (playwright, puppeteer) that does not override the UA; stealth stacks and spoofed UAs hide it.
const STR_HEADLESS: f32 = 0.6;
// UNVERIFIED: recalibrate from record-mode data (M5)
const STR_NO_UA: f32 = 0.4;
// UNVERIFIED: recalibrate from record-mode data (M5)
const STR_NO_H2: f32 = 0.5;
// UNVERIFIED: recalibrate from record-mode data (M5)
const STR_NO_SNI: f32 = 0.4;
// UNVERIFIED: recalibrate from record-mode data (M5)
const STR_OLD_TLS: f32 = 0.4;
// UNVERIFIED: recalibrate from record-mode data (M5)
const STR_HUMAN: f32 = 0.2;
// UNVERIFIED: recalibrate from record-mode data (M5)
const MODERN_MAJOR_CHROMIUM_FIREFOX: u32 = 100;
// UNVERIFIED: recalibrate from record-mode data (M5)
const MODERN_MAJOR_SAFARI: u32 = 15;

/// The JA4 `a` section (first 10 characters), borrowed from the input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Ja4Prefix<'a> {
    /// Two ASCII characters, e.g. `13`, `12`, `s3`, `00`.
    ver: &'a str,
    /// SNI flag: `d` (domain present) or `i` (IP / absent).
    sni: u8,
    /// ALPN first/last character pair, e.g. `h2`, `h3`, `h1`, `00`.
    alpn: &'a str,
}

impl Ja4Prefix<'_> {
    fn sni_present(&self) -> bool {
        self.sni == b'd'
    }

    fn alpn_modern(&self) -> bool {
        matches!(self.alpn, "h2" | "h3")
    }

    fn alpn_legacy(&self) -> bool {
        matches!(self.alpn, "h1" | "00")
    }

    fn is_tls13(&self) -> bool {
        self.ver == "13"
    }

    /// TLS 1.2 or lower (including SSL 3 / 2). `00` (unknown) is not "old".
    fn is_old_tls(&self) -> bool {
        matches!(self.ver, "12" | "11" | "10" | "s3" | "s2")
    }
}

/// Parse the first 10 characters of a JA4 string. `None` if the string is
/// shorter than 10 bytes, not ASCII, or does not have the JA4 shape
/// (`<t|q|d><2 ver><d|i><2 digits><2 digits><2 alnum>` then end or `_`).
fn parse_ja4(s: &str) -> Option<Ja4Prefix<'_>> {
    if !s.is_ascii() {
        return None;
    }
    let b = s.as_bytes();
    if b.len() < 10 || (b.len() > 10 && b[10] != b'_') {
        return None;
    }
    let proto = b[0];
    if !matches!(proto, b't' | b'q' | b'd') {
        return None;
    }
    let sni = b[3];
    if !matches!(sni, b'd' | b'i') {
        return None;
    }
    if !b[1..3].iter().all(u8::is_ascii_alphanumeric)
        || !b[4..8].iter().all(u8::is_ascii_digit)
        || !b[8..10].iter().all(u8::is_ascii_alphanumeric)
    {
        return None;
    }
    // All ASCII, so these byte ranges are valid char boundaries.
    Some(Ja4Prefix {
        ver: &s[1..3],
        sni,
        alpn: &s[8..10],
    })
}

fn family_name(f: Family) -> &'static str {
    match f {
        Family::Chrome => "chrome",
        Family::Edge => "edge",
        Family::Firefox => "firefox",
        Family::Safari => "safari",
        Family::Library(_) => "library",
        Family::Other => "other",
    }
}

pub struct TlsUaCoherence {
    decl: ModuleDecl,
}

impl TlsUaCoherence {
    pub fn new() -> Self {
        let needs: [Need; 0] = [];
        Self {
            decl: util::decl(
                "tls_ua_coherence",
                Stage::Passive,
                &needs,
                &[Feed::Bot],
                Silence::Ignore,
                0.4,
                0.5,
            ),
        }
    }
}

impl Default for TlsUaCoherence {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for TlsUaCoherence {
    fn decl(&self) -> &ModuleDecl {
        &self.decl
    }

    fn run(&self, input: &ModuleInput) -> ModuleOutput {
        // A header we cannot read is as good as absent. The user agent alone can still be
        // damning (self-declared library or headless browser), so JA4 is not required for those.
        let ja4 = input.sig.ja4.as_deref().and_then(parse_ja4);

        let ua_str = input.sig.ua.as_deref().filter(|s| !s.trim().is_empty());
        let parsed = ua_str.map(ua::parse);
        let fam = parsed.map_or("none", |u| family_name(u.family));
        let claims_browser = parsed.is_some_and(|u| u.claims_browser());

        // Candidate findings in contract order; the strongest wins, earliest on ties.
        let mut best: Option<(f32, &'static str)> = None;
        let mut consider = |s: f32, why: &'static str| {
            if best.is_none_or(|(b, _)| s > b) {
                best = Some((s, why));
            }
        };

        match parsed {
            None => {
                if ja4.is_some() {
                    consider(STR_NO_UA, "no user agent");
                }
            }
            Some(u) => {
                if matches!(u.family, Family::Library(_)) {
                    consider(STR_LIBRARY, WHY_LIBRARY);
                }
                if u.headless {
                    consider(STR_HEADLESS, WHY_HEADLESS);
                }
                if let Some(ja4) = ja4.filter(|_| claims_browser) {
                    if ja4.alpn_legacy() {
                        consider(STR_NO_H2, "browser user agent without h2/h3");
                    }
                    if !ja4.sni_present() {
                        consider(STR_NO_SNI, "browser user agent without SNI");
                    }
                    let modern = match (u.family, u.major) {
                        (Family::Safari, Some(m)) => m >= MODERN_MAJOR_SAFARI,
                        (_, Some(m)) => m >= MODERN_MAJOR_CHROMIUM_FIREFOX,
                        _ => false,
                    };
                    if ja4.is_old_tls() && modern {
                        consider(STR_OLD_TLS, "modern browser on old TLS");
                    }
                }
            }
        }

        // Nothing to go on: no usable handshake and no damning user agent.
        if ja4.is_none() && best.is_none() {
            return ModuleOutput::no_opinion(NoOpinion::CouldNotAsk);
        }
        let val = util::map([
            ("ja4_ver", Value::from(ja4.map_or("", |j| j.ver))),
            ("alpn", Value::from(ja4.map_or("", |j| j.alpn))),
            ("fam", Value::from(fam)),
        ]);

        let item = if let Some((s, why)) = best {
            let mut item = util::ev(val, Direction::Bot, Feed::Bot, s, why);
            item.hard = TOOL_UA_REASONS.contains(&why);
            item
        } else if ja4.is_some_and(|j| claims_browser && j.alpn_modern() && j.is_tls13()) {
            util::ev(
                val,
                Direction::Human,
                Feed::Bot,
                STR_HUMAN,
                "handshake matches claimed browser",
            )
        } else {
            return ModuleOutput::no_opinion(NoOpinion::Neutral);
        };
        ModuleOutput::evidence(vec![item])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use detomate_proto::{Evidence, Signals, validate_decl, validate_output};

    const CHROME: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";
    const SAFARI: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Safari/605.1.15";
    const FIREFOX: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0";
    const GOOD: &str = "t13d1516h2_8daaf6152771_02713d6af862";

    fn run(ja4: Option<&str>, ua: Option<&str>) -> ModuleOutput {
        let m = TlsUaCoherence::new();
        let sig = Signals {
            ja4: ja4.map(str::to_string),
            ua: ua.map(str::to_string),
            ..Default::default()
        };
        let out = m.run(&ModuleInput::new(Stage::Passive, 0, sig));
        validate_output(m.decl(), &out).expect("valid output");
        out
    }

    fn only(out: &ModuleOutput) -> &Evidence {
        assert_eq!(out.ev.len(), 1, "{out:?}");
        &out.ev[0]
    }

    fn assert_bot(out: &ModuleOutput, s: f32, why: &str) {
        let e = only(out);
        assert_eq!(
            (e.dir, e.feed, e.str),
            (Direction::Bot, Feed::Bot, s),
            "{out:?}"
        );
        assert!(e.why.contains(why), "{} vs {why}", e.why);
    }

    #[test]
    fn decl_is_valid_and_matches_contract() {
        let m = TlsUaCoherence::new();
        validate_decl(m.decl()).unwrap();
        let d = m.decl();
        assert_eq!(d.n, "tls_ua_coherence");
        assert_eq!(d.feeds, vec![Feed::Bot]);
        assert_eq!(
            (d.stage, d.silence, d.w, d.cap),
            (Stage::Passive, Silence::Ignore, 0.4, 0.5)
        );
        assert!(d.needs.is_empty());
    }

    #[test]
    fn ja4_absent_is_could_not_ask() {
        assert_eq!(run(None, Some(CHROME)).no, Some(NoOpinion::CouldNotAsk));
        assert_eq!(run(None, None).no, Some(NoOpinion::CouldNotAsk));
    }

    #[test]
    fn unparsable_ja4_is_could_not_ask() {
        for s in [
            "",
            "t13d1516h",
            "t13d1516h2x",
            "x13d1516h2",
            "t13x1516h2",
            "t13dabcdh2",
            "t13d1516h-",
            "t13d1516é2",
            "é13d1516h2_abc",
        ] {
            assert_eq!(
                run(Some(s), Some(CHROME)).no,
                Some(NoOpinion::CouldNotAsk),
                "{s}"
            );
        }
    }

    #[test]
    fn parser_fields() {
        let p = parse_ja4(GOOD).unwrap();
        assert_eq!((p.ver, p.sni, p.alpn), ("13", b'd', "h2"));
        // Bare prefix, other protocol letters, other version codes.
        let p = parse_ja4("q13d0310h3").unwrap();
        assert_eq!((p.ver, p.alpn), ("13", "h3"));
        assert!(parse_ja4("t00i0000").is_none()); // 8 chars
        assert!(parse_ja4("ts3i010000").unwrap().is_old_tls());
        assert!(!parse_ja4("t00d010000").unwrap().is_old_tls());
        assert!(parse_ja4("t12d1516h1_a_b").unwrap().alpn_legacy());
    }

    #[test]
    fn parser_rejects_short_and_non_ascii_without_panicking() {
        for i in 0..10 {
            assert!(parse_ja4(&GOOD[..i]).is_none());
        }
        // Multi-byte chars straddling the 10-byte mark must not panic.
        assert!(parse_ja4("t13d1516hé").is_none());
        assert!(parse_ja4("t13d151é6h2").is_none());
        assert!(parse_ja4(&"é".repeat(100)).is_none());
        assert!(parse_ja4("").is_none());
        assert!(parse_ja4(&"t".repeat(65536)).is_none());
        assert!(parse_ja4("\0\0\0\0\0\0\0\0\0\0").is_none());
    }

    #[test]
    fn library_ua_fires() {
        for ua in ["python-requests/2.31.0", "curl/8.5.0"] {
            assert_bot(&run(Some(GOOD), Some(ua)), 0.6, "library");
        }
    }

    #[test]
    fn library_and_headless_uas_fire_without_a_handshake() {
        assert_bot(&run(None, Some("python-requests/2.31.0")), 0.6, "library");
        let headless = CHROME.replace("Chrome/", "HeadlessChrome/");
        assert_bot(&run(None, Some(&headless)), 0.6, "headless");
        assert_bot(&run(Some(GOOD), Some(&headless)), 0.6, "headless");
        // An unreadable JA4 does not hide a bad user agent either.
        assert_bot(&run(Some("garbage"), Some("curl/8.5.0")), 0.6, "library");
        // But a headless UA with a legacy handshake still reports its strongest finding only.
        let out = run(
            Some("t13d1516h1_8daaf6152771_02713d6af862"),
            Some(&headless),
        );
        assert_eq!(out.ev.len(), 1);
    }

    #[test]
    fn missing_ua_fires() {
        assert_bot(&run(Some(GOOD), None), 0.4, "no user agent");
        assert_bot(&run(Some(GOOD), Some("  ")), 0.4, "no user agent");
    }

    #[test]
    fn browser_without_h2_fires_on_both_sides() {
        for alpn in ["h1", "00"] {
            let ja4 = format!("t13d1516{alpn}_a_b");
            assert_bot(&run(Some(&ja4), Some(CHROME)), 0.5, "h2/h3");
        }
        // h3 and h2 do not fire.
        assert!(run(Some("q13d0310h3_a_b"), Some(CHROME)).ev[0].dir == Direction::Human);
        // A non-browser claim with h1 is not this check's business.
        assert_eq!(
            run(
                Some("t13d1516h1_a_b"),
                Some("Mozilla/5.0 (compatible; SomeBot)")
            )
            .no,
            Some(NoOpinion::Neutral)
        );
    }

    #[test]
    fn browser_without_sni_fires() {
        assert_bot(&run(Some("t13i1516h2_a_b"), Some(FIREFOX)), 0.4, "SNI");
    }

    #[test]
    fn modern_browser_on_old_tls_fires_at_thresholds() {
        let tls12 = "t12d1516h2_a_b";
        let ua = |fam: &str, v: u32| match fam {
            "chrome" => format!("Mozilla/5.0 (Windows NT 10.0) Chrome/{v}.0.0.0 Safari/537.36"),
            "edge" => format!(
                "Mozilla/5.0 (Windows NT 10.0) Chrome/{v}.0.0.0 Safari/537.36 Edg/{v}.0.0.0"
            ),
            "firefox" => {
                format!("Mozilla/5.0 (X11; Linux x86_64; rv:{v}.0) Gecko/20100101 Firefox/{v}.0")
            }
            _ => format!(
                "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) Version/{v}.1 Safari/605.1.15"
            ),
        };
        for fam in ["chrome", "edge", "firefox"] {
            assert_bot(&run(Some(tls12), Some(&ua(fam, 100))), 0.4, "old TLS");
            assert_eq!(
                run(Some(tls12), Some(&ua(fam, 99))).no,
                Some(NoOpinion::Neutral),
                "{fam} 99"
            );
        }
        assert_bot(&run(Some(tls12), Some(&ua("safari", 15))), 0.4, "old TLS");
        assert_eq!(
            run(Some(tls12), Some(&ua("safari", 14))).no,
            Some(NoOpinion::Neutral)
        );
        // Older protocol codes count as "12 or lower".
        assert_bot(&run(Some("t11d1516h2_a_b"), Some(CHROME)), 0.4, "old TLS");
        assert_bot(&run(Some("ts3d1516h2_a_b"), Some(CHROME)), 0.4, "old TLS");
        // Unknown version code `00` is not old.
        assert_eq!(
            run(Some("t00d1516h2_a_b"), Some(CHROME)).no,
            Some(NoOpinion::Neutral)
        );
    }

    #[test]
    fn strongest_finding_wins_and_is_named() {
        // h1 (0.5) beats no-SNI (0.4) and old TLS (0.4).
        let out = run(Some("t12i1516h1_a_b"), Some(CHROME));
        assert_bot(&out, 0.5, "h2/h3");
        // no-SNI and old TLS tie at 0.4: one item only.
        assert_eq!(run(Some("t12i1516h2_a_b"), Some(CHROME)).ev.len(), 1);
    }

    #[test]
    fn coherent_handshake_is_human_item() {
        for (ja4, ua) in [
            (GOOD, CHROME),
            ("t13d1516h2_a_b", SAFARI),
            ("q13d0310h3_a_b", FIREFOX),
        ] {
            let out = run(Some(ja4), Some(ua));
            let e = only(&out);
            assert_eq!(
                (e.dir, e.feed, e.str),
                (Direction::Human, Feed::Bot, 0.2),
                "{ja4}"
            );
        }
    }

    #[test]
    fn val_is_short_and_has_no_raw_input() {
        let out = run(Some(GOOD), Some(CHROME));
        let v = &only(&out).val;
        assert_eq!(util::get_str(v, "ja4_ver"), Some("13"));
        assert_eq!(util::get_str(v, "alpn"), Some("h2"));
        assert_eq!(util::get_str(v, "fam"), Some("chrome"));
        assert_eq!(
            run(Some(GOOD), None).ev[0].val,
            util::map([
                ("ja4_ver", "13".into()),
                ("alpn", "h2".into()),
                ("fam", "none".into())
            ])
        );
    }

    #[test]
    fn neutral_cases() {
        // Browser claim over TLS 1.2 + h2 with an older browser: nothing notable, no human item.
        assert_eq!(
            run(
                Some("t12d1516h2_a_b"),
                Some("Mozilla/5.0 Chrome/60.0.0.0 Safari/537.36")
            )
            .no,
            Some(NoOpinion::Neutral)
        );
        // Unknown agent family with a fine handshake.
        assert_eq!(
            run(Some(GOOD), Some("SomeCrawler/1.0")).no,
            Some(NoOpinion::Neutral)
        );
        // Browser claim without a parsable major on TLS 1.2.
        assert_eq!(
            run(Some("t12d1516h2_a_b"), Some("Chrome/ Safari/537")).no,
            Some(NoOpinion::Neutral)
        );
    }

    #[test]
    fn hostile_input_does_not_panic() {
        let big = "a".repeat(64 * 1024);
        let wide = "é".repeat(30 * 1024);
        let ja4s = [
            None,
            Some(""),
            Some(GOOD),
            Some(big.as_str()),
            Some(wide.as_str()),
            Some("\u{0}"),
            Some("t13d1516h2_"),
        ];
        let uas = [
            None,
            Some(""),
            Some(CHROME),
            Some(big.as_str()),
            Some(wide.as_str()),
            Some("Chrome/99999999999999999999"),
        ];
        for j in ja4s {
            for u in uas {
                let _ = run(j, u);
            }
        }
        // Client payload of any shape is ignored.
        let m = TlsUaCoherence::new();
        for cli in [
            Value::Nil,
            Value::F64(f64::NAN),
            Value::from(i64::MIN),
            Value::from("x"),
            Value::Array(vec![Value::from(u64::MAX)]),
        ] {
            let mut input = ModuleInput::new(
                Stage::Passive,
                u64::MAX,
                Signals {
                    ja4: Some(GOOD.into()),
                    ua: Some(CHROME.into()),
                    ..Default::default()
                },
            );
            input.cli = Some(cli);
            validate_output(m.decl(), &m.run(&input)).unwrap();
        }
    }
}
