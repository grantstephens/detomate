//! Signed challenges, pass notes and response tokens, plus the replay record.
//!
//! All token kinds share one wire format:
//! `base64url(msgpack(payload)) "." base64url(hmac_sha256(subkey, payload_bytes))`.
//! Every field is inside the signed payload; there is no algorithm field and no
//! unsigned field. The payload carries a `typ` ("chal" / "pass" / "resp"), and the kinds
//! are signed with different subkeys derived from the deployment secret, so one
//! cannot be presented as another.
//!
//! Time is always passed in (`now_ms` unix milliseconds for challenges, `now_unix`
//! seconds for pass notes); nothing here reads the clock. Challenge expiry is
//! measured in whole seconds (`now_ms / 1000`); the issue time is kept to the
//! millisecond so the caller can time the solve.
//!
//! The only thing remembered about a visitor is `SHA256(challenge)` until the
//! challenge expires (see [`Storage::insert_if_absent`]), likewise for a redeemed
//! response token.

mod storage;
#[cfg(test)]
mod tests;

use std::sync::Arc;

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use detomate_pow::{HeavyPuzzle, PowError, Puzzle, Work};
use detomate_proto::{PROTO_VERSION, Stage, decode, encode};
use hmac::{Hmac, KeyInit, Mac};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

pub use storage::{MemoryStorage, Secret, Storage, StorageError};

/// Challenge lifetime in seconds.
pub const CHALLENGE_TTL_SECS: u64 = 300;
/// Longest pass note lifetime accepted at issue: 365 days.
pub const MAX_PASS_TTL_SECS: u64 = 365 * 24 * 3600;
/// Largest token accepted; checked before any parsing.
pub const MAX_TOKEN_LEN: usize = 2048;
/// Longest server-chosen challenge context, in bytes.
pub const MAX_CTX_LEN: usize = 32;
/// Highest score band in a pass note.
pub const MAX_BAND: u8 = 3;
/// How long after its issue a response token may be redeemed, in milliseconds.
pub const RESPONSE_TTL_MS: u64 = 300_000;

const MAX_PAYLOAD_LEN: usize = 1024;
const TYP_CHALLENGE: &str = "chal";
const TYP_PASS: &str = "pass";
const TYP_GATE: &str = "gate";
const TYP_RESPONSE: &str = "resp";
const TYP_STAMP: &str = "stamp";
const DOMAIN_RESPONSE: &[u8] = b"detomate/v1/response-sign";
const DOMAIN_CHALLENGE: &[u8] = b"detomate/v1/challenge-sign";
const DOMAIN_PASS: &[u8] = b"detomate/v1/pass-sign";
const DOMAIN_GATE: &[u8] = b"detomate/v1/gate-sign";
const DOMAIN_HW: &[u8] = b"detomate/v1/hw-class";
const DOMAIN_ASN: &[u8] = b"detomate/v1/asn-bind";
const DOMAIN_LABEL: &[u8] = b"detomate/v1/label-sign";
const DOMAIN_STAMP: &[u8] = b"detomate/v1/frame-stamp-sign";
const DOMAIN_STAMP_IP: &[u8] = b"detomate/v1/frame-stamp-ip";

type HmacSha256 = Hmac<Sha256>;

