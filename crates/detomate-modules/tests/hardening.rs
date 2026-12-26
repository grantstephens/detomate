//! The v0.2 scoring rules end to end: built-in modules, the real engine and funnel, replaying
//! live records. `tests/data/replay.jsonl` holds four recorded loads with the address and
//! network number removed; the network class stays.

use std::collections::BTreeMap;

use detomate_core::{
    Config, Decision, Engine, Funnel, GateSet, ModuleCfg, Preset, Threshold, Trust,
    scorer::NO_CREDIT_NOTE,
};
use detomate_proto::{AsnClass, Direction, Feed, Mode, Scores, Signals, Stage, Value};

/// The guard's configuration: nine modules on, the two unverified ones record-only, `low` 0.4
/// and `high` 0.64, the robot-tell weights, passive signals allowed to refuse.
fn guard() -> Config {
    let mut c = Config::default();
    for n in [
        "asn_geo_rdns",
        "tls_ua_coherence",
        "resource_fetch_coherence",
        "hash_rate_vs_device",
        "clock_tz_consistency",
        "hidden_url_timing",
        "heavy_rate_vs_device",
        "hardware_probes",
        "render_consistency",
    ] {
        let (w, cap) = match n {
            "tls_ua_coherence" | "render_consistency" => (Some(1.0), Some(0.6)),
            "hardware_probes" => (Some(0.6), Some(0.6)),
            _ => (None, None),
        };
        c.modules.insert(
            n.into(),
            ModuleCfg {
                mode: Mode::On,
                w,
                cap,
            },
        );
    }
    c.threshold = Threshold::Explicit {
        low: 0.4,
        high: 0.64,
    };
    c.min_stage_to_skip_to_gate = Stage::Passive;
    c
}

struct Record {
    name: String,
    stage: Stage,
    sig: Signals,
    cli: BTreeMap<String, Value>,
}

fn records() -> Vec<Record> {
    let text = include_str!("data/replay.jsonl");
    text.lines()
        .map(|l| {
            let v: serde_json::Value = serde_json::from_str(l).unwrap();
            Record {
                name: v["name"].as_str().unwrap().to_owned(),
                stage: match v["stage"].as_str().unwrap() {
                    "passive" => Stage::Passive,
                    "probe" => Stage::Probe,
                    _ => Stage::Heavy,
                },
                sig: serde_json::from_value(v["sig"].clone()).unwrap(),
                cli: serde_json::from_value(v["cli"].clone()).unwrap(),
            }
        })
        .collect()
}

fn record(name: &str) -> Record {
    records().into_iter().find(|r| r.name == name).unwrap()
}

fn run(
    cfg: &Config,
    stage: Stage,
    sig: &Signals,
    cli: &BTreeMap<String, Value>,
) -> (Scores, Decision) {
    let e = Engine::new(cfg.clone(), detomate_modules::all()).unwrap();
    let o = e.evaluate(stage, 0, sig, cli);
    let d = Funnel::new(cfg).decide(stage, &o.scores, o.strong, true, &GateSet::default());
    (o.scores, d)
}

fn bot_evidence(s: &Scores) -> f64 {
    s.reasons
        .iter()
        .filter(|r| r.feed == Feed::Bot && r.eff > 0.0)
        .map(|r| f64::from(r.eff))
        .sum()
}

fn is_gate(d: Decision) -> bool {
    matches!(d, Decision::Gate(_))
}

