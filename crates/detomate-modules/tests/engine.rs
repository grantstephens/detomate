//! The built-in modules wired into the real engine.

use std::collections::BTreeMap;

use detomate_core::{Config, Decision, Engine, Funnel, GateSet, ModuleCfg};
use detomate_proto::{AsnClass, Mode, Signals, Stage};

fn config(mode: Mode) -> Config {
    let mut c = Config::default();
    for m in detomate_modules::all() {
        c.modules.insert(
            m.decl().n.clone(),
            ModuleCfg {
                mode,
                w: None,
                cap: None,
            },
        );
    }
    c
}

fn scraper() -> Signals {
    Signals {
        asn_class: Some(AsnClass::Hosting),
        ua: Some("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/126.0.0.0 Safari/537.36".into()),
        // browser UA, no SNI, HTTP/1.1 ALPN
        ja4: Some("t13i1516h1_8daaf6152771_02713d6af862".into()),
        ..Signals::default()
    }
}

#[test]
fn builtin_set_is_valid_unique_and_within_the_single_signal_bound() {
    let engine =
        Engine::new(config(Mode::On), detomate_modules::all()).expect("registry accepts all");
    let caps: Vec<f32> = engine.decls().map(|d| d.cap).collect();
    assert_eq!(caps.len(), 13);
    assert!(caps.iter().all(|c| *c <= 0.6), "{caps:?}");
}

#[test]
fn an_unconfigured_engine_only_records_the_unverified_modules() {
    let cfg = Config::default();
    let engine = Engine::new(cfg.clone(), detomate_modules::all()).unwrap();
    let recorded: Vec<&str> = engine
        .decls()
        .filter(|d| cfg.mode_of(&d.n) == Mode::Record)
        .map(|d| d.n.as_str())
        .collect();
    assert_eq!(recorded, ["upload_vs_network", "widget_frame"]);
    let o = engine.evaluate(Stage::Passive, 0, &scraper(), &BTreeMap::new());
    assert!(o.scores.auto > cfg.high(), "{}", o.scores.auto);
}

#[test]
fn record_mode_scores_nothing_but_lists_reasons() {
    let engine = Engine::new(config(Mode::Record), detomate_modules::all()).unwrap();
    let o = engine.evaluate(Stage::Passive, 0, &scraper(), &BTreeMap::new());
    assert_eq!(
        (o.scores.bot, o.scores.proxy, o.scores.auto),
        (0.5, 0.5, 0.5)
    );
    assert!(o.scores.reasons.iter().any(|r| r.m == "asn_geo_rdns"));
    assert!(o.scores.reasons.iter().any(|r| r.m == "tls_ua_coherence"));
    assert_eq!(engine.rejected(), 0);
}

#[test]
fn on_mode_moves_a_scraper_up_and_no_module_output_is_rejected() {
    let engine = Engine::new(config(Mode::On), detomate_modules::all()).unwrap();
    let o = engine.evaluate(Stage::Passive, 0, &scraper(), &BTreeMap::new());
    assert!(o.scores.bot > 0.6, "bot = {}", o.scores.bot);
    assert!(o.scores.proxy > 0.5);
    assert_eq!(engine.rejected(), 0);
    // Passive stage: the probe-stage modules must not have run.
    assert!(
        o.scores
            .reasons
            .iter()
            .all(|r| r.m == "asn_geo_rdns" || r.m == "tls_ua_coherence")
    );
}

#[test]
fn the_measurement_modules_move_nothing_for_classes_they_do_not_speak_for() {
    use detomate_proto::Value;
    let with = Engine::new(config(Mode::On), detomate_modules::all()).unwrap();
    let mut base = detomate_modules::all();
    base.retain(|m| m.decl().n != "latency_probe" && m.decl().n != "upload_vs_network");
    assert_eq!(base.len(), 11);
    // `config` names every module; the subset engine needs its own list.
    let mut cfg = config(Mode::On);
    cfg.modules.remove("latency_probe");
    cfg.modules.remove("upload_vs_network");
    let without = Engine::new(cfg, base).unwrap();

    let arr = |xs: &[f64]| Value::Array(xs.iter().map(|x| Value::from(*x)).collect());
    let map = |pairs: Vec<(&str, Value)>| {
        Value::Map(
            pairs
                .into_iter()
                .map(|(k, v)| (Value::from(k), v))
                .collect(),
        )
    };
    let cli = BTreeMap::from([
        (
            "latency_probe".to_owned(),
            map(vec![
                ("rtts", arr(&[12.0, 40.0, 900.0])),
                ("srv_rtts", arr(&[15.0, 50.0])),
            ]),
        ),
        (
            "upload_vs_network".to_owned(),
            map(vec![
                ("bytes", Value::from(524_288)),
                ("ms", Value::from(300)),
                ("cli_ms", Value::from(350.0)),
            ]),
        ),
    ]);
    for stage in [Stage::Passive, Stage::Probe, Stage::Heavy] {
        for sig in [scraper(), Signals::default()] {
            let a = with.evaluate(stage, 0, &sig, &cli);
            let b = without.evaluate(stage, 0, &sig, &BTreeMap::new());
            assert_eq!(
                (a.scores.bot, a.scores.proxy, a.scores.auto, &a.scores.ver),
                (b.scores.bot, b.scores.proxy, b.scores.auto, &b.scores.ver),
                "{stage:?}"
            );
            assert!(a.scores.reasons.iter().all(|r| r.eff == 0.0
                || (r.m != "latency_probe" && r.m != "upload_vs_network")));
        }
    }
    assert_eq!(with.rejected(), 0);
}

