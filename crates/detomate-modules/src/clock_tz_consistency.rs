//! `clock_tz_consistency`: do the clocks the client reports agree with each
//! other and with the server, and does the client's time zone fit the country
//! of its IP address? Rules: `docs/contracts/modules.md` section 5.
//!
//! The absolute client clock is never trusted, only consistency. A time zone
//! that sits on another continent than the IP country is weak evidence of a
//! proxy (and, more weakly, of an automated client with a default zone).
//!
//! Known limits: the continent check is coarse by design (zones on the same
//! continent never mismatch, and `Atlantic/`, `Indian/`, `Pacific/`,
//! `Antarctica/`, `UTC` and `Etc/*` zones are skipped). Country codes must be
//! uppercase ISO 3166-1 alpha-2 (plus `XK`); anything else is skipped.

use detomate_core::Module;
use detomate_proto::{
    Direction, Evidence, Feed, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion, Silence,
    Stage, Value,
};

use crate::util;

// UNVERIFIED: recalibrate from record-mode data (M5)
/// Minimum performance-clock interval for the wall-vs-performance check (ms).
const MIN_INTERVAL_MS: f64 = 200.0;
// UNVERIFIED: recalibrate from record-mode data (M5)
/// Largest tolerated disagreement between wall and performance clocks (ms).
const WALL_PERF_TOLERANCE_MS: f64 = 50.0;
// UNVERIFIED: recalibrate from record-mode data (M5)
/// How far the client's elapsed time may exceed the server's before it is flagged (ms).
const SERVER_SLACK_MS: f64 = 250.0;
// UNVERIFIED: recalibrate from record-mode data (M5)
/// Timer resolutions below this are finer than any shipping browser allows (ms).
const FINEST_TIMER_MS: f64 = 0.001;
// UNVERIFIED: recalibrate from record-mode data (M5)
const STR_CLOCK: f32 = 0.6;
// UNVERIFIED: recalibrate from record-mode data (M5)
const STR_TIMER: f32 = 0.5;
// UNVERIFIED: recalibrate from record-mode data (M5)
const STR_TZ_PROXY: f32 = 0.4;
// UNVERIFIED: recalibrate from record-mode data (M5)
const STR_TZ_BOT: f32 = 0.25;
// UNVERIFIED: recalibrate from record-mode data (M5)
const STR_CLOCKS_OK: f32 = 0.15;
// UNVERIFIED: recalibrate from record-mode data (M5)
const STR_TZ_OK: f32 = 0.2;

/// Longest zone name we look at (the longest IANA names are under 40 bytes).
const MAX_ZONE_LEN: usize = 64;

// Continent bits. Zone prefixes `America` covers both Americas, `Australia`
// covers Oceania.
const AFRICA: u8 = 1;
const AMERICA: u8 = 2;
const ASIA: u8 = 4;
const EUROPE: u8 = 8;
const OCEANIA: u8 = 16;
const ANY: u8 = AFRICA | AMERICA | ASIA | EUROPE | OCEANIA;

