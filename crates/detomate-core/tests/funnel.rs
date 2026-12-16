mod common;

use common::*;
use detomate_core::{
    Config, ConfigError, DEFAULT_PROBE_MARGIN, Decision, Exit, Funnel, GateCost, GateSet, Preset,
    StageMix, Threshold, Trust, startup_report,
};
use detomate_proto::{Mode, PROTO_VERSION, Scores, Stage};

fn scores(stage: Stage, auto: f32) -> Scores {
    Scores {
        v: PROTO_VERSION,
        ver: "1".into(),
        stage,
        bot: auto,
        proxy: 0.5,
        auto,
        reasons: vec![],
    }
}

fn cfg(p: Preset) -> Config {
    Config {
        threshold: Threshold::Preset(p),
        ..Config::default()
    }
}

fn decide(
    c: &Config,
    stage: Stage,
    auto: f32,
    strong: bool,
    script: bool,
    g: &GateSet,
) -> Decision {
    Funnel::new(c).decide(stage, &scores(stage, auto), strong, script, g)
}

const FULL: Decision = Decision::Pass { trust: Trust::Full };
const LOW: Decision = Decision::Pass { trust: Trust::Low };

#[test]
fn unknown_at_passive_probes_for_every_preset() {
    for p in Preset::ALL {
        let d = decide(
            &cfg(p),
            Stage::Passive,
            0.5,
            false,
            true,
            &GateSet::default(),
        );
        assert_eq!(d, Decision::Probe, "{p:?}");
    }
}

#[test]
fn thresholds_per_stage() {
    let c = cfg(Preset::Balanced); // low 0.40, pass line after the probe 0.47, high 0.80
    let g = GateSet::new(vec![gate("redirect", GateCost::Free)]);
    let at = |st, a| decide(&c, st, a, false, true, &g);
    assert_eq!(at(Stage::Passive, 0.39), FULL);
    assert_eq!(at(Stage::Passive, 0.40), Decision::Probe);
    assert_eq!(at(Stage::Passive, 0.79), Decision::Probe);
    // Passive signals alone do not skip to a gate by default.
    assert_eq!(at(Stage::Passive, 0.95), Decision::Probe);
    // Having paid the probe, a clean client may score up to `low + probe_margin`.
    assert_eq!(at(Stage::Probe, 0.39), FULL);
    assert_eq!(at(Stage::Probe, 0.415), FULL);
    assert_eq!(at(Stage::Probe, 0.469), FULL);
    assert_eq!(at(Stage::Probe, 0.471), Decision::Heavy);
    assert_eq!(at(Stage::Probe, 0.60), Decision::Heavy);
    assert_eq!(at(Stage::Probe, 0.80), Decision::Gate(0));
    assert_eq!(at(Stage::Heavy, 0.39), FULL);
    assert_eq!(at(Stage::Heavy, 0.469), FULL);
    assert_eq!(at(Stage::Heavy, 0.471), Decision::Gate(0));
    assert_eq!(at(Stage::Heavy, 0.60), Decision::Gate(0));
}

#[test]
fn probe_margin_is_validated_and_zero_restores_one_line() {
    let mut c = cfg(Preset::Balanced);
    assert_eq!(c.probe_low(), 0.40 + DEFAULT_PROBE_MARGIN);
    c.probe_margin = 0.0;
    let g = GateSet::new(vec![gate("redirect", GateCost::Free)]);
    assert_eq!(
        decide(&c, Stage::Probe, 0.415, false, true, &g),
        Decision::Heavy
    );
    for bad in [-0.01, f32::NAN, 0.40] {
        c.probe_margin = bad; // 0.40 + 0.40 = 0.80 = high
        assert!(
            matches!(c.check(), Err(ConfigError::ProbeMargin { .. })),
            "{bad}"
        );
    }
}

#[test]
fn never_moves_backwards() {
    let g = GateSet::new(vec![gate("x", GateCost::Free), gate("y", GateCost::High)]);
    for p in Preset::ALL {
        let c = cfg(p);
        for i in 0..=100 {
            let a = i as f32 / 100.0;
            for script in [true, false] {
                let probe = decide(&c, Stage::Probe, a, false, script, &g);
                assert_ne!(probe, Decision::Probe, "{p:?} {a}");
                let heavy = decide(&c, Stage::Heavy, a, false, script, &g);
                assert!(
                    heavy != Decision::Probe && heavy != Decision::Heavy,
                    "{p:?} {a}"
                );
            }
        }
    }
}

#[test]
fn no_script_cannot_be_fully_trusted_and_skips_puzzles() {
    let c = cfg(Preset::Balanced);
    let g = GateSet::new(vec![
        gate("sms", GateCost::High),
        gate("mail", GateCost::Low),
    ]);
    assert_eq!(decide(&c, Stage::Passive, 0.1, false, false, &g), LOW);
    // At or above low: straight to the cheapest gate, even from the passive stage and
    // even though the score is below `high`.
    assert_eq!(
        decide(&c, Stage::Passive, 0.5, false, false, &g),
        Decision::Gate(1)
    );
    assert_eq!(
        decide(&c, Stage::Passive, 0.95, false, false, &g),
        Decision::Gate(1)
    );
    // No gate configured: the built-in refuse gate.
    let none = GateSet::default();
    let Decision::Gate(i) = decide(&c, Stage::Passive, 0.5, false, false, &none) else {
        panic!()
    };
    assert_eq!(none.get(i).unwrap().name(), "refuse");
}