/// On a residential address a line-like round trip and upload rate are human-direction evidence
/// from modules that are not human-credit modules: they are listed with `eff = 0` and move no
/// score, because a bot driving a real browser on a home line measures the same.
#[test]
fn line_like_measurements_earn_no_credit() {
    use detomate_proto::Value;
    let with = Engine::new(config(Mode::On), detomate_modules::all()).unwrap();
    let mut base = detomate_modules::all();
    base.retain(|m| m.decl().n != "latency_probe" && m.decl().n != "upload_vs_network");
    let mut cfg = config(Mode::On);
    cfg.modules.remove("latency_probe");
    cfg.modules.remove("upload_vs_network");
    let without = Engine::new(cfg, base).unwrap();

    let arr = |xs: &[f64]| Value::Array(xs.iter().map(|x| Value::from(*x)).collect());
    let map = |pairs: Vec<(&str, Value)>| {
        Value::Map(
            pairs
                .into_iter()
                .map(|(k, v)| (Value::from(k), v))
                .collect(),
        )
    };
    let cli = BTreeMap::from([
        (
            "latency_probe".to_owned(),
            map(vec![
                ("rtts", arr(&[40.0])),
                ("srv_rtts", arr(&[34.0, 35.0, 36.0, 40.0])),
            ]),
        ),
        (
            "upload_vs_network".to_owned(),
            map(vec![
                ("bytes", Value::from(524_288)),
                ("ms", Value::from(160)),
            ]),
        ),
    ]);
    let mut sig = Signals {
        asn_class: Some(AsnClass::Residential),
        ..Signals::default()
    };
    sig.caps.script = true; // both modules need the client script
    for stage in [Stage::Probe, Stage::Heavy] {
        let a = with.evaluate(stage, 0, &sig, &cli);
        let b = without.evaluate(stage, 0, &sig, &BTreeMap::new());
        assert_eq!(
            (a.scores.bot, a.scores.proxy, a.scores.auto),
            (b.scores.bot, b.scores.proxy, b.scores.auto),
            "{stage:?}"
        );
    }
    let a = with.evaluate(Stage::Probe, 0, &sig, &cli);
    let r = a
        .scores
        .reasons
        .iter()
        .find(|r| r.m == "latency_probe")
        .expect("the measurement is still listed");
    assert_eq!(r.eff, 0.0);
    assert!(r.str > 0.0 && r.why.ends_with(detomate_core::scorer::NO_CREDIT_NOTE));

    // The owner can still opt a module in.
    let mut credited = config(Mode::On);
    credited.human_credit_modules.push("latency_probe".into());
    let credited = Engine::new(credited, detomate_modules::all()).unwrap();
    let c = credited.evaluate(Stage::Probe, 0, &sig, &cli);
    let shift = |p: f32| (f64::from(p) / (1.0 - f64::from(p))).ln();
    assert!((shift(a.scores.proxy) - shift(c.scores.proxy) - 0.12).abs() < 1e-4);
}

const PHONE_UA: &str = "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Mobile Safari/537.36";

fn hw_cli(nan: i64, renderer: &str) -> BTreeMap<String, detomate_proto::Value> {
    use detomate_proto::Value;
    let m = |pairs: Vec<(&str, Value)>| {
        Value::Map(
            pairs
                .into_iter()
                .map(|(k, v)| (Value::from(k), v))
                .collect(),
        )
    };
    BTreeMap::from([(
        "hardware_probes".to_owned(),
        m(vec![
            ("nan", Value::from(nan)),
            (
                "gl",
                m(vec![
                    ("renderer", Value::from(renderer)),
                    ("vendor", Value::from("Google Inc.")),
                ]),
            ),
            ("cores", Value::from(8)),
        ]),
    )])
}

fn phone() -> Signals {
    let mut sig = Signals {
        asn_class: Some(AsnClass::Mobile),
        ua: Some(PHONE_UA.into()),
        ..Signals::default()
    };
    sig.caps.script = true; // the module needs the client script
    sig
}

