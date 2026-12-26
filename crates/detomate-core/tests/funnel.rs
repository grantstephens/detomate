mod common;

use common::*;
use detomate_core::{
    Config, ConfigError, DEFAULT_PROBE_PASS_BOT_NATS, Decision, Exit, Funnel, GateCost, GateSet,
    Preset, StageMix, TOOL_UA_REASONS, Threshold, Trust, VERDICT_VERSION, scorer::logit,
    startup_report,
};
use detomate_proto::{Direction, Feed, Mode, PROTO_VERSION, Reason, Scores, Stage};

/// A `hard` reason: these tests are about thresholds, stages and gates, so the evidence is of the
/// kind that may refuse. The hard/soft rule has its own tests at the end.
fn reason(m: &str, feed: Feed, eff: f32, why: &str) -> Reason {
    Reason {
        hard: true,
        m: m.into(),
        feed,
        dir: if eff < 0.0 {
            Direction::Human
        } else {
            Direction::Bot
        },
        mode: Mode::On,
        str: 1.0,
        eff,
        why: why.into(),
        val: None,
    }
}

/// Scores with exactly these reasons and the given automation score.
fn scores_with(stage: Stage, auto: f32, reasons: Vec<Reason>) -> Scores {
    Scores {
        v: PROTO_VERSION,
        ver: VERDICT_VERSION.into(),
        stage,
        bot: auto,
        proxy: 0.5,
        auto,
        reasons,
    }
}

/// Scores whose bot evidence is what `auto` implies: its log-odds, if positive, split over two
/// modules (so two modules corroborate and the evidence sums to `logit(auto)`).
fn scores(stage: Stage, auto: f32) -> Scores {
    let half = (logit(f64::from(auto)).max(0.0) / 2.0) as f32;
    let reasons = if half > 0.0 {
        vec![
            reason("a", Feed::Bot, half, "x"),
            reason("b", Feed::Bot, half, "x"),
        ]
    } else {
        vec![]
    };
    scores_with(stage, auto, reasons)
}

fn decide_with(c: &Config, s: &Scores, strong: bool, script: bool, g: &GateSet) -> Decision {
    Funnel::new(c).decide(s.stage, s, strong, script, g)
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
    let c = cfg(Preset::Balanced); // low 0.40, high 0.80
    let g = GateSet::new(vec![gate("redirect", GateCost::Free)]);
    let at = |st, a| decide(&c, st, a, false, true, &g);
    assert_eq!(at(Stage::Passive, 0.39), FULL);
    assert_eq!(at(Stage::Passive, 0.40), Decision::Probe);
    assert_eq!(at(Stage::Passive, 0.79), Decision::Probe);
    // Passive signals alone do not skip to a gate by default.
    assert_eq!(at(Stage::Passive, 0.95), Decision::Probe);
    // From the probe stage on the line is the bot evidence, here 0.52 nats at auto 0.627.
    assert_eq!(at(Stage::Probe, 0.39), FULL);
    assert_eq!(at(Stage::Probe, 0.50), FULL);
    assert_eq!(at(Stage::Probe, 0.60), Decision::Heavy);
    assert_eq!(at(Stage::Probe, 0.80), Decision::Gate(0));
    assert_eq!(at(Stage::Heavy, 0.39), FULL);
    // Below `high` nothing is refused, even after the heavy stage.
    assert_eq!(at(Stage::Heavy, 0.60), LOW);
    assert_eq!(at(Stage::Heavy, 0.80), Decision::Gate(0));
}