#[test]
fn block_needs_a_line_a_high_score_and_strong_evidence() {
    let mut c = cfg(Preset::Balanced);
    let g = GateSet::new(vec![gate("x", GateCost::Free)]);
    // No block line configured: never blocks.
    assert_ne!(
        decide(&c, Stage::Probe, 1.0, true, true, &g),
        Decision::Block
    );
    c.block = Some(0.95);
    // High score alone does not block.
    assert_eq!(
        decide(&c, Stage::Probe, 0.99, false, true, &g),
        Decision::Gate(0)
    );
    // Strong evidence below the line does not block.
    assert_eq!(
        decide(&c, Stage::Probe, 0.9, true, true, &g),
        Decision::Gate(0)
    );
    assert_eq!(
        decide(&c, Stage::Probe, 0.95, true, true, &g),
        Decision::Block
    );
    // No-script clients can be blocked on strong evidence too.
    assert_eq!(
        decide(&c, Stage::Passive, 0.99, true, false, &g),
        Decision::Block
    );
}

#[test]
fn expensive_gates_wait_for_heavy_cheap_ones_for_min_stage() {
    let c = cfg(Preset::Balanced);
    let sms = GateSet::new(vec![gate("sms", GateCost::High)]);
    assert_eq!(
        decide(&c, Stage::Probe, 0.95, false, true, &sms),
        Decision::Heavy
    );
    assert_eq!(
        decide(&c, Stage::Heavy, 0.95, false, true, &sms),
        Decision::Gate(0)
    );

    // Mixed set: cheapest wins before heavy; after heavy the cheapest still wins.
    let mixed = GateSet::new(vec![
        gate("sms", GateCost::High),
        gate("redirect", GateCost::Free),
    ]);
    assert_eq!(
        decide(&c, Stage::Probe, 0.95, false, true, &mixed),
        Decision::Gate(1)
    );
    assert_eq!(
        decide(&c, Stage::Heavy, 0.95, false, true, &mixed),
        Decision::Gate(1)
    );
    // Equal cost: config order.
    let tie = GateSet::new(vec![gate("a", GateCost::Low), gate("b", GateCost::Low)]);
    assert_eq!(
        decide(&c, Stage::Probe, 0.95, false, true, &tie),
        Decision::Gate(0)
    );

    // Medium is expensive; Low is cheap.
    let med = GateSet::new(vec![gate("m", GateCost::Medium)]);
    assert_eq!(
        decide(&c, Stage::Probe, 0.95, false, true, &med),
        Decision::Heavy
    );

    // Owner lowers the skip rule: passive signals alone may reach a cheap gate, not an expensive one.
    let mut early = c.clone();
    early.min_stage_to_skip_to_gate = Stage::Passive;
    let cheap = GateSet::new(vec![gate("redirect", GateCost::Free)]);
    assert_eq!(
        decide(&early, Stage::Passive, 0.95, false, true, &cheap),
        Decision::Gate(0)
    );
    assert_eq!(
        decide(&early, Stage::Passive, 0.95, false, true, &sms),
        Decision::Probe
    );

    // Default refuse gate is free, so it follows the same skip rule.
    let none = GateSet::default();
    assert_eq!(
        decide(&c, Stage::Passive, 0.95, false, true, &none),
        Decision::Probe
    );
    assert!(matches!(
        decide(&c, Stage::Probe, 0.95, false, true, &none),
        Decision::Gate(0)
    ));
}

#[test]
fn startup_report_lists_modules_and_gates() {
    let (m, _) = fake(decl("fresh", Stage::Passive, 1.0, 0.5), bot_out(1.0));
    let (on, _) = fake(decl("live", Stage::Passive, 1.0, 0.5), bot_out(1.0));
    let mut cfg = cfg_with(&[("live", Mode::On), ("typo", Mode::On)]);
    cfg.caps.script = true;
    let e = engine(cfg, vec![m, on]);
    let sms = GateSet::new(vec![
        gate("sms", GateCost::High),
        Box::new(TestGate {
            name: "voice",
            cost: GateCost::Medium,
            non_visual: true,
        }),
    ]);
    let r = startup_report(&e, &sms);
    let text = r.to_string();
    assert!(text.contains("`fresh` is record-only"), "{text}");
    assert!(!text.contains("`live` is record-only"), "{text}");
    assert!(text.contains("unknown module `typo`"), "{text}");
    assert!(
        text.contains("gate `sms` has no non-visual route"),
        "{text}"
    );
    assert!(!text.contains("gate `voice`"), "{text}");
    assert!(text.contains("only medium or high cost gates"), "{text}");

    let mixed = GateSet::new(vec![
        gate("sms", GateCost::High),
        gate("redirect", GateCost::Free),
    ]);
    assert!(
        !startup_report(&e, &mixed)
            .to_string()
            .contains("only medium")
    );
    // The built-in refuse default is not a configured gate.
    let r = startup_report(&e, &GateSet::default());
    assert!(!r.to_string().contains("gate `refuse`") && !r.to_string().contains("only medium"));
}

#[test]
fn stage_mix_shares() {
    let mix = StageMix::new();
    let s = mix.snapshot();
    assert_eq!((s.total, s.passed_passive, s.gated), (0, 0.0, 0.0));
    for e in [
        Exit::PassedPassive,
        Exit::PassedPassive,
        Exit::PassedPassive,
        Exit::Gated,
    ] {
        mix.record(e);
    }
    let s = mix.snapshot();
    assert_eq!(
        (s.total, s.passed_passive, s.gated, s.blocked),
        (4, 0.75, 0.25, 0.0)
    );
    assert_eq!(Exit::of(Stage::Probe, &FULL), Some(Exit::PassedProbe));
    assert_eq!(Exit::of(Stage::Passive, &Decision::Probe), None);
    assert_eq!(
        Exit::of(Stage::Heavy, &Decision::Block),
        Some(Exit::Blocked)
    );
}
