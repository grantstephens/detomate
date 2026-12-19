//! Multi-solution SHA-256 hash-cash used as the stage-2 puzzle.
//!
//! The client must find `count` distinct nonces, in strictly increasing order, such
//! that `SHA256(prefix || signals_hash || nonce_le)` has at least `bits` leading zero
//! bits. Asking for several smaller solutions instead of one large one narrows the
//! spread of the solve time, so `elapsed - rtt` is a usable hash-rate measurement.
//! `signals_hash` binds a solution to the signals the client reported with it.
//!
//! The stage-3 puzzle ([`HeavyPuzzle`], `sha256-romix`) has the same shape but each
//! nonce costs a memory-hard evaluation; [`Work`] is either kind.
//!
//! No clock, threads or OS access: this crate also builds for `wasm32-unknown-unknown`.

use sha2::{Digest, Sha256};

/// Hardest puzzle accepted (leading zero bits per solution).
pub const MAX_BITS: u8 = 28;
/// Most solutions one puzzle may ask for.
pub const MAX_COUNT: u8 = 32;

/// Smallest heavy memory size: `2^10` blocks of 32 bytes (32 KiB).
pub const HEAVY_MIN_MEM_LOG2: u8 = 10;
/// Largest heavy memory size: `2^20` blocks of 32 bytes (32 MiB).
pub const HEAVY_MAX_MEM_LOG2: u8 = 20;
/// Hardest heavy puzzle accepted (leading zero bits per solution).
pub const HEAVY_MAX_BITS: u8 = 12;
/// Most solutions one heavy puzzle may ask for.
pub const HEAVY_MAX_COUNT: u8 = 8;

/// Score at or below which the easiest difficulty is used.
pub const SCORE_LOW: f64 = 0.3;
/// Score at or above which the hardest difficulty is used.
pub const SCORE_HIGH: f64 = 0.9;

/// Why a puzzle could not be built or a solution was refused.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PowError {
    /// `bits` is above [`MAX_BITS`].
    #[error("bits {0} above the limit of {MAX_BITS}")]
    BitsTooHigh(u8),
    /// `count` is outside `1..=`[`MAX_COUNT`].
    #[error("count {0} outside 1..={MAX_COUNT}")]
    CountOutOfRange(u8),
    /// The answer has the wrong number of nonces.
    #[error("expected {expected} nonces, got {got}")]
    WrongCount { expected: usize, got: usize },
    /// Nonces repeat or are not strictly increasing.
    #[error("nonce {0} is not greater than the one before it")]
    NotIncreasing(usize),
    /// A nonce does not reach the required number of leading zero bits.
    #[error("nonce {0} does not meet the difficulty")]
    TooFewBits(usize),
    /// Heavy `bits` is above [`HEAVY_MAX_BITS`].
    #[error("heavy bits {0} above the limit of {HEAVY_MAX_BITS}")]
    HeavyBitsTooHigh(u8),
    /// Heavy `count` is outside `1..=`[`HEAVY_MAX_COUNT`].
    #[error("heavy count {0} outside 1..={HEAVY_MAX_COUNT}")]
    HeavyCountOutOfRange(u8),
    /// `mem_log2` is outside [`HEAVY_MIN_MEM_LOG2`]`..=`[`HEAVY_MAX_MEM_LOG2`].
    #[error("mem_log2 {0} outside {HEAVY_MIN_MEM_LOG2}..={HEAVY_MAX_MEM_LOG2}")]
    MemOutOfRange(u8),
}

/// A hash-cash puzzle. Fields are validated on construction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Puzzle {
    prefix: [u8; 16],
    bits: u8,
    count: u8,
}

impl Puzzle {
    /// Build a puzzle, enforcing `bits <= 28` and `count` in `1..=32`.
    pub fn new(prefix: [u8; 16], bits: u8, count: u8) -> Result<Self, PowError> {
        if bits > MAX_BITS {
            return Err(PowError::BitsTooHigh(bits));
        }
        if !(1..=MAX_COUNT).contains(&count) {
            return Err(PowError::CountOutOfRange(count));
        }
        Ok(Self {
            prefix,
            bits,
            count,
        })
    }

    /// The random per-challenge prefix.
    pub fn prefix(&self) -> &[u8; 16] {
        &self.prefix
    }

    /// Required leading zero bits per solution.
    pub fn bits(&self) -> u8 {
        self.bits
    }

    /// Number of solutions required.
    pub fn count(&self) -> u8 {
        self.count
    }

    fn base(&self, signals_hash: &[u8; 32]) -> Sha256 {
        let mut h = Sha256::new();
        h.update(self.prefix);
        h.update(signals_hash);
        h
    }

    fn meets(&self, base: &Sha256, nonce: u64) -> bool {
        let mut h = base.clone();
        h.update(nonce.to_le_bytes());
        let digest: [u8; 32] = h.finalize().into();
        leading_zero_bits(&digest) >= u32::from(self.bits)
    }
}