#[test]
fn from_the_probe_on_a_client_passes_iff_its_bot_evidence_is_small() {
    let g = GateSet::new(vec![gate("redirect", GateCost::Free)]);
    let c = cfg(Preset::Strict);
    let d = |reasons: Vec<Reason>, auto: f32| {
        decide_with(
            &c,
            &scores_with(Stage::Probe, auto, reasons),
            false,
            true,
            &g,
        )
    };
    let at_line = DEFAULT_PROBE_PASS_BOT_NATS;
    // At the line passes, just over does not, whatever the automation score says.
    assert_eq!(d(vec![reason("a", Feed::Bot, at_line, "x")], 0.9), FULL);
    assert_eq!(
        d(vec![reason("a", Feed::Bot, at_line + 0.01, "x")], 0.3),
        Decision::Heavy
    );
    // The sum is what counts, across modules.
    let two = vec![
        reason("a", Feed::Bot, 0.1, "x"),
        reason("b", Feed::Bot, 0.1, "x"),
    ];
    assert_eq!(d(two, 0.3), Decision::Heavy);
    // Proxy evidence and credited human evidence are not bot evidence: proxy alone passes,
    // and credit does not cancel an accusation.
    assert_eq!(d(vec![reason("a", Feed::Proxy, 1.5, "vpn")], 0.95), FULL);
    let offset = vec![
        reason("a", Feed::Bot, 0.4, "x"),
        reason("hw", Feed::Bot, -0.5, "y"),
    ];
    assert_eq!(d(offset, 0.4), Decision::Heavy);
}

#[test]
fn probe_pass_bot_nats_is_validated_and_zero_means_any_evidence_blocks() {
    let mut c = cfg(Preset::Balanced);
    assert_eq!(c.probe_pass_bot_nats, DEFAULT_PROBE_PASS_BOT_NATS);
    c.probe_pass_bot_nats = 0.0;
    c.check().unwrap();
    let g = GateSet::new(vec![gate("redirect", GateCost::Free)]);
    let s = |eff| scores_with(Stage::Probe, 0.5, vec![reason("a", Feed::Bot, eff, "x")]);
    assert_eq!(decide_with(&c, &s(0.0), false, true, &g), FULL);
    assert_eq!(decide_with(&c, &s(0.01), false, true, &g), Decision::Heavy);
    for bad in [-0.01, f32::NAN, f32::INFINITY] {
        c.probe_pass_bot_nats = bad;
        assert!(matches!(c.check(), Err(ConfigError::ProbePass(_))), "{bad}");
    }
}

#[test]
fn passive_refusal_needs_corroboration_but_a_known_tool_is_its_own() {
    let mut c = cfg(Preset::Strict); // high 0.70
    c.min_stage_to_skip_to_gate = Stage::Passive;
    let g = GateSet::new(vec![gate("redirect", GateCost::Free)]);
    let d = |reasons: Vec<Reason>, auto: f32, c: &Config| {
        decide_with(
            c,
            &scores_with(Stage::Passive, auto, reasons),
            false,
            true,
            &g,
        )
    };
    let one = vec![reason("asn", Feed::Bot, 1.0, "datacenter address")];
    let two = vec![
        reason("asn", Feed::Bot, 0.6, "datacenter address"),
        reason("tls", Feed::Bot, 0.3, "no user agent"),
    ];
    // One module over `high` is challenged, two are refused.
    assert_eq!(d(one.clone(), 0.9, &c), Decision::Probe);
    assert_eq!(d(two, 0.9, &c), Decision::Gate(0));
    // Two items of one module are still one module; proxy evidence is not bot evidence.
    let same = vec![
        reason("asn", Feed::Bot, 0.5, "datacenter address"),
        reason("asn", Feed::Bot, 0.5, "again"),
        reason("asn", Feed::Proxy, 0.8, "hosting network"),
    ];
    assert_eq!(d(same, 0.9, &c), Decision::Probe);
    // A known-tool user agent counts for two on its own: `curl` is refused on one request.
    for why in TOOL_UA_REASONS {
        let tool = vec![reason("tls_ua_coherence", Feed::Bot, 0.5, why)];
        assert_eq!(d(tool, 0.9, &c), Decision::Gate(0), "{why}");
    }
    // An item that carries no weight (record mode, eff 0) corroborates nothing.
    let silent = vec![
        reason("asn", Feed::Bot, 1.0, "datacenter address"),
        reason("tls_ua_coherence", Feed::Bot, 0.0, TOOL_UA_REASONS[0]),
    ];
    assert_eq!(d(silent, 0.9, &c), Decision::Probe);
    // Below `high` nothing changes; the knob moves the requirement; 1 and 0 disable it.
    assert_eq!(d(one.clone(), 0.6, &c), Decision::Probe);
    c.passive_refuse_min_modules = 3;
    let two3 = vec![
        reason("a", Feed::Bot, 0.6, "x"),
        reason("b", Feed::Bot, 0.6, "x"),
    ];
    assert_eq!(d(two3, 0.9, &c), Decision::Probe);
    for n in [1, 0] {
        c.passive_refuse_min_modules = n;
        assert_eq!(d(one.clone(), 0.9, &c), Decision::Gate(0), "{n}");
    }
}