// ISO 3166-1 alpha-2, 249 codes, grouped by primary continent, plus `XK`
// (Kosovo, user-assigned but common in geo-IP data). Territories follow their
// geography, not their sovereign.
const AFRICA_CC: &[&str] = &[
    "AO", "BF", "BI", "BJ", "BW", "CD", "CF", "CG", "CI", "CM", "CV", "DJ", "DZ", "EG", "EH", "ER",
    "ET", "GA", "GH", "GM", "GN", "GQ", "GW", "KE", "KM", "LR", "LS", "LY", "MA", "MG", "ML", "MR",
    "MU", "MW", "MZ", "NA", "NE", "NG", "RE", "RW", "SC", "SD", "SH", "SL", "SN", "SO", "SS", "ST",
    "SZ", "TD", "TG", "TN", "TZ", "UG", "YT", "ZA", "ZM", "ZW",
];
const AMERICA_CC: &[&str] = &[
    // North America, Central America, Caribbean
    "AG", "AI", "AW", "BB", "BL", "BM", "BQ", "BS", "BZ", "CA", "CR", "CU", "CW", "DM", "DO", "GD",
    "GL", "GP", "GT", "HN", "HT", "JM", "KN", "KY", "LC", "MF", "MQ", "MS", "MX", "NI", "PA", "PM",
    "PR", "SV", "SX", "TC", "TT", "US", "VC", "VG", "VI", // South America
    "AR", "BO", "BR", "CL", "CO", "EC", "FK", "GF", "GY", "PE", "PY", "SR", "UY", "VE",
];
const ASIA_CC: &[&str] = &[
    "AE", "AF", "AM", "AZ", "BD", "BH", "BN", "BT", "CC", "CN", "CX", "CY", "GE", "HK", "ID", "IL",
    "IN", "IO", "IQ", "IR", "JO", "JP", "KG", "KH", "KP", "KR", "KW", "KZ", "LA", "LB", "LK", "MM",
    "MN", "MO", "MV", "MY", "NP", "OM", "PH", "PK", "PS", "QA", "SA", "SG", "SY", "TH", "TJ", "TL",
    "TM", "TR", "TW", "UZ", "VN", "YE",
];
const EUROPE_CC: &[&str] = &[
    "AD", "AL", "AT", "AX", "BA", "BE", "BG", "BY", "CH", "CZ", "DE", "DK", "EE", "ES", "FI", "FO",
    "FR", "GB", "GG", "GI", "GR", "HR", "HU", "IE", "IM", "IS", "IT", "JE", "LI", "LT", "LU", "LV",
    "MC", "MD", "ME", "MK", "MT", "NL", "NO", "PL", "PT", "RO", "RS", "RU", "SE", "SI", "SJ", "SK",
    "SM", "UA", "VA", "XK",
];
const OCEANIA_CC: &[&str] = &[
    "AS", "AU", "CK", "FJ", "FM", "GU", "KI", "MH", "MP", "NC", "NF", "NR", "NU", "NZ", "PF", "PG",
    "PN", "PW", "SB", "TK", "TO", "TV", "UM", "VU", "WF", "WS",
];
/// Antarctic and sub-Antarctic territories: no zone can contradict them.
const ANTARCTIC_CC: &[&str] = &["AQ", "BV", "GS", "HM", "TF"];

/// Second continent for countries whose zones span two (transcontinental
/// countries, plus Spain: `Africa/Ceuta`).
const EXTRA: &[(&str, u8)] = &[
    ("RU", ASIA),
    ("TR", EUROPE),
    ("KZ", EUROPE),
    ("CY", EUROPE),
    ("GE", EUROPE),
    ("AM", EUROPE),
    ("AZ", EUROPE),
    ("EG", ASIA),
    ("ID", OCEANIA),
    ("ES", AFRICA),
];

/// Continent set of an uppercase ISO country code, or `None` if unknown.
fn country_continents(cc: &str) -> Option<u8> {
    if cc.len() != 2 {
        return None;
    }
    let base = if AFRICA_CC.contains(&cc) {
        AFRICA
    } else if AMERICA_CC.contains(&cc) {
        AMERICA
    } else if ASIA_CC.contains(&cc) {
        ASIA
    } else if EUROPE_CC.contains(&cc) {
        EUROPE
    } else if OCEANIA_CC.contains(&cc) {
        OCEANIA
    } else if ANTARCTIC_CC.contains(&cc) {
        ANY
    } else {
        return None;
    };
    let extra = EXTRA.iter().find(|(c, _)| *c == cc).map_or(0, |(_, b)| *b);
    Some(base | extra)
}

/// Parsed IANA zone prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Zone {
    prefix: &'static str,
    /// Continent bit, or 0 for oceanic/polar prefixes that never mismatch.
    continent: u8,
}