fn logit(p: f32) -> f64 {
    (f64::from(p) / (1.0 - f64::from(p))).ln()
}

/// In `on` mode a phone whose hardware fits its claim does not score higher than without the
/// module; a phone with a desktop GPU gains exactly `0.7 * 0.4` nats on the bot score; one module
/// alone, at its strongest item, stays under the strict `high` (0.7) threshold.
#[test]
fn hardware_probes_move_bot_only_on_a_mismatch_and_cannot_decide_alone() {
    let with = Engine::new(config(Mode::On), detomate_modules::all()).unwrap();
    let mut base = detomate_modules::all();
    base.retain(|m| m.decl().n != "hardware_probes");
    let mut cfg = config(Mode::On);
    cfg.modules.remove("hardware_probes");
    let without = Engine::new(cfg, base).unwrap();
    let sig = phone();

    let b = without.evaluate(Stage::Probe, 0, &sig, &BTreeMap::new());
    let clean = with.evaluate(Stage::Probe, 0, &sig, &hw_cli(127, "Adreno (TM) 740"));
    assert!(
        clean.scores.auto <= b.scores.auto,
        "{} vs {}",
        clean.scores.auto,
        b.scores.auto
    );
    assert!(clean.scores.bot <= b.scores.bot);
    assert!(
        clean
            .scores
            .reasons
            .iter()
            .any(|r| r.m == "hardware_probes")
    );

    let bad = hw_cli(
        255,
        "ANGLE (NVIDIA, NVIDIA GeForce RTX 3060 Direct3D11 vs_5_0 ps_5_0, D3D11)",
    );
    let a = with.evaluate(Stage::Probe, 0, &sig, &bad);
    assert!(
        a.scores.bot > b.scores.bot,
        "{} vs {}",
        a.scores.bot,
        b.scores.bot
    );
    assert!(a.scores.auto > b.scores.auto);
    let shift = logit(a.scores.bot) - logit(b.scores.bot);
    assert!((shift - 0.42).abs() < 1e-4, "{shift}");
    assert_eq!(with.rejected(), 0);

    // Alone: the strongest item here (0.7 * 0.6 = 0.42 nats, under the 0.6 cap) stays under `high`.
    let mut solo = Config::default();
    solo.modules.insert(
        "hardware_probes".into(),
        ModuleCfg {
            mode: Mode::On,
            w: None,
            cap: None,
        },
    );
    let solo = Engine::new(
        solo,
        vec![Box::new(
            detomate_modules::hardware_probes::HardwareProbes::new(),
        )],
    )
    .unwrap();
    let o = solo.evaluate(Stage::Probe, 0, &sig, &bad);
    assert!(
        o.scores.bot > 0.5 && o.scores.bot < 0.64,
        "{}",
        o.scores.bot
    );
    assert!(o.scores.auto < 0.64, "{}", o.scores.auto);
}

const DESKTOP_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

fn obj(pairs: Vec<(&str, detomate_proto::Value)>) -> detomate_proto::Value {
    detomate_proto::Value::Map(
        pairs
            .into_iter()
            .map(|(k, v)| (detomate_proto::Value::from(k), v))
            .collect(),
    )
}

/// A `render_consistency` payload whose page and worker differ in exactly the fields `edit` names.
fn render_cli(page_edit: &[(&str, detomate_proto::Value)], leak: bool) -> detomate_proto::Value {
    use detomate_proto::Value;
    let mut page = vec![
        ("renderer", Value::from("SwiftShader")),
        ("vendor", Value::from("Google Inc.")),
        ("plat", Value::from("Linux x86_64")),
        ("hc", Value::from(6)),
        ("lang", Value::from("en-US")),
        ("ua", Value::from("UA/1")),
    ];
    let worker = obj(page.clone());
    for (k, v) in page_edit {
        page.iter_mut().find(|(n, _)| n == k).unwrap().1 = v.clone();
    }
    obj(vec![
        ("page", obj(page)),
        ("worker", worker),
        ("leak", Value::Boolean(leak)),
    ])
}

/// Bot evidence the funnel counts after the probe: positive `eff` on the bot feed.
fn bot_pos(o: &detomate_core::Outcome) -> f64 {
    o.scores
        .reasons
        .iter()
        .filter(|r| r.feed == detomate_proto::Feed::Bot && r.eff > 0.0)
        .map(|r| f64::from(r.eff))
        .sum()
}

