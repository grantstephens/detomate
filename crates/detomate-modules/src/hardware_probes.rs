//! `hardware_probes`: does the hardware the client measured fit the device its user agent claims?
//! The client's probes (`cli["hardware_probes"]`: the sign byte of a computed NaN, the WebGL
//! renderer, a pointer-chase timing) are judged only against the claim, never against a fixed
//! speed. The NaN byte is read only for Chromium-family user agents. Two rules are hard evidence
//! besides the automation flag: a reading the claimed browser cannot give, and no graphics card on a
//! datacentre network. Rules: docs/contracts/hardware-probes.md, section 3; docs/contracts/modules.md, section 11.
//!
//! The evidence always carries the measurements in `val`, so every load is a datapoint. The timings
//! and core count are recorded for later and take no part in any rule; the touch points take part in
//! one (a phone or tablet user agent that reports none), and `deviceMemory` only by being there,
//! which marks a Chromium engine.
//! Known limit: a bot that claims the hardware it really runs on (a desktop UA on a desktop
//! Chromium with a real GPU) passes.

use detomate_core::Module;
use detomate_proto::{
    AsnClass, Direction, Evidence, Feed, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion,
    Silence, Stage, Value,
};

use crate::ua::{self, Device, Family, Os};
use crate::util;

// UNVERIFIED: small, record-first; with weight 0.4 the strongest rule is 0.28 nats.
/// `navigator.webdriver`: the browser says it is driven. Full strength (0.4 nats), over the post-probe
/// pass line on its own.
const STR_AUTOMATION: f32 = 1.0;
/// `deviceMemory` behind a user agent whose browser does not have it (anything on iOS, Firefox,
/// Safari): the claim is false.
const STR_IMPOSSIBLE: f32 = 1.0;
/// A Chromium engine drawing without a graphics card from a datacentre.
const STR_DATACENTRE_NO_GPU: f32 = 0.7;
const STR_MOBILE_DESKTOP_GPU: f32 = 0.7;
const STR_MOBILE_X86: f32 = 0.5;
const STR_SOFTWARE: f32 = 0.5;
const STR_DESKTOP_MOBILE_GPU: f32 = 0.4;
const STR_NO_WEBGL: f32 = 0.2;
// UNVERIFIED: 0 false positives in 40 real phone loads, 31 of 31 hits on a bot that only fakes the UA, and
// it is the first thing Playwright's device emulation fixes (it reports 1). A second line, not a first.
const STR_MOBILE_NO_TOUCH: f32 = 0.4;
const STR_HUMAN: f32 = 0.2;
/// Strings are matched on their first this-many characters.
const MAX_STR: usize = 200;

const SOFTWARE: &[&str] = &[
    "swiftshader",
    "llvmpipe",
    "softpipe",
    "software",
    "basic render",
    "microsoft basic",
];
/// Windows' own software renderer, what a cloud or remote desktop shows a real person.
const WINDOWS_SOFTWARE: &[&str] = &["basic render", "microsoft basic"];
const DESKTOP_GPU: &[&str] = &[
    "nvidia", "geforce", "quadro", "radeon", "amd ", "rtx", "gtx", "iris", "uhd", "intel(r)",
    "arc ",
];
const MOBILE_GPU: &[&str] = &[
    "adreno",
    "mali",
    "powervr",
    "apple gpu",
    "apple a",
    "apple m",
];

pub struct HardwareProbes {
    decl: ModuleDecl,
}

impl HardwareProbes {
    pub fn new() -> Self {
        Self {
            decl: util::decl(
                "hardware_probes",
                Stage::Probe,
                &[Need::ClientScript],
                &[Feed::Bot],
                Silence::Ignore,
                0.4,
                0.5,
            ),
        }
    }
}

impl Default for HardwareProbes {
    fn default() -> Self {
        Self::new()
    }
}

/// The first [`MAX_STR`] characters of the string at `key`.
fn text(v: &Value, key: &str) -> Option<String> {
    let s = util::get_str(v, key)?;
    let end = s.char_indices().nth(MAX_STR).map_or(s.len(), |(i, _)| i);
    Some(s[..end].to_owned())
}

fn matches(s: &str, needles: &[&str]) -> bool {
    let l = s.to_lowercase();
    needles.iter().any(|n| l.contains(n))
}

/// A non-negative finite number at `key`.
fn nonneg(v: &Value, key: &str) -> Option<f64> {
    util::get_num(v, key).filter(|x| *x >= 0.0)
}