/// Why a token was refused or could not be issued.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum TokenError {
    /// Longer than [`MAX_TOKEN_LEN`].
    #[error("token too long")]
    TooLong,
    /// Not in the token format, or the payload does not decode.
    #[error("malformed token")]
    Malformed,
    /// The MAC does not match (tampered, wrong deployment, or secret rotated).
    #[error("bad signature")]
    BadSignature,
    /// Signed correctly but of the other token kind.
    #[error("wrong token type")]
    WrongType,
    /// Signed correctly but with a payload version this build does not issue.
    #[error("unsupported payload version")]
    UnsupportedVersion,
    /// Past its expiry.
    #[error("expired")]
    Expired,
    /// This challenge was already answered.
    #[error("challenge already redeemed")]
    Replayed,
    /// The proof of work was refused. The challenge stays redeemable.
    #[error("proof of work rejected: {0}")]
    Pow(#[from] PowError),
    /// A field is outside its allowed range.
    #[error("invalid {0}")]
    Invalid(&'static str),
    /// Storage failed.
    #[error(transparent)]
    Storage(#[from] StorageError),
    /// The random source failed.
    #[error("random source failed")]
    Rng,
}

#[derive(Serialize, Deserialize)]
struct ChallengeWire {
    typ: String,
    v: u8,
    stage: Stage,
    prefix: [u8; 16],
    bits: u8,
    count: u8,
    iat_ms: u64,
    exp: u64,
    #[serde(default)]
    ctx: Option<Vec<u8>>,
    /// `mem_log2` of a heavy challenge; absent (not even encoded) for stage-2 hash-cash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mem: Option<u8>,
}

#[derive(Serialize, Deserialize)]
struct PassWire {
    typ: String,
    v: u8,
    band: u8,
    iat: u64,
    exp: u64,
    hw: [u8; 16],
    asn: [u8; 16],
}

#[derive(Serialize, Deserialize)]
struct ResponseWire<C> {
    typ: String,
    v: u8,
    claims: C,
}

#[derive(Serialize, Deserialize)]
struct StampWire {
    typ: String,
    v: u8,
    iat_ms: u64,
    ip: Option<[u8; 16]>,
    asn: Option<u32>,
}

/// How the request presenting a frame stamp compares with the one that fetched the frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stamp {
    /// Milliseconds since the frame was served.
    pub age_ms: u64,
    /// `None` when either request had no address.
    pub same_ip: Option<bool>,
    /// `None` when either request had no known network.
    pub same_asn: Option<bool>,
}

/// What a response token (the answer of a Turnstile-style widget) vouches for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponseClaims {
    /// The site the widget belongs to.
    pub sitekey: String,
    /// Hostname of the page that embeds the widget.
    pub host: String,
    pub action: String,
    pub cdata: String,
    /// The visit's run id, as in the record.
    pub run: String,
    /// Issue time, unix milliseconds.
    pub iat_ms: u64,
    /// The engine would let this visitor through.
    pub pass: bool,
    /// The visitor opted out of the record: nothing about the redemption is written down.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub quiet: bool,
}

impl ResponseClaims {
    /// Whether more than [`RESPONSE_TTL_MS`] have passed since the issue.
    pub fn expired(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.iat_ms) > RESPONSE_TTL_MS
    }
}

/// A verified, unexpired challenge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Challenge {
    /// Funnel stage the challenge was issued for.
    pub stage: Stage,
    /// The work to solve; [`Work::Heavy`] if and only if `stage` is [`Stage::Heavy`].
    pub work: Work,
    /// Issue time, unix milliseconds.
    pub iat_ms: u64,
    /// Expiry, unix seconds.
    pub exp: u64,
    /// Server-chosen context hash, if any.
    pub ctx: Option<Vec<u8>>,
}

/// What a successful [`TokenService::redeem`] reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Redeemed {
    /// Funnel stage the challenge was issued for.
    pub stage: Stage,
    /// Leading zero bits that were required.
    pub bits: u8,
    /// Number of solutions that were required.
    pub count: u8,
    /// The work that was solved.
    pub work: Work,
    /// Issue time, unix milliseconds; see [`Redeemed::elapsed_ms`].
    pub iat_ms: u64,
    /// Expiry, unix seconds.
    pub exp: u64,
    /// Server-chosen context hash, if any.
    pub ctx: Option<Vec<u8>>,
}

impl Redeemed {
    /// Milliseconds from issue to `now_ms`, saturating at 0 if the clock went back.
    /// Subtract the client's RTT to get compute time for [`detomate_pow::hash_rate`].
    pub fn elapsed_ms(&self, now_ms: u64) -> u64 {
        now_ms.saturating_sub(self.iat_ms)
    }
}

/// A verified, unexpired pass note.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pass {
    /// Score band from the last pass, `0..=3`.
    pub band: u8,
    /// Issue time, unix seconds.
    pub iat: u64,
    /// Expiry, unix seconds.
    pub exp: u64,
    /// Hardware-class hash (see [`TokenService::hw_class_hash`]).
    pub hw: [u8; 16],
    /// Network hash (see [`TokenService::asn_hash`]).
    pub asn: [u8; 16],
}

/// Issues and checks tokens against one [`Storage`].
pub struct TokenService {
    storage: Arc<dyn Storage>,
    /// Keys development labels instead of the storage secret when set (see
    /// [`TokenService::with_label_secret`]).
    label_secret: Option<Secret>,
}