/// The weight and cap of `render_consistency`, proven against the pass line (0.15 nats of bot
/// evidence after the probe): a renderer mismatch, a platform mismatch or a wrapped function alone
/// stops a clean client from passing; a difference in `hc`, `lang` or `ua` alone does not. The
/// first four are judged beside the faint item the matrix runs showed from `hardware_probes` (a
/// null WebGL context: 0.2 * 0.6 = 0.12 nats), which passes on its own.
#[test]
fn render_consistency_weight_and_cap_against_the_pass_line() {
    use detomate_proto::Value;
    let mut cfg = Config::default();
    for n in ["hardware_probes", "render_consistency"] {
        cfg.modules.insert(
            n.into(),
            ModuleCfg {
                mode: Mode::On,
                w: None,
                cap: None,
            },
        );
    }
    let engine = || {
        Engine::new(
            cfg.clone(),
            vec![
                Box::new(detomate_modules::hardware_probes::HardwareProbes::new()),
                Box::new(detomate_modules::render_consistency::RenderConsistency::new()),
            ],
        )
        .unwrap()
    };
    let mut sig = Signals {
        asn_class: Some(AsnClass::Residential),
        ua: Some(DESKTOP_UA.into()),
        ..Signals::default()
    };
    sig.caps.script = true;
    let faint = |with_render: Option<Value>| {
        let mut cli = BTreeMap::from([(
            "hardware_probes".to_owned(),
            obj(vec![("gl", Value::Nil), ("nan", Value::from(255))]),
        )]);
        if let Some(r) = with_render {
            cli.insert("render_consistency".to_owned(), r);
        }
        cli
    };
    let funnel = Funnel::new(&cfg);
    let decide = |o: &detomate_core::Outcome| {
        funnel.decide(Stage::Probe, &o.scores, o.strong, true, &GateSet::default())
    };
    let passes = |d: Decision| matches!(d, Decision::Pass { .. });
    let eng = engine();

    // The baseline: 0.12 nats, passes.
    let base = eng.evaluate(Stage::Probe, 0, &sig, &faint(None));
    assert!((bot_pos(&base) - 0.12).abs() < 1e-6, "{}", bot_pos(&base));
    assert!(passes(decide(&base)));

    let cases: [(&str, Value, f64, bool); 7] = [
        (
            "renderer",
            render_cli(&[("renderer", Value::from("Iris"))], false),
            0.6,
            false,
        ),
        (
            "vendor",
            render_cli(&[("vendor", Value::from("Intel"))], false),
            0.6,
            false,
        ),
        (
            "platform",
            render_cli(&[("plat", Value::from("Win32"))], false),
            0.6,
            false,
        ),
        ("leak", render_cli(&[], true), 0.5, false),
        (
            "hc",
            render_cli(&[("hc", Value::from(4))], false),
            0.1,
            true,
        ),
        (
            "lang",
            render_cli(&[("lang", Value::from("de"))], false),
            0.1,
            true,
        ),
        (
            "ua",
            render_cli(&[("ua", Value::from("UA/2"))], false),
            0.1,
            true,
        ),
    ];
    for (name, render, nats, passes_still) in cases {
        let mut cli = faint(Some(render));
        if passes_still {
            cli.remove("hardware_probes");
        }
        let o = eng.evaluate(Stage::Probe, 0, &sig, &cli);
        let r = o
            .scores
            .reasons
            .iter()
            .find(|r| r.m == "render_consistency")
            .unwrap();
        assert!(
            (f64::from(r.eff) - nats).abs() < 1e-6,
            "{name}: eff {}",
            r.eff
        );
        assert_eq!(passes(decide(&o)), passes_still, "{name}: {}", bot_pos(&o));
        assert_eq!(eng.rejected(), 0);
    }

    // Rule 1 alone, with nothing else faint, also refuses the pass.
    let mut only = BTreeMap::new();
    only.insert(
        "render_consistency".to_owned(),
        render_cli(&[("renderer", Value::from("Iris"))], false),
    );
    let o = eng.evaluate(Stage::Probe, 0, &sig, &only);
    assert!(!passes(decide(&o)), "{}", bot_pos(&o));

    // Agreement earns nothing: not a human-credit module, so the item is listed at eff 0 and the
    // scores equal those without the module.
    let agree = eng.evaluate(Stage::Probe, 0, &sig, &faint(Some(render_cli(&[], false))));
    let r = agree
        .scores
        .reasons
        .iter()
        .find(|r| r.m == "render_consistency")
        .unwrap();
    assert_eq!((r.eff, r.str), (0.0, 0.0));
    assert_eq!(
        (agree.scores.bot, agree.scores.proxy, agree.scores.auto),
        (base.scores.bot, base.scores.proxy, base.scores.auto)
    );

    // Record mode moves nothing.
    let mut recording = Config::default();
    recording
        .modules
        .insert("render_consistency".into(), ModuleCfg::default());
    let rec = Engine::new(
        recording,
        vec![Box::new(
            detomate_modules::render_consistency::RenderConsistency::new(),
        )],
    )
    .unwrap();
    let o = rec.evaluate(Stage::Probe, 0, &sig, &only);
    assert_eq!(bot_pos(&o), 0.0);
    assert_eq!(o.scores.bot, 0.5);
}
