//! detomate-client: browser half (WASM).
//!
//! Two exports for the JS loader: [`solve`] runs the stage-2 hash-cash puzzle and
//! [`sha256`] hashes the pre-solve signals (`s0`) that the puzzle is bound to. Both
//! accept hostile input: invalid arguments give an empty result, never a panic.

use detomate_pow::{HeavyPuzzle, Puzzle, solve as pow_solve, solve_heavy as pow_solve_heavy};
use sha2::{Digest, Sha256};
use wasm_bindgen::prelude::*;

/// Solve the puzzle `(prefix, bits, count)` bound to `signals_hash`.
///
/// Returns the nonces (counted up from 0, so always below 2^53, which `f64` holds
/// exactly) as a `Float64Array`. `prefix` must be 16 bytes, `signals_hash` 32 bytes,
/// `bits <= 28` and `count` in `1..=32`; anything else returns an empty array.
#[wasm_bindgen]
pub fn solve(prefix: &[u8], bits: u8, count: u8, signals_hash: &[u8]) -> Vec<f64> {
    let (Ok(prefix), Ok(hash)) = (
        <[u8; 16]>::try_from(prefix),
        <[u8; 32]>::try_from(signals_hash),
    ) else {
        return Vec::new();
    };
    match Puzzle::new(prefix, bits, count) {
        Ok(puzzle) => pow_solve(&puzzle, hash)
            .into_iter()
            .map(|n| n as f64)
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// Solve the heavy (`sha256-romix`) puzzle `(prefix, bits, count, mem_log2)`; the
/// signals hash is all zero at that stage.
///
/// Returns the nonces like [`solve`]. `prefix` must be 16 bytes and the rest within
/// the limits of [`HeavyPuzzle::new`]; anything else returns an empty array. Needs
/// `32 << mem_log2` bytes; if the allocation fails the wasm module traps and the
/// worker reports the error to the loader.
#[wasm_bindgen]
pub fn solve_heavy(prefix: &[u8], bits: u8, count: u8, mem_log2: u8) -> Vec<f64> {
    let Ok(prefix) = <[u8; 16]>::try_from(prefix) else {
        return Vec::new();
    };
    match HeavyPuzzle::new(prefix, bits, count, mem_log2) {
        Ok(puzzle) => pow_solve_heavy(&puzzle, [0; 32])
            .into_iter()
            .map(|n| n as f64)
            .collect(),
        Err(_) => Vec::new(),
    }
}

/// SHA-256 of `data` as a `Uint8Array` of 32 bytes.
#[wasm_bindgen]
pub fn sha256(data: &[u8]) -> Vec<u8> {
    Sha256::digest(data).to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PREFIX: [u8; 16] = [7; 16];

    fn nonces_as_u64(v: &[f64]) -> Vec<u64> {
        v.iter().map(|&n| n as u64).collect()
    }

    #[test]
    fn solution_verifies_against_pow() {
        let hash = [3u8; 32];
        let out = solve(&PREFIX, 8, 4, &hash);
        assert_eq!(out.len(), 4);
        assert!(
            out.iter()
                .all(|&n| n.fract() == 0.0 && n < 9_007_199_254_740_992.0)
        );
        let puzzle = Puzzle::new(PREFIX, 8, 4).unwrap();
        detomate_pow::verify(&puzzle, hash, &nonces_as_u64(&out)).unwrap();
    }

    #[test]
    fn solution_is_bound_to_signals_hash() {
        let out = solve(&PREFIX, 10, 4, &[1u8; 32]);
        let puzzle = Puzzle::new(PREFIX, 10, 4).unwrap();
        assert!(detomate_pow::verify(&puzzle, [2u8; 32], &nonces_as_u64(&out)).is_err());
    }

    #[test]
    fn invalid_arguments_give_empty_array() {
        let hash = [0u8; 32];
        assert!(solve(&PREFIX[..15], 8, 4, &hash).is_empty());
        assert!(solve(&[0; 17], 8, 4, &hash).is_empty());
        assert!(solve(&PREFIX, 8, 4, &hash[..31]).is_empty());
        assert!(solve(&PREFIX, 8, 4, &[0; 33]).is_empty());
        assert!(solve(&PREFIX, 29, 4, &hash).is_empty());
        assert!(solve(&PREFIX, 8, 0, &hash).is_empty());
        assert!(solve(&PREFIX, 8, 33, &hash).is_empty());
        assert!(solve(&[], 8, 4, &[]).is_empty());
    }

    #[test]
    fn heavy_solution_verifies_against_pow() {
        let out = solve_heavy(&PREFIX, 3, 4, 10);
        assert_eq!(out.len(), 4);
        let puzzle = HeavyPuzzle::new(PREFIX, 3, 4, 10).unwrap();
        detomate_pow::verify_heavy(&puzzle, [0; 32], &nonces_as_u64(&out)).unwrap();
    }

    #[test]
    fn heavy_invalid_arguments_give_empty_array() {
        assert!(solve_heavy(&PREFIX[..15], 3, 4, 10).is_empty());
        assert!(solve_heavy(&PREFIX, 13, 4, 10).is_empty());
        assert!(solve_heavy(&PREFIX, 3, 0, 10).is_empty());
        assert!(solve_heavy(&PREFIX, 3, 9, 10).is_empty());
        assert!(solve_heavy(&PREFIX, 3, 4, 9).is_empty());
        assert!(solve_heavy(&PREFIX, 3, 4, 21).is_empty());
    }

    #[test]
    fn sha256_known_vectors() {
        assert_eq!(
            sha256(b"abc"),
            [
                0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae,
                0x22, 0x23, 0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61,
                0xf2, 0x00, 0x15, 0xad
            ]
        );
        assert_eq!(sha256(b"").len(), 32);
    }
}
