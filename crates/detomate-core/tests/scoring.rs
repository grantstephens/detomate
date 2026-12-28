mod common;

use common::*;
use detomate_conformance::{
    fixture_root,
    score::{ScoreCase, Scorer, run_score_cases},
};
use detomate_core::{
    Config, EngineError, ModuleCfg, Preset, Threshold, VERDICT_VERSION,
    scorer::{self, Params, ScoreInput},
};
use detomate_proto::{
    Direction, Feed, MAX_CAP, Mode, NoOpinion, Scores, Silence, Stage, validate_decl,
    validate_output,
};
use std::sync::atomic::Ordering::Relaxed;

struct CoreScorer;

impl Scorer for CoreScorer {
    fn score(&self, case: &ScoreCase) -> Result<Scores, String> {
        for m in &case.modules {
            validate_decl(&m.decl).map_err(|e| format!("{}: {e}", m.decl.n))?;
            validate_output(&m.decl, &m.out).map_err(|e| format!("{}: {e}", m.decl.n))?;
        }
        let stage = case
            .modules
            .iter()
            .map(|m| m.decl.stage)
            .max()
            .unwrap_or(Stage::Passive);
        let params = Params {
            k: case.params.k,
            b0: case.params.b0,
        };
        let inputs = case.modules.iter().map(|m| ScoreInput {
            decl: &m.decl,
            mode: m.mode,
            w: m.w,
            cap: m.cap,
            human_credit: m.human_credit,
            out: &m.out,
        });
        Ok(scorer::score(stage, params, inputs))
    }
}

#[test]
fn all_conformance_score_fixtures_pass() {
    let dir = fixture_root().join("score");
    let fails = run_score_cases(&dir, &CoreScorer);
    assert!(fails.is_empty(), "{fails:#?}");
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 16);
}

fn one(
    cfg: Config,
    d: detomate_proto::ModuleDecl,
    out: detomate_proto::ModuleOutput,
) -> detomate_core::Outcome {
    let (m, _) = fake(d, out);
    eval(&engine(cfg, vec![m]), Stage::Probe, &script_sig())
}

#[test]
fn cap_clamps_and_owner_cap_is_clamped_to_max_cap() {
    let d = decl("a", Stage::Passive, 2.0, 0.6);
    let o = one(cfg_with(&[("a", Mode::On)]), d.clone(), bot_out(1.0));
    assert_eq!(o.scores.reasons[0].eff, 0.6);

    let mut cfg = cfg_with(&[("a", Mode::On)]);
    cfg.modules.insert(
        "a".into(),
        ModuleCfg {
            mode: Mode::On,
            w: Some(5.0),
            cap: Some(100.0),
        },
    );
    let o = one(cfg, d, bot_out(1.0));
    assert_eq!(o.scores.reasons[0].eff, MAX_CAP);
}

#[test]
fn human_evidence_is_capped_too() {
    let d = decl("a", Stage::Passive, 2.0, 0.6);
    let out = detomate_proto::ModuleOutput::evidence(vec![ev(Direction::Human, Feed::Bot, 1.0)]);
    let mut cfg = cfg_with(&[("a", Mode::On)]);
    cfg.human_credit_modules = vec!["a".into()];
    let o = one(cfg, d, out);
    assert_eq!(o.scores.reasons[0].eff, -0.6);
    assert!(o.scores.bot < 0.5);
}

#[test]
fn human_evidence_counts_only_from_human_credit_modules() {
    // `a` is credited, `b` is not; both say "human" on both feeds, `b` also accuses.
    let both = |dir| {
        detomate_proto::ModuleOutput::evidence(vec![
            ev(dir, Feed::Bot, 1.0),
            ev(dir, Feed::Proxy, 1.0),
        ])
    };
    let mut da = decl("a", Stage::Passive, 1.0, 0.6);
    da.feeds = vec![Feed::Bot, Feed::Proxy];
    let mut db = decl("b", Stage::Passive, 1.0, 0.6);
    db.feeds = vec![Feed::Bot, Feed::Proxy];
    let (a, _) = fake(da, both(Direction::Human));
    let (b, _) = fake(db, both(Direction::Human));
    let (c, _) = fake(decl("c", Stage::Passive, 1.0, 0.6), bot_out(0.5));
    let mut cfg = cfg_with(&[("a", Mode::On), ("b", Mode::On), ("c", Mode::On)]);
    cfg.human_credit_modules = vec!["a".into()];
    let s = eval(&engine(cfg, vec![a, b, c]), Stage::Probe, &script_sig()).scores;
    let eff: Vec<_> = s
        .reasons
        .iter()
        .map(|r| (r.m.as_str(), r.feed, r.eff))
        .collect();
    assert_eq!(
        eff,
        vec![
            ("a", Feed::Bot, -0.6),
            ("a", Feed::Proxy, -0.6),
            ("b", Feed::Bot, 0.0),
            ("b", Feed::Proxy, 0.0),
            ("c", Feed::Bot, 0.5),
        ]
    );
    // The uncredited items are still listed, with a note saying why they weigh nothing.
    assert!(s.reasons[0].why == "because");
    assert!(
        s.reasons[2].why.ends_with(scorer::NO_CREDIT_NOTE),
        "{}",
        s.reasons[2].why
    );
    assert!((f64::from(s.bot) - scorer::sigma(-0.1)).abs() < 1e-6);
}

