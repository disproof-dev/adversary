//! Stable random choices for deterministic exploration.
//!
//! Seed: SHA-256("adversary/actions/v1\0" || run_seed.to_le_bytes()).
//! Generator: ChaCha20, starting at its default stream and position.
//! Sampling: rejection sampling over next_u64(), then modulo the bound.

use rand_chacha::ChaCha20Rng;
use rand_core::{Rng, SeedableRng};
use sha2::{Digest, Sha256};

use crate::AdapterError;

pub fn run_seed(master_seed: u64, run_index: u32) -> u64 {
    master_seed.wrapping_add(u64::from(run_index))
}

fn action_seed(run_seed: u64) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(b"adversary/actions/v1\0");
    hasher.update(run_seed.to_le_bytes());

    let digest = hasher.finalize();
    let mut seed = [0_u8; 32];
    seed.copy_from_slice(&digest);
    seed
}

pub struct ActionRng {
    inner: ChaCha20Rng,
}

impl ActionRng {
    pub fn new(run_seed: u64) -> Self {
        Self {
            inner: ChaCha20Rng::from_seed(action_seed(run_seed)),
        }
    }

    /// Returns an unbiased index in 0..len.
    pub fn index(&mut self, len: usize) -> Result<usize, AdapterError> {
        let bound =
            u64::try_from(len).map_err(|_| AdapterError::new("action count exceeds u64"))?;

        if bound == 0 {
            return Err(AdapterError::new("cannot sample an empty action set"));
        }

        // Reject the small remainder so every index has equal probability.
        let threshold = bound.wrapping_neg() % bound;

        loop {
            let value = self.inner.next_u64();

            if value >= threshold {
                // The remainder is less than len, so it fits in usize.
                return Ok((value % bound) as usize);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seed_derivation_matches_known_output() {
        assert_eq!(
            action_seed(42),
            [
                0x3d, 0xc1, 0xe9, 0x90, 0x58, 0xec, 0x15, 0xda, 0x52, 0x01, 0xc5, 0xc4, 0xd7, 0xda,
                0x92, 0x61, 0xb0, 0x7e, 0xdf, 0x29, 0xbf, 0xd6, 0xdd, 0x0c, 0xa9, 0x56, 0x08, 0x41,
                0x28, 0xc7, 0x27, 0x58,
            ]
        );
    }

    #[test]
    fn generator_matches_chacha20_zero_seed_vector() {
        let mut rng = ChaCha20Rng::from_seed([0; 32]);

        assert_eq!(rng.next_u32(), 0xade0_b876);
        assert_eq!(rng.next_u32(), 0x903d_f1a0);
    }

    #[test]
    fn identical_seeds_produce_identical_choices() {
        let mut first = ActionRng::new(42);
        let mut second = ActionRng::new(42);

        for len in [1, 2, 3, 7, 16, 31].into_iter().cycle().take(100) {
            let index = first.index(len).unwrap();

            assert!(index < len);
            assert_eq!(index, second.index(len).unwrap());
        }
    }

    #[test]
    fn empty_set_is_rejected() {
        assert!(ActionRng::new(42).index(0).is_err());
    }

    #[test]
    fn run_seeds_wrap_explicitly() {
        assert_eq!(run_seed(42, 0), 42);
        assert_eq!(run_seed(42, 1), 43);
        assert_eq!(run_seed(u64::MAX, 1), 0);
        assert_eq!(run_seed(u64::MAX, 2), 1);
    }
}
