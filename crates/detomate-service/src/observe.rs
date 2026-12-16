//! Per-load observation store. Owned by ServiceEdge. Contract: docs/contracts/service-protocol.md section "Load store".

use detomate_proto::{Fetch, FetchKind, Hidden};

/// What was observed for one load.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LoadObs {
    /// When the load was created (HTML served), unix ms.
    pub created_ms: u64,
    pub fetches: Vec<Fetch>,
    /// First hit on the script-variant hidden URL.
    pub hidden_script: Option<Hidden>,
    /// First hit on the image-variant hidden URL.
    pub hidden_image: Option<Hidden>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HiddenVariant {
    Script,
    Image,
}

pub struct LoadStore {
    _private: (),
}

impl LoadStore {
    pub const TTL_MS: u64 = 300_000;
    pub const MAX_FETCHES: usize = 32;

    pub fn new(_max_entries: usize) -> Self {
        unimplemented!("ServiceEdge")
    }

    /// Create a load; returns its id (22 chars, base64url of 16 random bytes).
    pub fn create(&self, _now_ms: u64) -> String {
        unimplemented!("ServiceEdge")
    }

    /// Record a sub-resource fetch. `false` if the load is unknown/expired.
    pub fn record_fetch(&self, _load: &str, _kind: FetchKind, _now_ms: u64) -> bool {
        unimplemented!("ServiceEdge")
    }

    /// Record a hidden-URL hit (first hit per variant wins). `false` if unknown/expired.
    pub fn record_hidden(&self, _load: &str, _variant: HiddenVariant, _script_hdrs: bool, _now_ms: u64) -> bool {
        unimplemented!("ServiceEdge")
    }

    /// Non-consuming read. `None` if unknown or expired.
    pub fn get(&self, _load: &str, _now_ms: u64) -> Option<LoadObs> {
        unimplemented!("ServiceEdge")
    }

    /// Forget a load.
    pub fn remove(&self, _load: &str) {
        unimplemented!("ServiceEdge")
    }

    pub fn len(&self) -> usize {
        unimplemented!("ServiceEdge")
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