#[test]
fn bot_direction_evidence_never_needs_credit() {
    let d = decl("x", Stage::Passive, 1.0, 0.6);
    let o = one(cfg_with(&[("x", Mode::On)]), d, bot_out(1.0));
    assert_eq!(o.scores.reasons[0].eff, 0.6);
    assert_eq!(o.scores.reasons[0].why, "because");
}

#[test]
fn only_hardware_probes_gets_human_credit_by_default() {
    let c = Config::default();
    assert!(c.human_credit("hardware_probes"));
    for m in [
        "asn_geo_rdns",
        "tls_ua_coherence",
        "resource_fetch_coherence",
        "hash_rate_vs_device",
        "clock_tz_consistency",
        "hidden_url_timing",
        "heavy_rate_vs_device",
        "latency_probe",
        "upload_vs_network",
    ] {
        assert!(!c.human_credit(m), "{m}");
    }
    assert_eq!(VERDICT_VERSION, "2");
}

#[test]
fn record_mode_never_changes_scores_but_keeps_raw_value() {
    let d = decl("a", Stage::Passive, 1.0, 0.6);
    let rec = one(cfg_with(&[("a", Mode::Record)]), d.clone(), bot_out(1.0));
    let on = one(cfg_with(&[("a", Mode::On)]), d, bot_out(1.0));
    assert_eq!(
        (rec.scores.bot, rec.scores.proxy, rec.scores.auto),
        (0.5, 0.5, 0.5)
    );
    assert!(on.scores.auto > 0.5);
    assert_eq!(rec.scores.reasons[0].eff, 0.0);
    assert!(rec.scores.reasons[0].val.is_some());
    assert!(on.scores.reasons[0].val.is_none());
    assert_eq!(on.scores.ver, VERDICT_VERSION);
}

#[test]
fn record_mode_silence_has_no_effect() {
    let mut d = decl("a", Stage::Passive, 1.0, 0.6);
    d.silence = Silence::Strong;
    let o = one(cfg_with(&[("a", Mode::Record)]), d, no_answer());
    assert_eq!(o.scores.auto, 0.5);
    assert_eq!(o.scores.reasons.len(), 1);
    assert!(!o.strong);
}

#[test]
fn modules_not_in_config_default_to_record() {
    let d = decl("a", Stage::Passive, 1.0, 0.6);
    let o = one(Config::default(), d, bot_out(1.0));
    assert_eq!(o.scores.auto, 0.5);
    assert_eq!(o.scores.reasons[0].mode, Mode::Record);
}

#[test]
fn strict_high_exceeds_single_cap_in_log_odds() {
    // logit(0.70) = ln(0.70 / 0.30) = ln(2.333) = 0.847 > 0.6, the largest default cap.
    // The other presets are higher still: logit(0.80) = 1.386, logit(0.90) = 2.197.
    for p in Preset::ALL {
        let high = f64::from(p.thresholds().1);
        assert!(scorer::logit(high) > 0.6, "{p:?}");
    }
    assert!((scorer::logit(0.70) - 0.8473).abs() < 1e-4);
}

#[test]
fn one_module_at_default_cap_cannot_reach_high_from_the_middle() {
    // A module feeding both scores at its cap in both: L_bot = 0.6, L_proxy = 0.6.
    let mut d = decl("a", Stage::Passive, 1.0, 0.6);
    d.feeds = vec![Feed::Bot, Feed::Proxy];
    let out = detomate_proto::ModuleOutput::evidence(vec![
        ev(Direction::Bot, Feed::Bot, 1.0),
        ev(Direction::Bot, Feed::Proxy, 1.0),
    ]);
    let both = one(cfg_with(&[("a", Mode::On)]), d.clone(), out)
        .scores
        .auto;
    let bot_only = one(cfg_with(&[("a", Mode::On)]), d, bot_out(1.0))
        .scores
        .auto;
    for p in Preset::ALL {
        let high = p.thresholds().1;
        assert!(
            both < high && bot_only < high,
            "{p:?}: both={both} bot={bot_only} high={high}"
        );
    }
}

