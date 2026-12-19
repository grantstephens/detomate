//! Pluggable storage: the deployment secret and the replay record.

use std::{
    collections::{BTreeSet, HashMap},
    sync::{Mutex, PoisonError},
};

use zeroize::Zeroizing;

/// Failure inside a storage backend.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum StorageError {
    /// The backend failed; the message is for logs, not for clients.
    #[error("storage backend failed: {0}")]
    Backend(String),
}

/// The deployment secret: 32 random bytes. Zeroized on drop; `Debug` is redacted.
#[derive(Clone)]
pub struct Secret(Zeroizing<[u8; 32]>);

impl Secret {
    /// Wrap existing secret bytes (for storage backends that persist the secret).
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(Zeroizing::new(bytes))
    }

    /// A fresh secret from the operating system's random source.
    pub fn generate() -> Result<Self, StorageError> {
        let mut b = Zeroizing::new([0u8; 32]);
        getrandom::fill(&mut *b).map_err(|e| StorageError::Backend(format!("rng: {e}")))?;
        Ok(Self(b))
    }

    /// The raw bytes, for persisting. Never use them as a key directly; the token
    /// service derives per-purpose subkeys.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

/// What the library needs remembered. In a multi-server deployment every server
/// shares one implementation (for example a database or Redis).
///
/// The token service asks for the secret on every operation, so a backend that caches
/// it must pick up rotation made through another server.
pub trait Storage: Send + Sync {
    /// The secret, created from 32 random bytes the first time anyone asks. Concurrent
    /// first calls must all see the same secret.
    fn get_or_create_secret(&self) -> Result<Secret, StorageError>;

    /// Replace the secret. Every outstanding challenge and pass note stops verifying.
    fn rotate_secret(&self) -> Result<(), StorageError>;

    /// Record `key` until `expires_at_unix`. Returns `true` only for the first caller
    /// (this must be atomic), `false` if `key` is already recorded and unexpired.
    /// Keys whose expiry is at or before `now_unix` count as forgotten, and a backend
    /// should drop them opportunistically.
    ///
    /// Eviction uses the caller's `now_unix`, so servers sharing one storage must have
    /// synchronised clocks. The record grows with issuance rate times the challenge
    /// lifetime (300 s); callers should rate limit issuance.
    fn insert_if_absent(
        &self,
        key: [u8; 32],
        expires_at_unix: u64,
        now_unix: u64,
    ) -> Result<bool, StorageError>;

    /// Count one use of `key`, remembered until `expires_at_unix`. Returns `true` while the count
    /// including this call is at most `max_uses`, `false` once it is spent (the count stops
    /// growing). This must be atomic. Keys whose expiry is at or before `now_unix` count as
    /// forgotten, and a backend should drop them opportunistically.
    fn count_use(
        &self,
        key: [u8; 32],
        max_uses: u32,
        expires_at_unix: u64,
        now_unix: u64,
    ) -> Result<bool, StorageError>;
}

#[derive(Default)]
struct Inner {
    secret: Option<Secret>,
    seen: HashMap<[u8; 32], u64>,
    by_expiry: BTreeSet<(u64, [u8; 32])>,
    uses: HashMap<[u8; 32], (u32, u64)>,
    uses_by_expiry: BTreeSet<(u64, [u8; 32])>,
}

/// In-process storage. Good for tests and single-process deployments; the secret and
/// replay record are lost on restart, which invalidates all outstanding tokens.
#[derive(Default)]
pub struct MemoryStorage {
    inner: Mutex<Inner>,
}

impl MemoryStorage {
    /// Empty storage; the secret is created on first use.
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of replay keys currently held (expired ones are dropped on insert).
    pub fn len(&self) -> usize {
        self.lock().seen.len()
    }

    /// Number of pass notes with a use count held.
    pub fn uses_len(&self) -> usize {
        self.lock().uses.len()
    }

    /// Whether no replay keys are held.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        // Every critical section leaves `Inner` consistent, so a poisoned lock is safe to reuse.
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Storage for MemoryStorage {
    fn get_or_create_secret(&self) -> Result<Secret, StorageError> {
        let mut g = self.lock();
        if let Some(s) = &g.secret {
            return Ok(s.clone());
        }
        let s = Secret::generate()?;
        g.secret = Some(s.clone());
        Ok(s)
    }

    fn rotate_secret(&self) -> Result<(), StorageError> {
        self.lock().secret = Some(Secret::generate()?);
        Ok(())
    }

    fn insert_if_absent(
        &self,
        key: [u8; 32],
        expires_at_unix: u64,
        now_unix: u64,
    ) -> Result<bool, StorageError> {
        let mut g = self.lock();
        let Inner {
            seen, by_expiry, ..
        } = &mut *g;
        while let Some(&(exp, k)) = by_expiry.first() {
            if exp > now_unix {
                break;
            }
            by_expiry.remove(&(exp, k));
            seen.remove(&k);
        }
        if seen.contains_key(&key) {
            return Ok(false);
        }
        seen.insert(key, expires_at_unix);
        by_expiry.insert((expires_at_unix, key));
        Ok(true)
    }

    fn count_use(
        &self,
        key: [u8; 32],
        max_uses: u32,
        expires_at_unix: u64,
        now_unix: u64,
    ) -> Result<bool, StorageError> {
        let mut g = self.lock();
        let Inner {
            uses,
            uses_by_expiry,
            ..
        } = &mut *g;
        while let Some(&(exp, k)) = uses_by_expiry.first() {
            if exp > now_unix {
                break;
            }
            uses_by_expiry.remove(&(exp, k));
            uses.remove(&k);
        }
        let (count, _) = uses.entry(key).or_insert_with(|| {
            uses_by_expiry.insert((expires_at_unix, key));
            (0, expires_at_unix)
        });
        if *count >= max_uses {
            return Ok(false);
        }
        *count += 1;
        Ok(true)
    }
}