/// The answer-shape checks shared by both puzzles, then `meets` on each nonce in order,
/// stopping at the first bad one.
fn check_nonces(
    count: u8,
    nonces: &[u64],
    mut meets: impl FnMut(u64) -> bool,
) -> Result<(), PowError> {
    let expected = usize::from(count);
    if nonces.len() != expected {
        return Err(PowError::WrongCount {
            expected,
            got: nonces.len(),
        });
    }
    if let Some(i) = nonces.windows(2).position(|w| w[1] <= w[0]) {
        return Err(PowError::NotIncreasing(i + 1));
    }
    match nonces.iter().position(|&n| !meets(n)) {
        Some(i) => Err(PowError::TooFewBits(i)),
        None => Ok(()),
    }
}

fn leading_zero_bits(digest: &[u8; 32]) -> u32 {
    let mut n = 0;
    for &b in digest {
        if b == 0 {
            n += 8;
        } else {
            return n + b.leading_zeros();
        }
    }
    n
}

/// Find the first `count` nonces (counting up from 0) that meet the difficulty.
pub fn solve(puzzle: &Puzzle, signals_hash: [u8; 32]) -> Vec<u64> {
    let base = puzzle.base(&signals_hash);
    let mut out = Vec::with_capacity(usize::from(puzzle.count));
    let mut nonce = 0u64;
    while out.len() < usize::from(puzzle.count) {
        if puzzle.meets(&base, nonce) {
            out.push(nonce);
        }
        nonce += 1;
    }
    out
}

/// Check an answer in O(count): right length, strictly increasing, every hash meets `bits`.
pub fn verify(puzzle: &Puzzle, signals_hash: [u8; 32], nonces: &[u64]) -> Result<(), PowError> {
    let base = puzzle.base(&signals_hash);
    check_nonces(puzzle.count, nonces, |n| puzzle.meets(&base, n))
}

/// Range of difficulties a stage may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DifficultyRange {
    /// Bits used at or below score [`SCORE_LOW`].
    pub min_bits: u8,
    /// Bits used at or above score [`SCORE_HIGH`].
    pub max_bits: u8,
}

impl DifficultyRange {
    /// Stage-2 defaults: 12 to 20 bits.
    pub const STAGE2: Self = Self {
        min_bits: 12,
        max_bits: 20,
    };
}

impl Default for DifficultyRange {
    fn default() -> Self {
        Self::STAGE2
    }
}

/// Stage-2 solution count.
pub const STAGE2_COUNT: u8 = 8;

/// Bits for an automation score: linear between the range ends over
/// [`SCORE_LOW`]..=[`SCORE_HIGH`], clamped outside, never above [`MAX_BITS`].
/// A NaN score gets the minimum. Monotone non-decreasing in `auto_score`.
pub fn difficulty(auto_score: f64, range: DifficultyRange) -> u8 {
    let lo = range.min_bits.min(MAX_BITS);
    let hi = range.max_bits.min(MAX_BITS).max(lo);
    let t = ((auto_score - SCORE_LOW) / (SCORE_HIGH - SCORE_LOW)).clamp(0.0, 1.0);
    let t = if t.is_nan() { 0.0 } else { t };
    let bits = f64::from(lo) + t * f64::from(hi - lo);
    (bits.round() as u8).clamp(lo, hi)
}

/// Expected number of hashes a client needs: `count * 2^bits`.
pub fn expected_hashes(puzzle: &Puzzle) -> f64 {
    f64::from(puzzle.count) * f64::from(puzzle.bits).exp2()
}

/// A memory-hard puzzle (`sha256-romix`): `m = 2^mem_log2` blocks of 32 bytes are filled
/// by a hash chain seeded from `prefix || signals_hash || nonce`, then read back in a
/// data-dependent order. Fields are validated on construction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeavyPuzzle {
    prefix: [u8; 16],
    bits: u8,
    count: u8,
    mem_log2: u8,
}

impl HeavyPuzzle {
    /// Build a puzzle, enforcing `bits <= 12`, `count` in `1..=8` and `mem_log2` in `10..=20`.
    pub fn new(prefix: [u8; 16], bits: u8, count: u8, mem_log2: u8) -> Result<Self, PowError> {
        if bits > HEAVY_MAX_BITS {
            return Err(PowError::HeavyBitsTooHigh(bits));
        }
        if !(1..=HEAVY_MAX_COUNT).contains(&count) {
            return Err(PowError::HeavyCountOutOfRange(count));
        }
        if !(HEAVY_MIN_MEM_LOG2..=HEAVY_MAX_MEM_LOG2).contains(&mem_log2) {
            return Err(PowError::MemOutOfRange(mem_log2));
        }
        Ok(Self {
            prefix,
            bits,
            count,
            mem_log2,
        })
    }

    /// The random per-challenge prefix.
    pub fn prefix(&self) -> &[u8; 16] {
        &self.prefix
    }

    /// Required leading zero bits per solution.
    pub fn bits(&self) -> u8 {
        self.bits
    }

    /// Number of solutions required.
    pub fn count(&self) -> u8 {
        self.count
    }

    /// Memory size: `2^mem_log2` blocks of 32 bytes.
    pub fn mem_log2(&self) -> u8 {
        self.mem_log2
    }