#[test]
fn malformed_output_is_dropped_without_effect() {
    let d = decl("a", Stage::Passive, 1.0, 0.6);
    let cfg = cfg_with(&[("a", Mode::On), ("b", Mode::On)]);
    for s in [f32::NAN, f32::INFINITY, -1.0, 2.0] {
        let (m, runs) = fake(d.clone(), bot_out(s));
        let e = engine(cfg.clone(), vec![m]);
        let o = eval(&e, Stage::Probe, &script_sig());
        assert_eq!(runs.load(Relaxed), 1);
        assert_eq!(e.rejected(), 1);
        assert_eq!(
            (o.scores.bot, o.scores.proxy, o.scores.auto),
            (0.5, 0.5, 0.5)
        );
        assert!(o.scores.reasons.is_empty() && !o.strong);
    }
    // A rejected module does not disturb the good one next to it.
    let (bad, _) = fake(d, bot_out(f32::NAN));
    let (good, _) = fake(decl("b", Stage::Passive, 1.0, 0.6), bot_out(1.0));
    let e = engine(cfg.clone(), vec![bad, good]);
    let o = eval(&e, Stage::Probe, &script_sig());
    assert_eq!(e.rejected(), 1);
    assert_eq!(o.scores.reasons.len(), 1);
    assert_eq!(o.scores.reasons[0].m, "b");
}

#[test]
fn wrong_feed_and_empty_shape_are_rejected() {
    let d = decl("a", Stage::Passive, 1.0, 0.6);
    let wrong_feed =
        detomate_proto::ModuleOutput::evidence(vec![ev(Direction::Bot, Feed::Proxy, 1.0)]);
    let empty = detomate_proto::ModuleOutput::evidence(vec![]);
    for out in [wrong_feed, empty] {
        let (m, _) = fake(d.clone(), out);
        let e = engine(cfg_with(&[("a", Mode::On)]), vec![m]);
        let o = eval(&e, Stage::Probe, &script_sig());
        assert_eq!((e.rejected(), o.scores.auto), (1, 0.5));
    }
}

#[test]
fn module_runs_only_from_its_stage_and_never_when_off() {
    let (m, runs) = fake(decl("late", Stage::Probe, 1.0, 0.6), bot_out(1.0));
    let (off, off_runs) = fake(decl("off", Stage::Passive, 1.0, 0.6), bot_out(1.0));
    let e = engine(
        cfg_with(&[("late", Mode::On), ("off", Mode::Off)]),
        vec![m, off],
    );
    assert!(
        eval(&e, Stage::Passive, &script_sig())
            .scores
            .reasons
            .is_empty()
    );
    assert_eq!(runs.load(Relaxed), 0);
    assert_eq!(
        eval(&e, Stage::Probe, &script_sig()).scores.reasons.len(),
        1
    );
    assert_eq!(runs.load(Relaxed), 1);
    assert_eq!(off_runs.load(Relaxed), 0);
}

#[test]
fn unmet_need_means_module_does_not_run_and_is_reported() {
    let d = needs(
        decl("clock", Stage::Passive, 1.0, 0.6),
        &[detomate_proto::Need::ClientScript],
    );
    let (m, runs) = fake(d, bot_out(1.0));
    let mut cfg = cfg_with(&[("clock", Mode::On)]);
    cfg.caps.script = false;
    let e = engine(cfg, vec![m]);
    let no_script = detomate_proto::Signals::default();
    let o = eval(&e, Stage::Probe, &no_script);
    assert_eq!(runs.load(Relaxed), 0);
    assert!(o.scores.reasons.is_empty());

    let report = detomate_core::startup_report(&e, &detomate_core::GateSet::default()).to_string();
    assert!(
        report.contains("`clock` turned itself off") && report.contains("client script"),
        "{report}"
    );

    eval(&e, Stage::Probe, &script_sig());
    assert_eq!(runs.load(Relaxed), 1);
}

#[test]
fn strong_needs_on_mode_and_strong_silence() {
    for (silence, mode, want) in [
        (Silence::Strong, Mode::On, true),
        (Silence::Mild, Mode::On, false),
        (Silence::Strong, Mode::Record, false),
    ] {
        let mut d = decl("a", Stage::Passive, 1.0, 0.6);
        d.silence = silence;
        assert_eq!(one(cfg_with(&[("a", mode)]), d, no_answer()).strong, want);
    }
    let mut d = decl("a", Stage::Passive, 1.0, 0.6);
    d.silence = Silence::Strong;
    let o = one(
        cfg_with(&[("a", Mode::On)]),
        d,
        detomate_proto::ModuleOutput::no_opinion(NoOpinion::CouldNotAsk),
    );
    assert!(!o.strong);
}

