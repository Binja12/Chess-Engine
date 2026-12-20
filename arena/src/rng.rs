//! `Rng`: a small seeded random number generator (xorshift64*), the same kind the random engine
//! uses. The same seed always gives the same numbers, so a draw of openings can be repeated
//! exactly. Rust's standard library has no random numbers.

/// Used instead of a seed of 0, since xorshift started at 0 stays at 0 forever.
const SEED_FOR_ZERO: u64 = 0x9E37_79B9_7F4A_7C15;

/// The xorshift64* output multiplier.
const MULTIPLIER: u64 = 0x2545_F491_4F6C_DD1D;

/// A deterministic pseudo-random number generator: the same seed always gives the same numbers.
pub(crate) struct Rng {
    /// The xorshift state, never 0.
    state: u64,
}

impl Rng {
    /// A generator started from `seed`. Every seed works, 0 too.
    pub(crate) fn new(seed: u64) -> Rng {
        let state = if seed == 0 { SEED_FOR_ZERO } else { seed };
        Rng { state }
    }

    /// The next pseudo-random 64-bit number.
    fn next_rand(&mut self) -> u64 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        self.state.wrapping_mul(MULTIPLIER)
    }

    /// A pseudo-random index from 0 to `n - 1`, each about equally likely. Panics if `n` is 0.
    pub(crate) fn below(&mut self, n: usize) -> usize {
        (self.next_rand() % n as u64) as usize
    }
}