    fn blocks(&self) -> usize {
        1usize << self.mem_log2
    }

    /// `2m`, as a float.
    fn compressions_per_eval(&self) -> f64 {
        f64::from(self.mem_log2).exp2() * 2.0
    }

    /// Run one evaluation in `v`, which is fully overwritten (and so reusable).
    fn eval(&self, v: &mut Vec<[u8; 32]>, signals_hash: &[u8; 32], nonce: u64) -> [u8; 32] {
        let m = self.blocks();
        v.clear();
        v.reserve_exact(m);
        let mut seed = Sha256::new();
        seed.update(self.prefix);
        seed.update(signals_hash);
        seed.update(nonce.to_le_bytes());
        let mut x: [u8; 32] = seed.finalize().into();
        v.push(x);
        for _ in 1..m {
            x = Sha256::digest(x).into();
            v.push(x);
        }
        let mask = (m - 1) as u32;
        for _ in 0..m {
            let j = (u32::from_le_bytes([x[0], x[1], x[2], x[3]]) & mask) as usize;
            let mut t = x;
            for (a, b) in t.iter_mut().zip(&v[j]) {
                *a ^= b;
            }
            x = Sha256::digest(t).into();
        }
        x
    }

    fn meets(&self, v: &mut Vec<[u8; 32]>, signals_hash: &[u8; 32], nonce: u64) -> bool {
        leading_zero_bits(&self.eval(v, signals_hash, nonce)) >= u32::from(self.bits)
    }
}

/// One evaluation of the heavy puzzle: `2m` SHA-256 compressions and `32 * m` bytes of memory.
pub fn heavy_hash(p: &HeavyPuzzle, signals_hash: &[u8; 32], nonce: u64) -> [u8; 32] {
    p.eval(&mut Vec::new(), signals_hash, nonce)
}

/// Find the first `count` nonces (counting up from 0) that meet the difficulty.
pub fn solve_heavy(p: &HeavyPuzzle, signals_hash: [u8; 32]) -> Vec<u64> {
    let mut v = Vec::new();
    let mut out = Vec::with_capacity(usize::from(p.count));
    let mut nonce = 0u64;
    while out.len() < usize::from(p.count) {
        if p.meets(&mut v, &signals_hash, nonce) {
            out.push(nonce);
        }
        nonce += 1;
    }
    out
}

/// Check an answer with the same rules and errors as [`verify`]. At most `count`
/// evaluations are run: the first bad nonce ends the check.
pub fn verify_heavy(
    p: &HeavyPuzzle,
    signals_hash: [u8; 32],
    nonces: &[u64],
) -> Result<(), PowError> {
    let mut v = Vec::new();
    check_nonces(p.count, nonces, |n| p.meets(&mut v, &signals_hash, n))
}

/// SHA-256 compressions a solver scanning from 0 spent: `(last_nonce + 1) * 2m`.
/// `None` for an empty slice.
pub fn heavy_hashes(p: &HeavyPuzzle, nonces: &[u64]) -> Option<f64> {
    let last = *nonces.last()?;
    Some((last as f64 + 1.0) * p.compressions_per_eval())
}

/// Range of difficulties the heavy stage may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeavyRange {
    /// Fewest bits ever asked for.
    pub min_bits: u8,
    /// Most bits ever asked for.
    pub max_bits: u8,
}

impl Default for HeavyRange {
    fn default() -> Self {
        Self {
            min_bits: 1,
            max_bits: 10,
        }
    }
}

/// Bits that make a solver at `hps` SHA-256 compressions per second spend about
/// `target_ms`: `count * 2^bits` evaluations of `2m` compressions each, `bits` rounded
/// to the nearest log2 and clamped to `range` (and to [`HEAVY_MAX_BITS`]). NaN, zero or
/// negative `hps` get `range.min_bits`. Monotone non-decreasing in `hps`.
pub fn heavy_difficulty(
    hps: f64,
    target_ms: u64,
    mem_log2: u8,
    count: u8,
    range: HeavyRange,
) -> u8 {
    let lo = range.min_bits.min(HEAVY_MAX_BITS);
    let hi = range.max_bits.min(HEAVY_MAX_BITS).max(lo);
    if hps.is_nan() || hps <= 0.0 {
        return lo;
    }
    let work = hps * (target_ms as f64 / 1000.0);
    let per_solution = f64::from(count.max(1)) * (f64::from(mem_log2).exp2() * 2.0);
    let bits = (work / per_solution).log2().round();
    // NaN (0 * inf) and -inf fall through to `lo`; +inf to `hi`.
    if bits.is_nan() {
        return lo;
    }
    bits.clamp(f64::from(lo), f64::from(hi)) as u8
}

/// The puzzle behind a challenge: stage-2 hash-cash or the stage-3 heavy puzzle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Work {
    /// Stage-2 hash-cash.
    Hashcash(Puzzle),
    /// Stage-3 memory-hard puzzle.
    Heavy(HeavyPuzzle),
}