#[test]
fn registry_rejects_duplicates_and_bad_decls() {
    let (a, _) = fake(decl("a", Stage::Passive, 1.0, 0.6), bot_out(1.0));
    let (b, _) = fake(decl("a", Stage::Probe, 1.0, 0.6), bot_out(1.0));
    assert!(matches!(
        detomate_core::Engine::new(Config::default(), vec![a, b]),
        Err(EngineError::Registry(
            detomate_core::RegistryError::Duplicate(_)
        ))
    ));
    let (c, _) = fake(decl("c", Stage::Passive, 1.0, 99.0), bot_out(1.0));
    assert!(matches!(
        detomate_core::Engine::new(Config::default(), vec![c]),
        Err(EngineError::Registry(
            detomate_core::RegistryError::Invalid { .. }
        ))
    ));
}

#[test]
fn config_validation_and_roundtrip() {
    let mut c = Config {
        threshold: Threshold::Explicit {
            low: 0.5,
            high: 0.9,
        },
        ..Config::default()
    };
    assert!(
        c.check().is_err(),
        "low must stay under 0.5 so unknown goes to a probe"
    );
    c.threshold = Threshold::Explicit {
        low: 0.3,
        high: 0.2,
    };
    assert!(c.check().is_err());
    c.threshold = Threshold::Preset(Preset::Strict);
    c.block = Some(0.5);
    assert!(c.check().is_err(), "block line sits above high");
    c.block = Some(0.95);
    c.modules.insert(
        "a".into(),
        ModuleCfg {
            mode: Mode::On,
            w: Some(f32::NAN),
            cap: None,
        },
    );
    assert!(c.check().is_err());
    c.modules.insert(
        "a".into(),
        ModuleCfg {
            mode: Mode::On,
            w: Some(0.3),
            cap: None,
        },
    );
    assert_eq!(c.check(), Ok(()));
    let back: Config = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
    assert_eq!(back, c);
    let sparse: Config = serde_json::from_str(r#"{"threshold":{"preset":"relaxed"}}"#).unwrap();
    assert_eq!((sparse.low(), sparse.high()), (0.45, 0.90));
}

#[test]
fn presets_move_only_thresholds() {
    assert_eq!(Preset::Relaxed.thresholds(), (0.45, 0.90));
    assert_eq!(Preset::Balanced.thresholds(), (0.40, 0.80));
    assert_eq!(Preset::Strict.thresholds(), (0.35, 0.70));
    let a = Config {
        threshold: Threshold::Preset(Preset::Relaxed),
        ..Config::default()
    };
    let b = Config {
        threshold: Threshold::Preset(Preset::Strict),
        ..Config::default()
    };
    assert_eq!(
        (&a.modules, a.proxy, a.block),
        (&b.modules, b.proxy, b.block)
    );
}

#[test]
fn proxy_context_scales_with_bot_evidence() {
    // Contract: a human on a VPN costs ~0.08 nats; the gate opens as bot evidence rises.
    // Two modules feed bot (human-like, -0.6 each), a third feeds proxy (+0.6).
    let human =
        || detomate_proto::ModuleOutput::evidence(vec![ev(Direction::Human, Feed::Bot, 1.0)]);
    let mut p = decl("p", Stage::Passive, 1.0, 0.6);
    p.feeds = vec![Feed::Proxy];
    let proxy = detomate_proto::ModuleOutput::evidence(vec![ev(Direction::Bot, Feed::Proxy, 1.0)]);
    let (a, _) = fake(decl("a", Stage::Passive, 1.0, 0.6), human());
    let (b, _) = fake(decl("b", Stage::Passive, 1.0, 0.6), human());
    let (c, _) = fake(p, proxy);
    let mut cfg = cfg_with(&[("a", Mode::On), ("b", Mode::On), ("p", Mode::On)]);
    cfg.human_credit_modules = vec!["a".into(), "b".into()];
    let o = eval(&engine(cfg, vec![a, b, c]), Stage::Probe, &script_sig()).scores;
    // L_bot = -1.2, L_proxy = 0.6: gate = sigma(-1.7) = 0.1544, L_auto = -1.2 + 0.5*0.6*0.1544.
    let expect = scorer::sigma(-1.2 + 0.3 * scorer::sigma(-1.7));
    assert!((f64::from(o.auto) - expect).abs() < 1e-6);
}

#[test]
fn a_misspelt_engine_key_is_rejected_at_every_level() {
    for bad in [
        r#"{"refuse_need_hard": true}"#,
        r#"{"modules": {"m": {"mode": "on", "weight": 2}}}"#,
        r#"{"proxy": {"K": 1.0}}"#,
        r#"{"threshold": {"explicit": {"low": 0.4, "high": 0.6, "hgih": 0.7}}}"#,
    ] {
        assert!(
            serde_json::from_str::<detomate_core::Config>(bad).is_err(),
            "{bad}"
        );
    }
}
