//! Multi-solution SHA-256 hash-cash used as the stage-2 puzzle.
//!
//! The client must find `count` distinct nonces, in strictly increasing order, such
//! that `SHA256(prefix || signals_hash || nonce_le)` has at least `bits` leading zero
//! bits. Asking for several smaller solutions instead of one large one narrows the
//! spread of the solve time, so `elapsed - rtt` is a usable hash-rate measurement.
//! `signals_hash` binds a solution to the signals the client reported with it.
//!
//! No clock, threads or OS access: this crate also builds for `wasm32-unknown-unknown`.

use sha2::{Digest, Sha256};

/// Hardest puzzle accepted (leading zero bits per solution).
pub const MAX_BITS: u8 = 28;
/// Most solutions one puzzle may ask for.
pub const MAX_COUNT: u8 = 32;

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
    let expected = usize::from(puzzle.count);
    if nonces.len() != expected {
        return Err(PowError::WrongCount {
            expected,
            got: nonces.len(),
        });
    }
    if let Some(i) = nonces.windows(2).position(|w| w[1] <= w[0]) {
        return Err(PowError::NotIncreasing(i + 1));
    }
    let base = puzzle.base(&signals_hash);
    match nonces.iter().position(|&n| !puzzle.meets(&base, n)) {
        Some(i) => Err(PowError::TooFewBits(i)),
        None => Ok(()),
    }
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

/// Hashes per second, from the client's total solve time minus the network round trip.
/// `None` when no time is left after removing `rtt_ms` (or the inputs are not finite).
pub fn hash_rate(puzzle: &Puzzle, elapsed_ms: f64, rtt_ms: f64) -> Option<f64> {
    let compute_ms = elapsed_ms - if rtt_ms < 0.0 { 0.0 } else { rtt_ms };
    if !compute_ms.is_finite() || compute_ms <= 0.0 {
        return None;
    }
    let rate = expected_hashes(puzzle) / (compute_ms / 1000.0);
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

    #[test]
    fn hash_rate_removes_rtt() {
        let p = puzzle(10, 8); // 8192 expected hashes
        assert_eq!(expected_hashes(&p), 8192.0);
        assert_eq!(hash_rate(&p, 1100.0, 100.0), Some(8192.0));
        assert_eq!(hash_rate(&p, 100.0, 100.0), None);
        assert_eq!(hash_rate(&p, 50.0, 100.0), None);
        assert_eq!(hash_rate(&p, f64::NAN, 1.0), None);
        // A negative RTT cannot inflate compute time.
        assert_eq!(hash_rate(&p, 1000.0, -100.0), Some(8192.0 / 1.0));
        // Subnormal compute time overflows the rate; that is not a measurement.
        assert_eq!(hash_rate(&p, 5e-324, 0.0), None);
        assert_eq!(hash_rate(&p, f64::INFINITY, 0.0), None);
        assert_eq!(hash_rate(&p, 1000.0, f64::NAN), None);
    }
}