/// Parse the prefix of a canonical IANA zone name (`Area/Location`).
/// `None` for anything else: `UTC`, `Etc/*`, unknown areas, no location part,
/// over-long or non-printable names.
fn parse_zone(tz: &str) -> Option<Zone> {
    if tz.len() > MAX_ZONE_LEN || !tz.bytes().all(|b| b.is_ascii_graphic()) {
        return None;
    }
    let (prefix, rest) = tz.split_once('/')?;
    if rest.is_empty() {
        return None;
    }
    let (prefix, continent) = match prefix {
        "Africa" => ("Africa", AFRICA),
        "America" => ("America", AMERICA),
        "Asia" => ("Asia", ASIA),
        "Europe" => ("Europe", EUROPE),
        "Australia" => ("Australia", OCEANIA),
        "Atlantic" => ("Atlantic", 0),
        "Indian" => ("Indian", 0),
        "Pacific" => ("Pacific", 0),
        "Antarctica" => ("Antarctica", 0),
        _ => return None,
    };
    Some(Zone { prefix, continent })
}

enum TzCheck {
    /// Zone or country unusable, or zone can never mismatch.
    Skipped,
    Match,
    Mismatch,
}

fn tz_check(zone: Option<Zone>, cc: Option<&str>) -> TzCheck {
    let (Some(zone), Some(cc)) = (zone, cc) else {
        return TzCheck::Skipped;
    };
    if zone.continent == 0 {
        return TzCheck::Skipped;
    }
    match country_continents(cc) {
        // Unknown country, or polar territory that no zone can contradict.
        None | Some(ANY) => TzCheck::Skipped,
        Some(set) if set & zone.continent != 0 => TzCheck::Match,
        Some(_) => TzCheck::Mismatch,
    }
}

pub struct ClockTzConsistency {
    decl: ModuleDecl,
}

impl ClockTzConsistency {
    pub fn new() -> Self {
        Self {
            decl: util::decl(
                "clock_tz_consistency",
                Stage::Probe,
                &[Need::ClientScript],
                &[Feed::Bot, Feed::Proxy],
                Silence::Mild,
                0.5,
                0.5,
            ),
        }
    }
}

impl Default for ClockTzConsistency {
    fn default() -> Self {
        Self::new()
    }
}

