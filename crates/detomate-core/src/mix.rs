//! Running count of where visitors left the funnel. No per-client state.

use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

use detomate_proto::Stage;

use crate::funnel::Decision;

/// Where a visitor left the funnel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Exit {
    PassedPassive,
    PassedProbe,
    PassedHeavy,
    Gated,
    Blocked,
}

impl Exit {
    /// The exit a decision made at `stage` represents; `None` when the client stays in the funnel.
    pub fn of(stage: Stage, d: &Decision) -> Option<Exit> {
        match d {
            Decision::Pass { .. } => Some(match stage {
                Stage::Passive => Exit::PassedPassive,
                Stage::Probe => Exit::PassedProbe,
                Stage::Heavy => Exit::PassedHeavy,
            }),
            Decision::Gate(_) => Some(Exit::Gated),
            Decision::Block => Some(Exit::Blocked),
            Decision::Probe | Decision::Heavy => None,
        }
    }
}

/// Lock-free exit counters.
#[derive(Debug, Default)]
pub struct StageMix {
    counts: [AtomicU64; 5],
}

/// Counts and shares (0 to 1) at one moment. Shares are all 0 when empty.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MixSnapshot {
    pub total: u64,
    pub passed_passive: f32,
    pub passed_probe: f32,
    pub passed_heavy: f32,
    pub gated: f32,
    pub blocked: f32,
}

impl StageMix {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn record(&self, exit: Exit) {
        self.counts[exit as usize].fetch_add(1, Relaxed);
    }

    pub fn snapshot(&self) -> MixSnapshot {
        let c: [u64; 5] = std::array::from_fn(|i| self.counts[i].load(Relaxed));
        let total: u64 = c.iter().sum();
        let share = |n: u64| {
            if total == 0 {
                0.0
            } else {
                (n as f64 / total as f64) as f32
            }
        };
        MixSnapshot {
            total,
            passed_passive: share(c[Exit::PassedPassive as usize]),
            passed_probe: share(c[Exit::PassedProbe as usize]),
            passed_heavy: share(c[Exit::PassedHeavy as usize]),
            gated: share(c[Exit::Gated as usize]),
            blocked: share(c[Exit::Blocked as usize]),
        }
    }
}