impl Work {
    /// The random per-challenge prefix.
    pub fn prefix(&self) -> &[u8; 16] {
        match self {
            Self::Hashcash(p) => p.prefix(),
            Self::Heavy(p) => p.prefix(),
        }
    }

    /// Required leading zero bits per solution.
    pub fn bits(&self) -> u8 {
        match self {
            Self::Hashcash(p) => p.bits(),
            Self::Heavy(p) => p.bits(),
        }
    }

    /// Number of solutions required.
    pub fn count(&self) -> u8 {
        match self {
            Self::Hashcash(p) => p.count(),
            Self::Heavy(p) => p.count(),
        }
    }

    /// Check an answer with [`verify`] or [`verify_heavy`].
    pub fn verify(&self, signals_hash: [u8; 32], nonces: &[u64]) -> Result<(), PowError> {
        match self {
            Self::Hashcash(p) => verify(p, signals_hash, nonces),
            Self::Heavy(p) => verify_heavy(p, signals_hash, nonces),
        }
    }

    /// Hashes a solver scanning from 0 did to reach `nonces`: `last_nonce + 1` for
    /// hash-cash, [`heavy_hashes`] for the heavy puzzle. `None` for an empty slice.
    pub fn hashes(&self, nonces: &[u64]) -> Option<f64> {
        match self {
            Self::Hashcash(_) => nonces.last().map(|&n| n as f64 + 1.0),
            Self::Heavy(p) => heavy_hashes(p, nonces),
        }
    }

    /// Expected hashes to solve: `count * 2^bits` for hash-cash, times `2m` for heavy.
    pub fn expected_hashes(&self) -> f64 {
        match self {
            Self::Hashcash(p) => expected_hashes(p),
            Self::Heavy(p) => {
                f64::from(p.count) * f64::from(p.bits).exp2() * p.compressions_per_eval()
            }
        }
    }
}

