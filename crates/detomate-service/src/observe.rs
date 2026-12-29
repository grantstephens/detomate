//! Per-load observation store. Owned by ServiceEdge. Contract: docs/contracts/service-protocol.md section "Load store".

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use detomate_proto::{Fetch, FetchKind, Hidden, Signals, Stage};
use sha2::{Digest, Sha256};

use crate::record::{Price, Src};
use crate::turnstile::SiteVisit;

/// What the upload test of a heavy challenge observed, summed over its chunk requests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UploadObs {
    /// Bytes actually received.
    pub bytes: u64,
    /// Sum of the body transfer times (service clock, first to last body chunk of each request).
    pub ms: u64,
    /// Accepted chunk requests.
    pub chunks: u32,
    /// The accepted chunks in order: `(bytes, start_ms, end_ms)` on the service clock (handler
    /// start, last body byte).
    pub list: Vec<(u64, u64, u64)>,
    /// A chunk came from another network (ASN) than the visit's.
    pub elsewhere: bool,
}

/// Why [`LoadStore::record_upload`] did not record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UploadRefused {
    /// No such live load, or it has no heavy attachment.
    Unknown,
    /// [`LoadStore::UP_CHUNKS_MAX`] chunks were already recorded.
    Replayed,
}

/// What the heavy answer needs from the probe answer that preceded it.
#[derive(Clone, Debug, PartialEq)]
pub struct HeavyAttach {
    /// The signals the probe was scored on (without the client address).
    pub sig: Signals,
    /// The merged module payload of the probe, server keys included, as JSON.
    pub payload: Vec<u8>,
    /// When the heavy challenge was issued, unix ms.
    pub issued_ms: u64,
    /// The upload test so far; chunks accumulate.
    pub up: Option<UploadObs>,
    /// Bytes this visit was asked to upload, 0 when none, and the time it was given for them.
    pub up_asked: u32,
    pub up_budget_ms: u32,
    /// Wrong heavy answers so far.
    pub wrong: u8,
}

/// What one visit is asked to measure: which of the WebGL pool readings (`g`, of 25) and which
/// of the seeded scenes (`s`, of 64) to report. Chosen per load when its probe is issued; not part
/// of the signed challenge. Contract: `docs/contracts/randomness.md` section 2.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize)]
pub struct Profile {
    /// 8 distinct pool indices in `0..=24`, ascending.
    pub g: Vec<u8>,
    /// 2 distinct scene ids in `0..=63`, ascending.
    pub s: Vec<u8>,
}

impl Profile {
    const G_POOL: u8 = 25;
    const G_ASKED: usize = 8;
    /// Pool readings that every real GPU measured so far (a phone's Mali-G715, a desktop's Radeon 780M)
    /// reports differently from SwiftShader; every profile asks at least [`Self::G_ANCHORED`] of them, so a
    /// real device cannot draw eight limits that all match the software signature. See
    /// `docs/contracts/randomness.md` section 2.
    pub const G_ANCHORS: [u8; 8] = [2, 3, 4, 10, 11, 12, 21, 22];
    /// How many of [`Self::G_ANCHORS`] each profile includes.
    pub const G_ANCHORED: usize = 3;
    const S_POOL: u8 = 64;
    const S_ASKED: usize = 2;

    /// A fresh profile from the operating system RNG.
    pub fn random() -> Self {
        Self {
            g: Self::draw_g(),
            s: pick(Self::S_POOL, Self::S_ASKED),
        }
    }
}

impl Profile {
    /// 8 distinct readings of the pool, ascending: [`Self::G_ANCHORED`] of the anchors, the rest drawn from
    /// everything that is left.
    fn draw_g() -> Vec<u8> {
        let mut g = pick_from(Self::G_ANCHORS.to_vec(), Self::G_ANCHORED);
        let rest: Vec<u8> = (0..Self::G_POOL).filter(|i| !g.contains(i)).collect();
        g.extend(pick_from(rest, Self::G_ASKED - Self::G_ANCHORED));
        g.sort_unstable();
        g
    }
}

/// `n` distinct values of `0..pool`, ascending.
fn pick(pool: u8, n: usize) -> Vec<u8> {
    pick_from((0..pool).collect(), n)
}

/// `n` distinct values of `all`, ascending (a partial Fisher-Yates shuffle).
fn pick_from(mut all: Vec<u8>, n: usize) -> Vec<u8> {
    for i in 0..n {
        let mut raw = [0u8; 4];
        getrandom::fill(&mut raw).expect("operating system RNG unavailable");
        let j = i + u32::from_le_bytes(raw) as usize % (all.len() - i);
        all.swap(i, j);
    }
    let mut out = all[..n].to_vec();
    out.sort_unstable();
    out
}

