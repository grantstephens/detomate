//! The built-in modules wired into the real engine.

use std::collections::BTreeMap;

use detomate_core::{Config, Engine, ModuleCfg};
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
    assert_eq!(caps.len(), 10);
    assert!(caps.iter().all(|c| *c <= 0.6), "{caps:?}");
}

#[test]
fn record_mode_scores_nothing_but_lists_reasons() {
    let engine = Engine::new(Config::default(), detomate_modules::all()).unwrap();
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
    assert_eq!(base.len(), 8);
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

/// On a residential address a line-like round trip and upload rate give small human evidence on the
/// proxy feed: it lowers the proxy score and, by the scoring contract (human-like proxy evidence never
/// lowers the automation score), moves neither the bot score nor `auto`.
#[test]
fn line_like_measurements_lower_only_the_proxy_score() {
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
            (a.scores.bot, a.scores.auto),
            (b.scores.bot, b.scores.auto),
            "{stage:?}"
        );
        assert!(
            a.scores.proxy < b.scores.proxy,
            "{stage:?}: {} vs {}",
            a.scores.proxy,
            b.scores.proxy
        );
    }
    // At the probe stage only the latency module is due: 0.3 * 0.4 = 0.12 nats toward human.
    let a = with.evaluate(Stage::Probe, 0, &sig, &cli);
    let b = without.evaluate(Stage::Probe, 0, &sig, &BTreeMap::new());
    let shift = |p: f32| (f64::from(p) / (1.0 - f64::from(p))).ln();
    assert!((shift(b.scores.proxy) - shift(a.scores.proxy) - 0.12).abs() < 1e-4);
}