fn dev_name(d: Device) -> &'static str {
    match d {
        Device::Desktop => "desktop",
        Device::Phone => "phone",
        Device::Tablet => "tablet",
        Device::Unknown => "unknown",
    }
}

fn opt(x: Option<f64>) -> Value {
    x.map_or(Value::Nil, Value::from)
}

fn opt_str(s: &Option<String>) -> Value {
    s.as_deref().map_or(Value::Nil, Value::from)
}

impl Module for HardwareProbes {
    fn decl(&self) -> &ModuleDecl {
        &self.decl
    }

    fn run(&self, input: &ModuleInput) -> ModuleOutput {
        // `input.cli` is this module's own payload.
        let Some(c) = input.cli.as_ref() else {
            return ModuleOutput::no_opinion(NoOpinion::NoAnswer);
        };
        // The byte is an integer 0..=255; anything else is not a reading.
        let nan = util::get_num(c, "nan").filter(|x| (0.0..=255.0).contains(x) && x.fract() == 0.0);
        let gl = util::get(c, "gl");
        let gl_null = matches!(gl, Some(Value::Nil));
        let (renderer, vendor) = match gl {
            Some(g @ Value::Map(_)) => (text(g, "renderer"), text(g, "vendor")),
            _ => (None, None),
        };
        let chase = util::get(c, "chase");
        let ch = |k: &str| chase.and_then(|m| nonneg(m, k));
        let (c16, c64, c256, c1024) = (ch("16"), ch("64"), ch("256"), ch("1024"));

        // The client sends `wd` only when `navigator.webdriver` is `true`.
        let automated = matches!(util::get(c, "wd"), Some(Value::Boolean(true)));
        let gl_usable = gl_null || renderer.is_some() || vendor.is_some();
        if !automated
            && nan.is_none()
            && !gl_usable
            && [c16, c64, c256, c1024].iter().all(Option::is_none)
        {
            return ModuleOutput::no_opinion(NoOpinion::NoAnswer);
        }

        let parsed = input.sig.ua.as_deref().map(ua::parse);
        let device = parsed.map_or(Device::Unknown, |u| u.device);
        let claims_browser = parsed.is_some_and(|u| u.claims_browser());
        let mobile_ua = matches!(device, Device::Phone | Device::Tablet);
        let desktop_ua = device == Device::Desktop;
        // A reading of exactly zero; an absent or odd value says nothing.
        let no_touch = util::get_num(c, "touch") == Some(0.0);

        // Only Chromium leaves the NaN bit pattern to the CPU; Firefox and Safari canonicalize it,
        // so there the byte says nothing about the hardware. It is still recorded in `val`.
        let chromium = parsed.is_some_and(|u| u.chromium);
        let x86 = chromium && nan == Some(255.0);
        let arm = chromium && nan == Some(127.0);
        let r = renderer.as_deref().unwrap_or("");
        let software = matches(r, SOFTWARE);
        let desktop_gpu = matches(r, DESKTOP_GPU);
        let mobile_gpu = matches(r, MOBILE_GPU);
        let apple = matches(r, &["apple"]);

        // Only Chromium has `navigator.deviceMemory`, whatever the user agent says.
        let chromium_engine = nonneg(c, "mem").is_some();
        let impossible = chromium_engine
            && parsed.is_some_and(|u| {
                u.os == Os::Ios || matches!(u.family, Family::Firefox | Family::Safari)
            });
        let datacentre_no_gpu = chromium_engine
            && input.sig.asn_class == Some(AsnClass::Hosting)
            && (gl_null || (software && !matches(r, WINDOWS_SOFTWARE)));

        // Strongest applicable bot rule (first of equals, in contract order), else the human rule.
        // The last field marks hard evidence.
        let bot_rules = [
            (automated, STR_AUTOMATION, "automation flag", true),
            (
                impossible,
                STR_IMPOSSIBLE,
                "a browser engine the claimed device cannot run",
                true,
            ),
            (
                datacentre_no_gpu,
                STR_DATACENTRE_NO_GPU,
                "no graphics card on a datacentre network",
                true,
            ),
            (
                mobile_ua && desktop_gpu && !mobile_gpu,
                STR_MOBILE_DESKTOP_GPU,
                "mobile agent with a desktop GPU",
                false,
            ),
            (
                mobile_ua && x86,
                STR_MOBILE_X86,
                "mobile agent on x86 floating point",
                false,
            ),
            (software, STR_SOFTWARE, "software-rendered GPU", false),
            (
                desktop_ua && mobile_gpu && !desktop_gpu && !apple,
                STR_DESKTOP_MOBILE_GPU,
                "desktop agent with a mobile GPU",
                false,
            ),
            (gl_null && claims_browser, STR_NO_WEBGL, "no WebGL", false),
            (
                mobile_ua && no_touch,
                STR_MOBILE_NO_TOUCH,
                "mobile agent with no touch points",
                false,
            ),
        ];
        let mut bot: Option<(f32, &str, bool)> = None;
        for (hit, s, w, hard) in bot_rules {
            if hit && bot.is_none_or(|(best, ..)| s > best) {
                bot = Some((s, w, hard));
            }
        }
        let (dir, strength, why, hard) = if let Some((s, w, hard)) = bot {
            (Direction::Bot, s, w, hard)
        } else if mobile_ua && arm && mobile_gpu {
            (
                Direction::Human,
                STR_HUMAN,
                "hardware matches the claimed mobile device",
                false,
            )
        } else if desktop_ua && x86 && desktop_gpu && !software {
            (
                Direction::Human,
                STR_HUMAN,
                "hardware matches the claimed desktop",
                false,
            )
        } else {
            (Direction::Human, 0.0, "hardware measured", false)
        };

        let ratio = match (c16, c1024) {
            (Some(a), Some(b)) if a > 0.0 => Value::from(b / a),
            _ => Value::Nil,
        };
        let val = util::map([
            ("nan", opt(nan)),
            ("renderer", opt_str(&renderer)),
            ("vendor", opt_str(&vendor)),
            ("gl_null", Value::Boolean(gl_null)),
            ("c16", opt(c16)),
            ("c64", opt(c64)),
            ("c256", opt(c256)),
            ("c1024", opt(c1024)),
            ("r1024_16", ratio),
            ("cores", opt(util::get_num(c, "cores"))),
            ("touch", opt(util::get_num(c, "touch"))),
            ("mem", opt(util::get_num(c, "mem"))),
            ("ms", opt(util::get_num(c, "ms"))),
            ("dev", Value::from(dev_name(device))),
            ("wd", Value::Boolean(automated)),
        ]);
        ModuleOutput::evidence(vec![Evidence {
            val,
            dir,
            feed: Feed::Bot,
            str: strength,
            why: why.to_owned(),
            hard,
        }])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use detomate_proto::Signals;
    use detomate_proto::validate::{validate_decl, validate_output};

    const MAC_INTEL: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Safari/605.1.15";
    const WIN: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";
    const PIXEL: &str = "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Mobile Safari/537.36";
    const TABLET: &str = "Mozilla/5.0 (Linux; Android 14; SM-X710) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";
    const IPHONE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Mobile/15E148 Safari/604.1";

    const NVIDIA: &str = "ANGLE (NVIDIA, NVIDIA GeForce RTX 3060 Direct3D11 vs_5_0 ps_5_0, D3D11)";
    const ADRENO: &str = "Adreno (TM) 740";
    const SWIFT: &str =
        "ANGLE (Google, Vulkan 1.3.0 (SwiftShader Device (Subzero)), SwiftShader driver)";
    const APPLE: &str = "Apple M2";

    fn gl(renderer: &str) -> Value {
        util::map([
            ("renderer", Value::from(renderer)),
            ("vendor", Value::from("Google Inc.")),
        ])
    }

    fn payload(nan: Option<i64>, gl: Option<Value>) -> Value {
        let mut p = Vec::new();
        if let Some(n) = nan {
            p.push((Value::from("nan"), Value::from(n)));
        }
        if let Some(g) = gl {
            p.push((Value::from("gl"), g));
        }
        Value::Map(p)
    }

    fn run_with(ua: Option<&str>, cli: Option<Value>) -> ModuleOutput {
        let m = HardwareProbes::new();
        let mut i = ModuleInput::new(
            Stage::Probe,
            0,
            Signals {
                ua: ua.map(str::to_owned),
                ..Signals::default()
            },
        );
        i.cli = cli;
        let out = m.run(&i);
        validate_output(m.decl(), &out).unwrap();
        out
    }

    fn judge(ua: &str, nan: Option<i64>, renderer: Option<&str>) -> (Direction, f32, String) {
        let out = run_with(Some(ua), Some(payload(nan, renderer.map(gl))));
        let e = &out.ev[0];
        assert_eq!(e.feed, Feed::Bot);
        (e.dir, e.str, e.why.clone())
    }

    fn val<'a>(out: &'a ModuleOutput, k: &str) -> &'a Value {
        util::get(&out.ev[0].val, k).unwrap_or_else(|| panic!("no {k}"))
    }

    #[test]
    fn decl_matches_contract() {
        let m = HardwareProbes::new();
        validate_decl(m.decl()).unwrap();
        let d = m.decl();
        assert_eq!(d.n, "hardware_probes");
        assert_eq!(d.stage, Stage::Probe);
        assert_eq!(d.needs, vec![Need::ClientScript]);
        assert_eq!(d.feeds, vec![Feed::Bot]);
        assert_eq!(d.silence, Silence::Ignore);
        assert_eq!((d.w, d.cap), (0.4, 0.5));
    }

    #[test]
    fn nothing_usable_is_no_answer() {
        let junk = util::map([
            ("nan", Value::from("255")),
            ("gl", Value::from(true)),
            ("chase", Value::from(3)),
            ("cores", Value::from(8)),
        ]);
        for cli in [
            None,
            Some(util::map([])),
            Some(Value::from(3)),
            Some(junk),
            Some(util::map([("nan", Value::from(256))])),
            Some(util::map([("nan", Value::from(-1))])),
            Some(util::map([("nan", Value::from(1.5))])),
            Some(util::map([(
                "gl",
                util::map([("renderer", Value::from(7))]),
            )])),
            Some(util::map([(
                "chase",
                util::map([("16", Value::from(-2.0))]),
            )])),
            // Only the datapoints that no rule reads do not make a measurement.
            Some(util::map([
                ("cores", Value::from(8)),
                ("touch", Value::from(0)),
            ])),
        ] {
            assert_eq!(
                run_with(Some(PIXEL), cli),
                ModuleOutput::no_opinion(NoOpinion::NoAnswer)
            );
        }
    }

    /// The one item for a client on `class` reporting `deviceMemory` (when `mem`) and `gl`.
    fn on_network(ua: &str, class: AsnClass, mem: bool, gl: Value) -> Evidence {
        let mut p = vec![(Value::from("gl"), gl)];
        if mem {
            p.push((Value::from("mem"), Value::from(8)));
        }
        let m = HardwareProbes::new();
        let mut i = ModuleInput::new(
            Stage::Probe,
            0,
            Signals {
                ua: Some(ua.to_owned()),
                asn_class: Some(class),
                ..Signals::default()
            },
        );
        i.cli = Some(Value::Map(p));
        let out = m.run(&i);
        validate_output(m.decl(), &out).unwrap();
        out.ev[0].clone()
    }

    #[test]
    fn device_memory_behind_a_browser_without_it_is_hard() {
        let firefox = "Mozilla/5.0 (X11; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0";
        for ua in [IPHONE, MAC_INTEL, firefox] {
            let e = on_network(ua, AsnClass::Residential, true, gl(APPLE));
            assert_eq!((e.str, e.hard), (1.0, true), "{ua}");
            assert!(!on_network(ua, AsnClass::Residential, false, gl(APPLE)).hard);
        }
        for ua in [WIN, PIXEL] {
            assert!(!on_network(ua, AsnClass::Residential, true, gl(ADRENO)).hard);
        }
    }

    #[test]
    fn no_graphics_card_is_hard_only_for_chromium_in_a_datacentre() {
        let shapbot =
            "Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko); compatible; ShapBot/0.1.0";
        for g in [
            Value::Nil,
            gl(SWIFT),
            gl("llvmpipe (LLVM 15.0.7, 256 bits)"),
        ] {
            for ua in [WIN, shapbot] {
                let e = on_network(ua, AsnClass::Hosting, true, g.clone());
                assert_eq!((e.str, e.hard), (0.7, true), "{ua} {g}");
            }
            // At home, or in a browser without deviceMemory (Tor exits are datacentres).
            assert!(!on_network(WIN, AsnClass::Residential, true, g.clone()).hard);
            assert!(!on_network(WIN, AsnClass::Hosting, false, g).hard);
        }
        // A cloud desktop draws with Windows' own renderer; a real card is a real card.
        for r in [
            "ANGLE (Microsoft, Microsoft Basic Render Driver Direct3D11 vs_5_0 ps_5_0, D3D11)",
            NVIDIA,
        ] {
            assert!(!on_network(WIN, AsnClass::Hosting, true, gl(r)).hard, "{r}");
        }
    }

    #[test]
    fn rule_1_mobile_agent_with_a_desktop_gpu() {
        let (d, s, w) = judge(PIXEL, Some(127), Some(NVIDIA));
        assert_eq!((d, s), (Direction::Bot, 0.7));
        assert_eq!(w, "mobile agent with a desktop GPU");
        assert_eq!(judge(TABLET, None, Some("Intel(R) UHD Graphics")).1, 0.7);
        assert_eq!(judge(IPHONE, None, Some("AMD Radeon Pro")).1, 0.7);
        // A string naming both kinds is not accused by this rule (the mobile GPU wins).
        assert_ne!(judge(PIXEL, None, Some("Mali via Intel(R) bridge")).1, 0.7);
        // A desktop agent with that GPU is simply a desktop.
        assert_eq!(judge(WIN, Some(255), Some(NVIDIA)).0, Direction::Human);
    }

    #[test]
    fn rule_2_mobile_agent_on_x86_floating_point() {
        let (d, s, w) = judge(PIXEL, Some(255), None);
        assert_eq!((d, s), (Direction::Bot, 0.5));
        assert_eq!(w, "mobile agent on x86 floating point");
        assert_eq!(judge(PIXEL, Some(255), Some(ADRENO)).1, 0.5);
        // ARM, an unknown byte and no reading do not accuse.
        for nan in [Some(127), Some(0), Some(254)] {
            assert_eq!(judge(PIXEL, nan, None).1, 0.0, "{nan:?}");
        }
    }

    #[test]
    fn rule_3_software_renderer() {
        for r in [
            SWIFT,
            "llvmpipe (LLVM 15.0.7, 256 bits)",
            "Softpipe",
            "Google SwiftShader",
            "Microsoft Basic Render Driver",
            "Mesa Software Rasterizer",
        ] {
            let (d, s, w) = judge(WIN, Some(255), Some(r));
            assert_eq!(
                (d, s, w.as_str()),
                (Direction::Bot, 0.5, "software-rendered GPU"),
                "{r}"
            );
        }
        // Needs no UA claim.
        let out = run_with(None, Some(payload(None, Some(gl(SWIFT)))));
        assert_eq!((out.ev[0].dir, out.ev[0].str), (Direction::Bot, 0.5));
    }

    #[test]
    fn rule_4_desktop_agent_with_a_mobile_gpu() {
        let (d, s, w) = judge(WIN, Some(255), Some(ADRENO));
        assert_eq!((d, s), (Direction::Bot, 0.4));
        assert_eq!(w, "desktop agent with a mobile GPU");
        assert_eq!(judge(WIN, None, Some("Mali-G78")).1, 0.4);
        assert_eq!(judge(WIN, None, Some("PowerVR Rogue")).1, 0.4);
        // Apple GPUs sit in Macs that say Intel in the user agent: never accused, either NaN byte.
        for nan in [Some(255), Some(127), None] {
            for r in [
                APPLE,
                "Apple GPU",
                "ANGLE (Apple, Apple M1 Pro, OpenGL 4.1)",
            ] {
                let (d, s, _) = judge(MAC_INTEL, nan, Some(r));
                assert!(d == Direction::Human && s <= 0.2, "{nan:?} {r}");
                assert!(judge(WIN, nan, Some(r)).1 <= 0.2, "{nan:?} {r}");
            }
        }
    }

    #[test]
    fn rule_5_no_webgl_only_for_a_claimed_browser() {
        let out = run_with(Some(WIN), Some(util::map([("gl", Value::Nil)])));
        let e = &out.ev[0];
        assert_eq!(
            (e.dir, e.str, e.why.as_str()),
            (Direction::Bot, 0.2, "no WebGL")
        );
        assert_eq!(val(&out, "gl_null"), &Value::Boolean(true));
        // Key absent is "not attempted"; no UA or a library claims no browser.
        let out = run_with(Some(WIN), Some(util::map([("nan", Value::from(255))])));
        assert_eq!(out.ev[0].str, 0.0);
        assert_eq!(val(&out, "gl_null"), &Value::Boolean(false));
        for ua in [None, Some("curl/8.5.0")] {
            let out = run_with(ua, Some(util::map([("gl", Value::Nil)])));
            assert_eq!(out.ev[0].str, 0.0, "{ua:?}");
        }
    }

    const FIREFOX_ANDROID: &str =
        "Mozilla/5.0 (Android 14; Mobile; rv:128.0) Gecko/128.0 Firefox/128.0";
    const FIREFOX_LINUX: &str =
        "Mozilla/5.0 (X11; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0";
    const SAMSUNG: &str = "Mozilla/5.0 (Linux; Android 14; SM-S918B) AppleWebKit/537.36 (KHTML, like Gecko) SamsungBrowser/25.0 Chrome/121.0.0.0 Mobile Safari/537.36";
    const OPERA_ANDROID: &str = "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Mobile Safari/537.36 OPR/80.0.0.0";

    #[test]
    fn the_nan_byte_is_read_only_for_chromium_family_agents() {
        // Firefox canonicalizes NaN: 255 on a phone UA is no x86 tell, 127 on x86 Linux no ARM tell.
        for ua in [FIREFOX_ANDROID, IPHONE, FIREFOX_LINUX] {
            for nan in [255, 127] {
                let (d, s, w) = judge(ua, Some(nan), None);
                assert_eq!((d, s), (Direction::Human, 0.0), "{ua} {nan}");
                assert_eq!(w, "hardware measured");
            }
        }
        // ...nor does the byte earn human credit there (Firefox Android with an ARM GPU).
        assert_eq!(judge(FIREFOX_ANDROID, Some(127), Some(ADRENO)).1, 0.0);
        assert_eq!(
            judge(FIREFOX_LINUX, Some(255), Some("AMD Radeon RX 6600")).1,
            0.0
        );
        // The rules that do not read the byte still fire for every engine.
        assert_eq!(judge(FIREFOX_ANDROID, None, Some(NVIDIA)).1, 0.7);
        assert_eq!(judge(FIREFOX_LINUX, None, Some(SWIFT)).1, 0.5);
        // Chromium family, including Opera and Samsung Internet, keeps the rule.
        for ua in [PIXEL, SAMSUNG, OPERA_ANDROID] {
            let (d, s, w) = judge(ua, Some(255), None);
            assert_eq!((d, s), (Direction::Bot, 0.5), "{ua}");
            assert_eq!(w, "mobile agent on x86 floating point");
            assert_eq!(judge(ua, Some(127), Some(ADRENO)).1, 0.2, "{ua}");
        }
        // The reading is still recorded where it is not used.
        let out = run_with(Some(FIREFOX_LINUX), Some(payload(Some(127), None)));
        assert_eq!(util::num(val(&out, "nan")), Some(127.0));
    }

    #[test]
    fn rule_7_mobile_agent_with_no_touch_points() {
        let with_touch = |ua: &str, touch: Option<f64>, nan: i64, renderer: &str| {
            let mut p = payload(Some(nan), Some(gl(renderer)));
            if let (Value::Map(m), Some(t)) = (&mut p, touch) {
                m.push((Value::from("touch"), Value::from(t)));
            }
            let out = run_with(Some(ua), Some(p));
            let e = &out.ev[0];
            (e.dir, e.str, e.why.clone())
        };
        // A phone and a tablet claim that report 0 touch points are bots, even with matching hardware.
        let (d, s, w) = with_touch(PIXEL, Some(0.0), 127, ADRENO);
        assert_eq!(
            (d, s, w.as_str()),
            (Direction::Bot, 0.4, "mobile agent with no touch points")
        );
        assert_eq!(with_touch(IPHONE, Some(0.0), 127, "Apple GPU").1, 0.4);
        assert_eq!(with_touch(TABLET, Some(0.0), 127, ADRENO).1, 0.4);
        // Real touch counts (1 is what Playwright's phone emulation and some real Android devices report),
        // an absent reading and a non-number are no evidence, and the human credit survives a real one.
        assert_eq!(with_touch(PIXEL, Some(5.0), 127, ADRENO).1, 0.2);
        assert_eq!(
            with_touch(PIXEL, Some(1.0), 127, ADRENO).0,
            Direction::Human
        );
        assert_eq!(with_touch(PIXEL, None, 127, ADRENO).1, 0.2);
        // Desktop agents are never judged on it, and an iPad in desktop mode (a Mac UA with 5 points) is fine.
        assert_eq!(with_touch(WIN, Some(0.0), 255, NVIDIA).1, 0.2);
        assert_eq!(
            with_touch(MAC_INTEL, Some(5.0), 127, APPLE).0,
            Direction::Human
        );
        // Stronger rules still win: the fake phone on a desktop GPU keeps its 0.7 reason.
        let (_, s, w) = with_touch(PIXEL, Some(0.0), 255, NVIDIA);
        assert_eq!((s, w.as_str()), (0.7, "mobile agent with a desktop GPU"));
        // A weaker one does not hide it: no WebGL (0.2) loses to no touch (0.4).
        let mut p = util::map([("gl", Value::Nil), ("touch", Value::from(0))]);
        if let Value::Map(m) = &mut p {
            m.push((Value::from("nan"), Value::from(127)));
        }
        let out = run_with(Some(PIXEL), Some(p));
        assert_eq!(out.ev[0].why, "mobile agent with no touch points");
    }

    #[test]
    fn rule_6_matching_hardware_is_small_human_evidence() {
        let (d, s, w) = judge(PIXEL, Some(127), Some(ADRENO));
        assert_eq!((d, s), (Direction::Human, 0.2));
        assert_eq!(w, "hardware matches the claimed mobile device");
        // Safari does not leave the NaN byte to the CPU, so no credit for it.
        assert_eq!(judge(IPHONE, Some(127), Some("Apple GPU")).1, 0.0);
        let (d, s, w) = judge(WIN, Some(255), Some(NVIDIA));
        assert_eq!((d, s), (Direction::Human, 0.2));
        assert_eq!(w, "hardware matches the claimed desktop");
        // Missing pieces: no evidence.
        assert_eq!(judge(PIXEL, Some(127), None).1, 0.0);
        assert_eq!(judge(PIXEL, None, Some(ADRENO)).1, 0.0);
        assert_eq!(judge(WIN, Some(127), Some(NVIDIA)).1, 0.0);
        assert_eq!(judge(WIN, Some(255), Some("Unknown GPU")).1, 0.0);
    }

    #[test]
    fn nothing_to_say_is_a_zero_strength_datapoint() {
        let (d, s, w) = judge(WIN, Some(255), Some("Some Renderer"));
        assert_eq!(
            (d, s, w.as_str()),
            (Direction::Human, 0.0, "hardware measured")
        );
        let (_, s, w) = judge("curl/8.5.0", Some(255), None);
        assert_eq!((s, w.as_str()), (0.0, "hardware measured"));
    }

    #[test]
    fn the_strongest_bot_rule_wins() {
        // Android UA with a desktop GPU and an x86 NaN: rule 1 (0.7) over rule 2 (0.5).
        let (d, s, w) = judge(PIXEL, Some(255), Some(NVIDIA));
        assert_eq!(
            (d, s, w.as_str()),
            (Direction::Bot, 0.7, "mobile agent with a desktop GPU")
        );
        // x86 + software renderer on a phone: equal strength, the earlier rule (2) is named.
        let (_, s, w) = judge(PIXEL, Some(255), Some(SWIFT));
        assert_eq!((s, w.as_str()), (0.5, "mobile agent on x86 floating point"));
        // Software + a mobile GPU string on a desktop: 0.5 over 0.4.
        let (_, s, w) = judge(WIN, None, Some("Adreno software"));
        assert_eq!((s, w.as_str()), (0.5, "software-rendered GPU"));
        // A bot item beats a matching human item: software + desktop GPU names never earn human.
        let (d, s, _) = judge(WIN, Some(255), Some("NVIDIA llvmpipe"));
        assert_eq!((d, s), (Direction::Bot, 0.5));
        // No WebGL with an x86 reading on a desktop: only rule 5 applies.
        let out = run_with(Some(WIN), Some(payload(Some(255), Some(Value::Nil))));
        assert_eq!((out.ev[0].dir, out.ev[0].str), (Direction::Bot, 0.2));
    }

    #[test]
    fn the_automation_flag_is_one_hard_item_that_outranks_the_other_rules() {
        let with_wd = |wd: Value, rest: Vec<(Value, Value)>| {
            let mut p = vec![(Value::from("wd"), wd)];
            p.extend(rest);
            run_with(Some(PIXEL), Some(Value::Map(p)))
        };
        // Alone, and over the strongest hardware rule: one item either way.
        for rest in [vec![], vec![(Value::from("gl"), gl(NVIDIA))]] {
            let out = with_wd(Value::from(true), rest);
            assert_eq!(out.ev.len(), 1);
            let e = &out.ev[0];
            assert_eq!(
                (e.dir, e.str, e.why.as_str(), e.hard),
                (Direction::Bot, 1.0, "automation flag", true)
            );
        }
        // Only a true boolean counts.
        for wd in [Value::from(false), Value::from(1), Value::from("true")] {
            let out = with_wd(wd, vec![(Value::from("gl"), gl(NVIDIA))]);
            assert!(!out.ev[0].hard);
            assert_eq!(out.ev[0].why, "mobile agent with a desktop GPU");
        }
    }

    #[test]
    fn val_carries_every_measurement() {
        let cli = util::map([
            ("nan", Value::from(255)),
            ("gl", gl(NVIDIA)),
            (
                "chase",
                util::map([
                    ("16", Value::from(1.6)),
                    ("64", Value::from(2.7)),
                    ("256", Value::from(3.05)),
                    ("1024", Value::from(8.8)),
                ]),
            ),
            ("cores", Value::from(6)),
            ("touch", Value::from(0)),
            ("mem", Value::from(8)),
            ("ms", Value::from(31.5)),
        ]);
        let out = run_with(Some(WIN), Some(cli));
        assert_eq!(util::num(val(&out, "nan")), Some(255.0));
        assert_eq!(val(&out, "renderer"), &Value::from(NVIDIA));
        assert_eq!(val(&out, "vendor"), &Value::from("Google Inc."));
        assert_eq!(util::num(val(&out, "c16")), Some(1.6));
        assert_eq!(util::num(val(&out, "c1024")), Some(8.8));
        let r = util::num(val(&out, "r1024_16")).unwrap();
        assert!((r - 5.5).abs() < 1e-9, "{r}");
        for (k, v) in [("cores", 6.0), ("touch", 0.0), ("mem", 8.0), ("ms", 31.5)] {
            assert_eq!(util::num(val(&out, k)), Some(v), "{k}");
        }
        assert_eq!(val(&out, "dev"), &Value::from("desktop"));
        assert_eq!(val(&out, "gl_null"), &Value::Boolean(false));
    }

    #[test]
    fn missing_pieces_are_nil_and_a_zero_c16_gives_no_ratio() {
        let out = run_with(Some(WIN), Some(util::map([("nan", Value::from(127))])));
        for k in [
            "renderer", "vendor", "c16", "c64", "c256", "c1024", "r1024_16", "cores", "touch",
            "mem", "ms",
        ] {
            assert_eq!(val(&out, k), &Value::Nil, "{k}");
        }
        let out = run_with(
            None,
            Some(util::map([(
                "chase",
                util::map([("16", Value::from(0)), ("1024", Value::from(9.0))]),
            )])),
        );
        assert_eq!(val(&out, "r1024_16"), &Value::Nil);
        assert_eq!(util::num(val(&out, "c1024")), Some(9.0));
        assert_eq!(val(&out, "dev"), &Value::from("unknown"));
    }

    #[test]
    fn strings_are_matched_on_their_first_200_characters_case_insensitively() {
        let r = format!("{}SWIFTSHADER", "x".repeat(MAX_STR));
        assert_eq!(judge(WIN, None, Some(&r)).1, 0.0, "past the cut");
        let r = format!("{}SWIFTSHADER", "x".repeat(MAX_STR - 11));
        assert_eq!(judge(WIN, None, Some(&r)).1, 0.5, "inside the cut");
        assert_eq!(judge(WIN, None, Some("LLVMPIPE")).1, 0.5);
        // Multi-byte characters are cut on a boundary, and the stored string is the cut one.
        let out = run_with(Some(WIN), Some(payload(None, Some(gl(&"é".repeat(5000))))));
        assert_eq!(
            val(&out, "renderer").as_str().unwrap().chars().count(),
            MAX_STR
        );
    }

    #[test]
    fn hostile_input_never_panics() {
        let big = "a".repeat(65_536);
        let nested = (0..1_000).fold(Value::Nil, |v, _| Value::Array(vec![v]));
        let huge = Value::Array(vec![Value::from(1.0); 100_000]);
        let nums = [
            Value::F64(f64::NAN),
            Value::F64(f64::INFINITY),
            Value::F64(f64::NEG_INFINITY),
            Value::from(i64::MIN),
            Value::from(i64::MAX),
            Value::from(u64::MAX),
        ];
        let mut cases = vec![
            util::map([
                ("nan", Value::from(big.as_str())),
                ("gl", Value::from(big.as_str())),
            ]),
            payload(None, Some(gl(&big))),
            payload(
                None,
                Some(util::map([
                    ("renderer", huge.clone()),
                    ("vendor", nested.clone()),
                ])),
            ),
            util::map([
                ("gl", huge.clone()),
                ("chase", huge.clone()),
                ("nan", nested.clone()),
            ]),
            util::map([(
                "chase",
                util::map([("16", Value::from(big.as_str())), ("1024", nested)]),
            )]),
            Value::Array(vec![Value::Nil; 10]),
        ];
        for n in nums {
            cases.push(util::map([
                ("nan", n.clone()),
                ("gl", util::map([("renderer", n.clone())])),
                (
                    "chase",
                    util::map([("16", n.clone()), ("64", n.clone()), ("1024", n.clone())]),
                ),
                ("cores", n.clone()),
                ("touch", n.clone()),
                ("mem", n.clone()),
                ("ms", n),
            ]));
        }
        for ua in [None, Some(PIXEL), Some(big.as_str())] {
            for c in &cases {
                let _ = run_with(ua, Some(c.clone()));
            }
        }
    }
}