/// A challenge that was issued for a load and not answered yet, kept so that a load that expires
/// or is evicted can be written to the record as an `expired` line. Only set in record mode.
#[derive(Clone, Debug, PartialEq)]
pub struct Pending {
    /// The load id, which the record calls the run.
    pub run: String,
    pub src: Src,
    /// The puzzle that is waiting for an answer.
    pub price: Price,
    /// The stage that puzzle belongs to: [`Stage::Probe`] or [`Stage::Heavy`].
    pub reached: Stage,
}

/// Why a pending challenge left the store unanswered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gone {
    /// The load outlived [`LoadStore::TTL_MS`].
    Ttl,
    /// The store was full and this was the entry it gave up.
    Evicted,
    /// Dropped after too many wrong heavy answers.
    Wrong,
}

impl Gone {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ttl => "ttl",
            Self::Evicted => "evicted",
            Self::Wrong => "wrong",
        }
    }
}

/// An unanswered challenge that left the store.
#[derive(Clone, Debug, PartialEq)]
pub struct Expired {
    /// When it happened, unix ms (the moment of expiry for a TTL, else the call that did it).
    pub ts: u64,
    pub pending: Pending,
    pub why: Gone,
    /// See [`LoadObs::site`].
    pub site: Option<Arc<SiteVisit>>,
}

/// Most expired entries waiting to be written; more are dropped.
const EXPIRED_KEEP: usize = 4096;

/// How long a load without activity is left alone by eviction.
const IDLE_GRACE_MS: u64 = 10_000;

/// What was observed for one load.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LoadObs {
    /// When the load was created (HTML served), unix ms.
    pub created_ms: u64,
    pub fetches: Vec<Fetch>,
    /// Arrival times (unix ms) of the latency pings, at most [`LoadStore::PING_KEEP`].
    pub pings: Vec<u64>,
    /// First hit on the script-variant hidden URL.
    pub hidden_script: Option<Hidden>,
    /// First hit on the image-variant hidden URL.
    pub hidden_image: Option<Hidden>,
    /// Set once the probe was answered and a heavy challenge issued; see [`LoadStore::attach_heavy`].
    pub heavy: Option<Arc<HeavyAttach>>,
    /// The unanswered challenge of this load, in record mode.
    pub pending: Option<Pending>,
    /// What the probe challenge of this load asked to be measured; none when it was never issued
    /// one.
    pub profile: Option<Profile>,
    /// The Turnstile-style widget this load belongs to, if it is one.
    pub site: Option<Arc<SiteVisit>>,
    /// The `widget_frame` payload of a widget's load: what its `start` showed about the frame.
    pub frame: serde_json::Map<String, serde_json::Value>,
    /// The load was served as a check page (`P/check`), not started by a widget.
    pub interstitial: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HiddenVariant {
    Script,
    Image,
}

type Key = [u8; 32];

struct Entry {
    /// Insertion sequence number; the key into `Inner::order`.
    seq: u64,
    obs: LoadObs,
}

#[derive(Default)]
struct Inner {
    entries: HashMap<Key, Entry>,
    /// Insertion order, oldest first.
    order: BTreeMap<u64, Key>,
    /// The subset of `order` that has shown no activity (no fetch, no hidden hit).
    /// A flood of bare loads is evicted before loads that behaved like a browser.
    idle: BTreeMap<u64, Key>,
    next_seq: u64,
    /// Unanswered challenges that left the store, waiting for [`LoadStore::take_expired`].
    expired: Vec<Expired>,
}

impl Inner {
    fn remove(&mut self, key: &Key) {
        self.remove_as(key, None);
    }

    /// Remove an entry; with `why` its unanswered challenge is queued as expired.
    fn remove_as(&mut self, key: &Key, why: Option<(Gone, u64)>) {
        if let Some(e) = self.entries.remove(key) {
            self.order.remove(&e.seq);
            self.idle.remove(&e.seq);
            if let (Some((why, ts)), Some(pending)) = (why, e.obs.pending)
                && self.expired.len() < EXPIRED_KEEP
            {
                self.expired.push(Expired {
                    ts,
                    pending,
                    why,
                    site: e.obs.site,
                });
            }
        }
    }

    /// Mark a load as having shown activity.
    fn touch(&mut self, key: &Key) {
        if let Some(e) = self.entries.get(key) {
            self.idle.remove(&e.seq);
        }
    }

    /// Evict one entry: the oldest idle one that is past [`IDLE_GRACE_MS`], else the oldest. A
    /// load that was just served has had no time to show activity, so it is not preferred.
    fn evict_one(&mut self, now_ms: u64) -> bool {
        let stale_idle = self.idle.first_key_value().filter(|(_, key)| {
            self.entries
                .get(*key)
                .is_some_and(|e| now_ms.saturating_sub(e.obs.created_ms) >= IDLE_GRACE_MS)
        });
        let key = match stale_idle.or_else(|| self.order.first_key_value()) {
            Some((_, key)) => *key,
            None => return false,
        };
        self.remove_as(&key, Some((Gone::Evicted, now_ms)));
        true
    }