impl TokenService {
    /// Service backed by `storage`. The secret is read on every operation, so a
    /// rotation shows up immediately.
    pub fn new(storage: Arc<dyn Storage>) -> Self {
        Self {
            storage,
            label_secret: None,
        }
    }

    /// Key development labels with `secret` instead of the storage secret. Two instances given the
    /// same label secret accept each other's labels, and share nothing else: challenges, pass notes,
    /// and every other MAC stay under each instance's own secret.
    #[must_use]
    pub fn with_label_secret(mut self, secret: Secret) -> Self {
        self.label_secret = Some(secret);
        self
    }

    fn key(&self, domain: &[u8]) -> Result<Zeroizing<[u8; 32]>, StorageError> {
        let secret = self.storage.get_or_create_secret()?;
        Ok(subkey(&secret, domain))
    }

    /// Issue a challenge valid for [`CHALLENGE_TTL_SECS`]. `ctx` is an optional
    /// server-chosen context hash of at most [`MAX_CTX_LEN`] bytes.
    pub fn issue_challenge(
        &self,
        stage: Stage,
        bits: u8,
        count: u8,
        ctx: Option<&[u8]>,
        now_ms: u64,
    ) -> Result<String, TokenError> {
        if ctx.is_some_and(|c| c.len() > MAX_CTX_LEN) {
            return Err(TokenError::Invalid("ctx"));
        }
        let work = Work::Hashcash(Puzzle::new(random_prefix()?, bits, count)?);
        self.seal_challenge(stage, work, ctx, now_ms)
    }

    /// Issue a stage-3 challenge for the memory-hard puzzle; valid for
    /// [`CHALLENGE_TTL_SECS`]. The stage is [`Stage::Heavy`]. Answer it with
    /// `signals_hash` all zeros.
    pub fn issue_heavy_challenge(
        &self,
        bits: u8,
        count: u8,
        mem_log2: u8,
        ctx: Option<&[u8]>,
        now_ms: u64,
    ) -> Result<String, TokenError> {
        if ctx.is_some_and(|c| c.len() > MAX_CTX_LEN) {
            return Err(TokenError::Invalid("ctx"));
        }
        let work = Work::Heavy(HeavyPuzzle::new(random_prefix()?, bits, count, mem_log2)?);
        self.seal_challenge(Stage::Heavy, work, ctx, now_ms)
    }

    fn seal_challenge(
        &self,
        stage: Stage,
        work: Work,
        ctx: Option<&[u8]>,
        now_ms: u64,
    ) -> Result<String, TokenError> {
        check_stage(stage, &work)?;
        let exp = (now_ms / 1000)
            .checked_add(CHALLENGE_TTL_SECS)
            .ok_or(TokenError::Invalid("time"))?;
        let wire = ChallengeWire {
            typ: TYP_CHALLENGE.into(),
            v: PROTO_VERSION,
            stage,
            prefix: *work.prefix(),
            bits: work.bits(),
            count: work.count(),
            iat_ms: now_ms,
            exp,
            ctx: ctx.map(<[u8]>::to_vec),
            mem: match work {
                Work::Hashcash(_) => None,
                Work::Heavy(p) => Some(p.mem_log2()),
            },
        };
        seal(&*self.key(DOMAIN_CHALLENGE)?, &wire)
    }

    /// Verify the signature, then the type and expiry. A challenge is valid up to but
    /// not including `exp`.
    pub fn open_challenge(&self, token: &str, now_ms: u64) -> Result<Challenge, TokenError> {
        let w: ChallengeWire = unseal(&*self.key(DOMAIN_CHALLENGE)?, token)?;
        if w.typ != TYP_CHALLENGE {
            return Err(TokenError::WrongType);
        }
        if w.v != PROTO_VERSION {
            return Err(TokenError::UnsupportedVersion);
        }
        if now_ms / 1000 >= w.exp {
            return Err(TokenError::Expired);
        }
        if w.ctx.as_ref().is_some_and(|c| c.len() > MAX_CTX_LEN) {
            return Err(TokenError::Invalid("ctx"));
        }
        let work = match w.mem {
            None => Work::Hashcash(Puzzle::new(w.prefix, w.bits, w.count)?),
            Some(m) => Work::Heavy(HeavyPuzzle::new(w.prefix, w.bits, w.count, m)?),
        };
        check_stage(w.stage, &work)?;
        Ok(Challenge {
            stage: w.stage,
            work,
            iat_ms: w.iat_ms,
            exp: w.exp,
            ctx: w.ctx,
        })
    }