#[test]
fn a_datacentre_load_with_no_graphics_card_adds_up_to_a_refusal() {
    let cfg = guard();
    for name in ["lighthouse_phone_probe", "lighthouse_desktop_probe"] {
        let r = record(name);
        assert_eq!(r.sig.asn_class, Some(AsnClass::Hosting));
        let (s, d) = run(&cfg, r.stage, &r.sig, &r.cli);
        // The recorded v0.1.14 scores were 0.548 to 0.576: below the passive 0.616, the browser
        // checks it passed took the datacenter evidence back.
        assert!(s.auto >= cfg.high(), "{name}: {}", s.auto);
        assert!(s.reasons.iter().all(|r| !r.hard), "{name}: {s:?}");
        assert!(is_gate(d), "{name}: {d:?}");
        // Everything it passed earned nothing.
        for r in s.reasons.iter().filter(|r| r.dir == Direction::Human) {
            if r.m != "hardware_probes" {
                assert_eq!(r.eff, 0.0, "{name}: {} {}", r.m, r.why);
            }
        }
        assert!(
            s.reasons
                .iter()
                .any(|r| r.m == "hardware_probes" && r.eff > 0.0),
            "{name}: the software renderer is the tell"
        );
        // A datacentre address alone is under the line.
        let (s, d) = run(&cfg, Stage::Passive, &r.sig, &BTreeMap::new());
        assert!(s.auto < cfg.high(), "{name}: {}", s.auto);
        assert_eq!(d, Decision::Probe, "{name}");
    }
}