/// Hashes per second: the work a solver scanning from 0 did to reach `nonces`
/// ([`Work::hashes`], not the luck-dependent [`Work::expected_hashes`]) over the client's total
/// solve time minus the network round trip. `None` for an empty `nonces`, or when no time is left
/// after removing `rtt_ms` (or the inputs are not finite).
pub fn hash_rate(work: &Work, nonces: &[u64], elapsed_ms: f64, rtt_ms: f64) -> Option<f64> {
    let compute_ms = elapsed_ms - if rtt_ms < 0.0 { 0.0 } else { rtt_ms };
    if !compute_ms.is_finite() || compute_ms <= 0.0 {
        return None;
    }
    let rate = work.hashes(nonces)? / (compute_ms / 1000.0);
    (rate.is_finite() && rate > 0.0).then_some(rate)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PREFIX: [u8; 16] = *b"0123456789abcdef";
    const SIG: [u8; 32] = [7; 32];

    fn puzzle(bits: u8, count: u8) -> Puzzle {
        Puzzle::new(PREFIX, bits, count).unwrap()
    }

    #[test]
    fn solve_then_verify() {
        let p = puzzle(8, 4);
        let n = solve(&p, SIG);
        assert_eq!(n.len(), 4);
        assert_eq!(verify(&p, SIG, &n), Ok(()));
    }

    #[test]
    fn solution_is_bound_to_signals() {
        let p = puzzle(8, 4);
        let n = solve(&p, SIG);
        let mut other = SIG;
        other[31] ^= 1;
        assert!(verify(&p, other, &n).is_err());
    }

    #[test]
    fn solution_is_bound_to_prefix() {
        let n = solve(&puzzle(8, 4), SIG);
        let other = Puzzle::new([9; 16], 8, 4).unwrap();
        assert!(verify(&other, SIG, &n).is_err());
    }

    #[test]
    fn duplicates_and_descending_rejected() {
        let p = puzzle(8, 4);
        let n = solve(&p, SIG);
        let mut dup = n.clone();
        dup[1] = dup[0];
        assert_eq!(verify(&p, SIG, &dup), Err(PowError::NotIncreasing(1)));
        let mut desc = n.clone();
        desc.swap(2, 3);
        assert_eq!(verify(&p, SIG, &desc), Err(PowError::NotIncreasing(3)));
        // One valid nonce repeated count times must not count as count solutions.
        assert!(verify(&p, SIG, &[n[0]; 4]).is_err());
    }

    #[test]
    fn wrong_count_rejected() {
        let p = puzzle(8, 4);
        let n = solve(&p, SIG);
        assert_eq!(
            verify(&p, SIG, &n[..3]),
            Err(PowError::WrongCount {
                expected: 4,
                got: 3
            })
        );
        let mut more = n.clone();
        more.push(n[3] + 1);
        assert_eq!(
            verify(&p, SIG, &more),
            Err(PowError::WrongCount {
                expected: 4,
                got: 5
            })
        );
        assert!(verify(&p, SIG, &[]).is_err());
    }

    #[test]
    fn insufficient_bits_rejected() {
        let easy = puzzle(4, 4);
        let n = solve(&easy, SIG);
        // Solutions to a 4-bit puzzle are almost surely not all 20-bit solutions.
        let hard = puzzle(20, 4);
        assert!(matches!(
            verify(&hard, SIG, &n),
            Err(PowError::TooFewBits(_))
        ));
    }

    #[test]
    fn limits_enforced_on_construction() {
        assert!(Puzzle::new(PREFIX, MAX_BITS, MAX_COUNT).is_ok());
        assert_eq!(
            Puzzle::new(PREFIX, MAX_BITS + 1, 1),
            Err(PowError::BitsTooHigh(MAX_BITS + 1))
        );
        assert_eq!(Puzzle::new(PREFIX, 8, 0), Err(PowError::CountOutOfRange(0)));
        assert_eq!(
            Puzzle::new(PREFIX, 8, MAX_COUNT + 1),
            Err(PowError::CountOutOfRange(33))
        );
    }

    #[test]
    fn zero_bits_accepts_any_increasing_nonces() {
        let p = puzzle(0, 3);
        assert_eq!(solve(&p, SIG), vec![0, 1, 2]);
        assert_eq!(verify(&p, SIG, &[5, 9, 10]), Ok(()));
    }

    #[test]
    fn difficulty_monotone_and_clamped() {
        let r = DifficultyRange::default();
        assert_eq!(difficulty(-5.0, r), 12);
        assert_eq!(difficulty(0.3, r), 12);
        assert_eq!(difficulty(0.6, r), 16);
        assert_eq!(difficulty(0.9, r), 20);
        assert_eq!(difficulty(7.0, r), 20);
        assert_eq!(difficulty(f64::NAN, r), 12);
        let mut prev = 0;
        for i in 0..=1000 {
            let d = difficulty(f64::from(i) / 1000.0, r);
            assert!(d >= prev && (12..=20).contains(&d));
            prev = d;
        }
    }

    #[test]
    fn difficulty_never_exceeds_limit() {
        let r = DifficultyRange {
            min_bits: 40,
            max_bits: 60,
        };
        assert_eq!(difficulty(1.0, r), MAX_BITS);
        let inverted = DifficultyRange {
            min_bits: 20,
            max_bits: 10,
        };
        assert_eq!(difficulty(0.0, inverted), 20);
        assert_eq!(difficulty(1.0, inverted), 20);
    }

    // The contract's pseudocode, written out straight-line and sharing nothing with
    // `HeavyPuzzle::eval`.
    fn reference_eval(prefix: &[u8; 16], signals: &[u8; 32], nonce: u64, mem_log2: u8) -> [u8; 32] {
        let m = 1usize << mem_log2;
        let mut input = prefix.to_vec();
        input.extend_from_slice(signals);
        input.extend_from_slice(&nonce.to_le_bytes());
        let mut v: Vec<Vec<u8>> = vec![Sha256::digest(&input).to_vec()];
        for i in 1..m {
            let prev = v[i - 1].clone();
            v.push(Sha256::digest(&prev).to_vec());
        }
        let mut x = v[m - 1].clone();
        for _ in 0..m {
            let j = (u32::from(x[0])
                | u32::from(x[1]) << 8
                | u32::from(x[2]) << 16
                | u32::from(x[3]) << 24) as usize
                & (m - 1);
            let mixed: Vec<u8> = (0..32).map(|k| x[k] ^ v[j][k]).collect();
            x = Sha256::digest(&mixed).to_vec();
        }
        x.try_into().unwrap()
    }

    fn reference_zero_bits(d: &[u8]) -> u32 {
        let mut n = 0;
        for byte in d {
            for bit in (0..8).rev() {
                if byte >> bit & 1 == 1 {
                    return n;
                }
                n += 1;
            }
        }
        n
    }

    fn heavy(bits: u8, count: u8, mem_log2: u8) -> HeavyPuzzle {
        HeavyPuzzle::new(PREFIX, bits, count, mem_log2).unwrap()
    }

    const ZERO: [u8; 32] = [0; 32];

    fn fixture_path() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../conformance/pow/heavy.json")
    }

    /// `DETOMATE_BLESS=1 cargo test -p detomate-pow` rewrites the fixture from this
    /// implementation; the checks below then pin it against the reference.
    fn bless() {
        let p = heavy(3, 4, 10);
        let nonces = solve_heavy(&p, ZERO);
        let last = *nonces.last().unwrap();
        let hashes: Vec<String> = nonces
            .iter()
            .map(|&n| hex::encode(heavy_hash(&p, &ZERO, n)))
            .collect();
        let scan: Vec<String> = (0..=last)
            .map(|n| hex::encode(heavy_hash(&p, &ZERO, n)))
            .collect();
        let doc = serde_json::json!({
            "doc": "sha256-romix vector (docs/contracts/heavy-stage.md): scan[n] is eval(prefix, signals_hash, n) in hex for n in 0..=last nonce; nonces are the first `count` n with >= bits leading zero bits; hashes[i] = scan[nonces[i]].",
            "prefix_hex": hex::encode(p.prefix()),
            "signals_hash_hex": hex::encode(ZERO),
            "bits": p.bits(),
            "count": p.count(),
            "mem_log2": p.mem_log2(),
            "nonces": nonces,
            "hashes": hashes,
            "scan": scan,
        });
        let mut text = serde_json::to_string_pretty(&doc).unwrap();
        text.push('\n');
        std::fs::create_dir_all(fixture_path().parent().unwrap()).unwrap();
        std::fs::write(fixture_path(), text).unwrap();
    }

    #[test]
    fn heavy_fixture_matches_reference_and_implementation() {
        if std::env::var_os("DETOMATE_BLESS").is_some() {
            bless();
        }
        let text = std::fs::read_to_string(fixture_path()).unwrap();
        let f: serde_json::Value = serde_json::from_str(&text).unwrap();
        let unhex = |k: &str| hex::decode(f[k].as_str().unwrap()).unwrap();
        let prefix: [u8; 16] = unhex("prefix_hex").try_into().unwrap();
        let signals: [u8; 32] = unhex("signals_hash_hex").try_into().unwrap();
        assert_eq!(signals, ZERO);
        let bits = f["bits"].as_u64().unwrap() as u8;
        let count = f["count"].as_u64().unwrap() as u8;
        let mem_log2 = f["mem_log2"].as_u64().unwrap() as u8;
        let nonces: Vec<u64> = f["nonces"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_u64().unwrap())
            .collect();
        let hashes: Vec<&str> = f["hashes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| h.as_str().unwrap())
            .collect();
        let scan: Vec<&str> = f["scan"]
            .as_array()
            .unwrap()
            .iter()
            .map(|h| h.as_str().unwrap())
            .collect();
        assert_eq!(nonces.len(), usize::from(count));
        assert_eq!(scan.len() as u64, nonces.last().unwrap() + 1);

        // The reference agrees with the file, and the file's nonces are exactly the
        // first `count` solutions in the scan.
        let mut expect_solutions = Vec::new();
        for (n, want) in scan.iter().enumerate() {
            let d = reference_eval(&prefix, &signals, n as u64, mem_log2);
            assert_eq!(hex::encode(d), *want, "reference eval of nonce {n}");
            if reference_zero_bits(&d) >= u32::from(bits) {
                expect_solutions.push(n as u64);
            }
        }
        assert_eq!(expect_solutions, nonces);
        for (n, h) in nonces.iter().zip(&hashes) {
            assert_eq!(scan[*n as usize], *h);
        }

        // The crate agrees with the file.
        let p = HeavyPuzzle::new(prefix, bits, count, mem_log2).unwrap();
        for (n, want) in scan.iter().enumerate() {
            assert_eq!(hex::encode(heavy_hash(&p, &signals, n as u64)), *want);
        }
        assert_eq!(solve_heavy(&p, signals), nonces);
        assert_eq!(verify_heavy(&p, signals, &nonces), Ok(()));
    }

    #[test]
    fn heavy_limits_enforced_on_construction() {
        assert!(HeavyPuzzle::new(PREFIX, HEAVY_MAX_BITS, HEAVY_MAX_COUNT, 20).is_ok());
        assert!(HeavyPuzzle::new(PREFIX, 0, 1, HEAVY_MIN_MEM_LOG2).is_ok());
        assert_eq!(
            HeavyPuzzle::new(PREFIX, 13, 4, 12),
            Err(PowError::HeavyBitsTooHigh(13))
        );
        assert_eq!(
            HeavyPuzzle::new(PREFIX, 2, 0, 12),
            Err(PowError::HeavyCountOutOfRange(0))
        );
        assert_eq!(
            HeavyPuzzle::new(PREFIX, 2, 9, 12),
            Err(PowError::HeavyCountOutOfRange(9))
        );
        assert_eq!(
            HeavyPuzzle::new(PREFIX, 2, 4, 9),
            Err(PowError::MemOutOfRange(9))
        );
        assert_eq!(
            HeavyPuzzle::new(PREFIX, 2, 4, 21),
            Err(PowError::MemOutOfRange(21))
        );
    }

    #[test]
    fn heavy_hash_depends_on_every_input_and_ignores_scratch_state() {
        let p = heavy(0, 1, 10);
        let base = heavy_hash(&p, &ZERO, 5);
        assert_ne!(base, heavy_hash(&p, &ZERO, 6));
        let mut s = ZERO;
        s[31] = 1;
        assert_ne!(base, heavy_hash(&p, &s, 5));
        assert_ne!(
            base,
            heavy_hash(&HeavyPuzzle::new([1; 16], 0, 1, 10).unwrap(), &ZERO, 5)
        );
        assert_ne!(base, heavy_hash(&heavy(0, 1, 11), &ZERO, 5));
        // A reused buffer holding another evaluation's leftovers changes nothing.
        let mut dirty = vec![[0xAA; 32]; 5000];
        assert_eq!(p.eval(&mut dirty, &ZERO, 5), base);
        assert_eq!(p.eval(&mut dirty, &ZERO, 5), base);
        assert_eq!(base, reference_eval(&PREFIX, &ZERO, 5, 10));
    }

    #[test]
    fn heavy_solve_then_verify_across_parameters() {
        for (prefix, bits, count, sig) in [
            ([1u8; 16], 0u8, 1u8, [0u8; 32]),
            ([2; 16], 2, 3, [0; 32]),
            ([3; 16], 3, 2, [9; 32]),
            (PREFIX, 4, 2, ZERO),
        ] {
            let p = HeavyPuzzle::new(prefix, bits, count, 10).unwrap();
            let n = solve_heavy(&p, sig);
            assert_eq!(n.len(), usize::from(count));
            assert!(n.windows(2).all(|w| w[0] < w[1]));
            assert_eq!(verify_heavy(&p, sig, &n), Ok(()));
            // Exactly the first `count` solutions: everything skipped fails.
            let last = *n.last().unwrap();
            let mut v = Vec::new();
            for k in 0..=last {
                assert_eq!(p.meets(&mut v, &sig, k), n.contains(&k), "nonce {k}");
            }
            // Another binding does not accept the answer unless it is trivial.
            if bits >= 3 {
                let mut other = sig;
                other[0] ^= 1;
                assert!(verify_heavy(&p, other, &n).is_err());
            }
        }
    }

    #[test]
    fn heavy_verify_rejects_bad_shape_and_weak_nonces() {
        let p = heavy(3, 3, 10);
        let n = solve_heavy(&p, ZERO);
        assert_eq!(
            verify_heavy(&p, ZERO, &n[..2]),
            Err(PowError::WrongCount {
                expected: 3,
                got: 2
            })
        );
        let mut more = n.clone();
        more.push(n[2] + 1);
        assert_eq!(
            verify_heavy(&p, ZERO, &more),
            Err(PowError::WrongCount {
                expected: 3,
                got: 4
            })
        );
        assert!(verify_heavy(&p, ZERO, &[]).is_err());
        let mut dup = n.clone();
        dup[1] = dup[0];
        assert_eq!(
            verify_heavy(&p, ZERO, &dup),
            Err(PowError::NotIncreasing(1))
        );
        let mut desc = n.clone();
        desc.swap(1, 2);
        assert_eq!(
            verify_heavy(&p, ZERO, &desc),
            Err(PowError::NotIncreasing(2))
        );
        assert!(verify_heavy(&p, ZERO, &[n[0]; 3]).is_err());
        // Replace each nonce in turn with one that does not meet `bits`.
        let mut v = Vec::new();
        let weak = (0..)
            .find(|&k| !p.meets(&mut v, &ZERO, k) && k > 0)
            .unwrap();
        for i in 0..3 {
            let mut bad = n.clone();
            bad[i] = weak;
            bad.sort_unstable();
            let at = bad.iter().position(|&x| x == weak).unwrap();
            assert_eq!(verify_heavy(&p, ZERO, &bad), Err(PowError::TooFewBits(at)));
        }
    }

    #[test]
    fn check_nonces_stops_at_the_first_bad_nonce() {
        let mut calls = 0;
        let r = check_nonces(4, &[1, 2, 3, 4], |n| {
            calls += 1;
            n != 2
        });
        assert_eq!(r, Err(PowError::TooFewBits(1)));
        assert_eq!(calls, 2);
        // Shape errors cost no evaluations at all.
        check_nonces(4, &[1, 2, 3], |_| panic!("evaluated")).unwrap_err();
        check_nonces(2, &[2, 2], |_| panic!("evaluated")).unwrap_err();
        // A fully valid answer costs exactly `count`.
        let mut calls = 0;
        check_nonces(4, &[1, 2, 3, 4], |_| {
            calls += 1;
            true
        })
        .unwrap();
        assert_eq!(calls, 4);
    }

    #[test]
    fn heavy_hashes_is_last_nonce_plus_one_times_2m() {
        let p = heavy(2, 2, 10);
        assert_eq!(heavy_hashes(&p, &[]), None);
        assert_eq!(heavy_hashes(&p, &[0]), Some(2048.0));
        assert_eq!(heavy_hashes(&p, &[3, 9]), Some(10.0 * 2048.0));
        let big = heavy(2, 2, 20);
        assert_eq!(heavy_hashes(&big, &[0, 4]), Some(5.0 * 2_097_152.0));
        assert_eq!(Work::Heavy(p).hashes(&[3, 9]), heavy_hashes(&p, &[3, 9]));
        let h = Work::Hashcash(puzzle(8, 2));
        assert_eq!(h.hashes(&[3, 9]), Some(10.0));
        assert_eq!(h.hashes(&[]), None);
    }

    #[test]
    fn heavy_difficulty_follows_the_contract_numbers() {
        let r = HeavyRange::default();
        assert_eq!(
            r,
            HeavyRange {
                min_bits: 1,
                max_bits: 10
            }
        );
        let d = |hps| heavy_difficulty(hps, 3000, 16, 4, r);
        assert_eq!(d(50_000.0), 1);
        assert_eq!(d(300_000.0), 1);
        assert_eq!(d(3_000_000.0), 4);
        assert_eq!(d(30_000_000.0), 7);
        assert_eq!(d(1e15), 10);
    }

    #[test]
    fn heavy_difficulty_is_monotone_clamped_and_total() {
        let r = HeavyRange::default();
        for (mem, count, target) in [(10, 1, 100), (16, 4, 3000), (20, 8, 10_000)] {
            let mut prev = 0;
            let mut hps = 1.0;
            while hps < 1e18 {
                let b = heavy_difficulty(hps, target, mem, count, r);
                assert!(b >= prev && (1..=10).contains(&b), "{hps}: {b}");
                prev = b;
                hps *= 1.3;
            }
        }
        for bad in [f64::NAN, 0.0, -5.0, f64::NEG_INFINITY] {
            assert_eq!(heavy_difficulty(bad, 3000, 16, 4, r), 1);
        }
        assert_eq!(heavy_difficulty(f64::INFINITY, 3000, 16, 4, r), 10);
        assert_eq!(heavy_difficulty(1e6, 0, 16, 4, r), 1);
        assert_eq!(heavy_difficulty(1e6, u64::MAX, 16, 4, r), 10);
        // Out-of-contract inputs neither panic nor escape the clamp.
        assert!((1..=10).contains(&heavy_difficulty(1e6, 3000, 255, 0, r)));
        let wide = HeavyRange {
            min_bits: 0,
            max_bits: 99,
        };
        assert_eq!(heavy_difficulty(1e30, 3000, 10, 1, wide), HEAVY_MAX_BITS);
        assert_eq!(heavy_difficulty(1.0, 3000, 10, 1, wide), 0);
        let inverted = HeavyRange {
            min_bits: 6,
            max_bits: 2,
        };
        assert_eq!(heavy_difficulty(1.0, 3000, 16, 4, inverted), 6);
        assert_eq!(heavy_difficulty(1e12, 3000, 16, 4, inverted), 6);
    }

    #[test]
    fn work_dispatches_to_its_puzzle() {
        let hc = Work::Hashcash(puzzle(8, 4));
        let hv = Work::Heavy(heavy(3, 2, 10));
        assert_eq!((hc.bits(), hc.count(), hc.prefix()), (8, 4, &PREFIX));
        assert_eq!((hv.bits(), hv.count(), hv.prefix()), (3, 2, &PREFIX));
        assert_eq!(hc.expected_hashes(), 4.0 * 256.0);
        assert_eq!(hv.expected_hashes(), 2.0 * 8.0 * 2048.0);
        let n = solve(&puzzle(8, 4), SIG);
        assert_eq!(hc.verify(SIG, &n), Ok(()));
        let m = solve_heavy(&heavy(3, 2, 10), SIG);
        assert_eq!(hv.verify(SIG, &m), Ok(()));
        // A heavy answer is not a hash-cash answer and vice versa (different counts here).
        assert!(hc.verify(SIG, &m).is_err());
        assert!(hv.verify(SIG, &n).is_err());
        // Heavy hash rate uses the 2m-weighted work actually done: (last nonce + 1) * 2m.
        let rate = hash_rate(&hv, &m, 2000.0, 0.0).unwrap();
        assert_eq!(rate, (m[1] as f64 + 1.0) * 2048.0 / 2.0);
    }

    #[test]
    fn hash_rate_is_actual_work_over_compute_time() {
        // The scan stopped at nonce 8191: 8192 hashes, however many the puzzle expected.
        let p = Work::Hashcash(puzzle(10, 8)); // expects 8192 hashes
        let n = [100, 200, 300, 400, 500, 600, 700, 8191];
        assert_eq!(hash_rate(&p, &n, 1100.0, 100.0), Some(8192.0));
        // A lucky solve (last nonce 1023) is not read as a slow machine, an unlucky one (16383)
        // not as a fast one.
        let lucky = [1, 2, 3, 4, 5, 6, 7, 1023];
        let unlucky = [1, 2, 3, 4, 5, 6, 7, 16383];
        assert_eq!(hash_rate(&p, &lucky, 1000.0, 0.0), Some(1024.0));
        assert_eq!(hash_rate(&p, &unlucky, 1000.0, 0.0), Some(16384.0));
        assert_eq!(hash_rate(&p, &[], 1000.0, 0.0), None);
    }

    #[test]
    fn hash_rate_removes_rtt() {
        let p = Work::Hashcash(puzzle(10, 8));
        let n = [8191];
        assert_eq!(hash_rate(&p, &n, 1100.0, 100.0), Some(8192.0));
        assert_eq!(hash_rate(&p, &n, 100.0, 100.0), None);
        assert_eq!(hash_rate(&p, &n, 50.0, 100.0), None);
        assert_eq!(hash_rate(&p, &n, f64::NAN, 1.0), None);
        // A negative RTT cannot inflate compute time.
        assert_eq!(hash_rate(&p, &n, 1000.0, -100.0), Some(8192.0 / 1.0));
        // Subnormal compute time overflows the rate; that is not a measurement.
        assert_eq!(hash_rate(&p, &n, 5e-324, 0.0), None);
        assert_eq!(hash_rate(&p, &n, f64::INFINITY, 0.0), None);
        assert_eq!(hash_rate(&p, &n, 1000.0, f64::NAN), None);
    }
}