    /// Check an answer. The challenge is opened, the proof of work verified, and only
    /// then is `SHA256(token)` recorded until the challenge expires. A wrong answer
    /// stores nothing, so it cannot burn the challenge or grow the record; a second
    /// correct answer to the same challenge is [`TokenError::Replayed`].
    pub fn redeem(
        &self,
        token: &str,
        signals_hash: [u8; 32],
        nonces: &[u64],
        now_ms: u64,
    ) -> Result<Redeemed, TokenError> {
        let c = self.open_challenge(token, now_ms)?;
        c.work.verify(signals_hash, nonces)?;
        let key: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        if !self.storage.insert_if_absent(key, c.exp, now_ms / 1000)? {
            return Err(TokenError::Replayed);
        }
        Ok(Redeemed {
            stage: c.stage,
            bits: c.work.bits(),
            count: c.work.count(),
            work: c.work,
            iat_ms: c.iat_ms,
            exp: c.exp,
            ctx: c.ctx,
        })
    }

    /// Issue a pass note: a score band, the times and two keyed hashes that bind it to the
    /// client it was issued to (hardware class and network, see [`TokenService::hw_class_hash`] and
    /// [`TokenService::asn_hash`]). `ttl_secs` must be in `1..=`[`MAX_PASS_TTL_SECS`] and `band` at
    /// most [`MAX_BAND`].
    pub fn issue_pass(
        &self,
        band: u8,
        hw_class_hash: [u8; 16],
        asn_hash: [u8; 16],
        ttl_secs: u64,
        now_unix: u64,
    ) -> Result<String, TokenError> {
        self.issue_note_of(
            (TYP_PASS, DOMAIN_PASS),
            band,
            hw_class_hash,
            asn_hash,
            ttl_secs,
            now_unix,
        )
    }

    /// Issue the token a redirect gate is handed: the same fields as a pass note under its own
    /// type and key, so it is never accepted as one.
    pub fn issue_gate(
        &self,
        band: u8,
        hw_class_hash: [u8; 16],
        asn_hash: [u8; 16],
        ttl_secs: u64,
        now_unix: u64,
    ) -> Result<String, TokenError> {
        self.issue_note_of(
            (TYP_GATE, DOMAIN_GATE),
            band,
            hw_class_hash,
            asn_hash,
            ttl_secs,
            now_unix,
        )
    }

    fn issue_note_of(
        &self,
        (typ, domain): (&str, &[u8]),
        band: u8,
        hw_class_hash: [u8; 16],
        asn_hash: [u8; 16],
        ttl_secs: u64,
        now_unix: u64,
    ) -> Result<String, TokenError> {
        if band > MAX_BAND {
            return Err(TokenError::Invalid("band"));
        }
        if ttl_secs == 0 || ttl_secs > MAX_PASS_TTL_SECS {
            return Err(TokenError::Invalid("ttl"));
        }
        let exp = now_unix
            .checked_add(ttl_secs)
            .ok_or(TokenError::Invalid("time"))?;
        let wire = PassWire {
            typ: typ.into(),
            v: PROTO_VERSION,
            band,
            iat: now_unix,
            exp,
            hw: hw_class_hash,
            asn: asn_hash,
        };
        seal(&*self.key(domain)?, &wire)
    }

    /// Verify a pass note's signature, type and expiry (valid up to but not including `exp`).
    pub fn verify_pass(&self, note: &str, now_unix: u64) -> Result<Pass, TokenError> {
        self.verify_note_of((TYP_PASS, DOMAIN_PASS), note, now_unix)
    }

    /// [`TokenService::verify_pass`] for a gate token ([`TokenService::issue_gate`]).
    pub fn verify_gate(&self, token: &str, now_unix: u64) -> Result<Pass, TokenError> {
        self.verify_note_of((TYP_GATE, DOMAIN_GATE), token, now_unix)
    }

    fn verify_note_of(
        &self,
        (typ, domain): (&str, &[u8]),
        note: &str,
        now_unix: u64,
    ) -> Result<Pass, TokenError> {
        let w: PassWire = unseal(&*self.key(domain)?, note)?;
        if w.typ != typ {
            return Err(TokenError::WrongType);
        }
        if w.v != PROTO_VERSION {
            return Err(TokenError::UnsupportedVersion);
        }
        if now_unix >= w.exp {
            return Err(TokenError::Expired);
        }
        if w.band > MAX_BAND {
            return Err(TokenError::Invalid("band"));
        }
        Ok(Pass {
            band: w.band,
            iat: w.iat,
            exp: w.exp,
            hw: w.hw,
            asn: w.asn,
        })
    }

