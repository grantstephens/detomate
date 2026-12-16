//! `asn_geo_rdns`: reads the network class, ASN and reverse-DNS name that the
//! service resolved upstream. A hosting network (by ASN class or by a well-known
//! cloud PTR suffix) is evidence of a proxy and, more weakly, of a bot; a
//! residential or mobile network is mild evidence of a direct human connection.
//!
//! Rules: `docs/contracts/modules.md` section 1.

use detomate_core::Module;
use detomate_proto::{
    Direction, Evidence, Feed, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion, Silence,
    Stage, Value, signals::AsnClass,
};

use crate::util;

// UNVERIFIED: recalibrate from record-mode data (M5)
/// Hosting ASN class: proxy feed strength.
const HOSTING_PROXY: f32 = 0.8;
/// Hosting ASN class: bot feed strength (a datacenter ASN is direct bot evidence).
const HOSTING_BOT: f32 = 0.6;
/// Hosting-looking PTR on a non-hosting ASN class: proxy feed strength.
const PTR_PROXY: f32 = 0.7;
/// Hosting-looking PTR on a non-hosting ASN class: bot feed strength.
const PTR_BOT: f32 = 0.5;
/// VPN or relay range: proxy feed strength (people use VPNs; it is not bot evidence by itself).
const VPN_PROXY: f32 = 0.8;
/// Residential or mobile network: proxy feed human strength.
const RESIDENTIAL_HUMAN: f32 = 0.2;

/// PTR suffixes (lowercase) that identify well-known hosting providers.
const HOSTING_PTR_SUFFIXES: &[&str] = &[
    ".compute.amazonaws.com",
    ".compute-1.amazonaws.com",
    ".googleusercontent.com",
    ".cloudapp.azure.com",
    ".cloudapp.net",
    ".linodeusercontent.com",
    ".vultrusercontent.com",
    ".ovh.net",
    ".your-server.de",
    ".contaboserver.net",
];

pub struct AsnGeoRdns {
    decl: ModuleDecl,
}

impl AsnGeoRdns {
    pub fn new() -> Self {
        Self {
            decl: util::decl(
                "asn_geo_rdns",
                Stage::Passive,
                &([] as [Need; 0]),
                &[Feed::Proxy, Feed::Bot],
                Silence::Ignore,
                0.6,
                0.6,
            ),
        }
    }
}

impl Default for AsnGeoRdns {
    fn default() -> Self {
        Self::new()
    }
}

/// True if `ptr` (ignoring one trailing dot and ASCII case) ends with a hosting suffix.
fn hosting_ptr(ptr: &str) -> bool {
    let b = ptr.as_bytes();
    let b = b.strip_suffix(b".").unwrap_or(b);
    HOSTING_PTR_SUFFIXES.iter().any(|s| {
        let s = s.as_bytes();
        b.len() >= s.len() && b[b.len() - s.len()..].eq_ignore_ascii_case(s)
    })
}

fn class_name(c: AsnClass) -> &'static str {
    match c {
        AsnClass::Residential => "residential",
        AsnClass::Mobile => "mobile",
        AsnClass::Business => "business",
        AsnClass::Education => "education",
        AsnClass::Hosting => "hosting",
        AsnClass::Vpn => "vpn",
        AsnClass::Unknown => "unknown",
    }
}

impl Module for AsnGeoRdns {
    fn decl(&self) -> &ModuleDecl {
        &self.decl
    }

