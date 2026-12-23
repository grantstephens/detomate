#![allow(dead_code)]

use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

use detomate_core::{Config, Engine, Gate, GateAction, GateCost, GateRequest, Module, ModuleCfg};
use detomate_proto::{
    Caps, Direction, Evidence, Feed, Mode, ModuleDecl, ModuleInput, ModuleOutput, Need, NoOpinion,
    PROTO_VERSION, Signals, Silence, Stage, Value,
};

/// A module that returns a fixed output and counts its runs.
pub struct Fake {
    pub decl: ModuleDecl,
    pub out: ModuleOutput,
    pub runs: Arc<AtomicUsize>,
}

impl Module for Fake {
    fn decl(&self) -> &ModuleDecl {
        &self.decl
    }

    fn run(&self, _: &ModuleInput) -> ModuleOutput {
        self.runs.fetch_add(1, Relaxed);
        self.out.clone()
    }
}

pub fn decl(name: &str, stage: Stage, w: f32, cap: f32) -> ModuleDecl {
    ModuleDecl {
        v: PROTO_VERSION,
        n: name.into(),
        ver: "1".into(),
        needs: vec![],
        feeds: vec![Feed::Bot],
        silence: Silence::Mild,
        stage,
        w,
        cap,
    }
}

pub fn ev(dir: Direction, feed: Feed, strength: f32) -> Evidence {
    Evidence {
        val: Value::from(7),
        dir,
        feed,
        str: strength,
        why: "because".into(),
        hard: false,
    }
}

pub fn fake(decl: ModuleDecl, out: ModuleOutput) -> (Box<dyn Module>, Arc<AtomicUsize>) {
    let runs = Arc::new(AtomicUsize::new(0));
    (
        Box::new(Fake {
            decl,
            out,
            runs: runs.clone(),
        }),
        runs,
    )
}

pub fn bot_out(strength: f32) -> ModuleOutput {
    ModuleOutput::evidence(vec![ev(Direction::Bot, Feed::Bot, strength)])
}

pub fn no_answer() -> ModuleOutput {
    ModuleOutput::no_opinion(NoOpinion::NoAnswer)
}

pub fn cfg_with(modes: &[(&str, Mode)]) -> Config {
    let mut c = Config::default();
    for (n, m) in modes {
        c.modules.insert(
            (*n).into(),
            ModuleCfg {
                mode: *m,
                w: None,
                cap: None,
            },
        );
    }
    c
}

pub fn engine(cfg: Config, mods: Vec<Box<dyn Module>>) -> Engine {
    Engine::new(cfg, mods).unwrap()
}

pub fn script_sig() -> Signals {
    Signals {
        caps: Caps {
            script: true,
            ..Caps::default()
        },
        ..Signals::default()
    }
}

pub fn eval(e: &Engine, stage: Stage, sig: &Signals) -> detomate_core::Outcome {
    e.evaluate(stage, 0, sig, &BTreeMap::new())
}

pub struct TestGate {
    pub name: &'static str,
    pub cost: GateCost,
    pub non_visual: bool,
}

impl Gate for TestGate {
    fn name(&self) -> &str {
        self.name
    }

    fn cost(&self) -> GateCost {
        self.cost
    }

    fn non_visual(&self) -> bool {
        self.non_visual
    }

    fn handle(&self, _: &GateRequest) -> GateAction {
        GateAction::Allow
    }
}

pub fn gate(name: &'static str, cost: GateCost) -> Box<dyn Gate> {
    Box::new(TestGate {
        name,
        cost,
        non_visual: false,
    })
}

pub fn needs(mut d: ModuleDecl, n: &[Need]) -> ModuleDecl {
    d.needs = n.to_vec();
    d
}