    /// Count one use of a verified pass note against `max_uses`. `note` must be the string `pass`
    /// was verified from; the count is kept under its hash until the note expires. `true` while the
    /// note has uses left (this one included), `false` once the budget is spent.
    pub fn spend_pass(
        &self,
        note: &str,
        pass: &Pass,
        max_uses: u32,
        now_unix: u64,
    ) -> Result<bool, TokenError> {
        let key: [u8; 32] = Sha256::digest(note.as_bytes()).into();
        Ok(self.storage.count_use(key, max_uses, pass.exp, now_unix)?)
    }

    /// Issue a response token. Claims too large for the token format are
    /// [`TokenError::TooLong`].
    pub fn issue_response(&self, claims: &ResponseClaims) -> Result<String, TokenError> {
        let wire = ResponseWire {
            typ: TYP_RESPONSE.into(),
            v: PROTO_VERSION,
            claims,
        };
        seal(&*self.key(DOMAIN_RESPONSE)?, &wire)
    }

    /// Verify a response token's signature and type. Expiry
    /// ([`ResponseClaims::expired`]) and single use ([`TokenService::spend_response`])
    /// are the caller's checks, so that it can still name the run of a spent or stale token.
    pub fn open_response(&self, token: &str) -> Result<ResponseClaims, TokenError> {
        let w: ResponseWire<ResponseClaims> = unseal(&*self.key(DOMAIN_RESPONSE)?, token)?;
        if w.typ != TYP_RESPONSE {
            return Err(TokenError::WrongType);
        }
        if w.v != PROTO_VERSION {
            return Err(TokenError::UnsupportedVersion);
        }
        Ok(w.claims)
    }

    /// Redeem an opened, unexpired response token: `true` the first time, `false` after that.
    /// `token` must be the string `claims` was opened from.
    pub fn spend_response(
        &self,
        token: &str,
        claims: &ResponseClaims,
        now_ms: u64,
    ) -> Result<bool, TokenError> {
        let key: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        // Kept past the last second in which the token is still unexpired.
        let until = claims.iat_ms.saturating_add(RESPONSE_TTL_MS) / 1000 + 1;
        Ok(self.storage.insert_if_absent(key, until, now_ms / 1000)?)
    }

    /// Hash coarse hardware features to 16 bytes, keyed by this deployment's secret so
    /// the hash means nothing elsewhere. Stable until the secret is rotated.
    pub fn hw_class_hash(&self, features: &[u8]) -> Result<[u8; 16], TokenError> {
        let mac = hmac(&*self.key(DOMAIN_HW)?, features);
        let mut out = [0u8; 16];
        out.copy_from_slice(&mac[..16]);
        Ok(out)
    }

    /// Keyed hash of a client's ASN (`None` hashes as 0), the network half of a pass note's
    /// binding. Stable until the secret is rotated.
    pub fn asn_hash(&self, asn: Option<u32>) -> Result<[u8; 16], TokenError> {
        let mac = hmac(&*self.key(DOMAIN_ASN)?, &asn.unwrap_or(0).to_be_bytes());
        let mut out = [0u8; 16];
        out.copy_from_slice(&mac[..16]);
        Ok(out)
    }

    /// Sign a widget frame stamp: when the frame was served, to which network and to which
    /// address (kept only as a keyed hash).
    pub fn issue_stamp(
        &self,
        iat_ms: u64,
        ip: Option<&str>,
        asn: Option<u32>,
    ) -> Result<String, TokenError> {
        let wire = StampWire {
            typ: TYP_STAMP.into(),
            v: PROTO_VERSION,
            iat_ms,
            ip: ip.map(|ip| self.stamp_ip(ip)).transpose()?,
            asn,
        };
        seal(&*self.key(DOMAIN_STAMP)?, &wire)
    }

