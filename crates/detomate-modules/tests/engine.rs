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
    assert_eq!(caps.len(), 6);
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
