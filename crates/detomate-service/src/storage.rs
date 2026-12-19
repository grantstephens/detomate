//! The deployment secret lives in a file so tokens survive a restart; the replay
//! record stays in memory (a challenge expires within minutes anyway).

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use detomate_token::{MemoryStorage, Secret, Storage, StorageError};

/// [`Storage`] persisting the secret to `path` (mode 0600, written atomically).
pub struct FileSecretStorage {
    path: PathBuf,
    secret: Mutex<Secret>,
    replay: MemoryStorage,
}

impl FileSecretStorage {
    /// Load the secret from `path`, creating the file if it does not exist.
    /// A file that exists but cannot be parsed is an error, never overwritten.
    pub fn open(path: impl Into<PathBuf>) -> io::Result<Self> {
        let path = path.into();
        let secret = match fs::read(&path) {
            Ok(raw) => {
                warn_if_shared(&path);
                parse(&raw)?
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                let s = Secret::generate().map_err(to_io)?;
                match write_atomic(&path, &s, true) {
                    Ok(()) => s,
                    // Another instance published its secret first: use theirs.
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => parse(&fs::read(&path)?)?,
                    Err(e) => return Err(e),
                }
            }
            Err(e) => return Err(e),
        };
        Ok(Self {
            path,
            secret: Mutex::new(secret),
            replay: MemoryStorage::new(),
        })
    }
}

impl Storage for FileSecretStorage {
    fn get_or_create_secret(&self) -> Result<Secret, StorageError> {
        Ok(self
            .secret
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone())
    }

    fn rotate_secret(&self) -> Result<(), StorageError> {
        let fresh = Secret::generate()?;
        let mut cur = self.secret.lock().unwrap_or_else(PoisonError::into_inner);
        write_atomic(&self.path, &fresh, false)
            .map_err(|e| StorageError::Backend(format!("secret file: {e}")))?;
        *cur = fresh;
        Ok(())
    }

    fn insert_if_absent(
        &self,
        key: [u8; 32],
        expires_at_unix: u64,
        now_unix: u64,
    ) -> Result<bool, StorageError> {
        self.replay.insert_if_absent(key, expires_at_unix, now_unix)
    }

    fn count_use(
        &self,
        key: [u8; 32],
        max_uses: u32,
        expires_at_unix: u64,
        now_unix: u64,
    ) -> Result<bool, StorageError> {
        self.replay
            .count_use(key, max_uses, expires_at_unix, now_unix)
    }
}

fn to_io(e: StorageError) -> io::Error {
    io::Error::other(e.to_string())
}

/// 32 raw bytes, or 64 hex digits with optional surrounding whitespace.
fn parse(raw: &[u8]) -> io::Result<Secret> {
    let bytes: Option<[u8; 32]> = if raw.len() == 32 {
        raw.try_into().ok()
    } else {
        from_hex(raw.trim_ascii())
    };
    bytes.map(Secret::from_bytes).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "secret file must hold 32 raw bytes or 64 hex digits",
        )
    })
}

fn from_hex(h: &[u8]) -> Option<[u8; 32]> {
    if h.len() != 64 {
        return None;
    }
    let nib = |c: u8| (c as char).to_digit(16);
    let mut out = [0u8; 32];
    for (o, pair) in out.iter_mut().zip(h.chunks_exact(2)) {
        *o = u8::try_from(nib(pair[0])? << 4 | nib(pair[1])?).ok()?;
    }
    Some(out)
}

fn to_hex(b: &[u8; 32]) -> String {
    let mut s = String::with_capacity(65);
    for x in b {
        s.push_str(&format!("{x:02x}"));
    }
    s.push('\n');
    s
}

/// Log when the secret file can be read by group or others.
fn warn_if_shared(path: &Path) {
    #[cfg(unix)]
    if let Ok(m) = fs::metadata(path)
        && std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o077 != 0
    {
        tracing::warn!(
            "secret file {} is accessible by other users; chmod 600 it",
            path.display()
        );
    }
    #[cfg(not(unix))]
    let _ = path;
}

