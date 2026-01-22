//! Configuration types for the generator.

use crate::error::ConfigError;

/// Configuration for the generator.
#[derive(Debug, Clone)]
pub struct GeneratorConfig {
    /// Maximum recursion depth to prevent infinite recursion (default: 500).
    pub max_depth: usize,
    /// Maximum number of repetitions for `{...}` repeats (default: 5)
    pub max_repetitions: usize,
    /// Maximum number of generation attempts before returning MaxDepthExceeded (default: 10).
    /// Each attempt uses a different RNG state, which may allow generation to succeed
    /// for grammars that sometimes exceed depth limits.
    pub max_generation_attempts: usize,
}

impl GeneratorConfig {
    /// Validate the configuration, returning an error if any value is invalid.
    ///
    /// # Errors
    /// Returns `ConfigError` if:
    /// - `max_depth` is zero
    /// - `max_repetitions` is zero
    /// - `max_generation_attempts` is zero
    pub fn validate(&self) -> Result<(), ConfigError> {
        if self.max_depth == 0 {
            return Err(ConfigError::InvalidMaxDepth);
        }
        if self.max_repetitions == 0 {
            return Err(ConfigError::InvalidMaxRepetitions);
        }
        if self.max_generation_attempts == 0 {
            return Err(ConfigError::InvalidMaxGenerationAttempts);
        }
        Ok(())
    }

    /// Depth at which to start reducing expansion probability (10% of max_depth).
    /// After this depth, optional and repeat nodes expand with decreasing probability.
    #[inline]
    pub fn backpressure_start(&self) -> usize {
        self.max_depth / 10
    }

    /// Depth at which to stop expanding optional/repeat entirely (20% of max_depth).
    /// After this depth, optional nodes always skip and repeat nodes always produce zero iterations.
    #[inline]
    pub fn backpressure_cutoff(&self) -> usize {
        let start = self.backpressure_start();
        (self.max_depth / 5).max(start + 1) // Ensure cutoff > start
    }
}

impl Default for GeneratorConfig {
    fn default() -> Self {
        Self {
            max_depth: 500,
            max_repetitions: 5,
            max_generation_attempts: 10,
        }
    }
}

impl GeneratorConfig {
    /// Configuration optimized for fuzzing and stress testing.
    ///
    /// Uses higher depth and repetition limits to generate more complex
    /// and varied strings, useful for finding edge cases in parsers.
    ///
    /// # Values
    /// - `max_depth`: 1000
    /// - `max_repetitions`: 10
    /// - `max_generation_attempts`: 20
    pub fn fuzzing() -> Self {
        Self {
            max_depth: 1000,
            max_repetitions: 10,
            max_generation_attempts: 20,
        }
    }

    /// Configuration for standard testing scenarios.
    ///
    /// Balanced defaults suitable for most unit testing and integration
    /// testing use cases.
    ///
    /// # Values
    /// - `max_depth`: 500
    /// - `max_repetitions`: 5
    /// - `max_generation_attempts`: 10
    pub fn testing() -> Self {
        Self::default()
    }

    /// Configuration for quick, minimal generation.
    ///
    /// Uses low limits to generate short, simple strings quickly.
    /// Useful for smoke tests or when you need many small samples.
    ///
    /// # Values
    /// - `max_depth`: 100
    /// - `max_repetitions`: 2
    /// - `max_generation_attempts`: 5
    pub fn quick() -> Self {
        Self {
            max_depth: 100,
            max_repetitions: 2,
            max_generation_attempts: 5,
        }
    }
}

/// Temperature parameter for invalid string generation.
///
/// Controls the frequency and severity of faults during invalid generation:
/// - `0.0`: Produces valid output (no faults)
/// - `0.1`: Subtle faults (~2-5% of decision points affected)
/// - `0.5`: Moderate faults (~10-25% affected)
/// - `1.0`: Maximum chaos (all nodes can fault)
///
/// Values are automatically clamped to the valid range `0.0..=1.0`.
///
/// # Examples
/// ```rust
/// use ebnf_generator::Temperature;
///
/// let low = Temperature::new(0.1);   // subtle faults
/// let high = Temperature::new(0.9);  // aggressive faults
/// let clamped = Temperature::new(2.0); // clamped to 1.0
/// ```
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Temperature(f64);

impl Temperature {
    /// Subtle temperature (0.1) - minimal faults, mostly valid output.
    ///
    /// Affects ~2-5% of decision points. Useful for testing parsers
    /// that should be lenient with minor deviations.
    pub const SUBTLE: Self = Self(0.1);

    /// Moderate temperature (0.5) - balanced fault injection.
    ///
    /// Affects ~10-25% of decision points. Good default for fuzzing.
    pub const MODERATE: Self = Self(0.5);

    /// Chaos temperature (1.0) - maximum fault injection.
    ///
    /// All nodes can potentially fault. Useful for stress testing
    /// and finding edge cases in error handling.
    pub const CHAOS: Self = Self(1.0);

    /// Create a new Temperature value, clamping to the valid range `0.0..=1.0`.
    pub fn new(value: f64) -> Self {
        Self(value.clamp(0.0, 1.0))
    }

    /// Get the underlying f64 value.
    pub fn value(self) -> f64 {
        self.0
    }
}

impl Default for Temperature {
    fn default() -> Self {
        Self(0.5)
    }
}

impl From<f64> for Temperature {
    fn from(value: f64) -> Self {
        Self::new(value)
    }
}