    /// Move an entry to the young end of the order, when its lifetime starts again. The sweep
    /// relies on `order` following the lifetimes.
    fn requeue(&mut self, key: &Key) {
        if let Some(e) = self.entries.get_mut(key) {
            let old = std::mem::replace(&mut e.seq, self.next_seq);
            self.order.remove(&old);
            self.idle.remove(&old);
            self.order.insert(self.next_seq, *key);
            self.next_seq += 1;
        }
    }

    /// Drop every expired entry (oldest first; stops at the first live one).
    fn sweep(&mut self, now_ms: u64) {
        while let Some((_, key)) = self.order.first_key_value() {
            let key = *key;
            match self.entries.get(&key) {
                Some(e) if !LoadStore::live(&e.obs, now_ms) => {
                    let ts = LoadStore::since(&e.obs) + LoadStore::TTL_MS;
                    self.remove_as(&key, Some((Gone::Ttl, ts)));
                }
                _ => break,
            }
        }
    }

    /// The live observation for `load`, if any.
    fn live_mut(&mut self, load: &str, now_ms: u64) -> Option<&mut LoadObs> {
        self.sweep(now_ms);
        let e = self.entries.get_mut(&key_of(load))?;
        // The sweep only stops at the oldest live entry; a younger insertion can still be stale
        // if the clock went backwards between calls.
        LoadStore::live(&e.obs, now_ms).then_some(&mut e.obs)
    }
}

fn key_of(load: &str) -> Key {
    Sha256::digest(load.as_bytes()).into()
}

/// Thread-safe store of what each served page load later did. Keyed by `SHA256(load id)`;
/// holds no visitor data.
pub struct LoadStore {
    max_entries: usize,
    inner: Mutex<Inner>,
}

impl LoadStore {
    pub const TTL_MS: u64 = 300_000;
    pub const MAX_FETCHES: usize = 32;
    pub const PING_KEEP: usize = 16;
    /// Most upload chunk requests accepted per load.
    pub const UP_CHUNKS_MAX: u32 = 16;

