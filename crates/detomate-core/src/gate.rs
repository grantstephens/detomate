//! Gates: the pluggable top of the funnel.

use detomate_proto::Scores;

/// What a gate costs the client or the owner, cheapest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum GateCost {
    /// A redirect.
    Free,
    Low,
    Medium,
    /// For example a text message.
    High,
}

/// What the gate is told about the client.
#[derive(Clone, Debug)]
pub struct GateRequest {
    pub scores: Scores,
    /// Opaque signed token supplied by the caller; the gate passes it along.
    pub token: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GateAction {
    /// Let the client in.
    Allow,
    /// Send the client to this URL.
    Redirect(String),
    Refuse,
}

pub trait Gate: Send + Sync {
    fn name(&self) -> &str;
    fn cost(&self) -> GateCost;
    /// Whether the gate has a route that needs no vision. The library never
    /// enforces this; the startup report lists gates that lack it.
    fn non_visual(&self) -> bool {
        false
    }
    fn handle(&self, req: &GateRequest) -> GateAction;
}

/// The default gate when none is configured.
pub struct RefuseGate;

impl Gate for RefuseGate {
    fn name(&self) -> &str {
        "refuse"
    }

    fn cost(&self) -> GateCost {
        GateCost::Free
    }

    fn non_visual(&self) -> bool {
        true
    }

    fn handle(&self, _: &GateRequest) -> GateAction {
        GateAction::Refuse
    }
}

/// Gates in config order. With none configured, the set holds only [`RefuseGate`].
pub struct GateSet {
    gates: Vec<Box<dyn Gate>>,
    configured: usize,
}

impl GateSet {
    pub fn new(gates: Vec<Box<dyn Gate>>) -> Self {
        let configured = gates.len();
        let mut gates = gates;
        if gates.is_empty() {
            gates.push(Box::new(RefuseGate));
        }
        Self { gates, configured }
    }

    /// The gates the owner configured (empty when only the built-in default is in use).
    pub fn configured(&self) -> &[Box<dyn Gate>] {
        &self.gates[..self.configured]
    }

    /// Gate by the index in `Decision::Gate`.
    pub fn get(&self, index: usize) -> Option<&dyn Gate> {
        self.gates.get(index).map(|g| &**g)
    }

    pub(crate) fn costs(&self) -> impl Iterator<Item = (usize, GateCost)> + '_ {
        self.gates.iter().map(|g| g.cost()).enumerate()
    }
}

impl Default for GateSet {
    fn default() -> Self {
        Self::new(Vec::new())
    }
}
