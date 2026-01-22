//! Random number generation utilities.

use rand_chacha::ChaCha8Rng;
use rand::SeedableRng;

/// Simple RNG trait requiring only core random operations.
///
/// This trait provides a minimal interface for random number generation,
/// with default implementations for common operations.
pub trait SimpleRng {
    /// Get the next random u64.
    fn next_u64(&mut self) -> u64;

    /// Returns a random index in `[0, n)`.
    ///
    /// # Panics
    /// Panics if `n` is zero.
    #[inline]
    fn random_index(&mut self, n: usize) -> usize {
        (self.next_u64() as usize) % n
    }

    /// Returns `true` with the given probability (0.0 to 1.0).
    ///
    /// A probability of 0.0 always returns `false`, and 1.0 always returns `true`.
    #[inline]
    fn random_bool(&mut self, probability: f64) -> bool {
        (self.next_u64() as f64 / u64::MAX as f64) < probability
    }

    /// Choose a random element from a slice.
    ///
    /// Returns `None` if the slice is empty.
    fn random_choice<'a, T>(&mut self, slice: &'a [T]) -> Option<&'a T> {
        if slice.is_empty() {
            None
        } else {
            Some(&slice[self.random_index(slice.len())])
        }
    }
}

/// ChaCha8-based RNG implementing SimpleRng.
///
/// Uses the ChaCha8 algorithm which provides a good balance between
/// security and performance for deterministic generation.
pub struct ChaChaRng(ChaCha8Rng);

impl ChaChaRng {
    /// Create a new ChaCha8-based RNG from a 64-bit seed.
    ///
    /// The same seed always produces the same sequence of random numbers,
    /// ensuring deterministic generation.
    pub fn from_seed(seed: u64) -> Self {
        Self(ChaCha8Rng::seed_from_u64(seed))
    }
}

impl SimpleRng for ChaChaRng {
    fn next_u64(&mut self) -> u64 {
        use rand::RngCore;
        self.0.next_u64()
    }
}

/// Adapter to use `SimpleRng` with `rand_regex`.
///
/// This allows any `SimpleRng` implementation to work with the `rand_regex`
/// crate which requires the full `rand::RngCore` trait.
pub(crate) struct RngAdapter<'a, R: SimpleRng>(pub(crate) &'a mut R);

impl<R: SimpleRng> rand::RngCore for RngAdapter<'_, R> {
    fn next_u32(&mut self) -> u32 {
        self.0.next_u64() as u32
    }

    fn next_u64(&mut self) -> u64 {
        self.0.next_u64()
    }

    fn fill_bytes(&mut self, dest: &mut [u8]) {
        for chunk in dest.chunks_mut(8) {
            let bytes = self.0.next_u64().to_le_bytes();
            chunk.copy_from_slice(&bytes[..chunk.len()]);
        }
    }

    fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), rand::Error> {
        self.fill_bytes(dest);
        Ok(())
    }
}