/// Write to a sibling temp file created 0600 and flush it to disk, then publish it at `path`.
/// `exclusive` publishes with a hard link, which fails with `AlreadyExists` instead of replacing a
/// file another instance created first; otherwise the file is renamed over `path` (rotation).
fn write_atomic(path: &Path, secret: &Secret, exclusive: bool) -> io::Result<()> {
    // A name no other writer (thread or process) shares, so concurrent starts cannot delete
    // each other's temp file. `create_new` below refuses anything already there, symlinks included.
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(format!(
        ".{}.{}.tmp",
        std::process::id(),
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let tmp = PathBuf::from(tmp);
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let result = (|| {
        let mut f = opts.open(&tmp)?;
        f.write_all(to_hex(secret.as_bytes()).as_bytes())?;
        f.sync_all()?;
        if exclusive {
            fs::hard_link(&tmp, path)
        } else {
            fs::rename(&tmp, path)
        }
    })();
    // After a rename the temp file is gone; after a hard link or an error it is not.
    let _ = fs::remove_file(&tmp);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secret_survives_restart_and_rotation_is_persisted() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s");
        let a = FileSecretStorage::open(&path).unwrap();
        let first = *a.get_or_create_secret().unwrap().as_bytes();
        assert_eq!(
            *FileSecretStorage::open(&path)
                .unwrap()
                .get_or_create_secret()
                .unwrap()
                .as_bytes(),
            first
        );
        a.rotate_secret().unwrap();
        let rotated = *a.get_or_create_secret().unwrap().as_bytes();
        assert_ne!(rotated, first);
        assert_eq!(
            *FileSecretStorage::open(&path)
                .unwrap()
                .get_or_create_secret()
                .unwrap()
                .as_bytes(),
            rotated
        );
    }

    #[cfg(unix)]
    #[test]
    fn file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s");
        FileSecretStorage::open(&path).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn raw_and_hex_files_load_and_garbage_is_never_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let raw = dir.path().join("raw");
        fs::write(&raw, [7u8; 32]).unwrap();
        assert_eq!(
            *FileSecretStorage::open(&raw)
                .unwrap()
                .get_or_create_secret()
                .unwrap()
                .as_bytes(),
            [7u8; 32]
        );
        let hex = dir.path().join("hex");
        fs::write(&hex, format!("{}\n", "0a".repeat(32))).unwrap();
        assert_eq!(
            *FileSecretStorage::open(&hex)
                .unwrap()
                .get_or_create_secret()
                .unwrap()
                .as_bytes(),
            [10u8; 32]
        );
        let junk = dir.path().join("junk");
        fs::write(&junk, "not a secret").unwrap();
        assert!(FileSecretStorage::open(&junk).is_err());
        assert_eq!(fs::read_to_string(&junk).unwrap(), "not a secret");
    }

    #[test]
    fn replay_record_is_atomic() {
        let dir = tempfile::tempdir().unwrap();
        let s = FileSecretStorage::open(dir.path().join("s")).unwrap();
        assert!(s.insert_if_absent([1; 32], 100, 10).unwrap());
        assert!(!s.insert_if_absent([1; 32], 100, 11).unwrap());
    }
}

#[cfg(all(test, unix))]
mod race_tests {
    use super::*;

    #[test]
    fn instances_starting_together_share_one_secret() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("s");
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let p = path.clone();
                std::thread::spawn(move || {
                    *FileSecretStorage::open(&p)
                        .unwrap()
                        .get_or_create_secret()
                        .unwrap()
                        .as_bytes()
                })
            })
            .collect();
        let secrets: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert!(
            secrets.windows(2).all(|w| w[0] == w[1]),
            "all instances agree"
        );
        assert_eq!(
            secrets[0],
            *FileSecretStorage::open(&path)
                .unwrap()
                .get_or_create_secret()
                .unwrap()
                .as_bytes(),
            "and it is the one on disk"
        );
    }
}