#[test]
fn at_the_guards_high_a_clear_robot_tell_refuses_alone_and_a_weak_sign_does_not() {
    let cfg = guard();
    let home = record("home_phone_probe");
    assert_eq!(home.sig.asn_class, Some(AsnClass::Residential));
    let decide = |ua: &str, probe: &str| {
        let mut sig = home.sig.clone();
        sig.ua = Some(ua.into());
        let mut cli = home.cli.clone();
        cli.insert(
            "hardware_probes".into(),
            serde_json::from_str(probe).unwrap(),
        );
        run(&cfg, Stage::Probe, &sig, &cli)
    };
    let phone = home.sig.ua.clone().unwrap();
    let real = r#"{"mem":8,"gl":{"renderer":"ANGLE (ARM, Mali-G715, OpenGL ES 3.2)","vendor":"Google Inc. (ARM)"}}"#;

    let (s, d) = decide("curl/8.24.0", real);
    assert!(is_gate(d), "a command-line client: {} {d:?}", s.auto);
    let (s, d) = decide(&phone, r#"{"wd":true}"#);
    assert!(is_gate(d), "the automation flag: {} {d:?}", s.auto);

    let (s, d) = decide(&phone, real);
    assert!(!is_gate(d), "a real phone: {} {d:?}", s.auto);
    let (s, d) = decide(&phone, r#"{"mem":8,"gl":null}"#);
    assert!(!is_gate(d), "no graphics card at home: {} {d:?}", s.auto);
}

/// `gl_signature` payload as the client sends it: `r` is the claimed renderer, `limits` the answered
/// readings (index, value), identical in the page and the worker.
fn gl_payload(r: &str, limits: &[(u32, &str)]) -> Value {
    let g: serde_json::Map<String, serde_json::Value> = limits
        .iter()
        .map(|(i, v)| (i.to_string(), serde_json::Value::from(*v)))
        .collect();
    let asked: Vec<u32> = limits.iter().map(|(i, _)| *i).collect();
    serde_json::from_value(serde_json::json!({
        "r": r,
        "page": {"g": g.clone()},
        "worker": {"g": g},
        "asked": {"g": asked, "s": []},
    }))
    .unwrap()
}

/// The page-and-worker patcher that beat `render_consistency` ten visits in ten: a fake Intel renderer in
/// both realms, SwiftShader's limits underneath. In record mode the module is a datapoint; switched on, the
/// limits alone put it past the post-probe line, and real-looking limits still pass.
#[test]
fn gl_signature_prices_a_spoofed_renderer_over_software_limits_only_when_on() {
    let r = record("home_phone_probe");
    let software = [
        (0, "8192"),
        (3, "4096"),
        (4, "4096"),
        (5, "31"),
        (11, "1,1023"),
        (13, "4"),
    ];
    let real = [
        (0, "16384"),
        (3, "1024"),
        (4, "1024"),
        (5, "30"),
        (11, "1,1024"),
        (13, "8"),
    ];
    let with = |limits: &[(u32, &str)]| {
        let mut cli = r.cli.clone();
        cli.insert(
            "gl_signature".into(),
            gl_payload("Intel Iris OpenGL Engine", limits),
        );
        cli
    };
    let reason = |s: &Scores| {
        s.reasons
            .iter()
            .find(|x| x.m == "gl_signature")
            .cloned()
            .unwrap()
    };

    // Record mode (the default for a module the config does not name): visible, weightless.
    let (s, d) = run(&guard(), r.stage, &r.sig, &with(&software));
    assert_eq!(d, Decision::Pass { trust: Trust::Full }, "{s:?}");
    assert!(
        reason(&s).str > 0.5 && reason(&s).eff == 0.0,
        "{:?}",
        reason(&s)
    );

    let mut on = guard();
    on.modules.insert(
        "gl_signature".into(),
        ModuleCfg {
            mode: Mode::On,
            w: None,
            cap: None,
        },
    );
    let (s, d) = run(&on, r.stage, &r.sig, &with(&software));
    // Software graphics is soft evidence: the heavy puzzle, not a refusal.
    assert_eq!(d, Decision::Heavy, "{s:?}");
    assert!(bot_evidence(&s) > on.probe_pass_bot_nats.into(), "{s:?}");
    assert!(reason(&s).eff > 0.0, "{:?}", reason(&s));

    let (s, d) = run(&on, r.stage, &r.sig, &with(&real));
    assert_eq!(d, Decision::Pass { trust: Trust::Full }, "{s:?}");
    assert_eq!(bot_evidence(&s), 0.0, "{s:?}");
}

/// The two real GPUs recorded through `/physics/` on 22 Dec (a phone's Mali-G715, a desktop's Radeon 780M).
/// The service asks every probe at least three of the readings below (`Profile::G_ANCHORS`); both devices
/// report all eight differently from SwiftShader, so with the five readings they share with it as the rest
/// of the draw (the worst case) they still never match every answered limit.
#[test]
fn real_gpus_are_never_taken_for_software_under_any_stratified_draw() {
    const ANCHORS: [u32; 8] = [2, 3, 4, 10, 11, 12, 21, 22];
    const SHARED: [u32; 5] = [6, 7, 8, 9, 13];
    let phone = |i: u32| match i {
        2 => "32768",
        3 | 4 => "1024",
        10 => "1,4095.9375",
        11 => "1,1024",
        12 => "65536,65536",
        21 => "8192",
        22 => "4096",
        6 => "16",
        7 | 8 => "32",
        9 => "64",
        13 => "4",
        _ => unreachable!(),
    };
    let desktop = |i: u32| match i {
        2 => "16384",
        3 | 4 => "1024",
        10 => "1,2048",
        11 => "1,2048",
        12 => "16384,16384",
        21 => "8192",
        22 => "4096",
        6 => "16",
        7 | 8 => "32",
        9 => "64",
        13 => "4",
        _ => unreachable!(),
    };
    let r = record("home_phone_probe");
    let mut on = guard();
    on.modules.insert(
        "gl_signature".into(),
        ModuleCfg {
            mode: Mode::On,
            w: None,
            cap: None,
        },
    );
    let mut draws = 0;
    for (a, &xa) in ANCHORS.iter().enumerate() {
        for (b, &xb) in ANCHORS.iter().enumerate().skip(a + 1) {
            for &xc in ANCHORS.iter().skip(b + 1) {
                let asked: Vec<u32> = [xa, xb, xc].into_iter().chain(SHARED).collect();
                for (name, device) in [
                    ("phone", &phone as &dyn Fn(u32) -> &'static str),
                    ("desktop", &desktop),
                ] {
                    let limits: Vec<(u32, &str)> = asked.iter().map(|&i| (i, device(i))).collect();
                    let mut cli = r.cli.clone();
                    cli.insert(
                        "gl_signature".into(),
                        gl_payload("ANGLE (real GPU)", &limits),
                    );
                    let (s, _) = run(&on, r.stage, &r.sig, &cli);
                    let gl = s.reasons.iter().find(|x| x.m == "gl_signature").unwrap();
                    assert_eq!(gl.eff, 0.0, "{name} {asked:?}: {gl:?}");
                }
                draws += 1;
            }
        }
    }
    assert_eq!(draws, 56);
}

/// `latency_probe` on, with a per data centre origin leg: a far-away real visitor passes, a proxied visit
/// far above its data centre's leg is bot evidence and pays the heavy puzzle, a nearby proxy stays proxy evidence only
/// (a VPN user is never refused for it), and the same far-away visitor passes with no table at all.
#[test]
fn the_gap_far_above_a_data_centres_leg_is_bot_evidence_on_the_guard_and_nothing_else_is() {
    let base = record("home_phone_probe");
    let mut cfg = guard();
    cfg.modules.insert(
        "latency_probe".into(),
        ModuleCfg {
            mode: Mode::On,
            w: None,
            cap: None,
        },
    );
    let origin = detomate_modules::OriginRtt {
        default_ms: 0,
        by_colo: [("JNB".to_owned(), 110), ("AMS".to_owned(), 25)].into(),
    };
    let visit = |table: &detomate_modules::OriginRtt, colo: &str, edge_ms: u32, srv: &[f64]| {
        let mut sig = base.sig.clone();
        sig.colo = Some(colo.to_owned());
        sig.client_rtt_us = Some(edge_ms * 1000);
        let mut cli = base.cli.clone();
        let lp: Value =
            serde_json::from_value(serde_json::json!({"srv_rtts": srv, "rtts": []})).unwrap();
        cli.insert("latency_probe".into(), lp);
        let e = Engine::new(cfg.clone(), detomate_modules::all_with(table.clone())).unwrap();
        let o = e.evaluate(base.stage, 0, &sig, &cli);
        let d =
            Funnel::new(&cfg).decide(base.stage, &o.scores, o.strong, true, &GateSet::default());
        (o.scores, d)
    };
    let passes = |d: Decision| matches!(d, Decision::Pass { .. });

    // The real South African mobile visitor of 22 Dec (edge 80 ms, 198 ms to the origin): let in, with a table
    // that knows Johannesburg and with none at all.
    for table in [&origin, &detomate_modules::OriginRtt::default()] {
        let (s, d) = visit(table, "JNB", 80, &[198.0, 210.0]);
        assert!(passes(d), "{s:?}");
        assert_eq!(bot_evidence(&s), 0.0, "{s:?}");
    }
    // A residential exit through the same data centre (a 418 ms gap, 308 above the leg): priced, not refused
    // (latency is soft evidence).
    let (s, d) = visit(&origin, "JNB", 80, &[498.0, 505.0]);
    assert_eq!(d, Decision::Heavy, "{s:?}");
    assert!(bot_evidence(&s) > cfg.probe_pass_bot_nats.into(), "{s:?}");
    // With a smaller gap (360 ms: 250 above the leg) the table still accuses it, and with NO table it does not:
    // 360 is under the unknown-leg line (400), so it only prices.
    let (s, d) = visit(&origin, "JNB", 80, &[440.0, 445.0]);
    assert!(!passes(d), "{s:?}");
    let (s, d) = visit(
        &detomate_modules::OriginRtt::default(),
        "JNB",
        80,
        &[440.0, 445.0],
    );
    assert!(passes(d), "{s:?}");
    assert_eq!(bot_evidence(&s), 0.0);
    // A European proxy exit 100 ms above Amsterdam's leg is proxy evidence only: passed, never refused for it.
    let (s, d) = visit(&origin, "AMS", 15, &[140.0, 145.0]);
    assert!(passes(d), "{s:?}");
    assert_eq!(bot_evidence(&s), 0.0, "{s:?}");
    // An unknown data centre needs 400 extra ms.
    let (s, d) = visit(&origin, "SYD", 20, &[380.0, 390.0]);
    assert!(passes(d), "{s:?}");
    let (s, d) = visit(&origin, "SYD", 20, &[450.0, 455.0]);
    assert!(!passes(d), "{s:?}");
}

/// Which built-in findings may refuse (`docs/contracts/scoring.md`, "Hard evidence"): each hard
/// one with a soft neighbour from the same module.
#[test]
fn only_self_declared_tools_tampering_and_impossible_rates_are_hard() {
    let desktop = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/126.0.0.0 Safari/537.36";
    let hard = |module: &str, ua: &str, ja4: Option<&str>, cli: serde_json::Value| {
        let sig = Signals {
            ua: Some(ua.into()),
            ja4: ja4.map(Into::into),
            caps: detomate_proto::Caps {
                script: true,
                ..Default::default()
            },
            ..Signals::default()
        };
        let cli = BTreeMap::from([(module.to_owned(), serde_json::from_value(cli).unwrap())]);
        let stage = if module == "heavy_rate_vs_device" {
            Stage::Heavy
        } else {
            Stage::Probe
        };
        let (s, _) = run(&Config::default(), stage, &sig, &cli);
        let r = s.reasons.iter().find(|r| r.m == module).unwrap();
        assert_eq!(r.dir, Direction::Bot, "{module}: {r:?}");
        r.hard
    };
    let none = || serde_json::json!(null);
    assert!(hard("tls_ua_coherence", "curl/8.5.0", None, none()));
    assert!(hard(
        "tls_ua_coherence",
        "Mozilla/5.0 (X11; Linux x86_64) HeadlessChrome/126.0.0.0",
        None,
        none()
    ));
    assert!(!hard(
        "tls_ua_coherence",
        desktop,
        Some("t13i1516h2_8daaf6152771_02713d6af862"),
        none()
    ));

    let render = |page: serde_json::Value| {
        serde_json::json!({
            "page": page,
            "worker": {"renderer": "A", "vendor": "B", "plat": "Win32", "hc": 8},
        })
    };
    let m = "render_consistency";
    for page in [
        serde_json::json!({"renderer": "Z"}),
        serde_json::json!({"vendor": "Z"}),
        serde_json::json!({"plat": "Z"}),
    ] {
        assert!(hard(m, desktop, None, render(page)));
    }
    assert!(hard(m, desktop, None, serde_json::json!({"leak": true})));
    assert!(!hard(
        m,
        desktop,
        None,
        render(serde_json::json!({"hc": 4}))
    ));

    let gl = |g: &str, s: &str| {
        serde_json::json!({
            "asked": {"g": [0], "s": [1]},
            "page": {"g": {"0": "1"}, "s": {"1": "a"}},
            "worker": {"g": {"0": g}, "s": {"1": s}},
        })
    };
    assert!(hard("gl_signature", desktop, None, gl("2", "a")));
    assert!(!hard("gl_signature", desktop, None, gl("1", "b")));

    let m = "heavy_rate_vs_device";
    assert!(hard(
        m,
        desktop,
        None,
        serde_json::json!({"heavy_hps": 2e8})
    ));
    assert!(!hard(
        m,
        desktop,
        None,
        serde_json::json!({"heavy_hps": 5e7})
    ));
    assert!(!hard(
        "hash_rate_vs_device",
        desktop,
        None,
        serde_json::json!({"hps": 1e9})
    ));
    assert!(!hard(
        "hardware_probes",
        desktop,
        None,
        serde_json::json!({"gl": {"renderer": "SwiftShader"}})
    ));
}

#[test]
fn a_recorded_home_phone_passes_the_probe() {
    let cfg = guard();
    let r = record("home_phone_probe");
    assert_eq!(r.sig.asn_class, Some(AsnClass::Residential));
    let (s, d) = run(&cfg, r.stage, &r.sig, &r.cli);
    assert_eq!(d, Decision::Pass { trust: Trust::Full }, "{s:?}");
    assert_eq!(bot_evidence(&s), 0.0);
    // The phone's ARM and Mali claim is the one credited item.
    let hw = s.reasons.iter().find(|r| r.m == "hardware_probes").unwrap();
    assert!(hw.eff < 0.0, "{hw:?}");
}

#[test]
fn curl_is_refused_on_one_request_even_from_a_home_line() {
    let cfg = guard();
    let r = record("curl_passive");
    assert_eq!(r.sig.asn_class, Some(AsnClass::Residential));
    let (s, d) = run(&cfg, r.stage, &r.sig, &r.cli);
    assert!(s.auto >= cfg.high(), "{}", s.auto);
    assert!(is_gate(d), "{d:?}");
    // Take the tool away and one weak module is not corroborated: the visitor is challenged.
    let mut sig = r.sig.clone();
    sig.ua = Some("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/126.0.0.0 Safari/537.36".into());
    sig.asn_class = Some(AsnClass::Hosting);
    let (_, d) = run(&cfg, Stage::Passive, &sig, &BTreeMap::new());
    assert_eq!(d, Decision::Probe);
}

/// The review's example: SwiftShader headless Chrome on a residential address, with every check a
/// real browser passes. The old arithmetic read L_bot = -0.245 (auto 0.439) and let it in.
#[test]
fn a_software_rendered_browser_on_a_home_line_is_not_let_in_for_passing_checks() {
    let cfg = guard();
    let r = record("lighthouse_desktop_probe");
    let mut sig = r.sig.clone();
    sig.asn_class = Some(AsnClass::Residential);
    sig.cc = Some("GB".into());
    let (s, d) = run(&cfg, r.stage, &sig, &r.cli);
    assert_ne!(d, Decision::Pass { trust: Trust::Full }, "{s:?}");
    assert!(bot_evidence(&s) > cfg.probe_pass_bot_nats.into(), "{s:?}");
    assert!(s.bot > 0.5, "bot {}", s.bot);
    let human: Vec<_> = s
        .reasons
        .iter()
        .filter(|r| r.dir == Direction::Human)
        .collect();
    assert!(!human.is_empty());
    assert!(
        human
            .iter()
            .all(|r| r.eff == 0.0 && r.why.ends_with(NO_CREDIT_NOTE))
    );

    // The same load under the old rule (every module credited) reads as human.
    let mut old = cfg.clone();
    old.human_credit_modules = detomate_modules::all()
        .iter()
        .map(|m| m.decl().n.clone())
        .collect();
    let (o, _) = run(&old, r.stage, &sig, &r.cli);
    assert!(o.bot < 0.5, "{}", o.bot);
}

#[test]
fn a_vpn_alone_is_never_refused_at_any_preset_or_on_the_guard() {
    let sig = Signals {
        asn_class: Some(AsnClass::Vpn),
        asn: Some(1),
        ua: Some("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/126.0.0.0 Safari/537.36".into()),
        caps: detomate_proto::Caps {
            script: true,
            ..Default::default()
        },
        ..Signals::default()
    };
    // Every preset, and the guard's explicit thresholds: its `high` of 0.52 sits just under the
    // 0.5227 a VPN scores, so there only the funnel keeps a VPN from being refused.
    let mut configs: Vec<(String, Threshold)> = Preset::ALL
        .iter()
        .map(|p| (format!("{p:?}"), Threshold::Preset(*p)))
        .collect();
    configs.push((
        "guard".into(),
        Threshold::Explicit {
            low: 0.4,
            high: 0.52,
        },
    ));
    for (name, threshold) in configs {
        let mut cfg = Config {
            threshold,
            min_stage_to_skip_to_gate: Stage::Passive,
            ..Config::default()
        };
        for n in ["asn_geo_rdns", "tls_ua_coherence"] {
            cfg.modules.insert(
                n.into(),
                ModuleCfg {
                    mode: Mode::On,
                    w: None,
                    cap: None,
                },
            );
        }
        for stage in [Stage::Passive, Stage::Probe, Stage::Heavy] {
            let (s, d) = run(&cfg, stage, &sig, &BTreeMap::new());
            assert_eq!(bot_evidence(&s), 0.0, "{name} {stage:?}");
            if name != "guard" {
                assert!(s.auto < cfg.high(), "{name} {stage:?}: {}", s.auto);
            }
            match stage {
                Stage::Passive => assert_eq!(d, Decision::Probe, "{name}: {s:?}"),
                _ => assert_eq!(
                    d,
                    Decision::Pass { trust: Trust::Full },
                    "{name} {stage:?}: {s:?}"
                ),
            }
        }
    }
}