    fn run(&self, input: &ModuleInput) -> ModuleOutput {
        let sig = &input.sig;
        if sig.asn_class.is_none() && sig.asn.is_none() && sig.ptr.is_none() {
            return ModuleOutput::no_opinion(NoOpinion::CouldNotAsk);
        }

        let class_hosting = sig.asn_class == Some(AsnClass::Hosting);
        let ptr_hosting = sig.ptr.as_deref().is_some_and(hosting_ptr);

        // Raw measurements only: never the PTR name itself.
        let val = || {
            util::map([
                (
                    "cls",
                    sig.asn_class
                        .map_or(Value::Nil, |c| Value::from(class_name(c))),
                ),
                ("asn", sig.asn.map_or(Value::Nil, Value::from)),
                ("ptr", Value::from(ptr_hosting)),
            ])
        };

        if class_hosting || ptr_hosting {
            // Max per feed, never added: a hosting ASN class already carries the
            // stronger strengths, so the PTR only matters when the class was not Hosting.
            let (proxy, bot, why_proxy, why_bot) = if class_hosting {
                (
                    HOSTING_PROXY,
                    HOSTING_BOT,
                    "hosting network",
                    "datacenter address",
                )
            } else {
                (
                    PTR_PROXY,
                    PTR_BOT,
                    "hosting reverse DNS name",
                    "datacenter reverse DNS name",
                )
            };
            return ModuleOutput::evidence(vec![
                util::ev(val(), Direction::Bot, Feed::Proxy, proxy, why_proxy),
                util::ev(val(), Direction::Bot, Feed::Bot, bot, why_bot),
            ]);
        }

        match sig.asn_class {
            Some(AsnClass::Vpn) => ModuleOutput::evidence(vec![util::ev(
                val(),
                Direction::Bot,
                Feed::Proxy,
                VPN_PROXY,
                "VPN or relay network",
            )]),
            Some(AsnClass::Residential | AsnClass::Mobile) => {
                let e: Evidence = util::ev(
                    val(),
                    Direction::Human,
                    Feed::Proxy,
                    RESIDENTIAL_HUMAN,
                    "residential or mobile network",
                );
                ModuleOutput::evidence(vec![e])
            }
            _ => ModuleOutput::no_opinion(NoOpinion::Neutral),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use detomate_proto::{Signals, validate_decl, validate_output};

    fn run(sig: Signals) -> ModuleOutput {
        let m = AsnGeoRdns::new();
        let out = m.run(&ModuleInput::new(Stage::Passive, 0, sig));
        validate_decl(m.decl()).unwrap();
        validate_output(m.decl(), &out).unwrap();
        out
    }

    fn sig(class: Option<AsnClass>, asn: Option<u32>, ptr: Option<&str>) -> Signals {
        Signals {
            asn_class: class,
            asn,
            ptr: ptr.map(str::to_string),
            ..Signals::default()
        }
    }

    /// (feed, dir, str) triples of an output.
    fn items(o: &ModuleOutput) -> Vec<(Feed, Direction, f32)> {
        o.ev.iter().map(|e| (e.feed, e.dir, e.str)).collect()
    }

    #[test]
    fn vpn_range_is_proxy_evidence_only() {
        let o = run(sig(Some(AsnClass::Vpn), Some(1), None));
        assert_eq!(o.ev.len(), 1);
        let e = &o.ev[0];
        assert_eq!((e.feed, e.dir, e.str), (Feed::Proxy, Direction::Bot, 0.8));
    }

    #[test]
    fn nothing_resolved_could_not_ask() {
        assert_eq!(run(Signals::default()).no, Some(NoOpinion::CouldNotAsk));
    }

    #[test]
    fn hosting_class() {
        let o = run(sig(Some(AsnClass::Hosting), None, None));
        assert_eq!(
            items(&o),
            vec![
                (Feed::Proxy, Direction::Bot, 0.8),
                (Feed::Bot, Direction::Bot, 0.6)
            ]
        );
        assert_eq!(o.ev[0].why, "hosting network");
        assert_eq!(o.ev[1].why, "datacenter address");
    }

    #[test]
    fn hosting_class_with_hosting_ptr_is_max_not_sum() {
        let o = run(sig(
            Some(AsnClass::Hosting),
            Some(16509),
            Some("ec2-1-2-3-4.compute-1.amazonaws.com"),
        ));
        assert_eq!(
            items(&o),
            vec![
                (Feed::Proxy, Direction::Bot, 0.8),
                (Feed::Bot, Direction::Bot, 0.6)
            ]
        );
    }

    #[test]
    fn hosting_ptr_every_suffix() {
        for s in HOSTING_PTR_SUFFIXES {
            let ptr = format!("host-1{s}");
            let o = run(sig(Some(AsnClass::Business), None, Some(&ptr)));
            assert_eq!(
                items(&o),
                vec![
                    (Feed::Proxy, Direction::Bot, 0.7),
                    (Feed::Bot, Direction::Bot, 0.5)
                ],
                "{ptr}"
            );
        }
    }

    #[test]
    fn hosting_ptr_alone_and_over_residential() {
        for class in [None, Some(AsnClass::Residential), Some(AsnClass::Mobile)] {
            let o = run(sig(class, None, Some("x.ovh.net")));
            assert_eq!(
                items(&o),
                vec![
                    (Feed::Proxy, Direction::Bot, 0.7),
                    (Feed::Bot, Direction::Bot, 0.5)
                ]
            );
        }
    }

    #[test]
    fn ptr_matching_edges() {
        // Case-insensitive, one trailing dot stripped.
        assert!(hosting_ptr("A.B.Compute.AmazonAWS.com."));
        assert!(hosting_ptr("x.cloudapp.net"));
        // Needs the leading dot boundary; bare suffix, lookalikes, two dots: no.
        assert!(!hosting_ptr("ovh.net"));
        assert!(!hosting_ptr("notovh.net"));
        assert!(!hosting_ptr("x.ovh.net.."));
        assert!(!hosting_ptr("x.ovh.net.evil.com"));
        assert!(!hosting_ptr(""));
        assert!(!hosting_ptr("."));
        assert!(!hosting_ptr("dsl-1-2-3-4.example-isp.net"));
    }

    #[test]
    fn residential_and_mobile_are_human_on_proxy_only() {
        for class in [AsnClass::Residential, AsnClass::Mobile] {
            let o = run(sig(
                Some(class),
                Some(7922),
                Some("c-1-2-3-4.hsd1.wa.comcast.net"),
            ));
            assert_eq!(items(&o), vec![(Feed::Proxy, Direction::Human, 0.2)]);
            assert_eq!(o.ev[0].why, "residential or mobile network");
        }
    }

    #[test]
    fn neutral_cases() {
        for class in [AsnClass::Business, AsnClass::Education, AsnClass::Unknown] {
            assert_eq!(
                run(sig(Some(class), Some(1), None)).no,
                Some(NoOpinion::Neutral)
            );
        }
        // Only an ASN number, or only a non-hosting PTR: asked, nothing notable.
        assert_eq!(run(sig(None, Some(1), None)).no, Some(NoOpinion::Neutral));
        assert_eq!(
            run(sig(None, None, Some("mail.example.org"))).no,
            Some(NoOpinion::Neutral)
        );
    }

    #[test]
    fn val_does_not_retain_ptr() {
        let o = run(sig(
            Some(AsnClass::Hosting),
            Some(14061),
            Some("secret-name.ovh.net"),
        ));
        let dump = format!("{:?}", o.ev[0].val);
        assert!(!dump.contains("secret-name"));
    }

    #[test]
    fn hostile_input_never_panics() {
        let big = "a".repeat(64 * 1024);
        let big_suffix = format!("{big}.ovh.net");
        let strings = [
            "",
            ".",
            "..",
            big.as_str(),
            big_suffix.as_str(),
            "é.ovh.net",
            "\u{0}\u{ffff}",
            "ÿ.ovh.ne",
        ];
        let classes = [
            None,
            Some(AsnClass::Hosting),
            Some(AsnClass::Residential),
            Some(AsnClass::Unknown),
        ];
        let asns = [None, Some(0), Some(u32::MAX)];
        for ptr in strings {
            for class in classes {
                for asn in asns {
                    let mut s = sig(class, asn, Some(ptr));
                    s.cc = Some(ptr.to_string());
                    let mut input = ModuleInput::new(Stage::Passive, u64::MAX, s);
                    input.cli = Some(Value::from(f64::NAN));
                    let m = AsnGeoRdns::new();
                    let out = m.run(&input);
                    validate_output(m.decl(), &out).unwrap();
                }
            }
        }
    }
}