#[test]
fn corroboration_applies_only_at_the_passive_stage() {
    let c = cfg(Preset::Strict);
    let g = GateSet::new(vec![gate("redirect", GateCost::Free)]);
    // One module, from the probe stage on: refused as before.
    let s = scores_with(
        Stage::Probe,
        0.9,
        vec![reason("hw", Feed::Bot, 1.0, "software-rendered GPU")],
    );
    assert_eq!(decide_with(&c, &s, false, true, &g), Decision::Gate(0));
}

#[test]
fn no_script_clients_are_not_held_to_corroboration() {
    let c = cfg(Preset::Strict);
    let g = GateSet::new(vec![gate("redirect", GateCost::Free)]);
    let s = scores_with(
        Stage::Passive,
        0.9,
        vec![reason("asn", Feed::Bot, 1.0, "datacenter address")],
    );
    assert_eq!(decide_with(&c, &s, false, false, &g), Decision::Gate(0));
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

/// A high score with these bot reasons, `hard` as given.
fn accused(stage: Stage, hard: &[bool]) -> Scores {
    let reasons = hard
        .iter()
        .enumerate()
        .map(|(i, &hard)| Reason {
            hard,
            ..reason(&format!("m{i}"), Feed::Bot, 1.5, "x")
        })
        .collect();
    scores_with(stage, 0.99, reasons)
}

#[test]
fn with_refuse_needs_hard_soft_evidence_never_gates_or_blocks() {
    let g = GateSet::new(vec![gate("redirect", GateCost::Free)]);
    for p in Preset::ALL {
        let mut c = cfg(p);
        c.refuse_needs_hard = true;
        c.min_stage_to_skip_to_gate = Stage::Passive;
        c.block = Some(0.95);
        for (stage, want) in [
            (Stage::Passive, Decision::Probe),
            (Stage::Probe, Decision::Heavy),
            (Stage::Heavy, LOW),
        ] {
            let s = accused(stage, &[false, false, false]);
            assert_eq!(decide_with(&c, &s, true, true, &g), want, "{p:?} {stage:?}");
        }
        // A client that cannot run script is unchanged.
        let s = accused(Stage::Passive, &[false, false]);
        assert_eq!(decide_with(&c, &s, false, false, &g), Decision::Gate(0));
        assert_eq!(decide_with(&c, &s, true, false, &g), Decision::Block);
        // With the rule off the same evidence refuses.
        c.refuse_needs_hard = false;
        let s = accused(Stage::Heavy, &[false, false]);
        assert_eq!(decide_with(&c, &s, false, true, &g), Decision::Gate(0));
        assert_eq!(decide_with(&c, &s, true, true, &g), Decision::Block);
    }
}

#[test]
fn one_hard_item_that_counts_still_refuses() {
    let g = GateSet::new(vec![gate("redirect", GateCost::Free)]);
    let mut c = cfg(Preset::Balanced);
    c.refuse_needs_hard = true;
    let s = accused(Stage::Heavy, &[false, true]);
    assert_eq!(decide_with(&c, &s, false, true, &g), Decision::Gate(0));
    c.block = Some(0.95);
    assert_eq!(decide_with(&c, &s, true, true, &g), Decision::Block);
    c.block = None;
    // A record-mode hard item has `eff = 0`; hard proxy or human-direction items do not accuse.
    for (feed, eff) in [(Feed::Bot, 0.0), (Feed::Proxy, 1.5), (Feed::Bot, -0.5)] {
        let mut s = accused(Stage::Heavy, &[false]);
        s.reasons.push(reason("h", feed, eff, "x"));
        assert_eq!(decide_with(&c, &s, false, true, &g), LOW, "{feed:?} {eff}");
    }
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