    /// Verify a frame stamp and compare it with the request that presents it. Stamps are not
    /// single use and never expire: the caller judges the age.
    pub fn open_stamp(
        &self,
        token: &str,
        now_ms: u64,
        ip: Option<&str>,
        asn: Option<u32>,
    ) -> Result<Stamp, TokenError> {
        let w: StampWire = unseal(&*self.key(DOMAIN_STAMP)?, token)?;
        if w.typ != TYP_STAMP {
            return Err(TokenError::WrongType);
        }
        if w.v != PROTO_VERSION {
            return Err(TokenError::UnsupportedVersion);
        }
        let ip = ip.map(|ip| self.stamp_ip(ip)).transpose()?;
        Ok(Stamp {
            age_ms: now_ms.saturating_sub(w.iat_ms),
            same_ip: w.ip.zip(ip).map(|(a, b)| a == b),
            same_asn: w.asn.zip(asn).map(|(a, b)| a == b),
        })
    }

    fn stamp_ip(&self, ip: &str) -> Result<[u8; 16], TokenError> {
        let mac = hmac(&*self.key(DOMAIN_STAMP_IP)?, ip.as_bytes());
        let mut out = [0u8; 16];
        out.copy_from_slice(&mac[..16]);
        Ok(out)
    }

    /// The first 8 bytes of a keyed MAC over `data` under a subkey of its own (development labels).
    pub fn label_mac(&self, data: &[u8]) -> Result<[u8; 8], TokenError> {
        let key = match &self.label_secret {
            Some(secret) => subkey(secret, DOMAIN_LABEL),
            None => self.key(DOMAIN_LABEL)?,
        };
        let mac = hmac(&key, data);
        let mut out = [0u8; 8];
        out.copy_from_slice(&mac[..8]);
        Ok(out)
    }

    /// Whether `mac` is [`TokenService::label_mac`] of `data`, compared in constant time.
    pub fn label_mac_ok(&self, data: &[u8], mac: &[u8]) -> Result<bool, TokenError> {
        Ok(bool::from(self.label_mac(data)?.ct_eq(mac)))
    }
}

fn random_prefix() -> Result<[u8; 16], TokenError> {
    let mut prefix = [0u8; 16];
    getrandom::fill(&mut prefix).map_err(|_| TokenError::Rng)?;
    Ok(prefix)
}

/// A challenge is a stage-3 challenge if and only if its work is the heavy puzzle.
fn check_stage(stage: Stage, work: &Work) -> Result<(), TokenError> {
    if (stage == Stage::Heavy) == matches!(work, Work::Heavy(_)) {
        Ok(())
    } else {
        Err(TokenError::Invalid("stage"))
    }
}

fn hmac(key: &[u8; 32], data: &[u8]) -> [u8; 32] {
    // A 32-byte key is always a valid HMAC key length.
    let mut m = HmacSha256::new_from_slice(key).expect("HMAC accepts any key length");
    m.update(data);
    m.finalize().into_bytes().into()
}

fn subkey(secret: &Secret, domain: &[u8]) -> Zeroizing<[u8; 32]> {
    Zeroizing::new(hmac(secret.as_bytes(), domain))
}

fn seal<T: Serialize>(key: &[u8; 32], payload: &T) -> Result<String, TokenError> {
    let bytes = encode(payload).map_err(|_| TokenError::Malformed)?;
    if bytes.len() > MAX_PAYLOAD_LEN {
        return Err(TokenError::TooLong);
    }
    let mac = hmac(key, &bytes);
    Ok(format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(&bytes),
        URL_SAFE_NO_PAD.encode(mac)
    ))
}

/// Check length, format and MAC (in that order, MAC compared in constant time) before
/// the payload is decoded.
fn unseal<T: DeserializeOwned>(key: &[u8; 32], token: &str) -> Result<T, TokenError> {
    if token.len() > MAX_TOKEN_LEN {
        return Err(TokenError::TooLong);
    }
    let (p, m) = token.split_once('.').ok_or(TokenError::Malformed)?;
    if m.contains('.') {
        return Err(TokenError::Malformed);
    }
    // The decoder rejects non-canonical base64, so each token has exactly one string
    // form; the replay record is keyed on that string.
    let payload = URL_SAFE_NO_PAD
        .decode(p)
        .map_err(|_| TokenError::Malformed)?;
    let mac = URL_SAFE_NO_PAD
        .decode(m)
        .map_err(|_| TokenError::Malformed)?;
    if !bool::from(hmac(key, &payload).ct_eq(&mac)) {
        return Err(TokenError::BadSignature);
    }
    decode(&payload, MAX_PAYLOAD_LEN).map_err(|_| TokenError::Malformed)
}