/// Keep the strongest candidate; the earlier one wins ties.
fn keep_strongest(best: &mut Option<(f32, &'static str)>, strength: f32, why: &'static str) {
    if best.is_none_or(|(s, _)| strength > s) {
        *best = Some((strength, why));
    }
}

impl Module for ClockTzConsistency {
    fn decl(&self) -> &ModuleDecl {
        &self.decl
    }

    fn run(&self, input: &ModuleInput) -> ModuleOutput {
        let Some(cli) = input.cli.as_ref() else {
            return ModuleOutput::no_opinion(NoOpinion::NoAnswer);
        };
        let ts0 = util::get_num(cli, "ts0");
        let ts1 = util::get_num(cli, "ts1");
        let p0 = util::get_num(cli, "p0");
        let p1 = util::get_num(cli, "p1");
        let res = util::get_num(cli, "res");
        let srv_dt = util::get_num(cli, "srv_dt_ms");
        let zone = util::get_str(cli, "tz").and_then(parse_zone);
        let cc = input.sig.cc.as_deref();

        let mut clock_ran = false;
        let mut bot: Option<(f32, &'static str)> = None;

        // Wall clock vs performance clock.
        let dc = ts0.zip(ts1).map(|(a, b)| b - a);
        if let (Some(dc), Some(p0), Some(p1)) = (dc, p0, p1) {
            let dp = p1 - p0;
            if dp >= MIN_INTERVAL_MS {
                clock_ran = true;
                if (dc - dp).abs() > WALL_PERF_TOLERANCE_MS {
                    keep_strongest(&mut bot, STR_CLOCK, "wall and performance clocks disagree");
                }
            }
        }
        // Client clock vs server clock, and monotonicity.
        if let Some(dc) = dc {
            clock_ran = true;
            if srv_dt.is_some_and(|s| dc > s + SERVER_SLACK_MS) {
                keep_strongest(&mut bot, STR_CLOCK, "client clock ran faster than server");
            }
            if dc < 0.0 {
                keep_strongest(&mut bot, STR_CLOCK, "client clock went backwards");
            }
        }
        // Timer granularity. A zero resolution is not evidence.
        if let Some(r) = res {
            clock_ran = true;
            if r > 0.0 && r < FINEST_TIMER_MS {
                keep_strongest(&mut bot, STR_TIMER, "timer finer than browsers allow");
            }
        }

        // Time zone vs IP country: feeds proxy, and bot more weakly.
        let tz = tz_check(zone, cc);
        match tz {
            TzCheck::Mismatch => {
                keep_strongest(&mut bot, STR_TZ_BOT, "timezone does not match IP country");
            }
            TzCheck::Match | TzCheck::Skipped => {}
        }

        if !clock_ran && matches!(tz, TzCheck::Skipped) {
            return ModuleOutput::no_opinion(NoOpinion::NoAnswer);
        }

        let val = util::map([
            (
                "dw",
                dc.filter(|d| d.is_finite()).map_or(Value::Nil, Value::F64),
            ),
            ("res", res.map_or(Value::Nil, Value::F64)),
            ("tz", zone.map_or(Value::Nil, |z| Value::from(z.prefix))),
        ]);

        let mut out: Vec<Evidence> = Vec::with_capacity(2);
        match bot {
            Some((s, why)) => out.push(util::ev(val.clone(), Direction::Bot, Feed::Bot, s, why)),
            None if clock_ran => out.push(util::ev(
                val.clone(),
                Direction::Human,
                Feed::Bot,
                STR_CLOCKS_OK,
                "clocks consistent",
            )),
            None => {}
        }
        match tz {
            TzCheck::Mismatch => out.push(util::ev(
                val,
                Direction::Bot,
                Feed::Proxy,
                STR_TZ_PROXY,
                "timezone does not match IP country",
            )),
            TzCheck::Match => out.push(util::ev(
                val,
                Direction::Human,
                Feed::Proxy,
                STR_TZ_OK,
                "timezone matches IP country",
            )),
            TzCheck::Skipped => {}
        }
        ModuleOutput::evidence(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use detomate_proto::{Signals, validate_decl, validate_output};

    fn input(cc: Option<&str>, cli: Option<Value>) -> ModuleInput {
        let sig = Signals {
            cc: cc.map(str::to_string),
            ..Signals::default()
        };
        let mut i = ModuleInput::new(Stage::Probe, 1_700_000_000_000, sig);
        i.cli = cli;
        i
    }

    fn payload(pairs: &[(&str, Value)]) -> Value {
        Value::Map(
            pairs
                .iter()
                .map(|(k, v)| (Value::from(*k), v.clone()))
                .collect(),
        )
    }

    fn f(x: f64) -> Value {
        Value::F64(x)
    }

    fn run(cc: Option<&str>, cli: Option<Value>) -> ModuleOutput {
        let m = ClockTzConsistency::new();
        let out = m.run(&input(cc, cli));
        validate_decl(m.decl()).unwrap();
        validate_output(m.decl(), &out).unwrap();
        out
    }

    fn for_feed(out: &ModuleOutput, feed: Feed) -> Option<&Evidence> {
        out.ev.iter().find(|e| e.feed == feed)
    }

    /// Run with clock fields only (no tz) and return the bot item.
    fn clock(pairs: &[(&str, Value)]) -> Option<(Direction, f32, String)> {
        let out = run(None, Some(payload(pairs)));
        for_feed(&out, Feed::Bot).map(|e| (e.dir, e.str, e.why.clone()))
    }

    #[test]
    fn decl_matches_contract() {
        let d = ClockTzConsistency::new().decl;
        assert_eq!(d.n, "clock_tz_consistency");
        assert_eq!(d.feeds, vec![Feed::Bot, Feed::Proxy]);
        assert_eq!(d.needs, vec![Need::ClientScript]);
        assert_eq!(d.silence, Silence::Mild);
        assert_eq!((d.w, d.cap), (0.5, 0.5));
    }

    #[test]
    fn no_payload_or_nothing_usable_is_no_answer() {
        assert_eq!(run(Some("DE"), None).no, Some(NoOpinion::NoAnswer));
        assert_eq!(
            run(Some("DE"), Some(payload(&[]))).no,
            Some(NoOpinion::NoAnswer)
        );
        // Wrong types are absent.
        let junk = payload(&[
            ("ts0", Value::from("1")),
            ("ts1", Value::Nil),
            ("res", Value::Boolean(true)),
            ("tz", Value::from(5)),
        ]);
        assert_eq!(run(Some("DE"), Some(junk)).no, Some(NoOpinion::NoAnswer));
        // Only p0/p1 (no wall clock): wall-vs-perf cannot run.
        let only_perf = payload(&[("p0", f(0.0)), ("p1", f(500.0))]);
        assert_eq!(run(None, Some(only_perf)).no, Some(NoOpinion::NoAnswer));
        // tz present but no country and no clocks.
        let tz_only = payload(&[("tz", Value::from("Europe/Berlin"))]);
        assert_eq!(run(None, Some(tz_only)).no, Some(NoOpinion::NoAnswer));
    }

    #[test]
    fn wall_vs_performance_boundaries() {
        let mk = |wall: f64, dp: f64| {
            clock(&[
                ("ts0", f(1000.0)),
                ("ts1", f(1000.0 + wall)),
                ("p0", f(5.0)),
                ("p1", f(5.0 + dp)),
            ])
        };
        // Exactly 50 off is tolerated; 50.5 is not.
        assert_eq!(mk(1050.0, 1000.0).unwrap().0, Direction::Human);
        let hit = mk(1050.5, 1000.0).unwrap();
        assert_eq!((hit.0, hit.1), (Direction::Bot, 0.6));
        assert_eq!(hit.2, "wall and performance clocks disagree");
        // Disagreement in the other direction too.
        assert_eq!(mk(949.0, 1000.0).unwrap().1, 0.6);
        // dp = 200 is judged, dp just under is not (but the dc checks still ran).
        assert_eq!(mk(400.0, 200.0).unwrap().1, 0.6);
        assert_eq!(mk(400.0, 199.9).unwrap().0, Direction::Human);
    }

    #[test]
    fn server_clock_and_backwards() {
        let mk = |dc: f64, srv: f64| {
            clock(&[
                ("ts0", f(5000.0)),
                ("ts1", f(5000.0 + dc)),
                ("srv_dt_ms", f(srv)),
            ])
        };
        // dc == srv + 250 is fine, +251 fires.
        assert_eq!(mk(1250.0, 1000.0).unwrap().0, Direction::Human);
        let hit = mk(1251.0, 1000.0).unwrap();
        assert_eq!((hit.0, hit.1), (Direction::Bot, 0.6));
        assert_eq!(hit.2, "client clock ran faster than server");
        // A slower client clock is not flagged.
        assert_eq!(mk(10.0, 5000.0).unwrap().0, Direction::Human);
        // Backwards, with and without srv_dt_ms.
        let back = mk(-1.0, 5000.0).unwrap();
        assert_eq!((back.0, back.1), (Direction::Bot, 0.6));
        assert_eq!(back.2, "client clock went backwards");
        let back2 = clock(&[("ts0", f(5000.0)), ("ts1", f(4000.0))]).unwrap();
        assert_eq!(back2.2, "client clock went backwards");
        // dc == 0 is not backwards.
        assert_eq!(
            clock(&[("ts0", f(5.0)), ("ts1", f(5.0))]).unwrap().0,
            Direction::Human
        );
        // srv_dt_ms alone does nothing.
        assert!(clock(&[("srv_dt_ms", f(5.0))]).is_none());
    }

    #[test]
    fn timer_granularity() {
        let r = |x: f64| clock(&[("res", f(x))]).unwrap();
        let hit = r(0.0005);
        assert_eq!((hit.0, hit.1), (Direction::Bot, 0.5));
        assert_eq!(hit.2, "timer finer than browsers allow");
        assert_eq!(r(0.001).0, Direction::Human);
        assert_eq!(r(0.1).0, Direction::Human);
        // Frozen timer is not evidence, negative values neither.
        assert_eq!(r(0.0).0, Direction::Human);
        assert_eq!(r(-0.0005).0, Direction::Human);
        // Integer res accepted.
        assert_eq!(
            clock(&[("res", Value::from(1))]).unwrap().0,
            Direction::Human
        );
    }

    #[test]
    fn strongest_clock_finding_wins() {
        // res (0.5) and wall-vs-perf (0.6) both fire: 0.6 reported.
        let hit = clock(&[
            ("ts0", f(0.0)),
            ("ts1", f(2000.0)),
            ("p0", f(0.0)),
            ("p1", f(1000.0)),
            ("res", f(0.0001)),
        ])
        .unwrap();
        assert_eq!(
            (hit.1, hit.2.as_str()),
            (0.6, "wall and performance clocks disagree")
        );
    }

    #[test]
    fn clocks_consistent_is_human() {
        let out = run(
            None,
            Some(payload(&[
                ("ts0", f(1.7e12)),
                ("ts1", f(1.7e12 + 1000.0)),
                ("p0", f(10.0)),
                ("p1", f(1012.0)),
                ("res", f(0.1)),
                ("srv_dt_ms", f(1100.0)),
            ])),
        );
        assert_eq!(out.ev.len(), 1);
        let e = &out.ev[0];
        assert_eq!(
            (e.dir, e.feed, e.str, e.why.as_str()),
            (Direction::Human, Feed::Bot, 0.15, "clocks consistent")
        );
        assert_eq!(util::get_num(&e.val, "dw"), Some(1000.0));
        assert_eq!(util::get_num(&e.val, "res"), Some(0.1));
        assert_eq!(util::get(&e.val, "tz"), Some(&Value::Nil));
    }

    #[test]
    fn timezone_mismatch_feeds_both() {
        let cli = payload(&[("tz", Value::from("Asia/Tokyo"))]);
        let out = run(Some("DE"), Some(cli));
        let p = for_feed(&out, Feed::Proxy).unwrap();
        assert_eq!(
            (p.dir, p.str, p.why.as_str()),
            (Direction::Bot, 0.4, "timezone does not match IP country")
        );
        let b = for_feed(&out, Feed::Bot).unwrap();
        assert_eq!(
            (b.dir, b.str, b.why.as_str()),
            (Direction::Bot, 0.25, "timezone does not match IP country")
        );
        // Only the prefix is retained.
        assert_eq!(util::get_str(&p.val, "tz"), Some("Asia"));
        assert!(!format!("{:?}", p.val).contains("Tokyo"));
    }

    #[test]
    fn timezone_mismatch_competes_with_clock_findings() {
        let mk = |res: f64| payload(&[("tz", Value::from("America/New_York")), ("res", f(res))]);
        // Stronger clock finding wins the bot feed; proxy item still there.
        let out = run(Some("FR"), Some(mk(0.0001)));
        assert_eq!(for_feed(&out, Feed::Bot).unwrap().str, 0.5);
        assert_eq!(for_feed(&out, Feed::Proxy).unwrap().str, 0.4);
        // Clocks fine: the tz candidate (not the human item) lands on bot.
        let out = run(Some("FR"), Some(mk(0.1)));
        let b = for_feed(&out, Feed::Bot).unwrap();
        assert_eq!((b.dir, b.str), (Direction::Bot, 0.25));
    }

    #[test]
    fn timezone_match_is_human_on_proxy_only() {
        let out = run(
            Some("US"),
            Some(payload(&[("tz", Value::from("America/Chicago"))])),
        );
        assert_eq!(out.ev.len(), 1);
        let p = &out.ev[0];
        assert_eq!(
            (p.feed, p.dir, p.str, p.why.as_str()),
            (
                Feed::Proxy,
                Direction::Human,
                0.2,
                "timezone matches IP country"
            )
        );
        // With consistent clocks too, both feeds carry a human item.
        let out = run(
            Some("US"),
            Some(payload(&[
                ("tz", Value::from("America/Chicago")),
                ("res", f(0.1)),
            ])),
        );
        assert_eq!(out.ev.len(), 2);
        assert!(out.ev.iter().all(|e| e.dir == Direction::Human));
    }

    #[test]
    fn timezone_skips() {
        let cases = [
            (Some("DE"), "UTC"),
            (Some("DE"), "Etc/GMT+5"),
            (Some("DE"), "Pacific/Auckland"),
            (Some("DE"), "Atlantic/Reykjavik"),
            (Some("DE"), "Indian/Maldives"),
            (Some("DE"), "Antarctica/Troll"),
            (Some("DE"), "Europe"),
            (Some("DE"), "Europe/"),
            (Some("DE"), "europe/berlin"),
            (Some("DE"), ""),
            (Some("DE"), "Mars/Olympus"),
            (Some("ZZ"), "Asia/Tokyo"),
            (Some("de"), "Asia/Tokyo"),
            (Some("DEU"), "Asia/Tokyo"),
            (Some(""), "Asia/Tokyo"),
            (None, "Asia/Tokyo"),
            (Some("AQ"), "Asia/Tokyo"),
        ];
        for (cc, tz) in cases {
            let out = run(cc, Some(payload(&[("tz", Value::from(tz))])));
            assert_eq!(out.no, Some(NoOpinion::NoAnswer), "{cc:?} {tz}");
        }
    }

    #[test]
    fn skipped_timezone_still_reports_clocks() {
        let out = run(
            Some("ZZ"),
            Some(payload(&[
                ("tz", Value::from("Asia/Tokyo")),
                ("res", f(0.1)),
            ])),
        );
        assert_eq!(out.ev.len(), 1);
        assert_eq!(out.ev[0].feed, Feed::Bot);
    }

    #[test]
    fn country_table_sample() {
        let c = |cc: &str| country_continents(cc);
        assert_eq!(c("DE"), Some(EUROPE));
        assert_eq!(c("JP"), Some(ASIA));
        assert_eq!(c("US"), Some(AMERICA));
        assert_eq!(c("BR"), Some(AMERICA));
        assert_eq!(c("MX"), Some(AMERICA));
        assert_eq!(c("PA"), Some(AMERICA));
        assert_eq!(c("ZA"), Some(AFRICA));
        assert_eq!(c("AU"), Some(OCEANIA));
        assert_eq!(c("NZ"), Some(OCEANIA));
        assert_eq!(c("XK"), Some(EUROPE));
        // Transcontinental.
        assert_eq!(c("RU"), Some(EUROPE | ASIA));
        assert_eq!(c("TR"), Some(EUROPE | ASIA));
        assert_eq!(c("KZ"), Some(EUROPE | ASIA));
        assert_eq!(c("CY"), Some(EUROPE | ASIA));
        assert_eq!(c("GE"), Some(EUROPE | ASIA));
        assert_eq!(c("AM"), Some(EUROPE | ASIA));
        assert_eq!(c("AZ"), Some(EUROPE | ASIA));
        assert_eq!(c("EG"), Some(AFRICA | ASIA));
        assert_eq!(c("ID"), Some(ASIA | OCEANIA));
        assert_eq!(c("ES"), Some(EUROPE | AFRICA));
        // Polar.
        assert_eq!(c("AQ"), Some(ANY));
        // Unknown or garbage.
        for bad in [
            "",
            "A",
            "ZZ",
            "de",
            "DEU",
            "D1",
            "\u{e9}\u{e9}",
            "  ",
            "UK",
            "AN",
        ] {
            assert_eq!(c(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn country_table_is_complete_and_unique() {
        let lists = [
            AFRICA_CC,
            AMERICA_CC,
            ASIA_CC,
            EUROPE_CC,
            OCEANIA_CC,
            ANTARCTIC_CC,
        ];
        let mut all: Vec<&str> = lists.iter().flat_map(|l| l.iter().copied()).collect();
        // 249 ISO 3166-1 alpha-2 codes plus XK.
        assert_eq!(all.len(), 250);
        assert!(
            all.iter()
                .all(|c| c.len() == 2 && c.bytes().all(|b| b.is_ascii_uppercase()))
        );
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), 250);
        for (c, _) in EXTRA {
            assert!(all.contains(c));
        }
    }

    #[test]
    fn zone_parser() {
        let z = |s: &str| parse_zone(s).map(|z| (z.prefix, z.continent));
        assert_eq!(z("Europe/Berlin"), Some(("Europe", EUROPE)));
        assert_eq!(
            z("America/Argentina/Buenos_Aires"),
            Some(("America", AMERICA))
        );
        assert_eq!(z("Australia/Perth"), Some(("Australia", OCEANIA)));
        assert_eq!(z("Africa/Cairo"), Some(("Africa", AFRICA)));
        assert_eq!(z("Asia/Kolkata"), Some(("Asia", ASIA)));
        assert_eq!(z("Pacific/Fiji"), Some(("Pacific", 0)));
        assert_eq!(z("Atlantic/Azores"), Some(("Atlantic", 0)));
        assert_eq!(z("UTC"), None);
        assert_eq!(z("Etc/UTC"), None);
        assert_eq!(z("Europe/Ber lin"), None);
        assert_eq!(z("Europe/Berl\u{0}in"), None);
        assert_eq!(z("Europe/\u{e9}"), None);
        assert_eq!(z(&format!("Europe/{}", "a".repeat(MAX_ZONE_LEN))), None);
    }

    #[test]
    fn transcontinental_zones_match_either_side() {
        for (cc, tz) in [
            ("RU", "Europe/Moscow"),
            ("RU", "Asia/Vladivostok"),
            ("TR", "Europe/Istanbul"),
            ("TR", "Asia/Istanbul"),
            ("EG", "Africa/Cairo"),
            ("ES", "Africa/Ceuta"),
            ("ES", "Europe/Madrid"),
            ("ID", "Asia/Jakarta"),
        ] {
            let out = run(Some(cc), Some(payload(&[("tz", Value::from(tz))])));
            assert_eq!(out.ev.len(), 1, "{cc} {tz}");
            assert_eq!(out.ev[0].dir, Direction::Human, "{cc} {tz}");
        }
        // But not a third continent.
        let out = run(
            Some("RU"),
            Some(payload(&[("tz", Value::from("America/Lima"))])),
        );
        assert_eq!(for_feed(&out, Feed::Proxy).unwrap().dir, Direction::Bot);
    }

    #[test]
    fn hostile_input_never_panics() {
        let m = ClockTzConsistency::new();
        let big = "x".repeat(64 * 1024);
        let nasty = [
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::MAX,
            f64::MIN,
            i64::MIN as f64,
            i64::MAX as f64,
            -0.0,
            0.0,
        ];
        let mut cases: Vec<Value> = vec![
            Value::Nil,
            Value::from(1),
            Value::from("str"),
            Value::Array(vec![Value::from(1)]),
            payload(&[]),
            payload(&[
                ("tz", Value::from(big.as_str())),
                ("ts0", Value::from(big.as_str())),
            ]),
            payload(&[("tz", Value::from("")), ("res", Value::from(i64::MIN))]),
            payload(&[
                ("ts0", Value::from(i64::MIN)),
                ("ts1", Value::from(u64::MAX)),
                ("p0", Value::from(i64::MIN)),
                ("p1", Value::from(u64::MAX)),
                ("srv_dt_ms", Value::from(u64::MAX)),
                ("res", Value::from(i64::MAX)),
            ]),
            payload(&[("tz", Value::Array(vec![])), ("ts0", Value::Map(vec![]))]),
        ];
        for a in nasty {
            for b in nasty {
                cases.push(payload(&[
                    ("ts0", f(a)),
                    ("ts1", f(b)),
                    ("p0", f(b)),
                    ("p1", f(a)),
                    ("res", f(a)),
                    ("srv_dt_ms", f(b)),
                    ("tz", Value::from("Europe/Paris")),
                ]));
            }
        }
        for cli in cases {
            for cc in [
                None,
                Some(""),
                Some("FR"),
                Some(big.as_str()),
                Some("\u{1F600}"),
            ] {
                let out = m.run(&input(cc, Some(cli.clone())));
                validate_output(m.decl(), &out).unwrap();
            }
        }
        validate_output(m.decl(), &m.run(&input(None, None))).unwrap();
    }
}