    /// A store holding at most `max_entries` loads (at least one); the oldest is evicted when full.
    pub fn new(max_entries: usize) -> Self {
        Self {
            max_entries: max_entries.max(1),
            inner: Mutex::default(),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // No code path panics while holding the lock mid-update.
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// A load lives [`Self::TTL_MS`] from its creation, or from the heavy challenge's issue if later.
    fn live(obs: &LoadObs, now_ms: u64) -> bool {
        now_ms.saturating_sub(Self::since(obs)) < Self::TTL_MS
    }

    /// The moment the load's lifetime counts from.
    fn since(obs: &LoadObs) -> u64 {
        obs.heavy.as_ref().map_or(obs.created_ms, |h| h.issued_ms)
    }

    /// Create a load; returns its id (22 chars, base64url of 16 random bytes).
    pub fn create(&self, now_ms: u64) -> String {
        let mut inner = self.lock();
        inner.sweep(now_ms);
        let (id, key) = loop {
            let id = random_id();
            let key = key_of(&id);
            if !inner.entries.contains_key(&key) {
                break (id, key);
            }
        };
        while inner.entries.len() >= self.max_entries && inner.evict_one(now_ms) {}
        let seq = inner.next_seq;
        inner.next_seq += 1;
        inner.order.insert(seq, key);
        inner.idle.insert(seq, key);
        inner.entries.insert(
            key,
            Entry {
                seq,
                obs: LoadObs {
                    created_ms: now_ms,
                    ..LoadObs::default()
                },
            },
        );
        id
    }

    /// Record a sub-resource fetch. `false` if the load is unknown/expired.
    /// Beyond [`Self::MAX_FETCHES`] per load further fetches are dropped (still `true`).
    pub fn record_fetch(&self, load: &str, kind: FetchKind, now_ms: u64) -> bool {
        let mut inner = self.lock();
        let Some(obs) = inner.live_mut(load, now_ms) else {
            return false;
        };
        if obs.fetches.len() < Self::MAX_FETCHES {
            obs.fetches.push(Fetch {
                k: kind,
                dt_ms: dt_ms(obs.created_ms, now_ms),
            });
        }
        inner.touch(&key_of(load));
        true
    }

    /// Record a latency ping arrival. `false` if the load is unknown/expired. Beyond
    /// [`Self::PING_KEEP`] per load further pings are dropped (still `true`).
    pub fn record_ping(&self, load: &str, now_ms: u64) -> bool {
        let mut inner = self.lock();
        let Some(obs) = inner.live_mut(load, now_ms) else {
            return false;
        };
        if obs.pings.len() < Self::PING_KEEP {
            obs.pings.push(now_ms);
        }
        inner.touch(&key_of(load));
        true
    }

    /// Add one upload chunk (`bytes` received between `start_ms` and `end_ms`, the body transfer,
    /// sent from network `asn`) to a load with a heavy attachment; at most
    /// [`Self::UP_CHUNKS_MAX`] per load.
    pub fn record_upload(
        &self,
        load: &str,
        bytes: u64,
        start_ms: u64,
        end_ms: u64,
        asn: Option<u32>,
        now_ms: u64,
    ) -> Result<(), UploadRefused> {
        let mut inner = self.lock();
        let obs = inner.live_mut(load, now_ms).ok_or(UploadRefused::Unknown)?;
        let heavy = obs.heavy.as_mut().ok_or(UploadRefused::Unknown)?;
        if heavy
            .up
            .as_ref()
            .is_some_and(|u| u.chunks >= Self::UP_CHUNKS_MAX)
        {
            return Err(UploadRefused::Replayed);
        }
        let visit_asn = heavy.sig.asn;
        let up = Arc::make_mut(heavy).up.get_or_insert_with(Default::default);
        up.elsewhere |= visit_asn.zip(asn).is_some_and(|(a, b)| a != b);
        up.bytes += bytes;
        up.ms += end_ms.saturating_sub(start_ms);
        up.chunks += 1;
        up.list.push((bytes, start_ms, end_ms));
        Ok(())
    }

    /// Record a hidden-URL hit (first hit per variant wins). `false` if unknown/expired.
    pub fn record_hidden(
        &self,
        load: &str,
        variant: HiddenVariant,
        script_hdrs: bool,
        now_ms: u64,
    ) -> bool {
        let mut inner = self.lock();
        let Some(obs) = inner.live_mut(load, now_ms) else {
            return false;
        };
        let slot = match variant {
            HiddenVariant::Script => &mut obs.hidden_script,
            HiddenVariant::Image => &mut obs.hidden_image,
        };
        slot.get_or_insert(Hidden {
            dt_ms: dt_ms(obs.created_ms, now_ms),
            script_hdrs,
        });
        inner.touch(&key_of(load));
        true
    }

    /// Keep a load alive for its heavy answer: the load is no longer removed by the probe answer
    /// and expires [`Self::TTL_MS`] after `heavy.issued_ms`. `false` if unknown/expired.
    pub fn attach_heavy(&self, load: &str, heavy: HeavyAttach, now_ms: u64) -> bool {
        let mut inner = self.lock();
        let Some(obs) = inner.live_mut(load, now_ms) else {
            return false;
        };
        obs.heavy = Some(Arc::new(heavy));
        inner.requeue(&key_of(load));
        true
    }

    /// Forget the challenge `load` is waiting to have answered: nothing is to be written about it.
    pub fn clear_pending(&self, load: &str, now_ms: u64) {
        if let Some(obs) = self.lock().live_mut(load, now_ms) {
            obs.pending = None;
        }
    }

    /// Mark `load` as one served as a check page. `false` if the load is unknown or expired.
    pub fn set_interstitial(&self, load: &str, now_ms: u64) -> bool {
        let mut inner = self.lock();
        let Some(obs) = inner.live_mut(load, now_ms) else {
            return false;
        };
        obs.interstitial = true;
        true
    }

    /// Remember the challenge `load` is waiting to have answered (replacing any earlier one).
    /// `false` if the load is unknown or expired.
    pub fn set_pending(&self, load: &str, pending: Pending, now_ms: u64) -> bool {
        let mut inner = self.lock();
        let Some(obs) = inner.live_mut(load, now_ms) else {
            return false;
        };
        obs.pending = Some(pending);
        true
    }

    /// Mark `load` as a flow of a Turnstile-style widget. `false` if the load is unknown or
    /// expired.
    pub fn set_site(
        &self,
        load: &str,
        site: Arc<SiteVisit>,
        frame: serde_json::Map<String, serde_json::Value>,
        now_ms: u64,
    ) -> bool {
        let mut inner = self.lock();
        let Some(obs) = inner.live_mut(load, now_ms) else {
            return false;
        };
        obs.site = Some(site);
        obs.frame = frame;
        true
    }

    /// Remember what the probe of `load` asks to be measured. `false` if the load is unknown or
    /// expired.
    pub fn set_profile(&self, load: &str, profile: Profile, now_ms: u64) -> bool {
        let mut inner = self.lock();
        let Some(obs) = inner.live_mut(load, now_ms) else {
            return false;
        };
        obs.profile = Some(profile);
        true
    }

    /// Count a wrong heavy answer. At `max` wrong answers the load is dropped and `true` returned.
    pub fn heavy_wrong(&self, load: &str, max: u8, now_ms: u64) -> bool {
        let mut inner = self.lock();
        let Some(obs) = inner.live_mut(load, now_ms) else {
            return false;
        };
        let Some(heavy) = obs.heavy.as_mut() else {
            return false;
        };
        let heavy = Arc::make_mut(heavy);
        heavy.wrong = heavy.wrong.saturating_add(1);
        if heavy.wrong < max {
            return false;
        }
        inner.remove_as(&key_of(load), Some((Gone::Wrong, now_ms)));
        true
    }

    /// The unanswered challenges that expired or were evicted since the last call (the store is
    /// swept for `now_ms` first).
    pub fn take_expired(&self, now_ms: u64) -> Vec<Expired> {
        let mut inner = self.lock();
        inner.sweep(now_ms);
        std::mem::take(&mut inner.expired)
    }

    /// Non-consuming read. `None` if unknown or expired.
    pub fn get(&self, load: &str, now_ms: u64) -> Option<LoadObs> {
        self.lock().live_mut(load, now_ms).map(|o| o.clone())
    }

    /// Forget a load.
    pub fn remove(&self, load: &str) {
        self.lock().remove(&key_of(load));
    }

    /// Number of stored loads, including any expired ones not yet swept.
    pub fn len(&self) -> usize {
        self.lock().entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A fresh random id (22 chars, base64url of 16 random bytes).
pub fn random_id() -> String {
    let mut raw = [0u8; 16];
    getrandom::fill(&mut raw).expect("operating system RNG unavailable");
    URL_SAFE_NO_PAD.encode(raw)
}

fn dt_ms(created_ms: u64, now_ms: u64) -> u32 {
    u32::try_from(now_ms.saturating_sub(created_ms)).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::Arc;

    use super::*;

    #[test]
    fn every_profile_has_eight_distinct_readings_with_at_least_three_anchors() {
        let mut seen_non_anchor = HashSet::new();
        for _ in 0..3000 {
            let p = Profile::random();
            assert_eq!(p.g.len(), 8);
            assert!(p.g.windows(2).all(|w| w[0] < w[1]), "{:?}", p.g);
            assert!(p.g.iter().all(|&i| i < 25), "{:?}", p.g);
            let anchors =
                p.g.iter()
                    .filter(|i| Profile::G_ANCHORS.contains(i))
                    .count();
            assert!(anchors >= 3, "{:?}", p.g);
            seen_non_anchor.extend(
                p.g.iter()
                    .copied()
                    .filter(|i| !Profile::G_ANCHORS.contains(i)),
            );
        }
        // The rest stays random across the whole pool, and every anchor does get drawn.
        assert_eq!(seen_non_anchor.len(), 17);
    }

    #[test]
    fn the_anchors_are_drawn_evenly_so_a_bot_cannot_skip_one() {
        let mut count = [0u32; 25];
        for _ in 0..8000 {
            for i in Profile::random().g {
                count[i as usize] += 1;
            }
        }
        for a in Profile::G_ANCHORS {
            // 3 of 8 anchors plus a chance at the rest: about 3000 of 8000 draws; never anywhere near zero.
            assert!(
                count[a as usize] > 2400,
                "anchor {a}: {}",
                count[a as usize]
            );
        }
    }

    #[test]
    fn ids_are_22_chars_url_safe_and_unique() {
        let s = LoadStore::new(10_000);
        let ids: HashSet<String> = (0..2000).map(|_| s.create(0)).collect();
        assert_eq!(ids.len(), 2000);
        for id in &ids {
            assert_eq!(id.len(), 22);
            assert!(
                id.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            );
        }
    }

    #[test]
    fn records_fetches_with_elapsed_time() {
        let s = LoadStore::new(10);
        let id = s.create(1_000);
        assert!(s.record_fetch(&id, FetchKind::Css, 1_040));
        assert!(s.record_fetch(&id, FetchKind::Image, 1_100));
        let obs = s.get(&id, 1_200).unwrap();
        assert_eq!(obs.created_ms, 1_000);
        assert_eq!(
            obs.fetches,
            vec![
                Fetch {
                    k: FetchKind::Css,
                    dt_ms: 40
                },
                Fetch {
                    k: FetchKind::Image,
                    dt_ms: 100
                }
            ]
        );
        assert_eq!(obs.hidden_script, None);
        assert_eq!(obs.hidden_image, None);
    }

    #[test]
    fn unknown_loads_are_refused() {
        let s = LoadStore::new(10);
        assert!(!s.record_fetch("nope", FetchKind::Css, 0));
        assert!(!s.record_hidden("nope", HiddenVariant::Script, true, 0));
        assert_eq!(s.get("nope", 0), None);
        s.remove("nope");
        assert!(s.is_empty());
    }

    #[test]
    fn first_hidden_hit_wins_per_variant() {
        let s = LoadStore::new(10);
        let id = s.create(0);
        assert!(s.record_hidden(&id, HiddenVariant::Script, false, 50));
        assert!(s.record_hidden(&id, HiddenVariant::Script, true, 90));
        assert!(s.record_hidden(&id, HiddenVariant::Image, true, 70));
        assert!(s.record_hidden(&id, HiddenVariant::Image, false, 80));
        let obs = s.get(&id, 100).unwrap();
        assert_eq!(
            obs.hidden_script,
            Some(Hidden {
                dt_ms: 50,
                script_hdrs: false
            })
        );
        assert_eq!(
            obs.hidden_image,
            Some(Hidden {
                dt_ms: 70,
                script_hdrs: true
            })
        );
    }

    #[test]
    fn ttl_expiry() {
        let s = LoadStore::new(10);
        let id = s.create(1_000);
        let last_ok = 1_000 + LoadStore::TTL_MS - 1;
        assert!(s.get(&id, last_ok).is_some());
        assert!(s.record_fetch(&id, FetchKind::Script, last_ok));
        let dead = 1_000 + LoadStore::TTL_MS;
        assert!(!s.record_fetch(&id, FetchKind::Script, dead));
        assert!(!s.record_hidden(&id, HiddenVariant::Image, false, dead));
        assert_eq!(s.get(&id, dead), None);
        assert!(s.is_empty(), "expired entries are swept on access");
    }

    fn attach(issued_ms: u64) -> HeavyAttach {
        HeavyAttach {
            sig: Signals::default(),
            payload: Vec::new(),
            issued_ms,
            up: None,
            up_asked: 0,
            up_budget_ms: 0,
            wrong: 0,
        }
    }

    #[test]
    fn a_heavy_load_lives_from_the_heavy_issue_and_keeps_what_it_was_given() {
        let s = LoadStore::new(10);
        let id = s.create(1_000);
        let issued = 1_000 + LoadStore::TTL_MS - 1;
        assert!(s.attach_heavy(&id, attach(issued), issued));
        // Past the load's own TTL, within the heavy challenge's.
        let later = issued + LoadStore::TTL_MS - 1;
        let obs = s.get(&id, later).expect("alive for the heavy answer");
        assert_eq!(obs.heavy.as_deref(), Some(&attach(issued)));
        assert_eq!(obs.created_ms, 1_000);
        assert!(s.record_fetch(&id, FetchKind::Css, later));
        let dead = issued + LoadStore::TTL_MS;
        assert_eq!(s.get(&id, dead), None);
        assert!(s.is_empty(), "expired entries are swept on access");
    }

    #[test]
    fn attaching_to_an_unknown_or_expired_load_is_refused() {
        let s = LoadStore::new(10);
        assert!(!s.attach_heavy("nope", attach(0), 0));
        let id = s.create(0);
        assert!(!s.attach_heavy(&id, attach(LoadStore::TTL_MS), LoadStore::TTL_MS));
    }

    #[test]
    fn a_heavy_load_is_removed_only_on_request_and_outlasts_bare_loads_under_pressure() {
        let s = LoadStore::new(2);
        let a = s.create(0);
        assert!(s.attach_heavy(&a, attach(1), 1));
        let b = s.create(2);
        let later = 2 + IDLE_GRACE_MS;
        let c = s.create(later);
        assert_eq!(s.len(), 2);
        assert_eq!(s.get(&b, later), None, "the bare load went first");
        assert!(s.get(&a, later).is_some_and(|o| o.heavy.is_some()));
        assert!(s.get(&c, later).is_some());
        s.remove(&a);
        assert_eq!(s.get(&a, later), None);
    }

    #[test]
    fn a_heavy_load_does_not_hold_back_the_sweep_of_younger_loads() {
        let s = LoadStore::new(10);
        let a = s.create(0);
        let b = s.create(1);
        let issued = LoadStore::TTL_MS - 1;
        assert!(s.attach_heavy(&a, attach(issued), issued));
        assert!(s.get(&a, LoadStore::TTL_MS + 1).is_some());
        assert_eq!(s.len(), 1, "{b} is swept although an older load lives on");
    }

    #[test]
    fn expired_loads_are_swept_on_create() {
        let s = LoadStore::new(10);
        for _ in 0..5 {
            s.create(0);
        }
        let fresh = s.create(LoadStore::TTL_MS);
        assert_eq!(s.len(), 1);
        assert!(s.get(&fresh, LoadStore::TTL_MS).is_some());
    }

    #[test]
    fn capacity_evicts_oldest_first() {
        let s = LoadStore::new(3);
        let ids: Vec<String> = (0..3).map(|i| s.create(i)).collect();
        let d = s.create(3);
        assert_eq!(s.len(), 3);
        assert_eq!(s.get(&ids[0], 4), None);
        assert!(s.get(&ids[1], 4).is_some());
        let e = s.create(4);
        assert_eq!(s.len(), 3);
        assert_eq!(s.get(&ids[1], 5), None);
        for live in [&ids[2], &d, &e] {
            assert!(s.get(live, 5).is_some());
        }
    }

    #[test]
    fn removed_loads_do_not_count_toward_capacity() {
        let s = LoadStore::new(2);
        let a = s.create(0);
        let b = s.create(1);
        s.remove(&a);
        let c = s.create(2);
        assert_eq!(s.get(&a, 3), None);
        assert!(s.get(&b, 3).is_some());
        assert!(s.get(&c, 3).is_some());
    }

    #[test]
    fn zero_capacity_still_holds_one() {
        let s = LoadStore::new(0);
        let a = s.create(0);
        let b = s.create(1);
        assert_eq!(s.get(&a, 2), None);
        assert!(s.get(&b, 2).is_some());
    }

    #[test]
    fn fetches_are_capped() {
        let s = LoadStore::new(10);
        let id = s.create(0);
        for i in 0..(LoadStore::MAX_FETCHES as u64 + 10) {
            assert!(s.record_fetch(&id, FetchKind::Image, i));
        }
        let fetches = s.get(&id, 100).unwrap().fetches;
        assert_eq!(fetches.len(), LoadStore::MAX_FETCHES);
        assert_eq!(
            fetches.last().unwrap().dt_ms,
            LoadStore::MAX_FETCHES as u32 - 1
        );
    }

    #[test]
    fn remove_forgets_the_load() {
        let s = LoadStore::new(10);
        let id = s.create(0);
        s.remove(&id);
        assert_eq!(s.get(&id, 1), None);
        assert!(!s.record_fetch(&id, FetchKind::Css, 1));
        assert!(s.is_empty());
    }

    #[test]
    fn concurrent_create_and_record() {
        let s = Arc::new(LoadStore::new(100_000));
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let s = Arc::clone(&s);
                std::thread::spawn(move || {
                    (0..200)
                        .map(|i| {
                            let id = s.create(i);
                            assert!(s.record_fetch(&id, FetchKind::Css, i + 5));
                            assert!(s.record_hidden(&id, HiddenVariant::Script, true, i + 6));
                            id
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        let ids: Vec<String> = handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect();
        assert_eq!(ids.iter().collect::<HashSet<_>>().len(), 1600);
        assert_eq!(s.len(), 1600);
        for id in &ids {
            let obs = s.get(id, 1_000).unwrap();
            assert_eq!(obs.fetches.len(), 1);
            assert_eq!(obs.fetches[0].dt_ms, 5);
            assert_eq!(
                obs.hidden_script,
                Some(Hidden {
                    dt_ms: 6,
                    script_hdrs: true
                })
            );
        }
    }

    #[test]
    fn pings_are_kept_up_to_the_cap_and_unknown_loads_refused() {
        let s = LoadStore::new(10);
        let id = s.create(0);
        for i in 0..(LoadStore::PING_KEEP as u64 + 5) {
            assert!(s.record_ping(&id, 100 + i));
        }
        let pings = s.get(&id, 1_000).unwrap().pings;
        assert_eq!(pings.len(), LoadStore::PING_KEEP);
        assert_eq!(pings[..2], [100, 101]);
        assert!(!s.record_ping("nope", 0));
    }

    #[test]
    fn upload_chunks_accumulate_up_to_the_chunk_cap() {
        let s = LoadStore::new(10);
        let id = s.create(0);
        assert_eq!(
            s.record_upload(&id, 1, 1, 2, None, 5),
            Err(UploadRefused::Unknown)
        );
        assert!(s.attach_heavy(&id, attach(5), 5));
        for i in 0..LoadStore::UP_CHUNKS_MAX {
            assert_eq!(
                s.record_upload(
                    &id,
                    7,
                    10 * u64::from(i),
                    10 * u64::from(i) + 3,
                    None,
                    6 + u64::from(i)
                ),
                Ok(())
            );
        }
        assert_eq!(
            s.record_upload(&id, 9, 9, 18, None, 30),
            Err(UploadRefused::Replayed)
        );
        let n = u64::from(LoadStore::UP_CHUNKS_MAX);
        assert_eq!(
            s.get(&id, 31).unwrap().heavy.unwrap().up,
            Some(UploadObs {
                bytes: 7 * n,
                ms: 3 * n,
                chunks: LoadStore::UP_CHUNKS_MAX,
                list: (0..n).map(|i| (7, 10 * i, 10 * i + 3)).collect(),
                elsewhere: false,
            })
        );
        assert_eq!(
            s.record_upload("nope", 1, 1, 2, None, 0),
            Err(UploadRefused::Unknown)
        );
    }

    #[test]
    fn a_chunk_from_another_network_is_remembered() {
        let s = LoadStore::new(10);
        let id = s.create(0);
        let mut heavy = attach(5);
        heavy.sig.asn = Some(64_500);
        assert!(s.attach_heavy(&id, heavy, 5));
        let elsewhere = |s: &LoadStore| s.get(&id, 9).unwrap().heavy.unwrap().up.clone().unwrap();
        // An unknown network is not evidence.
        s.record_upload(&id, 1, 6, 7, None, 7).unwrap();
        s.record_upload(&id, 1, 7, 8, Some(64_500), 8).unwrap();
        assert!(!elsewhere(&s).elsewhere);
        s.record_upload(&id, 1, 8, 9, Some(64_501), 9).unwrap();
        s.record_upload(&id, 1, 9, 9, Some(64_500), 9).unwrap();
        assert!(elsewhere(&s).elsewhere);
    }

    fn pending(run: &str, reached: Stage) -> Pending {
        Pending {
            run: run.to_owned(),
            src: Src::Guard,
            price: Price {
                bits: 8,
                mem_kib: 0,
                count: 4,
                ms: None,
            },
            reached,
        }
    }

    #[test]
    fn an_unanswered_challenge_is_reported_once_when_its_load_expires() {
        let s = LoadStore::new(10);
        let id = s.create(1_000);
        assert!(s.set_pending(&id, pending(&id, Stage::Probe), 1_000));
        let bare = s.create(1_500);
        assert!(s.take_expired(1_000).is_empty());
        // The sweep that finds the first load dead queues it; the load without a challenge is not
        // reported.
        assert!(s.get(&bare, 1_000 + LoadStore::TTL_MS).is_some());
        let gone = s.take_expired(1_000);
        assert_eq!(gone.len(), 1);
        assert_eq!(gone[0].why, Gone::Ttl);
        assert_eq!(gone[0].ts, 1_000 + LoadStore::TTL_MS);
        assert_eq!(gone[0].pending.run, id);
        assert!(s.take_expired(1_000).is_empty());
    }

    #[test]
    fn an_answered_load_is_not_reported_and_an_evicted_one_is() {
        let s = LoadStore::new(2);
        let answered = s.create(0);
        s.set_pending(&answered, pending(&answered, Stage::Probe), 0);
        s.remove(&answered);
        let a = s.create(1);
        s.set_pending(&a, pending(&a, Stage::Heavy), 1);
        s.create(2);
        s.create(3);
        let gone = s.take_expired(1_000);
        assert_eq!(gone.len(), 1);
        assert_eq!(
            (gone[0].why, gone[0].pending.reached),
            (Gone::Evicted, Stage::Heavy)
        );
        assert_eq!(gone[0].ts, 3);
    }

    #[test]
    fn a_load_is_dropped_at_its_wrong_heavy_answer_limit_and_reported() {
        let s = LoadStore::new(10);
        let id = s.create(0);
        s.set_pending(&id, pending(&id, Stage::Heavy), 0);
        assert!(!s.heavy_wrong(&id, 2, 5), "no heavy attachment yet");
        assert!(s.attach_heavy(&id, attach(10), 10));
        assert!(!s.heavy_wrong(&id, 2, 11));
        assert_eq!(s.get(&id, 12).unwrap().heavy.unwrap().wrong, 1);
        assert!(s.heavy_wrong(&id, 2, 13));
        assert!(s.get(&id, 14).is_none());
        let gone = s.take_expired(1_000);
        assert_eq!(gone.len(), 1);
        assert_eq!(gone[0].why, Gone::Wrong);
    }
}

#[cfg(test)]
mod flood_tests {
    use super::*;

    #[test]
    fn a_flood_of_bare_loads_evicts_bare_loads_before_active_ones() {
        let s = LoadStore::new(4);
        let active = s.create(0);
        assert!(s.record_fetch(&active, FetchKind::Css, 10));
        let hit = s.create(1);
        assert!(s.record_hidden(&hit, HiddenVariant::Script, true, 10));
        for t in 1..40 {
            s.create(t * 6_000);
        }
        assert_eq!(s.len(), 4);
        let now = 39 * 6_000;
        assert!(
            s.get(&active, now).is_some(),
            "load with a fetch survives the flood"
        );
        assert!(
            s.get(&hit, now).is_some(),
            "load with a hidden hit survives the flood"
        );
    }

    #[test]
    fn a_load_just_served_is_not_evicted_for_having_no_activity_yet() {
        let s = LoadStore::new(2);
        let active = s.create(0);
        assert!(s.record_fetch(&active, FetchKind::Css, 0));
        let fresh = s.create(100);
        s.create(200);
        assert!(s.get(&fresh, 300).is_some());
        assert!(s.get(&active, 300).is_none(), "the oldest goes");
    }

    #[test]
    fn when_every_load_is_active_the_oldest_goes() {
        let s = LoadStore::new(2);
        let ids: Vec<_> = (0..3)
            .map(|t| {
                let id = s.create(t);
                s.record_fetch(&id, FetchKind::Css, t);
                id
            })
            .collect();
        assert!(s.get(&ids[0], 10).is_none());
        assert!(s.get(&ids[1], 10).is_some() && s.get(&ids[2], 10).is_some());
    }
}
