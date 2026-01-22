//! # ebnf-generator
//!
//! A deterministic string generator from EBNF grammars.
//!
//! ## Features
//! - Deterministic generation with seeded RNG
//! - Invalid string generation for parser fuzzing
//! - Comment stripping for EBNF preprocessing via [`strip_comments()`]
//!
//! ## Example
//! ```rust
//! use ebnf_generator::Generator;
//!
//! # fn main() {
//! let grammar_src = r#"greeting = "Hello" , " " , name ; name = "World" ;"#;
//! let grammar = ebnf::get_grammar(grammar_src).unwrap();
//! let mut generator = Generator::with_seed(&grammar, 42);
//! let output = generator.generate().unwrap();
//! assert_eq!(output, "Hello World");
//! # }
//! ```
//!
//! ## Preprocessing Grammars with Comments
//!
//! If your grammar uses `(* ... *)` style comments, preprocess it with [`strip_comments()`]:
//!
//! ```rust
//! use ebnf_generator::{strip_comments, Generator};
//!
//! # fn main() {
//! let src = r#"
//! (* A simple greeting grammar *)
//! greeting = "Hello" ;
//! "#;
//!
//! let stripped = strip_comments(src).unwrap();
//! let grammar = ebnf::get_grammar(&stripped).unwrap();
//! let mut generator = Generator::with_seed(&grammar, 42);
//! let output = generator.generate().unwrap();
//! assert_eq!(output, "Hello");
//! # }
//! ```

use std::collections::{BTreeMap, HashMap};
use std::num::NonZeroUsize;

use ebnf::{Expression, Grammar, Node, RegexExtKind, SymbolKind};
use lru::LruCache;
use rand_chacha::ChaCha8Rng;
use rand::SeedableRng;
use thiserror::Error;

/// Default capacity for the regex cache (number of entries before LRU eviction).
const REGEX_CACHE_CAPACITY: usize = 100;

// =============================================================================
// Fault Injection Constants
// =============================================================================

/// Base probability for injecting faults in string literals (15%).
const FAULT_PROB_LITERAL: f64 = 0.15;

/// Base probability for injecting faults in terminal references (5%).
/// Kept low because terminal faults can cause cascading chaos.
const FAULT_PROB_TERMINAL: f64 = 0.05;

/// Base probability for injecting faults in concatenation nodes (20%).
const FAULT_PROB_CONCATENATION: f64 = 0.20;

/// Base probability for injecting faults in alternation nodes (10%).
/// Kept lower because alternation faults are often too destructive.
const FAULT_PROB_ALTERNATION: f64 = 0.10;

/// Base probability for injecting faults in group nodes (15%).
const FAULT_PROB_GROUP: f64 = 0.15;

/// Base probability for injecting faults in optional nodes (10%).
const FAULT_PROB_OPTIONAL: f64 = 0.10;

/// Base probability for injecting faults in repeat nodes (25%).
/// Higher because repetition bugs are valuable for parser testing.
const FAULT_PROB_REPEAT: f64 = 0.25;

/// Base probability for injecting faults in regex extension nodes (25%).
const FAULT_PROB_REGEX_EXT: f64 = 0.25;

/// Base probability for injecting faults in regex string nodes (15%).
const FAULT_PROB_REGEX_STRING: f64 = 0.15;

/// Depth at which fault injection probability starts decreasing.
const FAULT_DEPTH_REDUCE_START: usize = 10;

/// Depth at which fault injection stops entirely to prevent stack overflow.
const FAULT_DEPTH_CUTOFF: usize = 25;

/// Depth at which invalid generation falls back to valid generation.
const INVALID_GEN_FALLBACK_DEPTH: usize = 30;

/// Maximum depth for terminal fault injection (shallow only to avoid infinite recursion).
const TERMINAL_FAULT_MAX_DEPTH: usize = 20;

/// Simple RNG trait requiring only two core operations.
pub trait SimpleRng {
    /// Get the next random u64.
    fn next_u64(&mut self) -> u64;

    /// Choose a random element from a slice.
    fn random_choice<'a, T>(&mut self, slice: &'a [T]) -> Option<&'a T> {
        if slice.is_empty() {
            None
        } else {
            let idx = (self.next_u64() as usize) % slice.len();
            Some(&slice[idx])
        }
    }
}

/// ChaCha8-based RNG implementing SimpleRng.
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

// Adapter for rand_regex compatibility
struct RngAdapter<'a, R: SimpleRng>(&'a mut R);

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

/// Errors that can occur during generation.
#[derive(Error, Debug, PartialEq)]
#[non_exhaustive]
pub enum GeneratorError {
    #[error("unknown rule: {0}")]
    UnknownRule(String),
    #[error("maximum depth exceeded (reached {depth_reached}, limit {max_depth})")]
    MaxDepthExceeded {
        /// The depth at which the limit was exceeded.
        depth_reached: usize,
        /// The configured maximum depth.
        max_depth: usize,
    },
    #[error("unknown node type encountered")]
    UnknownNode,
    #[error("invalid regex pattern: {0}")]
    InvalidRegex(String),
}

/// Errors that can occur during comment stripping.
#[derive(Error, Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum CommentError {
    /// An opening `(*` was found without a matching `*)`.
    #[error("unclosed comment starting at byte position {position}")]
    UnclosedComment {
        /// The byte position where the unclosed comment starts.
        position: usize,
    },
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

/// Strip `(* ... *)` style comments from an EBNF grammar source.
///
/// This function preprocesses EBNF source by removing comments while preserving
/// line numbers (newlines within comments are kept as whitespace). Comments
/// inside string literals (`"..."` or `'...'`) are not treated as comments.
///
/// # Syntax
/// - Comments start with `(*` and end with `*)`
/// - Nested comments are not supported (the first `*)` closes the comment)
/// - Escape sequences (`\"`, `\'`) inside strings are handled correctly
///
/// # Errors
/// Returns [`CommentError::UnclosedComment`] if an opening `(*` has no matching `*)`.
///
/// # Examples
/// ```rust
/// use ebnf_generator::strip_comments;
///
/// let src = r#"
/// (* This is a comment *)
/// digit = "0" | "1" | "2" ;
/// "#;
/// let stripped = strip_comments(src).unwrap();
/// assert!(!stripped.contains("This is a comment"));
///
/// // Comments inside strings are preserved
/// let src2 = r#"comment_marker = "(* not a comment *)" ;"#;
/// let stripped2 = strip_comments(src2).unwrap();
/// assert!(stripped2.contains("(* not a comment *)"));
/// ```
pub fn strip_comments(source: &str) -> Result<String, CommentError> {
    #[derive(Clone, Copy, PartialEq)]
    enum State {
        Normal,
        InDoubleQuotedString,
        InSingleQuotedString,
        InComment { start_pos: usize },
    }

    let mut result = String::with_capacity(source.len());
    let mut state = State::Normal;
    let mut chars = source.char_indices().peekable();

    while let Some((pos, ch)) = chars.next() {
        match state {
            State::Normal => {
                // Check for comment start: (*
                if ch == '(' && let Some(&(_, '*')) = chars.peek() {
                    chars.next(); // consume '*'
                    state = State::InComment { start_pos: pos };
                    // Push spaces for the opening delimiter
                    result.push(' ');
                    result.push(' ');
                    continue;
                }
                // Check for string start
                if ch == '"' {
                    state = State::InDoubleQuotedString;
                }
                if ch == '\'' {
                    state = State::InSingleQuotedString;
                }
                // Copy character (including string delimiters)
                result.push(ch);
            }
            State::InDoubleQuotedString => {
                // Handle escape sequence
                if ch == '\\' {
                    result.push(ch);
                    if let Some((_, escaped)) = chars.next() {
                        result.push(escaped);
                    }
                    continue;
                }
                // Check for string end
                if ch == '"' {
                    state = State::Normal;
                }
                // Copy string content (including closing quote)
                result.push(ch);
            }
            State::InSingleQuotedString => {
                // Handle escape sequence
                if ch == '\\' {
                    result.push(ch);
                    if let Some((_, escaped)) = chars.next() {
                        result.push(escaped);
                    }
                    continue;
                }
                // Check for string end
                if ch == '\'' {
                    state = State::Normal;
                }
                // Copy string content (including closing quote)
                result.push(ch);
            }
            State::InComment { .. } => {
                // Check for comment end: *)
                if ch == '*' && let Some(&(_, ')')) = chars.peek() {
                    chars.next(); // consume ')'
                    // Push spaces for the closing delimiter
                    result.push(' ');
                    result.push(' ');
                    state = State::Normal;
                    continue;
                }
                // Preserve newlines to maintain line numbers, replace other chars with space
                if ch == '\n' {
                    result.push('\n');
                } else {
                    result.push(' ');
                }
            }
        }
    }

    // Check if we ended in an unclosed comment
    if let State::InComment { start_pos } = state {
        return Err(CommentError::UnclosedComment { position: start_pos });
    }

    Ok(result)
}

/// A deterministic string generator from EBNF grammars.
pub struct Generator<'g, R: SimpleRng> {
    grammar: &'g Grammar,
    /// BTreeMap ensures deterministic iteration order for reproducible generation.
    rules: BTreeMap<&'g str, &'g Expression>,
    rng: R,
    config: GeneratorConfig,
    /// LRU cache for compiled regex patterns with bounded memory usage.
    regex_cache: LruCache<String, rand_regex::Regex>,
    /// Rule substitutions: when a Terminal matches a key, output the value instead of expanding.
    substitutions: HashMap<String, String>,
}

/// An iterator over generated strings from a grammar.
///
/// Created by calling [`Generator::iter()`]. Each call to `next()` generates
/// a new string from the grammar.
///
/// # Examples
/// ```rust
/// use ebnf_generator::Generator;
///
/// # fn main() {
/// let grammar = ebnf::get_grammar(r#"digit = "0" | "1" | "2" ;"#).unwrap();
/// let mut generator = Generator::with_seed(&grammar, 42);
///
/// // Generate first 5 strings
/// for result in generator.iter().take(5) {
///     let s = result.unwrap();
///     println!("Generated: {}", s);
/// }
/// # }
/// ```
pub struct GeneratorIter<'a, 'g, R: SimpleRng> {
    generator: &'a mut Generator<'g, R>,
}

impl<R: SimpleRng> Iterator for GeneratorIter<'_, '_, R> {
    type Item = Result<String, GeneratorError>;

    fn next(&mut self) -> Option<Self::Item> {
        Some(self.generator.generate())
    }
}

impl<'g> Generator<'g, ChaChaRng> {
    /// Create a generator with a seed (uses ChaChaRng for determinism).
    ///
    /// # Examples
    /// ```rust
    /// use ebnf_generator::Generator;
    ///
    /// # fn main() {
    /// let grammar = ebnf::get_grammar(r#"digit = "0" | "1" | "2" ;"#).unwrap();
    /// let mut generator = Generator::with_seed(&grammar, 42);
    /// // Same seed always produces the same output
    /// let result = generator.generate().unwrap();
    /// # }
    /// ```
    pub fn with_seed(grammar: &'g Grammar, seed: u64) -> Self {
        Self::new(grammar, ChaChaRng::from_seed(seed))
    }

    /// Create a generator with entropy from the system (non-deterministic).
    ///
    /// This is useful for production use cases where you want truly random
    /// generation. For testing or reproducible scenarios, use [`Self::with_seed`]
    /// instead.
    ///
    /// # Examples
    /// ```rust
    /// use ebnf_generator::Generator;
    ///
    /// # fn main() {
    /// let grammar = ebnf::get_grammar(r#"digit = "0" | "1" | "2" ;"#).unwrap();
    /// let mut generator = Generator::from_entropy(&grammar);
    /// // Each call produces potentially different output
    /// let result = generator.generate().unwrap();
    /// # }
    /// ```
    pub fn from_entropy(grammar: &'g Grammar) -> Self {
        Self::with_seed(grammar, rand::random())
    }

    /// Create a builder for configuring a generator.
    ///
    /// # Examples
    /// ```rust
    /// use ebnf_generator::Generator;
    ///
    /// # fn main() {
    /// let grammar = ebnf::get_grammar(r#"digit = "0" | "1" | "2" ;"#).unwrap();
    /// let mut generator = Generator::builder(&grammar)
    ///     .seed(42)
    ///     .max_depth(100)
    ///     .max_repetitions(3)
    ///     .build();
    /// let result = generator.generate().unwrap();
    /// # }
    /// ```
    pub fn builder(grammar: &'g Grammar) -> GeneratorBuilder<'g> {
        GeneratorBuilder::new(grammar)
    }
}

/// Builder for configuring a [`Generator`].
///
/// Use [`Generator::builder`] to create an instance.
#[must_use = "builders do nothing unless you call .build()"]
pub struct GeneratorBuilder<'g> {
    grammar: &'g Grammar,
    seed: Option<u64>,
    config: GeneratorConfig,
    substitutions: HashMap<String, String>,
}

impl<'g> GeneratorBuilder<'g> {
    /// Create a new builder for the given grammar.
    pub fn new(grammar: &'g Grammar) -> Self {
        Self {
            grammar,
            seed: None,
            config: GeneratorConfig::default(),
            substitutions: HashMap::new(),
        }
    }

    /// Set the seed for deterministic generation.
    ///
    /// If not set, entropy from the system will be used.
    pub fn seed(mut self, seed: u64) -> Self {
        self.seed = Some(seed);
        self
    }

    /// Set the maximum recursion depth (default: 500).
    ///
    /// # Panics
    /// Panics on `build()` if depth is zero.
    pub fn max_depth(mut self, depth: usize) -> Self {
        self.config.max_depth = depth;
        self
    }

    /// Set the maximum repetitions for `{...}` repeats (default: 5).
    ///
    /// # Panics
    /// Panics on `build()` if reps is zero.
    pub fn max_repetitions(mut self, reps: usize) -> Self {
        self.config.max_repetitions = reps;
        self
    }

    /// Set the maximum generation attempts before returning MaxDepthExceeded (default: 10).
    ///
    /// Each attempt uses a different RNG state, which may allow generation to succeed
    /// for grammars that sometimes exceed depth limits.
    ///
    /// # Panics
    /// Panics on `build()` if attempts is zero.
    pub fn max_generation_attempts(mut self, attempts: usize) -> Self {
        self.config.max_generation_attempts = attempts;
        self
    }

    /// Substitute a rule with a placeholder string.
    ///
    /// When the generator encounters a Terminal referencing the specified rule,
    /// it outputs the placeholder verbatim instead of expanding the rule.
    /// All occurrences of the rule get the same placeholder.
    ///
    /// This is useful for generating templates where specific parts should be
    /// replaced later with actual values.
    ///
    /// # Examples
    /// ```rust
    /// use ebnf_generator::Generator;
    ///
    /// # fn main() {
    /// let grammar_src = r#"
    /// statement = "SELECT " , column_name , " FROM " , table_name ;
    /// column_name = "id" | "name" | "email" ;
    /// table_name = "users" | "orders" ;
    /// "#;
    /// let grammar = ebnf::get_grammar(grammar_src).unwrap();
    ///
    /// let mut generator = Generator::builder(&grammar)
    ///     .seed(42)
    ///     .substitute("column_name", "{{column}}")
    ///     .substitute("table_name", "{{table}}")
    ///     .build();
    ///
    /// let output = generator.generate().unwrap();
    /// assert_eq!(output, "SELECT {{column}} FROM {{table}}");
    /// # }
    /// ```
    pub fn substitute(mut self, rule: impl Into<String>, placeholder: impl Into<String>) -> Self {
        self.substitutions.insert(rule.into(), placeholder.into());
        self
    }

    /// Build the generator with the configured options.
    ///
    /// # Panics
    /// Panics if `max_depth`, `max_repetitions`, or `max_generation_attempts` is zero.
    pub fn build(self) -> Generator<'g, ChaChaRng> {
        let seed = self.seed.unwrap_or_else(rand::random);
        Generator::with_substitutions(
            self.grammar,
            ChaChaRng::from_seed(seed),
            self.config,
            self.substitutions,
        )
    }
}

impl<'g, R: SimpleRng> Generator<'g, R> {
    /// Create a generator with any RNG implementing SimpleRng.
    pub fn new(grammar: &'g Grammar, rng: R) -> Self {
        Self::with_config(grammar, rng, GeneratorConfig::default())
    }

    /// Create a generator with custom configuration.
    ///
    /// # Panics
    /// Panics if `max_depth`, `max_repetitions`, or `max_generation_attempts` is zero.
    pub fn with_config(grammar: &'g Grammar, rng: R, config: GeneratorConfig) -> Self {
        Self::with_substitutions(grammar, rng, config, HashMap::new())
    }

    /// Create a generator with custom configuration and rule substitutions.
    ///
    /// # Panics
    /// Panics if `max_depth`, `max_repetitions`, or `max_generation_attempts` is zero.
    pub fn with_substitutions(
        grammar: &'g Grammar,
        rng: R,
        config: GeneratorConfig,
        substitutions: HashMap<String, String>,
    ) -> Self {
        assert!(config.max_depth > 0, "max_depth must be positive");
        assert!(config.max_repetitions > 0, "max_repetitions must be positive");
        assert!(config.max_generation_attempts > 0, "max_generation_attempts must be positive");

        let rules = grammar
            .expressions
            .iter()
            .map(|expr| (expr.lhs.as_str(), expr))
            .collect();

        Self {
            grammar,
            rules,
            rng,
            config,
            // SAFETY: REGEX_CACHE_CAPACITY is a constant > 0, so this unwrap is safe.
            regex_cache: LruCache::new(NonZeroUsize::new(REGEX_CACHE_CAPACITY).unwrap()),
            substitutions,
        }
    }

    /// Generate a string from the first rule in the grammar.
    /// Retries up to 10 times on MaxDepthExceeded errors.
    ///
    /// # Examples
    /// ```rust
    /// use ebnf_generator::Generator;
    ///
    /// # fn main() {
    /// let grammar = ebnf::get_grammar(r#"greeting = "Hello, " , "World" ;"#).unwrap();
    /// let mut generator = Generator::with_seed(&grammar, 42);
    /// let output = generator.generate().unwrap();
    /// assert_eq!(output, "Hello, World");
    /// # }
    /// ```
    pub fn generate(&mut self) -> Result<String, GeneratorError> {
        let first_rule = self
            .grammar
            .expressions
            .first()
            .ok_or_else(|| GeneratorError::UnknownRule("no rules in grammar".to_string()))?;

        self.generate_rule(&first_rule.lhs)
    }

    /// Generate a string from a specific rule.
    pub fn generate_rule(&mut self, rule_name: &str) -> Result<String, GeneratorError> {
        let expr = self
            .rules
            .get(rule_name)
            .ok_or_else(|| GeneratorError::UnknownRule(rule_name.to_string()))?;
        let mut buf = String::with_capacity(256);
        self.generate_node_into(&expr.rhs, 0, &mut buf)?;
        Ok(buf)
    }

    /// Create an iterator that generates strings from the grammar.
    ///
    /// The iterator is infinite - it will keep generating strings until you
    /// stop consuming it. Each call to `next()` generates a new string from
    /// the first rule in the grammar.
    ///
    /// # Examples
    /// ```rust
    /// use ebnf_generator::Generator;
    ///
    /// # fn main() {
    /// let grammar = ebnf::get_grammar(r#"digit = "0" | "1" | "2" ;"#).unwrap();
    /// let mut generator = Generator::with_seed(&grammar, 42);
    ///
    /// // Collect first 10 generated strings
    /// let strings: Vec<_> = generator.iter()
    ///     .take(10)
    ///     .filter_map(Result::ok)
    ///     .collect();
    ///
    /// assert_eq!(strings.len(), 10);
    /// # }
    /// ```
    pub fn iter(&mut self) -> GeneratorIter<'_, 'g, R> {
        GeneratorIter { generator: self }
    }

    /// Internal buffer-passing generation method for better performance.
    /// When depth exceeds max_depth, returns MaxDepthExceeded error.
    /// The generate() method will retry up to max_generation_attempts times.
    #[inline]
    fn generate_node_into(&mut self, node: &Node, depth: usize, buf: &mut String) -> Result<(), GeneratorError> {
        if depth > self.config.max_depth {
            return Err(GeneratorError::MaxDepthExceeded {
                depth_reached: depth,
                max_depth: self.config.max_depth,
            });
        }

        match node {
            Node::String(s) => {
                buf.push_str(s);
                Ok(())
            }

            Node::Terminal(name) => {
                // Check for substitution first - output placeholder verbatim if found
                if let Some(placeholder) = self.substitutions.get(name.as_str()) {
                    buf.push_str(placeholder);
                    return Ok(());
                }
                let expr = self
                    .rules
                    .get(name.as_str())
                    .ok_or_else(|| GeneratorError::UnknownRule(name.clone()))?;
                self.generate_node_into(&expr.rhs, depth + 1, buf)
            }

            Node::Multiple(nodes) => {
                for n in nodes {
                    self.generate_node_into(n, depth + 1, buf)?;
                }
                Ok(())
            }

            Node::Symbol(left, op, right) => match op {
                SymbolKind::Concatenation => {
                    self.generate_node_into(left, depth + 1, buf)?;
                    self.generate_node_into(right, depth + 1, buf)
                }
                SymbolKind::Alternation => {
                    let alternatives = collect_alternatives(node);

                    // When approaching depth limit, prefer shallow alternatives (no rule references)
                    // to avoid infinite recursion. Use backpressure thresholds for consistency.
                    let prefer_shallow_threshold = self.config.backpressure_start();
                    let force_shallow_threshold = self.config.backpressure_cutoff();

                    let chosen = if depth >= force_shallow_threshold {
                        // Must use shallow alternative if available
                        let shallow: Vec<_> = alternatives.iter()
                            .filter(|n| !node_contains_terminal(n))
                            .collect();
                        if !shallow.is_empty() {
                            let idx = (self.rng.next_u64() as usize) % shallow.len();
                            shallow[idx]
                        } else {
                            // No shallow alternatives, pick any (may truncate later)
                            let idx = (self.rng.next_u64() as usize) % alternatives.len();
                            alternatives[idx]
                        }
                    } else if depth >= prefer_shallow_threshold {
                        // Bias toward shallow alternatives based on depth
                        let shallow: Vec<_> = alternatives.iter()
                            .filter(|n| !node_contains_terminal(n))
                            .collect();
                        if !shallow.is_empty() {
                            // Probability of choosing shallow increases with depth
                            let progress = (depth - prefer_shallow_threshold) as f64
                                / (force_shallow_threshold - prefer_shallow_threshold) as f64;
                            let use_shallow = (self.rng.next_u64() as f64 / u64::MAX as f64) < (0.5 + 0.5 * progress);
                            if use_shallow {
                                let idx = (self.rng.next_u64() as usize) % shallow.len();
                                shallow[idx]
                            } else {
                                let idx = (self.rng.next_u64() as usize) % alternatives.len();
                                alternatives[idx]
                            }
                        } else {
                            let idx = (self.rng.next_u64() as usize) % alternatives.len();
                            alternatives[idx]
                        }
                    } else {
                        // Normal random selection
                        let idx = (self.rng.next_u64() as usize) % alternatives.len();
                        alternatives[idx]
                    };

                    self.generate_node_into(chosen, depth + 1, buf)
                }
            },

            Node::Group(inner) => self.generate_node_into(inner, depth + 1, buf),

            Node::Optional(inner) => {
                // Compute expansion probability only when needed
                let expansion_probability = self.expansion_probability(depth);
                let threshold = (0.5 * expansion_probability * (u64::MAX as f64)) as u64;
                if expansion_probability > 0.0 && self.rng.next_u64() < threshold {
                    self.generate_node_into(inner, depth + 1, buf)
                } else {
                    Ok(())
                }
            }

            Node::Repeat(inner) => {
                let expansion_probability = self.expansion_probability(depth);
                if expansion_probability == 0.0 {
                    return Ok(());
                }
                let effective_max = ((self.config.max_repetitions as f64) * expansion_probability).ceil() as usize;
                let count = (self.rng.next_u64() as usize) % (effective_max + 1);
                for _ in 0..count {
                    self.generate_node_into(inner, depth + 1, buf)?;
                }
                Ok(())
            }

            Node::RegexExt(inner, kind) => {
                let expansion_probability = self.expansion_probability(depth);
                if expansion_probability == 0.0 {
                    return match kind {
                        RegexExtKind::Repeat1 => self.generate_node_into(inner, depth + 1, buf),
                        _ => Ok(()),
                    };
                }
                let effective_max = ((self.config.max_repetitions as f64) * expansion_probability).ceil() as usize;
                let (min, max) = match kind {
                    RegexExtKind::Repeat0 => (0, effective_max),
                    RegexExtKind::Repeat1 => (1, effective_max.max(1)),
                    RegexExtKind::Optional => (0, if expansion_probability > 0.5 { 1 } else { 0 }),
                };
                let range = max - min + 1;
                let count = min + (self.rng.next_u64() as usize) % range;
                for _ in 0..count {
                    self.generate_node_into(inner, depth + 1, buf)?;
                }
                Ok(())
            }

            Node::RegexString(pattern) => {
                self.generate_from_regex_into(pattern, buf)
            }

            Node::Unknown => Err(GeneratorError::UnknownNode),
        }
    }

    /// Compute expansion probability based on depth and backpressure config.
    /// Start reducing after `backpressure_start`, stop entirely after `backpressure_cutoff`.
    #[inline]
    fn expansion_probability(&self, depth: usize) -> f64 {
        let start = self.config.backpressure_start();
        let cutoff = self.config.backpressure_cutoff();
        if depth > cutoff {
            0.0
        } else if depth > start {
            (cutoff - depth) as f64 / (cutoff - start) as f64
        } else {
            1.0
        }
    }

    fn generate_from_regex_into(&mut self, pattern: &str, buf: &mut String) -> Result<(), GeneratorError> {
        use rand::Rng;
        use rand_regex::Regex;

        // Fast path: cache hit with single lookup (also updates LRU order)
        if let Some(regex) = self.regex_cache.get(pattern) {
            let mut adapter = RngAdapter(&mut self.rng);
            buf.push_str(&adapter.sample::<String, _>(regex));
            return Ok(());
        }

        // Slow path: compile, cache (with LRU eviction if full), and generate
        let compiled = Regex::compile(pattern, self.config.max_repetitions as u32)
            .map_err(|err| GeneratorError::InvalidRegex(format!("{}: {}", pattern, err)))?;
        self.regex_cache.put(pattern.to_string(), compiled);

        // SAFETY: We just inserted the pattern above, so it must exist in the cache.
        // The LRU cache only evicts the *least* recently used entry on capacity overflow,
        // not the most recently inserted one.
        let regex = self.regex_cache.get(pattern).expect("just inserted");
        let mut adapter = RngAdapter(&mut self.rng);
        buf.push_str(&adapter.sample::<String, _>(regex));
        Ok(())
    }

    // ==================== Invalid String Generation ====================

    /// Generate an invalid string from the first rule with controlled chaos.
    ///
    /// `temperature` controls the frequency and severity of faults:
    /// - `0.0`: Produces valid output (no faults)
    /// - `0.1`: Subtle faults (~2-5% of decision points affected)
    /// - `0.5`: Moderate faults (~10-25% affected)
    /// - `1.0`: Maximum chaos (all nodes can fault)
    ///
    /// # Examples
    /// ```rust
    /// use ebnf_generator::{Generator, Temperature};
    ///
    /// # fn main() {
    /// let grammar = ebnf::get_grammar(r#"test = "hello" ;"#).unwrap();
    /// let mut generator = Generator::with_seed(&grammar, 42);
    ///
    /// // Low temperature: mostly valid with occasional faults
    /// let mild = generator.generate_invalid(Temperature::new(0.1)).unwrap();
    ///
    /// // High temperature: more likely to produce invalid output
    /// let chaotic = generator.generate_invalid(Temperature::new(0.9)).unwrap();
    /// # }
    /// ```
    pub fn generate_invalid(&mut self, temperature: Temperature) -> Result<String, GeneratorError> {
        let first_rule = self
            .grammar
            .expressions
            .first()
            .ok_or_else(|| GeneratorError::UnknownRule("no rules in grammar".to_string()))?;

        self.generate_invalid_rule_impl(&first_rule.lhs, temperature.value())
    }

    /// Generate an invalid string from a specific rule with controlled chaos.
    pub fn generate_invalid_rule(&mut self, rule_name: &str, temperature: Temperature) -> Result<String, GeneratorError> {
        self.generate_invalid_rule_impl(rule_name, temperature.value())
    }

    fn generate_invalid_rule_impl(&mut self, rule_name: &str, temperature: f64) -> Result<String, GeneratorError> {
        let expr = self
            .rules
            .get(rule_name)
            .ok_or_else(|| GeneratorError::UnknownRule(rule_name.to_string()))?;
        let mut buf = String::with_capacity(256);
        self.generate_invalid_node_into(&expr.rhs, 0, temperature, &mut buf)?;
        Ok(buf)
    }

    /// Check if a fault should be injected at this decision point.
    /// Fault probability is reduced at higher depths to prevent stack overflow.
    #[inline]
    fn should_inject_fault(&mut self, temperature: f64, base_prob: f64, depth: usize) -> bool {
        if temperature == 0.0 || depth > FAULT_DEPTH_CUTOFF {
            return false;
        }
        // Reduce fault injection probability after FAULT_DEPTH_REDUCE_START
        let depth_factor = if depth > FAULT_DEPTH_REDUCE_START {
            ((FAULT_DEPTH_CUTOFF - depth) as f64) / (FAULT_DEPTH_CUTOFF - FAULT_DEPTH_REDUCE_START) as f64
        } else {
            1.0
        };
        if depth_factor <= 0.0 {
            return false;
        }
        // Use normalized probability comparison to avoid overflow
        let roll = self.rng.next_u64() as f64 / u64::MAX as f64;
        roll < temperature * base_prob * depth_factor
    }

    /// Get a severity value (0.0 to temperature) for fault intensity.
    #[inline]
    fn fault_severity(&mut self, temperature: f64) -> f64 {
        let roll = self.rng.next_u64() as f64 / u64::MAX as f64;
        roll * temperature
    }

    /// Mutate a string with various character-level faults.
    fn mutate_string(&mut self, s: &str, severity: f64) -> String {
        if s.is_empty() {
            return self.generate_garbage(severity);
        }

        let chars: Vec<char> = s.chars().collect();
        let mut result: Vec<char> = Vec::with_capacity(chars.len() + 4);

        // Fault type selection based on severity
        let fault_roll = self.rng.next_u64() as f64 / u64::MAX as f64;

        if fault_roll < 0.3 {
            // Deletion: remove some characters
            let delete_count = ((chars.len() as f64 * severity).ceil() as usize).max(1).min(chars.len());
            let start_idx = if chars.len() > delete_count {
                (self.rng.next_u64() as usize) % (chars.len() - delete_count + 1)
            } else {
                0
            };
            for (i, &c) in chars.iter().enumerate() {
                if i < start_idx || i >= start_idx + delete_count {
                    result.push(c);
                }
            }
        } else if fault_roll < 0.6 {
            // Insertion: add random characters
            let insert_count = ((4.0 * severity).ceil() as usize).max(1);
            let insert_pos = (self.rng.next_u64() as usize) % (chars.len() + 1);
            for (i, &c) in chars.iter().enumerate() {
                if i == insert_pos {
                    for _ in 0..insert_count {
                        result.push(self.random_printable_char());
                    }
                }
                result.push(c);
            }
            if insert_pos == chars.len() {
                for _ in 0..insert_count {
                    result.push(self.random_printable_char());
                }
            }
        } else {
            // Mutation: change some characters
            let mutate_count = ((chars.len() as f64 * severity).ceil() as usize).max(1);
            let mut mutated = 0;
            for &c in &chars {
                if mutated < mutate_count && self.rng.next_u64() % 3 == 0 {
                    result.push(self.similar_char(c));
                    mutated += 1;
                } else {
                    result.push(c);
                }
            }
            // Ensure at least one mutation
            if mutated == 0 && !result.is_empty() {
                let idx = (self.rng.next_u64() as usize) % result.len();
                result[idx] = self.similar_char(result[idx]);
            }
        }

        result.into_iter().collect()
    }

    /// Generate garbage characters into a buffer.
    #[inline]
    fn generate_garbage_into(&mut self, severity: f64, buf: &mut String) {
        let len = ((10.0 * severity).ceil() as usize).max(1);
        for _ in 0..len {
            buf.push(self.random_printable_char());
        }
    }

    /// Generate garbage characters.
    fn generate_garbage(&mut self, severity: f64) -> String {
        let mut result = String::new();
        self.generate_garbage_into(severity, &mut result);
        result
    }

    /// Get a random printable ASCII character.
    #[inline]
    fn random_printable_char(&mut self) -> char {
        const PRINTABLE: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz!@#$%^&*()-_=+[]{}|;:',.<>?/~`";
        PRINTABLE[(self.rng.next_u64() as usize) % PRINTABLE.len()] as char
    }

    /// Get a similar character (for typo-like mutations).
    fn similar_char(&mut self, c: char) -> char {
        // Common typo substitutions
        let similar = match c {
            'a' => ['s', 'q', 'z', 'A'],
            'b' => ['v', 'n', 'g', 'B'],
            'c' => ['x', 'v', 'd', 'C'],
            'd' => ['s', 'f', 'e', 'D'],
            'e' => ['w', 'r', 'd', 'E'],
            'f' => ['d', 'g', 'r', 'F'],
            'g' => ['f', 'h', 't', 'G'],
            'h' => ['g', 'j', 'y', 'H'],
            'i' => ['u', 'o', 'k', 'I'],
            'j' => ['h', 'k', 'u', 'J'],
            'k' => ['j', 'l', 'i', 'K'],
            'l' => ['k', ';', 'o', 'L'],
            'm' => ['n', ',', 'j', 'M'],
            'n' => ['b', 'm', 'h', 'N'],
            'o' => ['i', 'p', 'l', 'O'],
            'p' => ['o', '[', ';', 'P'],
            'q' => ['w', 'a', '1', 'Q'],
            'r' => ['e', 't', 'f', 'R'],
            's' => ['a', 'd', 'w', 'S'],
            't' => ['r', 'y', 'g', 'T'],
            'u' => ['y', 'i', 'j', 'U'],
            'v' => ['c', 'b', 'f', 'V'],
            'w' => ['q', 'e', 's', 'W'],
            'x' => ['z', 'c', 's', 'X'],
            'y' => ['t', 'u', 'h', 'Y'],
            'z' => ['a', 'x', 's', 'Z'],
            '0' => ['9', '1', 'o', 'O'],
            '1' => ['2', '0', 'l', 'I'],
            '2' => ['1', '3', 'w', '@'],
            '3' => ['2', '4', 'e', '#'],
            '4' => ['3', '5', 'r', '$'],
            '5' => ['4', '6', 't', '%'],
            '6' => ['5', '7', 'y', '^'],
            '7' => ['6', '8', 'u', '&'],
            '8' => ['7', '9', 'i', '*'],
            '9' => ['8', '0', 'o', '('],
            '+' => ['-', '=', '*', '1'],
            '-' => ['+', '_', '=', '0'],
            '*' => ['/', '+', '8', 'x'],
            '/' => ['*', '\\', '?', '.'],
            '(' => [')', '[', '{', '9'],
            ')' => ['(', ']', '}', '0'],
            _ => return self.random_printable_char(),
        };
        similar[(self.rng.next_u64() as usize) % similar.len()]
    }

    /// Inject unicode faults into a string.
    fn inject_unicode_fault(&mut self, s: &str, severity: f64) -> String {
        let chars: Vec<char> = s.chars().collect();
        let mut result = String::with_capacity(s.len() + 8);

        let fault_type = (self.rng.next_u64() as usize) % 3;

        match fault_type {
            0 => {
                // Zero-width character injection
                let zwchars = ['\u{200B}', '\u{200C}', '\u{200D}', '\u{FEFF}', '\u{00AD}'];
                let inject_count = ((chars.len() as f64 * severity).ceil() as usize).max(1);
                let mut injected = 0;
                for &c in &chars {
                    result.push(c);
                    if injected < inject_count && self.rng.next_u64() % 3 == 0 {
                        let zwc = zwchars[(self.rng.next_u64() as usize) % zwchars.len()];
                        result.push(zwc);
                        injected += 1;
                    }
                }
            }
            1 => {
                // Homoglyph substitution (Cyrillic look-alikes)
                for &c in &chars {
                    let homoglyph = match c {
                        'a' => '\u{0430}', // Cyrillic а
                        'c' => '\u{0441}', // Cyrillic с
                        'e' => '\u{0435}', // Cyrillic е
                        'o' => '\u{043E}', // Cyrillic о
                        'p' => '\u{0440}', // Cyrillic р
                        'x' => '\u{0445}', // Cyrillic х
                        'y' => '\u{0443}', // Cyrillic у
                        'A' => '\u{0410}', // Cyrillic А
                        'B' => '\u{0412}', // Cyrillic В
                        'C' => '\u{0421}', // Cyrillic С
                        'E' => '\u{0415}', // Cyrillic Е
                        'H' => '\u{041D}', // Cyrillic Н
                        'K' => '\u{041A}', // Cyrillic К
                        'M' => '\u{041C}', // Cyrillic М
                        'O' => '\u{041E}', // Cyrillic О
                        'P' => '\u{0420}', // Cyrillic Р
                        'T' => '\u{0422}', // Cyrillic Т
                        'X' => '\u{0425}', // Cyrillic Х
                        _ => c,
                    };
                    if homoglyph != c && (self.rng.next_u64() as f64 / u64::MAX as f64) < severity {
                        result.push(homoglyph);
                    } else {
                        result.push(c);
                    }
                }
            }
            _ => {
                // Unusual whitespace injection
                let ws_chars = ['\t', '\u{00A0}', '\u{2003}', '\u{2009}'];
                let inject_count = ((chars.len() as f64 * severity / 2.0).ceil() as usize).max(1);
                let mut injected = 0;
                for &c in &chars {
                    result.push(c);
                    if injected < inject_count && self.rng.next_u64() % 4 == 0 {
                        let ws = ws_chars[(self.rng.next_u64() as usize) % ws_chars.len()];
                        result.push(ws);
                        injected += 1;
                    }
                }
            }
        }

        result
    }

    /// Generate invalid content from a node with fault injection.
    fn generate_invalid_node_into(
        &mut self,
        node: &Node,
        depth: usize,
        temperature: f64,
        buf: &mut String,
    ) -> Result<(), GeneratorError> {
        // Soft depth limit: truncate instead of failing
        if depth > self.config.max_depth {
            return Ok(());
        }

        // After INVALID_GEN_FALLBACK_DEPTH, fall back to valid generation to prevent
        // stack overflow from compounding faults in recursive grammars
        if depth > INVALID_GEN_FALLBACK_DEPTH {
            return self.generate_node_into(node, depth, buf);
        }

        match node {
            Node::String(s) => {
                if self.should_inject_fault(temperature, FAULT_PROB_LITERAL, depth) {
                    let severity = self.fault_severity(temperature);
                    let fault_type = (self.rng.next_u64() as usize) % 10;
                    match fault_type {
                        0..=3 => {
                            // Mutation (40%)
                            buf.push_str(&self.mutate_string(s, severity));
                        }
                        4..=5 => {
                            // Unicode fault (20%)
                            buf.push_str(&self.inject_unicode_fault(s, severity));
                        }
                        6..=7 => {
                            // Intra-literal whitespace (20%)
                            let chars: Vec<char> = s.chars().collect();
                            for (i, &c) in chars.iter().enumerate() {
                                buf.push(c);
                                if i < chars.len() - 1 && self.rng.next_u64() % 3 == 0 {
                                    buf.push(' ');
                                }
                            }
                        }
                        8 => {
                            // Empty string (10%)
                            // Don't push anything
                        }
                        _ => {
                            // Garbage replacement (10%)
                            self.generate_garbage_into(severity, buf);
                        }
                    }
                } else {
                    buf.push_str(s);
                }
                Ok(())
            }

            Node::Terminal(name) => {
                // Substitutions are never faulted - user wants exact placeholder
                if let Some(placeholder) = self.substitutions.get(name.as_str()) {
                    buf.push_str(placeholder);
                    return Ok(());
                }
                // Only inject at shallow depth to avoid stack overflow from wrong rule substitution
                if self.should_inject_fault(temperature, FAULT_PROB_TERMINAL, depth) && temperature > 0.5 && depth < TERMINAL_FAULT_MAX_DEPTH {
                    let severity = self.fault_severity(temperature);
                    let fault_type = (self.rng.next_u64() as usize) % 10;
                    match fault_type {
                        0..=2 => {
                            // Wrong rule substitution (30% of faults, high temp only, shallow depth)
                            // Use valid generation to avoid infinite recursion
                            let rule_count = self.rules.len();
                            if rule_count > 1 {
                                // Select a random rule that isn't the current one
                                let skip_count = (self.rng.next_u64() as usize) % (rule_count - 1);
                                let other = self.rules.keys()
                                    .filter(|&&r| r != name.as_str())
                                    .nth(skip_count);
                                if let Some(&other_name) = other {
                                    let expr = self.rules.get(other_name).unwrap();
                                    // Use valid generation for substituted rule to prevent recursion issues
                                    return self.generate_node_into(&expr.rhs, depth + 1, buf);
                                }
                            }
                            // Fallback: generate normally
                            let expr = self.rules.get(name.as_str())
                                .ok_or_else(|| GeneratorError::UnknownRule(name.clone()))?;
                            self.generate_invalid_node_into(&expr.rhs, depth + 1, temperature, buf)
                        }
                        3..=5 => {
                            // Empty (30% of faults)
                            Ok(())
                        }
                        _ => {
                            // Garbage (40% of faults)
                            self.generate_garbage_into(severity, buf);
                            Ok(())
                        }
                    }
                } else {
                    let expr = self.rules.get(name.as_str())
                        .ok_or_else(|| GeneratorError::UnknownRule(name.clone()))?;
                    self.generate_invalid_node_into(&expr.rhs, depth + 1, temperature, buf)
                }
            }

            Node::Multiple(nodes) => {
                if self.should_inject_fault(temperature, FAULT_PROB_CONCATENATION, depth) && nodes.len() > 1 {
                    let severity = self.fault_severity(temperature);
                    let fault_type = (self.rng.next_u64() as usize) % 10;
                    match fault_type {
                        0..=3 => {
                            // Skip element (40%)
                            let skip_idx = (self.rng.next_u64() as usize) % nodes.len();
                            for (i, n) in nodes.iter().enumerate() {
                                if i != skip_idx {
                                    self.generate_invalid_node_into(n, depth + 1, temperature, buf)?;
                                }
                            }
                        }
                        4..=5 => {
                            // Duplicate element (20%)
                            let dup_idx = (self.rng.next_u64() as usize) % nodes.len();
                            for (i, n) in nodes.iter().enumerate() {
                                self.generate_invalid_node_into(n, depth + 1, temperature, buf)?;
                                if i == dup_idx {
                                    self.generate_invalid_node_into(n, depth + 1, temperature, buf)?;
                                }
                            }
                        }
                        6..=7 => {
                            // Swap adjacent (20%)
                            let mut order: Vec<usize> = (0..nodes.len()).collect();
                            if nodes.len() >= 2 {
                                let swap_idx = (self.rng.next_u64() as usize) % (nodes.len() - 1);
                                order.swap(swap_idx, swap_idx + 1);
                            }
                            for &i in &order {
                                self.generate_invalid_node_into(&nodes[i], depth + 1, temperature, buf)?;
                            }
                        }
                        _ => {
                            // Early termination (20%)
                            let stop_at = ((nodes.len() as f64 * (1.0 - severity)).ceil() as usize).max(1);
                            for n in nodes.iter().take(stop_at) {
                                self.generate_invalid_node_into(n, depth + 1, temperature, buf)?;
                            }
                        }
                    }
                    Ok(())
                } else {
                    for n in nodes {
                        self.generate_invalid_node_into(n, depth + 1, temperature, buf)?;
                    }
                    Ok(())
                }
            }

            Node::Symbol(left, op, right) => match op {
                SymbolKind::Concatenation => {
                    if self.should_inject_fault(temperature, FAULT_PROB_CONCATENATION, depth) {
                        let fault_type = (self.rng.next_u64() as usize) % 10;
                        match fault_type {
                            0..=3 => {
                                // Skip one side (40%)
                                if self.rng.next_u64() % 2 == 0 {
                                    self.generate_invalid_node_into(left, depth + 1, temperature, buf)
                                } else {
                                    self.generate_invalid_node_into(right, depth + 1, temperature, buf)
                                }
                            }
                            4..=5 => {
                                // Swap order (20%)
                                self.generate_invalid_node_into(right, depth + 1, temperature, buf)?;
                                self.generate_invalid_node_into(left, depth + 1, temperature, buf)
                            }
                            6..=7 => {
                                // Duplicate one side (20%)
                                self.generate_invalid_node_into(left, depth + 1, temperature, buf)?;
                                self.generate_invalid_node_into(left, depth + 1, temperature, buf)?;
                                self.generate_invalid_node_into(right, depth + 1, temperature, buf)
                            }
                            _ => {
                                // Normal with children faulting (20%)
                                self.generate_invalid_node_into(left, depth + 1, temperature, buf)?;
                                self.generate_invalid_node_into(right, depth + 1, temperature, buf)
                            }
                        }
                    } else {
                        self.generate_invalid_node_into(left, depth + 1, temperature, buf)?;
                        self.generate_invalid_node_into(right, depth + 1, temperature, buf)
                    }
                }
                SymbolKind::Alternation => {
                    let alternatives = collect_alternatives(node);

                    // Choose alternative with shallow preference at depth
                    let prefer_shallow_threshold = self.config.max_depth / 2;
                    let force_shallow_threshold = self.config.max_depth * 4 / 5;

                    let choose_idx = |rng: &mut R, alts: &[&Node], depth: usize| -> usize {
                        if depth >= force_shallow_threshold {
                            let shallow_indices: Vec<_> = alts.iter().enumerate()
                                .filter(|(_, n)| !node_contains_terminal(n))
                                .map(|(i, _)| i)
                                .collect();
                            if !shallow_indices.is_empty() {
                                return shallow_indices[(rng.next_u64() as usize) % shallow_indices.len()];
                            }
                        } else if depth >= prefer_shallow_threshold {
                            let shallow_indices: Vec<_> = alts.iter().enumerate()
                                .filter(|(_, n)| !node_contains_terminal(n))
                                .map(|(i, _)| i)
                                .collect();
                            if !shallow_indices.is_empty() {
                                let progress = (depth - prefer_shallow_threshold) as f64
                                    / (force_shallow_threshold - prefer_shallow_threshold) as f64;
                                let use_shallow = (rng.next_u64() as f64 / u64::MAX as f64) < (0.5 + 0.5 * progress);
                                if use_shallow {
                                    return shallow_indices[(rng.next_u64() as usize) % shallow_indices.len()];
                                }
                            }
                        }
                        (rng.next_u64() as usize) % alts.len()
                    };

                    if self.should_inject_fault(temperature, FAULT_PROB_ALTERNATION, depth) {
                        let severity = self.fault_severity(temperature);
                        let fault_type = (self.rng.next_u64() as usize) % 10;
                        match fault_type {
                            0..=4 => {
                                // Invalid branch (garbage) (50%)
                                self.generate_garbage_into(severity, buf);
                                Ok(())
                            }
                            5..=7 => {
                                // Mixed branches (concatenate outputs from multiple branches) (30%)
                                let idx1 = choose_idx(&mut self.rng, &alternatives, depth);
                                let idx2 = choose_idx(&mut self.rng, &alternatives, depth);
                                self.generate_invalid_node_into(alternatives[idx1], depth + 1, temperature, buf)?;
                                self.generate_invalid_node_into(alternatives[idx2], depth + 1, temperature, buf)
                            }
                            _ => {
                                // Normal selection with child faulting (20%)
                                let idx = choose_idx(&mut self.rng, &alternatives, depth);
                                self.generate_invalid_node_into(alternatives[idx], depth + 1, temperature, buf)
                            }
                        }
                    } else {
                        let idx = choose_idx(&mut self.rng, &alternatives, depth);
                        self.generate_invalid_node_into(alternatives[idx], depth + 1, temperature, buf)
                    }
                }
            },

            Node::Group(inner) => {
                if self.should_inject_fault(temperature, FAULT_PROB_GROUP, depth) {
                    let fault_type = (self.rng.next_u64() as usize) % 10;
                    match fault_type {
                        0..=3 => {
                            // Incomplete recursion simulation (missing close) - add opening marker (40%)
                            buf.push('(');
                            self.generate_invalid_node_into(inner, depth + 1, temperature, buf)
                        }
                        4..=5 => {
                            // Extra closing (20%)
                            self.generate_invalid_node_into(inner, depth + 1, temperature, buf)?;
                            buf.push(')');
                            Ok(())
                        }
                        _ => {
                            // Normal with child faulting (40%)
                            self.generate_invalid_node_into(inner, depth + 1, temperature, buf)
                        }
                    }
                } else {
                    self.generate_invalid_node_into(inner, depth + 1, temperature, buf)
                }
            }

            Node::Optional(inner) => {
                // Skip is valid, so we focus on duplication
                if self.should_inject_fault(temperature, FAULT_PROB_OPTIONAL, depth) {
                    // Duplicate content (make optional appear multiple times)
                    let dup_count = 1 + (self.rng.next_u64() as usize) % 3;
                    for _ in 0..dup_count {
                        self.generate_invalid_node_into(inner, depth + 1, temperature, buf)?;
                    }
                    Ok(())
                } else {
                    let expansion_probability = self.expansion_probability(depth);
                    let threshold = (0.5 * expansion_probability * (u64::MAX as f64)) as u64;
                    if expansion_probability > 0.0 && self.rng.next_u64() < threshold {
                        self.generate_invalid_node_into(inner, depth + 1, temperature, buf)
                    } else {
                        Ok(())
                    }
                }
            }

            Node::Repeat(inner) => {
                // Repetition bugs are valuable for parser testing
                if self.should_inject_fault(temperature, FAULT_PROB_REPEAT, depth) {
                    let fault_type = (self.rng.next_u64() as usize) % 10;
                    match fault_type {
                        0..=4 => {
                            // Overcount: generate 2x max_repetitions (50%)
                            let count = self.config.max_repetitions + 2;
                            for _ in 0..count {
                                self.generate_invalid_node_into(inner, depth + 1, temperature, buf)?;
                            }
                            Ok(())
                        }
                        _ => {
                            // Normal behavior with child faulting (50%)
                            let expansion_probability = self.expansion_probability(depth);
                            let effective_max = ((self.config.max_repetitions as f64) * expansion_probability).ceil() as usize;
                            let count = (self.rng.next_u64() as usize) % (effective_max + 1);
                            for _ in 0..count {
                                self.generate_invalid_node_into(inner, depth + 1, temperature, buf)?;
                            }
                            Ok(())
                        }
                    }
                } else {
                    let expansion_probability = self.expansion_probability(depth);
                    if expansion_probability == 0.0 {
                        return Ok(());
                    }
                    let effective_max = ((self.config.max_repetitions as f64) * expansion_probability).ceil() as usize;
                    let count = (self.rng.next_u64() as usize) % (effective_max + 1);
                    for _ in 0..count {
                        self.generate_invalid_node_into(inner, depth + 1, temperature, buf)?;
                    }
                    Ok(())
                }
            }

            Node::RegexExt(inner, kind) => {
                if self.should_inject_fault(temperature, FAULT_PROB_REGEX_EXT, depth) {
                    let fault_type = (self.rng.next_u64() as usize) % 10;
                    match fault_type {
                        0..=2 => {
                            // Undercount (30%): for + generate 0, for others go below min
                            match kind {
                                RegexExtKind::Repeat1 => {
                                    // Generate 0 items for + (which requires 1+)
                                    Ok(())
                                }
                                _ => {
                                    // Normal for optional/repeat0
                                    self.generate_invalid_node_into(inner, depth + 1, temperature, buf)
                                }
                            }
                        }
                        3..=5 => {
                            // Overcount (30%): 2x max
                            let count = self.config.max_repetitions + 2;
                            for _ in 0..count {
                                self.generate_invalid_node_into(inner, depth + 1, temperature, buf)?;
                            }
                            Ok(())
                        }
                        6..=7 => {
                            // Off-by-one bounds (20%)
                            let expansion_probability = self.expansion_probability(depth);
                            let effective_max = ((self.config.max_repetitions as f64) * expansion_probability).ceil() as usize;
                            let (min, max) = match kind {
                                RegexExtKind::Repeat0 => (0, effective_max),
                                RegexExtKind::Repeat1 => (1, effective_max.max(1)),
                                RegexExtKind::Optional => (0, 1),
                            };
                            // Off by one: either min-1 (if min > 0) or max+1
                            let count = if min > 0 && self.rng.next_u64() % 2 == 0 {
                                min - 1
                            } else {
                                max + 1
                            };
                            for _ in 0..count {
                                self.generate_invalid_node_into(inner, depth + 1, temperature, buf)?;
                            }
                            Ok(())
                        }
                        _ => {
                            // Normal with child faulting (20%)
                            let expansion_probability = self.expansion_probability(depth);
                            let effective_max = ((self.config.max_repetitions as f64) * expansion_probability).ceil() as usize;
                            let (min, max) = match kind {
                                RegexExtKind::Repeat0 => (0, effective_max),
                                RegexExtKind::Repeat1 => (1, effective_max.max(1)),
                                RegexExtKind::Optional => (0, if expansion_probability > 0.5 { 1 } else { 0 }),
                            };
                            let range = max - min + 1;
                            let count = min + (self.rng.next_u64() as usize) % range;
                            for _ in 0..count {
                                self.generate_invalid_node_into(inner, depth + 1, temperature, buf)?;
                            }
                            Ok(())
                        }
                    }
                } else {
                    let expansion_probability = self.expansion_probability(depth);
                    if expansion_probability == 0.0 {
                        return match kind {
                            RegexExtKind::Repeat1 => self.generate_invalid_node_into(inner, depth + 1, temperature, buf),
                            _ => Ok(()),
                        };
                    }
                    let effective_max = ((self.config.max_repetitions as f64) * expansion_probability).ceil() as usize;
                    let (min, max) = match kind {
                        RegexExtKind::Repeat0 => (0, effective_max),
                        RegexExtKind::Repeat1 => (1, effective_max.max(1)),
                        RegexExtKind::Optional => (0, if expansion_probability > 0.5 { 1 } else { 0 }),
                    };
                    let range = max - min + 1;
                    let count = min + (self.rng.next_u64() as usize) % range;
                    for _ in 0..count {
                        self.generate_invalid_node_into(inner, depth + 1, temperature, buf)?;
                    }
                    Ok(())
                }
            }

            Node::RegexString(pattern) => {
                if self.should_inject_fault(temperature, FAULT_PROB_REGEX_STRING, depth) {
                    let severity = self.fault_severity(temperature);
                    // Generate valid regex output, then mutate it
                    let mut temp_buf = String::new();
                    self.generate_from_regex_into(pattern, &mut temp_buf)?;

                    let fault_type = (self.rng.next_u64() as usize) % 10;
                    match fault_type {
                        0..=4 => {
                            // Mutate output (50%)
                            buf.push_str(&self.mutate_string(&temp_buf, severity));
                        }
                        5..=6 => {
                            // Truncate (20%)
                            let truncate_at = if temp_buf.is_empty() {
                                0
                            } else {
                                let chars: Vec<char> = temp_buf.chars().collect();
                                let keep = ((chars.len() as f64 * (1.0 - severity)).ceil() as usize).max(1);
                                chars.iter().take(keep).collect::<String>().len()
                            };
                            buf.push_str(&temp_buf[..truncate_at]);
                        }
                        7..=8 => {
                            // Inject chars (20%)
                            let chars: Vec<char> = temp_buf.chars().collect();
                            let inject_pos = if chars.is_empty() { 0 } else { (self.rng.next_u64() as usize) % chars.len() };
                            for (i, c) in chars.iter().enumerate() {
                                if i == inject_pos {
                                    buf.push(self.random_printable_char());
                                }
                                buf.push(*c);
                            }
                        }
                        _ => {
                            // Unicode fault (10%)
                            buf.push_str(&self.inject_unicode_fault(&temp_buf, severity));
                        }
                    }
                    Ok(())
                } else {
                    self.generate_from_regex_into(pattern, buf)
                }
            }

            Node::Unknown => Err(GeneratorError::UnknownNode),
        }
    }
}

/// Collect all leaf alternatives from an alternation chain into a vector.
/// Uses iterative traversal with explicit stack to avoid unbounded recursion.
/// This is O(n) where n is the number of alternatives.
#[inline]
fn collect_alternatives(node: &Node) -> Vec<&Node> {
    let mut alternatives = Vec::new();
    let mut stack = vec![node];

    while let Some(current) = stack.pop() {
        match current {
            Node::Symbol(left, SymbolKind::Alternation, right) => {
                // Push right first so left is processed first (maintains order)
                stack.push(right);
                stack.push(left);
            }
            _ => alternatives.push(current),
        }
    }
    alternatives
}

/// Check if a node contains any Terminal (rule reference) nodes.
/// Used to identify "shallow" alternatives that don't recurse into other rules.
fn node_contains_terminal(node: &Node) -> bool {
    match node {
        Node::Terminal(_) => true,
        Node::String(_) | Node::RegexString(_) | Node::Unknown => false,
        Node::Group(inner) | Node::Optional(inner) | Node::Repeat(inner) => {
            node_contains_terminal(inner)
        }
        Node::RegexExt(inner, _) => node_contains_terminal(inner),
        Node::Multiple(nodes) => nodes.iter().any(node_contains_terminal),
        Node::Symbol(left, _, right) => {
            node_contains_terminal(left) || node_contains_terminal(right)
        }
    }
}

#[cfg(test)]
mod tests {
    /// Arithmetic expression validator using recursive descent parsing.
    /// Test-only module for validating generated arithmetic expressions.
    pub(super) mod arithmetic {
        use thiserror::Error;

        /// Maximum recursion depth for the arithmetic parser to prevent stack overflow.
        const MAX_PARSE_DEPTH: usize = 100;

        #[derive(Error, Debug, PartialEq)]
        pub enum ValidationError {
            #[error("unexpected character '{0}' at position {1}")]
            UnexpectedChar(char, usize),
            #[error("unexpected end of input")]
            UnexpectedEnd,
            #[error("expected expression at position {0}")]
            ExpectedExpression(usize),
            #[error("trailing characters after position {0}")]
            TrailingChars(usize),
            #[error("expression nesting too deep (max depth: {0})")]
            TooDeep(usize),
        }

        #[derive(Debug, Clone, PartialEq)]
        enum Token {
            Number(String),
            Plus,
            Minus,
            Star,
            Slash,
            LParen,
            RParen,
            Eof,
        }

        struct Lexer<'a> {
            input: &'a str,
            chars: Vec<char>,
            pos: usize,
        }

        impl<'a> Lexer<'a> {
            fn new(input: &'a str) -> Self {
                Self {
                    input,
                    chars: input.chars().collect(),
                    pos: 0,
                }
            }

            fn skip_whitespace(&mut self) {
                while self.pos < self.chars.len() && self.chars[self.pos].is_whitespace() {
                    self.pos += 1;
                }
            }

            fn next_token(&mut self) -> Result<Token, ValidationError> {
                self.skip_whitespace();

                if self.pos >= self.chars.len() {
                    return Ok(Token::Eof);
                }

                let c = self.chars[self.pos];

                if c.is_ascii_digit() {
                    let start = self.pos;
                    while self.pos < self.chars.len() && self.chars[self.pos].is_ascii_digit() {
                        self.pos += 1;
                    }
                    return Ok(Token::Number(self.input[start..self.pos].to_string()));
                }

                self.pos += 1;
                match c {
                    '+' => Ok(Token::Plus),
                    '-' => Ok(Token::Minus),
                    '*' => Ok(Token::Star),
                    '/' => Ok(Token::Slash),
                    '(' => Ok(Token::LParen),
                    ')' => Ok(Token::RParen),
                    _ => Err(ValidationError::UnexpectedChar(c, self.pos - 1)),
                }
            }

            fn current_pos(&self) -> usize {
                self.pos
            }
        }

        struct Parser<'a> {
            lexer: Lexer<'a>,
            current: Token,
            depth: usize,
        }

        impl<'a> Parser<'a> {
            fn new(input: &'a str) -> Result<Self, ValidationError> {
                let mut lexer = Lexer::new(input);
                let current = lexer.next_token()?;
                Ok(Self { lexer, current, depth: 0 })
            }

            fn check_depth(&self) -> Result<(), ValidationError> {
                if self.depth > MAX_PARSE_DEPTH {
                    Err(ValidationError::TooDeep(MAX_PARSE_DEPTH))
                } else {
                    Ok(())
                }
            }

            fn advance(&mut self) -> Result<(), ValidationError> {
                self.current = self.lexer.next_token()?;
                Ok(())
            }

            /// expression → term ( ("+" | "-") term )*
            fn parse_expression(&mut self) -> Result<(), ValidationError> {
                self.parse_term()?;

                loop {
                    match &self.current {
                        Token::Plus | Token::Minus => {
                            self.advance()?;
                            self.parse_term()?;
                        }
                        _ => break,
                    }
                }

                Ok(())
            }

            /// term → factor ( ("*" | "/") factor )*
            fn parse_term(&mut self) -> Result<(), ValidationError> {
                self.parse_factor()?;

                loop {
                    match &self.current {
                        Token::Star | Token::Slash => {
                            self.advance()?;
                            self.parse_factor()?;
                        }
                        _ => break,
                    }
                }

                Ok(())
            }

            /// factor → "-"? atom
            fn parse_factor(&mut self) -> Result<(), ValidationError> {
                if self.current == Token::Minus {
                    self.advance()?;
                }
                self.parse_atom()
            }

            /// atom → number | "(" expression ")"
            fn parse_atom(&mut self) -> Result<(), ValidationError> {
                match &self.current {
                    Token::Number(_) => {
                        self.advance()?;
                        Ok(())
                    }
                    Token::LParen => {
                        self.depth += 1;
                        self.check_depth()?;
                        self.advance()?;
                        self.parse_expression()?;
                        self.depth -= 1;
                        if self.current != Token::RParen {
                            return Err(ValidationError::ExpectedExpression(self.lexer.current_pos()));
                        }
                        self.advance()?;
                        Ok(())
                    }
                    Token::Eof => Err(ValidationError::UnexpectedEnd),
                    _ => Err(ValidationError::ExpectedExpression(self.lexer.current_pos())),
                }
            }

            fn parse(&mut self) -> Result<(), ValidationError> {
                // Handle empty input
                if self.current == Token::Eof {
                    return Err(ValidationError::UnexpectedEnd);
                }

                self.parse_expression()?;

                if self.current != Token::Eof {
                    return Err(ValidationError::TrailingChars(self.lexer.current_pos()));
                }

                Ok(())
            }
        }

        /// Validate that a string is a valid arithmetic expression.
        pub fn is_valid(expression: &str) -> Result<(), ValidationError> {
            let mut parser = Parser::new(expression)?;
            parser.parse()
        }
    }
    use super::*;

    mod temperature_tests {
        use super::*;

        #[test]
        fn temperature_clamps_below_zero() {
            let t = Temperature::new(-0.5);
            assert_eq!(t.value(), 0.0);
        }

        #[test]
        fn temperature_clamps_above_one() {
            let t = Temperature::new(1.5);
            assert_eq!(t.value(), 1.0);
        }

        #[test]
        fn temperature_preserves_valid_values() {
            let t = Temperature::new(0.5);
            assert_eq!(t.value(), 0.5);

            let t = Temperature::new(0.0);
            assert_eq!(t.value(), 0.0);

            let t = Temperature::new(1.0);
            assert_eq!(t.value(), 1.0);
        }

        #[test]
        fn temperature_default() {
            let t = Temperature::default();
            assert_eq!(t.value(), 0.5);
        }

        #[test]
        fn temperature_from_f64() {
            let t: Temperature = 0.3.into();
            assert_eq!(t.value(), 0.3);

            let t: Temperature = (-1.0).into();
            assert_eq!(t.value(), 0.0);
        }

        #[test]
        fn temperature_presets() {
            assert_eq!(Temperature::SUBTLE.value(), 0.1);
            assert_eq!(Temperature::MODERATE.value(), 0.5);
            assert_eq!(Temperature::CHAOS.value(), 1.0);
        }
    }

    const ARITHMETIC_GRAMMAR: &str = r#"
expression = term , { ( "+" | "-" ) , term } ;
term = factor , { ( "*" | "/" ) , factor } ;
factor = [ "-" ] , atom ;
atom = number | "(" , expression , ")" ;
number = digit , { digit } ;
digit = "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" ;
"#;

    mod validator_tests {
        use super::arithmetic::{is_valid, ValidationError};

        #[test]
        fn valid_numbers() {
            assert!(is_valid("123").is_ok());
            assert!(is_valid("0").is_ok());
            assert!(is_valid("999").is_ok());
        }

        #[test]
        fn valid_simple_operations() {
            assert!(is_valid("1+2").is_ok());
            assert!(is_valid("1-2").is_ok());
            assert!(is_valid("1*2").is_ok());
            assert!(is_valid("1/2").is_ok());
        }

        #[test]
        fn valid_with_whitespace() {
            assert!(is_valid("1 + 2").is_ok());
            assert!(is_valid("  1  +  2  ").is_ok());
            assert!(is_valid("1 +2").is_ok());
        }

        #[test]
        fn valid_unary_minus() {
            assert!(is_valid("-1").is_ok());
            assert!(is_valid("-1-1").is_ok());
            assert!(is_valid("1+-2").is_ok()); // binary plus, unary minus
            assert!(is_valid("1--2").is_ok()); // binary minus, unary minus
        }

        #[test]
        fn valid_parentheses() {
            assert!(is_valid("(1+2)").is_ok());
            assert!(is_valid("(1+2)*3").is_ok());
            assert!(is_valid("-(1+1)").is_ok());
            assert!(is_valid("((1))").is_ok());
        }

        #[test]
        fn valid_complex() {
            assert!(is_valid("1+2*3").is_ok());
            assert!(is_valid("(1+2)*(3-4)").is_ok());
            assert!(is_valid("-1*-2+-3").is_ok());
        }

        #[test]
        fn invalid_empty() {
            assert!(matches!(is_valid(""), Err(ValidationError::UnexpectedEnd)));
        }

        #[test]
        fn invalid_trailing_operator() {
            assert!(is_valid("1+").is_err());
            assert!(is_valid("12+").is_err());
        }

        #[test]
        fn invalid_double_binary_operators() {
            assert!(is_valid("1++2").is_err()); // ++ is not valid (both as binary)
            assert!(is_valid("1**2").is_err());
        }

        #[test]
        fn invalid_adjacent_numbers() {
            assert!(is_valid("1 2").is_err());
            assert!(is_valid("1 23").is_err());
            assert!(is_valid("1 2 3").is_err());
            assert!(is_valid("1 2+3").is_err());
        }

        #[test]
        fn invalid_unbalanced_parens() {
            assert!(is_valid("(1+2").is_err());
            assert!(is_valid("1+2)").is_err());
        }

        #[test]
        fn depth_limit_exceeded() {
            // Create deeply nested expression that exceeds MAX_PARSE_DEPTH (100)
            let mut expr = String::new();
            for _ in 0..110 {
                expr.push('(');
            }
            expr.push('1');
            for _ in 0..110 {
                expr.push(')');
            }
            let result = is_valid(&expr);
            assert!(matches!(result, Err(ValidationError::TooDeep(_))));
        }

        #[test]
        fn depth_limit_not_exceeded() {
            // Create moderately nested expression under MAX_PARSE_DEPTH
            let mut expr = String::new();
            for _ in 0..50 {
                expr.push('(');
            }
            expr.push('1');
            for _ in 0..50 {
                expr.push(')');
            }
            assert!(is_valid(&expr).is_ok());
        }
    }

    mod iterator_tests {
        use super::*;

        #[test]
        fn iter_generates_multiple_strings() {
            let grammar = ebnf::get_grammar(r#"digit = "0" | "1" | "2" ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);

            let strings: Vec<_> = generator.iter()
                .take(10)
                .filter_map(Result::ok)
                .collect();

            assert_eq!(strings.len(), 10);
            // All should be single digits 0, 1, or 2
            for s in &strings {
                assert!(["0", "1", "2"].contains(&s.as_str()));
            }
        }

        #[test]
        fn iter_is_deterministic() {
            let grammar = ebnf::get_grammar(r#"choice = "a" | "b" | "c" | "d" ;"#).unwrap();

            let mut gen1 = Generator::with_seed(&grammar, 42);
            let mut gen2 = Generator::with_seed(&grammar, 42);

            let results1: Vec<_> = gen1.iter().take(5).collect();
            let results2: Vec<_> = gen2.iter().take(5).collect();

            assert_eq!(results1.len(), results2.len());
            for (r1, r2) in results1.iter().zip(results2.iter()) {
                assert_eq!(r1.as_ref().ok(), r2.as_ref().ok());
            }
        }

        #[test]
        fn iter_different_seeds_produce_variation() {
            let grammar = ebnf::get_grammar(r#"choice = "a" | "b" | "c" | "d" ;"#).unwrap();

            let mut gen1 = Generator::with_seed(&grammar, 1);
            let mut gen2 = Generator::with_seed(&grammar, 2);

            let results1: Vec<String> = gen1.iter()
                .take(20)
                .filter_map(Result::ok)
                .collect();
            let results2: Vec<String> = gen2.iter()
                .take(20)
                .filter_map(Result::ok)
                .collect();

            // With different seeds, at least some should differ
            let mut any_different = false;
            for (r1, r2) in results1.iter().zip(results2.iter()) {
                if r1 != r2 {
                    any_different = true;
                    break;
                }
            }
            assert!(any_different, "Different seeds should produce different output");
        }
    }

    mod generator_tests {
        use super::*;
        use super::arithmetic;

        fn get_grammar() -> Grammar {
            ebnf::get_grammar(ARITHMETIC_GRAMMAR).unwrap()
        }

        #[test]
        fn determinism_same_seed() {
            let grammar = get_grammar();
            let mut generator1 = Generator::with_seed(&grammar, 42);
            let mut generator2 = Generator::with_seed(&grammar, 42);

            for _ in 0..10 {
                assert_eq!(generator1.generate().unwrap(), generator2.generate().unwrap());
            }
        }

        #[test]
        fn variation_different_seeds() {
            let grammar = get_grammar();
            let mut generator1 = Generator::with_seed(&grammar, 1);
            let mut generator2 = Generator::with_seed(&grammar, 2);

            // Generate multiple times - at least some should differ
            let mut any_different = false;
            for _ in 0..20 {
                if generator1.generate().unwrap() != generator2.generate().unwrap() {
                    any_different = true;
                    break;
                }
            }
            assert!(any_different, "Different seeds should produce different outputs");
        }

        #[test]
        fn generated_expressions_are_valid() {
            let grammar = get_grammar();

            for seed in 0..100 {
                let mut generator = Generator::with_seed(&grammar, seed);
                let expr = generator.generate().unwrap();
                assert!(
                    arithmetic::is_valid(&expr).is_ok(),
                    "Invalid expression generated with seed {}: '{}'",
                    seed,
                    expr
                );
            }
        }

        #[test]
        fn unknown_rule_error() {
            let grammar = get_grammar();
            let mut generator = Generator::with_seed(&grammar, 42);
            let result = generator.generate_rule("nonexistent");
            assert!(matches!(result, Err(GeneratorError::UnknownRule(_))));
        }

        #[test]
        fn max_depth_returns_error() {
            // Use a very simple recursive grammar that will definitely exceed depth 5
            // This should fail with MaxDepthExceeded after exhausting retries
            let grammar = ebnf::get_grammar(r#"a = a ;"#).unwrap();
            let config = GeneratorConfig {
                max_depth: 5,
                max_repetitions: 5,
                max_generation_attempts: 10,
            };
            let mut generator = Generator::with_config(&grammar, ChaChaRng::from_seed(42), config);
            let result = generator.generate();
            // Should fail with MaxDepthExceeded since the grammar is infinitely recursive
            assert!(matches!(result, Err(GeneratorError::MaxDepthExceeded { .. })));
        }

        #[test]
        fn invalid_regex_error() {
            // Invalid regex pattern (unclosed character class)
            let grammar = ebnf::get_grammar(r#"test = #'[' ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);
            let result = generator.generate();
            assert!(matches!(result, Err(GeneratorError::InvalidRegex(_))));
        }

        #[test]
        fn empty_grammar_error() {
            // Empty grammar (no rules)
            let grammar = Grammar { expressions: vec![] };
            let mut generator = Generator::with_seed(&grammar, 42);
            let result = generator.generate();
            assert!(matches!(result, Err(GeneratorError::UnknownRule(_))));
        }

        #[test]
        fn max_depth_config_edge() {
            // Test low depth works for simple non-recursive grammar
            let grammar = ebnf::get_grammar(r#"test = "hello" ;"#).unwrap();
            let config = GeneratorConfig {
                max_depth: 10,
                max_repetitions: 1,
                max_generation_attempts: 10,
            };
            let mut generator = Generator::with_config(&grammar, ChaChaRng::from_seed(42), config);
            let result = generator.generate();
            assert_eq!(result.unwrap(), "hello");
        }

        #[test]
        #[should_panic(expected = "max_depth must be positive")]
        fn with_config_panics_on_zero_max_depth() {
            let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
            let config = GeneratorConfig {
                max_depth: 0,
                max_repetitions: 5,
                max_generation_attempts: 10,
            };
            Generator::with_config(&grammar, ChaChaRng::from_seed(42), config);
        }

        #[test]
        #[should_panic(expected = "max_repetitions must be positive")]
        fn with_config_panics_on_zero_max_repetitions() {
            let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
            let config = GeneratorConfig {
                max_depth: 500,
                max_repetitions: 0,
                max_generation_attempts: 10,
            };
            Generator::with_config(&grammar, ChaChaRng::from_seed(42), config);
        }

        #[test]
        #[should_panic(expected = "max_generation_attempts must be positive")]
        fn with_config_panics_on_zero_max_generation_attempts() {
            let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
            let config = GeneratorConfig {
                max_depth: 500,
                max_repetitions: 5,
                max_generation_attempts: 0,
            };
            Generator::with_config(&grammar, ChaChaRng::from_seed(42), config);
        }

        #[test]
        fn computed_backpressure_values() {
            // Test that backpressure is computed as 10% and 20% of max_depth
            let config = GeneratorConfig {
                max_depth: 500,
                max_repetitions: 5,
                max_generation_attempts: 10,
            };
            assert_eq!(config.backpressure_start(), 50);   // 10% of 500
            assert_eq!(config.backpressure_cutoff(), 100); // 20% of 500

            // Test with different max_depth
            let config = GeneratorConfig {
                max_depth: 1000,
                max_repetitions: 10,
                max_generation_attempts: 20,
            };
            assert_eq!(config.backpressure_start(), 100);  // 10% of 1000
            assert_eq!(config.backpressure_cutoff(), 200); // 20% of 1000

            // Test edge case: max_depth=1 still produces valid values (cutoff > start)
            let config = GeneratorConfig {
                max_depth: 1,
                max_repetitions: 1,
                max_generation_attempts: 1,
            };
            assert_eq!(config.backpressure_start(), 0);    // 1/10 = 0
            assert_eq!(config.backpressure_cutoff(), 1);   // max(1/5, 0+1) = 1
            assert!(config.backpressure_cutoff() > config.backpressure_start());
        }

        #[test]
        fn invalid_from_unknown_rule_error() {
            let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);
            let result = generator.generate_invalid_rule("nonexistent", Temperature::new(0.5));
            assert!(matches!(result, Err(GeneratorError::UnknownRule(_))));
        }

        #[test]
        fn regex_cache_has_bounded_size() {
            // Create a grammar with many different regex patterns to exceed cache capacity
            let mut rules = String::new();
            for i in 0..150 {
                rules.push_str(&format!("r{} = #'[a-z]{{{}}}' ;\n", i, i + 1));
            }
            rules.push_str("start = r0 ;\n");
            let grammar = ebnf::get_grammar(&rules).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);

            // Generate from all rules to fill and exceed the cache
            for i in 0..150 {
                generator.generate_rule(&format!("r{}", i)).unwrap();
            }

            // The cache should have bounded size (REGEX_CACHE_CAPACITY = 100)
            assert!(
                generator.regex_cache.len() <= super::REGEX_CACHE_CAPACITY,
                "Cache size {} exceeds capacity {}",
                generator.regex_cache.len(),
                super::REGEX_CACHE_CAPACITY
            );
        }

        #[test]
        fn builder_without_seed_uses_entropy() {
            let grammar = ebnf::get_grammar(r#"test = "a" | "b" | "c" ;"#).unwrap();
            // Build two generators without explicit seeds
            let mut gen1 = Generator::builder(&grammar).build();
            let mut gen2 = Generator::builder(&grammar).build();

            // They should produce different sequences (with very high probability)
            // since each gets a random seed from system entropy
            let mut same_count = 0;
            for _ in 0..10 {
                if gen1.generate().unwrap() == gen2.generate().unwrap() {
                    same_count += 1;
                }
            }
            // At most 3 matches out of 10 is acceptable for 3 choices
            assert!(same_count < 8, "Entropy-seeded generators should differ");
        }

        #[test]
        fn builder_with_all_options() {
            let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
            let mut generator = Generator::builder(&grammar)
                .seed(42)
                .max_depth(100)
                .max_repetitions(3)
                .max_generation_attempts(5)
                .build();

            assert_eq!(generator.generate().unwrap(), "a");
            // Verify the config was applied
            assert_eq!(generator.config.max_depth, 100);
            assert_eq!(generator.config.max_repetitions, 3);
            assert_eq!(generator.config.max_generation_attempts, 5);
        }

        #[test]
        fn from_entropy_produces_variation() {
            let grammar = ebnf::get_grammar(r#"test = "a" | "b" | "c" ;"#).unwrap();
            let mut gen1 = Generator::from_entropy(&grammar);
            let mut gen2 = Generator::from_entropy(&grammar);

            // Collect sequences from both
            let seq1: Vec<_> = (0..10).map(|_| gen1.generate().unwrap()).collect();
            let seq2: Vec<_> = (0..10).map(|_| gen2.generate().unwrap()).collect();

            // They should differ (with very high probability)
            assert_ne!(seq1, seq2, "from_entropy generators should produce different sequences");
        }

        #[test]
        fn config_presets_have_valid_values() {
            let fuzzing = GeneratorConfig::fuzzing();
            assert!(fuzzing.max_depth > 0);
            assert!(fuzzing.max_repetitions > 0);
            assert!(fuzzing.max_generation_attempts > 0);

            let testing = GeneratorConfig::testing();
            assert!(testing.max_depth > 0);
            assert!(testing.max_repetitions > 0);
            assert!(testing.max_generation_attempts > 0);

            let quick = GeneratorConfig::quick();
            assert!(quick.max_depth > 0);
            assert!(quick.max_repetitions > 0);
            assert!(quick.max_generation_attempts > 0);
        }
    }

    mod node_tests {
        use super::*;

        #[test]
        fn string_node() {
            let grammar = ebnf::get_grammar(r#"test = "hello" ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);
            assert_eq!(generator.generate().unwrap(), "hello");
        }

        #[test]
        fn terminal_node() {
            let grammar = ebnf::get_grammar(r#"
                start = other ;
                other = "world" ;
            "#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);
            assert_eq!(generator.generate().unwrap(), "world");
        }

        #[test]
        fn concat_node() {
            let grammar = ebnf::get_grammar(r#"test = "a" , "b" , "c" ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);
            assert_eq!(generator.generate().unwrap(), "abc");
        }

        #[test]
        fn alt_node() {
            let grammar = ebnf::get_grammar(r#"test = "a" | "b" | "c" ;"#).unwrap();

            // Verify all alternatives can be produced
            let mut seen = std::collections::HashSet::new();
            for seed in 0..100 {
                let mut generator = Generator::with_seed(&grammar, seed);
                seen.insert(generator.generate().unwrap());
            }
            assert!(seen.contains("a"));
            assert!(seen.contains("b"));
            assert!(seen.contains("c"));
        }

        #[test]
        fn optional_node() {
            let grammar = ebnf::get_grammar(r#"test = "a" , [ "b" ] , "c" ;"#).unwrap();

            let mut with_optional = false;
            let mut without_optional = false;

            for seed in 0..100 {
                let mut generator = Generator::with_seed(&grammar, seed);
                let result = generator.generate().unwrap();
                if result == "abc" {
                    with_optional = true;
                } else if result == "ac" {
                    without_optional = true;
                }
            }

            assert!(with_optional, "Should sometimes include optional");
            assert!(without_optional, "Should sometimes skip optional");
        }

        #[test]
        fn repeat_node() {
            let grammar = ebnf::get_grammar(r#"test = { "x" } ;"#).unwrap();

            let mut saw_empty = false;
            let mut saw_multiple = false;

            for seed in 0..100 {
                let mut generator = Generator::with_seed(&grammar, seed);
                let result = generator.generate().unwrap();
                if result.is_empty() {
                    saw_empty = true;
                }
                if result.len() > 1 {
                    saw_multiple = true;
                }
            }

            assert!(saw_empty, "Repeat should sometimes produce empty");
            assert!(saw_multiple, "Repeat should sometimes produce multiple");
        }

        #[test]
        fn group_node() {
            let grammar = ebnf::get_grammar(r#"test = ( "a" | "b" ) , "c" ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);
            let result = generator.generate().unwrap();
            assert!(result == "ac" || result == "bc");
        }
    }

    mod regex_tests {
        use super::*;

        #[test]
        fn regex_identifier() {
            let grammar = ebnf::get_grammar(r#"identifier = #'[a-z][a-z0-9_]*' ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);
            let result = generator.generate().unwrap();

            let re = regex::Regex::new(r"^[a-z][a-z0-9_]*$").unwrap();
            assert!(re.is_match(&result), "Generated '{}' doesn't match regex", result);
        }

        #[test]
        fn regex_product_code() {
            let grammar = ebnf::get_grammar(r#"product_code = #'[A-Z]{3}' , "-" , #'[0-9]{4}' ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);
            let result = generator.generate().unwrap();

            let re = regex::Regex::new(r"^[A-Z]{3}-[0-9]{4}$").unwrap();
            assert!(re.is_match(&result), "Generated '{}' doesn't match pattern", result);
        }

        #[test]
        fn regex_hex_number() {
            let grammar = ebnf::get_grammar(r#"hex = "0x" , #'[0-9a-fA-F]+' ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);
            let result = generator.generate().unwrap();

            let re = regex::Regex::new(r"^0x[0-9a-fA-F]+$").unwrap();
            assert!(re.is_match(&result), "Generated '{}' doesn't match hex pattern", result);
        }
    }

    mod integration_tests {
        use super::*;
        use super::arithmetic;

        #[test]
        fn arithmetic_integration_large_sample() {
            let grammar = ebnf::get_grammar(ARITHMETIC_GRAMMAR).unwrap();

            for seed in 0..1000 {
                let mut generator = Generator::with_seed(&grammar, seed);
                let expr = generator.generate().unwrap();
                assert!(
                    arithmetic::is_valid(&expr).is_ok(),
                    "Seed {}: '{}' is invalid",
                    seed,
                    expr
                );
            }
        }

    }
}

#[cfg(test)]
mod proptest_tests {
    use super::*;
    use crate::tests::arithmetic;
    use proptest::prelude::*;

    const ARITHMETIC_GRAMMAR: &str = r#"
expression = term , { ( "+" | "-" ) , term } ;
term = factor , { ( "*" | "/" ) , factor } ;
factor = [ "-" ] , atom ;
atom = number | "(" , expression , ")" ;
number = digit , { digit } ;
digit = "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" ;
"#;

    proptest! {
        #[test]
        fn generated_expressions_are_always_valid(seed in 0u64..10000) {
            let grammar = ebnf::get_grammar(ARITHMETIC_GRAMMAR).unwrap();
            let mut generator = Generator::with_seed(&grammar, seed);
            let expr = generator.generate().unwrap();
            prop_assert!(
                arithmetic::is_valid(&expr).is_ok(),
                "Invalid expression with seed {}: '{}'", seed, expr
            );
        }

        #[test]
        fn determinism_property(seed in 0u64..10000) {
            let grammar = ebnf::get_grammar(ARITHMETIC_GRAMMAR).unwrap();
            let mut generator1 = Generator::with_seed(&grammar, seed);
            let mut generator2 = Generator::with_seed(&grammar, seed);

            for _ in 0..5 {
                let expr1 = generator1.generate().unwrap();
                let expr2 = generator2.generate().unwrap();
                prop_assert_eq!(expr1, expr2, "Same seed should produce same output");
            }
        }

        #[test]
        fn custom_config_respects_max_repetitions(seed in 0u64..1000, max_rep in 1usize..10) {
            let grammar = ebnf::get_grammar(r#"test = { "x" } ;"#).unwrap();
            let config = GeneratorConfig {
                max_depth: 50,
                max_repetitions: max_rep,
                max_generation_attempts: 10,
            };
            let mut generator = Generator::with_config(&grammar, ChaChaRng::from_seed(seed), config);
            let result = generator.generate().unwrap();
            prop_assert!(
                result.len() <= max_rep,
                "Result '{}' exceeds max_repetitions {}", result, max_rep
            );
        }
    }
}

#[cfg(test)]
mod invalid_generation_tests {
    use super::*;
    use crate::tests::arithmetic;

    const ARITHMETIC_GRAMMAR: &str = r#"
expression = term , { ( "+" | "-" ) , term } ;
term = factor , { ( "*" | "/" ) , factor } ;
factor = [ "-" ] , atom ;
atom = number | "(" , expression , ")" ;
number = digit , { digit } ;
digit = "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" ;
"#;

    fn get_grammar() -> Grammar {
        ebnf::get_grammar(ARITHMETIC_GRAMMAR).unwrap()
    }

    #[test]
    fn temperature_zero_produces_valid_output() {
        let grammar = get_grammar();
        // temp=0.0 should produce valid output
        for seed in 0..100 {
            let mut generator = Generator::with_seed(&grammar, seed);
            let result = generator.generate_invalid(Temperature::new(0.0)).unwrap();
            assert!(
                arithmetic::is_valid(&result).is_ok(),
                "temp=0.0 should produce valid output, but got '{}' (seed {})",
                result,
                seed
            );
        }
    }

    /// Helper to check if a result is invalid (validator returns error or panics on unicode)
    fn is_invalid(result: &str) -> bool {
        std::panic::catch_unwind(|| arithmetic::is_valid(result))
            .map(|r| r.is_err())
            .unwrap_or(true) // Panic means invalid (e.g., unicode chars that break validator)
    }

    #[test]
    fn high_temperature_produces_invalid_output() {
        let grammar = get_grammar();
        // At high temperature, most outputs should be invalid
        let mut invalid_count = 0;
        for seed in 0..100 {
            let mut generator = Generator::with_seed(&grammar, seed);
            let result = generator.generate_invalid(Temperature::new(1.0)).unwrap();
            if is_invalid(&result) {
                invalid_count += 1;
            }
        }
        // With temp=1.0, we expect a high proportion to be invalid
        assert!(
            invalid_count > 50,
            "Expected >50% invalid at temp=1.0, got {}/100",
            invalid_count
        );
    }

    #[test]
    fn temperature_scaling() {
        let grammar = get_grammar();
        // Count invalid outputs at different temperatures
        let mut invalid_low = 0;
        let mut invalid_high = 0;

        for seed in 0..200 {
            let mut gen_low = Generator::with_seed(&grammar, seed);
            let mut gen_high = Generator::with_seed(&grammar, seed + 10000);

            let result_low = gen_low.generate_invalid(Temperature::new(0.1)).unwrap();
            let result_high = gen_high.generate_invalid(Temperature::new(0.9)).unwrap();

            if is_invalid(&result_low) {
                invalid_low += 1;
            }
            if is_invalid(&result_high) {
                invalid_high += 1;
            }
        }

        // Higher temperature should produce more invalid outputs
        assert!(
            invalid_high > invalid_low,
            "Higher temp should produce more invalid: low={}, high={}",
            invalid_low,
            invalid_high
        );
    }

    #[test]
    fn determinism_with_same_seed() {
        // Use a simpler grammar to avoid extremely long outputs
        let grammar = ebnf::get_grammar(r#"test = "a" , [ "b" ] , "c" ;"#).unwrap();
        for seed in [42, 123, 999] {
            let mut gen1 = Generator::with_seed(&grammar, seed);
            let mut gen2 = Generator::with_seed(&grammar, seed);

            for temp in [0.1, 0.5, 1.0] {
                let r1 = gen1.generate_invalid(Temperature::new(temp)).unwrap();
                let r2 = gen2.generate_invalid(Temperature::new(temp)).unwrap();
                assert_eq!(
                    r1, r2,
                    "Same seed ({}) and temp ({}) should produce identical output",
                    seed, temp
                );
            }
        }
    }

    #[test]
    fn generate_invalid_rule_works() {
        let grammar = get_grammar();
        let mut generator = Generator::with_seed(&grammar, 42);

        // Should be able to generate from specific rules
        let _result = generator.generate_invalid_rule("expression", Temperature::new(0.5)).unwrap();
        let _result = generator.generate_invalid_rule("number", Temperature::new(0.5)).unwrap();
        let _result = generator.generate_invalid_rule("digit", Temperature::new(0.5)).unwrap();
    }

    #[test]
    fn unknown_rule_returns_error() {
        let grammar = get_grammar();
        let mut generator = Generator::with_seed(&grammar, 42);
        let result = generator.generate_invalid_rule("nonexistent", Temperature::new(0.5));
        assert!(matches!(result, Err(GeneratorError::UnknownRule(_))));
    }

    #[test]
    fn literal_mutations_applied() {
        // Simple grammar with just a literal
        let grammar = ebnf::get_grammar(r#"test = "hello" ;"#).unwrap();

        let mut saw_mutation = false;
        for seed in 0..100 {
            let mut generator = Generator::with_seed(&grammar, seed);
            let result = generator.generate_invalid(Temperature::new(0.8)).unwrap();
            if result != "hello" {
                saw_mutation = true;
                break;
            }
        }
        assert!(saw_mutation, "Should see mutations in literal at high temp");
    }

    #[test]
    fn repetition_faults_applied() {
        // Grammar with repetition that requires at least 1
        let grammar = ebnf::get_grammar(r#"test = "x"+ ;"#).unwrap();

        // At high temp, we might see undercount (0 items) for +
        let mut saw_empty = false;
        let mut saw_overcount = false;

        for seed in 0..200 {
            let mut generator = Generator::with_seed(&grammar, seed);
            let result = generator.generate_invalid(Temperature::new(0.9)).unwrap();

            if result.is_empty() || !result.chars().all(|c| c == 'x') {
                saw_empty = true;
            }
            // Overcount: more than max_repetitions (5 by default)
            if result.len() > 5 && result.chars().all(|c| c == 'x') {
                saw_overcount = true;
            }
        }

        // Should see at least one type of repetition fault
        assert!(
            saw_empty || saw_overcount,
            "Should see repetition faults (empty: {}, overcount: {})",
            saw_empty,
            saw_overcount
        );
    }

    #[test]
    fn concatenation_faults_applied() {
        // Grammar with concatenation
        let grammar = ebnf::get_grammar(r#"test = "a" , "b" , "c" ;"#).unwrap();

        let mut saw_skip = false;
        let mut saw_swap = false;
        let mut saw_dup = false;

        for seed in 0..200 {
            let mut generator = Generator::with_seed(&grammar, seed);
            let result = generator.generate_invalid(Temperature::new(0.8)).unwrap();

            // Skip: missing one element
            if result == "ab" || result == "ac" || result == "bc" {
                saw_skip = true;
            }
            // Swap: wrong order
            if result.contains("ba") || result.contains("cb") || result.contains("ca") {
                saw_swap = true;
            }
            // Duplicate: repeated element
            if result.contains("aa") || result.contains("bb") || result.contains("cc") {
                saw_dup = true;
            }
        }

        // Should see at least one type of concatenation fault
        assert!(
            saw_skip || saw_swap || saw_dup,
            "Should see concatenation faults (skip: {}, swap: {}, dup: {})",
            saw_skip,
            saw_swap,
            saw_dup
        );
    }

    #[test]
    fn alternation_faults_applied() {
        // Grammar with alternation
        let grammar = ebnf::get_grammar(r#"test = "a" | "b" | "c" ;"#).unwrap();

        let mut saw_garbage = false;
        let mut saw_mixed = false;

        for seed in 0..200 {
            let mut generator = Generator::with_seed(&grammar, seed);
            let result = generator.generate_invalid(Temperature::new(0.8)).unwrap();

            // Garbage: not a, b, or c
            if !["a", "b", "c"].contains(&result.as_str()) {
                if result.len() > 1 {
                    // Mixed branches would concatenate a, b, c
                    if result.chars().all(|c| c == 'a' || c == 'b' || c == 'c') {
                        saw_mixed = true;
                    } else {
                        saw_garbage = true;
                    }
                } else {
                    saw_garbage = true;
                }
            }
        }

        assert!(
            saw_garbage || saw_mixed,
            "Should see alternation faults (garbage: {}, mixed: {})",
            saw_garbage,
            saw_mixed
        );
    }

    #[test]
    fn unicode_faults_applied() {
        // Simple grammar
        let grammar = ebnf::get_grammar(r#"test = "hello" ;"#).unwrap();

        let mut saw_unicode = false;
        for seed in 0..200 {
            let mut generator = Generator::with_seed(&grammar, seed);
            let result = generator.generate_invalid(Temperature::new(0.9)).unwrap();

            // Check for non-ASCII characters (unicode faults)
            if result.chars().any(|c| !c.is_ascii()) {
                saw_unicode = true;
                break;
            }
        }

        assert!(saw_unicode, "Should see unicode faults at high temp");
    }

    #[test]
    fn temperature_clamped_to_valid_range() {
        let grammar = get_grammar();

        // Negative temperature should be clamped to 0
        let mut gen1 = Generator::with_seed(&grammar, 42);
        let result1 = gen1.generate_invalid(Temperature::new(-0.5)).unwrap();
        let mut gen2 = Generator::with_seed(&grammar, 42);
        let result2 = gen2.generate_invalid(Temperature::new(0.0)).unwrap();
        assert_eq!(result1, result2, "Negative temp should clamp to 0");

        // Temperature > 1 should be clamped to 1
        let mut gen3 = Generator::with_seed(&grammar, 42);
        let result3 = gen3.generate_invalid(Temperature::new(1.5)).unwrap();
        let mut gen4 = Generator::with_seed(&grammar, 42);
        let result4 = gen4.generate_invalid(Temperature::new(1.0)).unwrap();
        assert_eq!(result3, result4, "Temp > 1 should clamp to 1");
    }

    #[test]
    fn invalid_output_differs_from_valid() {
        // Use a simpler grammar to avoid very long outputs
        let grammar = ebnf::get_grammar(r#"test = "a" , "b" , [ "c" ] ;"#).unwrap();

        // At temp > 0, outputs should sometimes differ from valid generation
        let mut differ_count = 0;
        for seed in 0..100 {
            let mut gen_valid = Generator::with_seed(&grammar, seed);
            let mut gen_invalid = Generator::with_seed(&grammar, seed);

            let valid = gen_valid.generate().unwrap();
            let invalid = gen_invalid.generate_invalid(Temperature::new(0.5)).unwrap();

            if valid != invalid {
                differ_count += 1;
            }
        }

        assert!(
            differ_count > 20,
            "Expected significant difference between valid and invalid outputs, got {}/100",
            differ_count
        );
    }

    mod fault_helper_tests {
        use super::*;

        #[test]
        fn mutate_string_changes_content() {
            let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);

            let original = "hello world";
            let mut saw_change = false;
            for _ in 0..20 {
                let mutated = generator.mutate_string(original, 0.5);
                if mutated != original {
                    saw_change = true;
                    break;
                }
            }
            assert!(saw_change, "mutate_string should change content");
        }

        #[test]
        fn generate_garbage_returns_content() {
            let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);

            let garbage = generator.generate_garbage(0.5);
            assert!(!garbage.is_empty(), "generate_garbage should return non-empty");
        }

        #[test]
        fn similar_char_returns_different_char() {
            let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);

            let mut saw_different = false;
            for _ in 0..20 {
                let similar = generator.similar_char('a');
                if similar != 'a' {
                    saw_different = true;
                    break;
                }
            }
            assert!(saw_different, "similar_char should return different characters");
        }

        #[test]
        fn mutate_string_empty_input() {
            let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);

            // Empty string should return garbage
            let result = generator.mutate_string("", 0.5);
            assert!(!result.is_empty(), "mutate_string on empty should return garbage");
        }

        #[test]
        fn similar_char_fallback_for_unknown() {
            let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);

            // Characters not in the known set should return random printable
            let result = generator.similar_char('\u{1F600}'); // emoji
            assert!(result.is_ascii(), "similar_char fallback should return ASCII");
        }
    }

    #[test]
    fn group_faults_inject_parens() {
        // Grammar with a group
        let grammar = ebnf::get_grammar(r#"test = ( "a" | "b" ) ;"#).unwrap();

        let mut saw_open_paren = false;
        let mut saw_close_paren = false;

        for seed in 0..200 {
            let mut generator = Generator::with_seed(&grammar, seed);
            let result = generator.generate_invalid(Temperature::new(0.9)).unwrap();

            // Group faults add opening or closing parens
            if result.contains('(') {
                saw_open_paren = true;
            }
            if result.contains(')') {
                saw_close_paren = true;
            }
        }

        assert!(
            saw_open_paren || saw_close_paren,
            "Should see paren injection from group faults (open: {}, close: {})",
            saw_open_paren,
            saw_close_paren
        );
    }
}

#[cfg(test)]
mod comment_tests {
    use super::*;

    // ==========================================================================
    // Basic functionality
    // ==========================================================================

    #[test]
    fn strip_single_line_comment() {
        let src = r#"digit = "0" ; (* comment *)"#;
        let result = strip_comments(src).unwrap();
        assert_eq!(result, r#"digit = "0" ;              "#);
        assert!(!result.contains("comment"));
    }

    #[test]
    fn strip_multiline_comment() {
        let src = "digit = \"0\" ;\n(* line1\nline2\nline3 *)";
        let result = strip_comments(src).unwrap();
        // Newlines should be preserved
        assert_eq!(result.lines().count(), 4);
        assert!(!result.contains("line1"));
        assert!(!result.contains("line2"));
        assert!(!result.contains("line3"));
    }

    // ==========================================================================
    // Edge cases - boundaries
    // ==========================================================================

    #[test]
    fn empty_comment() {
        let src = r#"digit = "0" ; (**)"#;
        let result = strip_comments(src).unwrap();
        assert_eq!(result, r#"digit = "0" ;     "#);
    }

    #[test]
    fn comment_at_start() {
        let src = r#"(* start *) digit = "0" ;"#;
        let result = strip_comments(src).unwrap();
        assert!(result.trim_start().starts_with("digit"));
    }

    #[test]
    fn comment_at_end() {
        let src = r#"digit = "0" ; (* end *)"#;
        let result = strip_comments(src).unwrap();
        assert!(result.contains("digit"));
        assert!(!result.contains("end"));
    }

    #[test]
    fn only_comment() {
        let src = "(* just a comment *)";
        let result = strip_comments(src).unwrap();
        assert!(result.trim().is_empty() || result.chars().all(|c| c == ' '));
    }

    #[test]
    fn empty_input() {
        let result = strip_comments("").unwrap();
        assert_eq!(result, "");
    }

    // ==========================================================================
    // Multiple comments
    // ==========================================================================

    #[test]
    fn multiple_comments() {
        let src = r#"(* first *) digit = "0" ; (* second *) letter = "a" ; (* third *)"#;
        let result = strip_comments(src).unwrap();
        assert!(result.contains("digit"));
        assert!(result.contains("letter"));
        assert!(!result.contains("first"));
        assert!(!result.contains("second"));
        assert!(!result.contains("third"));
    }

    #[test]
    fn consecutive_comments() {
        let src = "(* one *)(* two *)(* three *)";
        let result = strip_comments(src).unwrap();
        assert!(result.trim().is_empty() || result.chars().all(|c| c == ' '));
    }

    // ==========================================================================
    // String literal protection (critical)
    // ==========================================================================

    #[test]
    fn comment_syntax_in_double_quoted_string_preserved() {
        let src = r#"marker = "(* not a comment *)" ;"#;
        let result = strip_comments(src).unwrap();
        assert!(result.contains("(* not a comment *)"));
    }

    #[test]
    fn comment_syntax_in_single_quoted_string_preserved() {
        let src = r#"marker = '(* not a comment *)' ;"#;
        let result = strip_comments(src).unwrap();
        assert!(result.contains("(* not a comment *)"));
    }

    #[test]
    fn partial_comment_syntax_in_string() {
        // "(*" alone in a string
        let src1 = r#"open = "(*" ;"#;
        let result1 = strip_comments(src1).unwrap();
        assert_eq!(result1, src1);

        // "*)" alone in a string
        let src2 = r#"close = "*)" ;"#;
        let result2 = strip_comments(src2).unwrap();
        assert_eq!(result2, src2);
    }

    #[test]
    fn escaped_quote_in_double_string() {
        // String with escaped quote: "foo \" bar"
        let src = r#"escaped = "foo \" bar (* still string *)" ;"#;
        let result = strip_comments(src).unwrap();
        assert!(result.contains("(* still string *)"));
    }

    #[test]
    fn escaped_quote_in_single_string() {
        // String with escaped quote: 'foo \' bar'
        let src = r#"escaped = 'foo \' bar (* still string *)' ;"#;
        let result = strip_comments(src).unwrap();
        assert!(result.contains("(* still string *)"));
    }

    // ==========================================================================
    // Error handling
    // ==========================================================================

    #[test]
    fn unclosed_comment_error() {
        let src = "(* unclosed comment";
        let err = strip_comments(src).unwrap_err();
        assert_eq!(err, CommentError::UnclosedComment { position: 0 });
    }

    #[test]
    fn unclosed_comment_at_offset() {
        let src = r#"digit = "0" ; (* unclosed"#;
        let err = strip_comments(src).unwrap_err();
        // The comment starts at byte position 14
        assert_eq!(err, CommentError::UnclosedComment { position: 14 });
    }

    // ==========================================================================
    // Line preservation
    // ==========================================================================

    #[test]
    fn preserves_line_count() {
        let src = "line1\n(* comment\nspanning\nlines *)\nline5";
        let result = strip_comments(src).unwrap();
        assert_eq!(src.lines().count(), result.lines().count());
    }

    // ==========================================================================
    // Non-comments
    // ==========================================================================

    #[test]
    fn asterisk_not_comment() {
        // Regex * operator should not be treated as comment
        let src = r#"digits = digit* ;"#;
        let result = strip_comments(src).unwrap();
        assert_eq!(result, src);
    }

    #[test]
    fn parentheses_not_comment() {
        // Grouping parentheses should not be treated as comment
        let src = r#"group = ( "a" | "b" ) ;"#;
        let result = strip_comments(src).unwrap();
        assert_eq!(result, src);
    }

    #[test]
    fn star_paren_sequence_not_comment() {
        // *) alone is not a comment closer if we're not in a comment
        let src = r#"pattern = digit *) ;"#;
        let result = strip_comments(src).unwrap();
        assert_eq!(result, src);
    }

    #[test]
    fn no_comments_unchanged() {
        let src = r#"digit = "0" | "1" | "2" ;"#;
        let result = strip_comments(src).unwrap();
        assert_eq!(result, src);
    }

    // ==========================================================================
    // Nested comments
    // ==========================================================================

    #[test]
    fn nested_comment_syntax_not_supported() {
        // (* outer (* inner *) still in outer? *)
        // First *) closes the comment
        let src = "(* outer (* inner *) rest";
        let result = strip_comments(src).unwrap();
        assert!(result.contains("rest"));
    }

    // ==========================================================================
    // Real-world usage
    // ==========================================================================

    #[test]
    fn real_grammar_with_comments() {
        let src = r#"
(* Calculator grammar *)
expression = term , { ( "+" | "-" ) , term } ;
(* Terms are products/quotients *)
term = factor , { ( "*" | "/" ) , factor } ;
factor = number | "(" , expression , ")" ; (* parenthesized expressions *)
number = digit , { digit } ;
digit = "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" ;
"#;
        let result = strip_comments(src).unwrap();
        // Comments should be stripped
        assert!(!result.contains("Calculator grammar"));
        assert!(!result.contains("Terms are"));
        assert!(!result.contains("parenthesized expressions"));
        // Grammar rules should remain
        assert!(result.contains("expression"));
        assert!(result.contains("term"));
        assert!(result.contains("factor"));
        assert!(result.contains("number"));
        assert!(result.contains("digit"));
        // Should be parseable
        let grammar = ebnf::get_grammar(&result);
        assert!(grammar.is_ok());
    }

    #[test]
    fn integration_with_generator() {
        let src = r#"
(* Simple grammar with comments *)
greeting = "Hello" , " " , name ;
name = "World" ; (* the name *)
"#;
        let stripped = strip_comments(src).unwrap();
        let grammar = ebnf::get_grammar(&stripped).unwrap();
        let mut generator = Generator::with_seed(&grammar, 42);
        let output = generator.generate().unwrap();
        assert_eq!(output, "Hello World");
    }

    // ==========================================================================
    // UTF-8 and special character handling
    // ==========================================================================

    #[test]
    fn utf8_content_preserved() {
        // UTF-8 characters in grammar should be preserved
        let src = r#"greeting = "Café" ; (* French coffee *)"#;
        let result = strip_comments(src).unwrap();
        assert!(result.contains("Café"));
        assert!(!result.contains("French"));
    }

    #[test]
    fn utf8_in_comment_replaced_with_spaces() {
        // UTF-8 characters in comments should be replaced (one space per char)
        let src = "(* 日本語 *)";
        let result = strip_comments(src).unwrap();
        assert!(!result.contains("日"));
        // Result should be all spaces
        assert!(result.chars().all(|c| c == ' '));
    }

    #[test]
    fn backslash_at_end_of_string() {
        // String ending with escaped backslash followed by comment
        let src = r#"escape = "foo\\" ; (* comment *)"#;
        let result = strip_comments(src).unwrap();
        assert!(result.contains(r#""foo\\""#));
        assert!(!result.contains("comment"));
    }

    #[test]
    fn multiple_strings_on_one_line() {
        let src = r#"multi = "a" | "b (* not comment *)" | "c" ;"#;
        let result = strip_comments(src).unwrap();
        // Should preserve all strings including the one with comment-like content
        assert_eq!(result, src);
    }

    #[test]
    fn comment_containing_quote_like_content() {
        let src = r#"(* this contains "quotes" and 'apostrophes' *) rule = "x" ;"#;
        let result = strip_comments(src).unwrap();
        assert!(!result.contains("quotes"));
        assert!(!result.contains("apostrophes"));
        assert!(result.contains(r#"rule = "x""#));
    }
}

#[cfg(test)]
mod substitution_tests {
    use super::*;

    #[test]
    fn basic_substitution_works() {
        let grammar_src = r#"
            statement = "SELECT " , column_name ;
            column_name = "id" | "name" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        let mut generator = Generator::builder(&grammar)
            .seed(42)
            .substitute("column_name", "{{column}}")
            .build();

        let output = generator.generate().unwrap();
        assert_eq!(output, "SELECT {{column}}");
    }

    #[test]
    fn multiple_substitutions() {
        let grammar_src = r#"
            statement = "SELECT " , column_name , " FROM " , table_name ;
            column_name = "id" | "name" ;
            table_name = "users" | "orders" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        let mut generator = Generator::builder(&grammar)
            .seed(42)
            .substitute("column_name", "{{column}}")
            .substitute("table_name", "{{table}}")
            .build();

        let output = generator.generate().unwrap();
        assert_eq!(output, "SELECT {{column}} FROM {{table}}");
    }

    #[test]
    fn multiple_occurrences_get_same_placeholder() {
        let grammar_src = r#"
            statement = col , ", " , col , ", " , col ;
            col = "a" | "b" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        let mut generator = Generator::builder(&grammar)
            .seed(42)
            .substitute("col", "{{col}}")
            .build();

        let output = generator.generate().unwrap();
        assert_eq!(output, "{{col}}, {{col}}, {{col}}");
    }

    #[test]
    fn substitution_with_generate_invalid() {
        let grammar_src = r#"
            statement = "SELECT " , column_name , " FROM " , table_name ;
            column_name = "id" | "name" ;
            table_name = "users" | "orders" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        let mut generator = Generator::builder(&grammar)
            .seed(42)
            .substitute("column_name", "{{column}}")
            .substitute("table_name", "{{table}}")
            .build();

        // Even with CHAOS temperature, placeholders should appear unchanged
        let output = generator.generate_invalid(Temperature::CHAOS).unwrap();
        assert!(output.contains("{{column}}"));
        assert!(output.contains("{{table}}"));
    }

    #[test]
    fn no_fault_injection_on_placeholders() {
        let grammar_src = r#"
            statement = placeholder ;
            placeholder = "value" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        // Run many iterations at high temperature, placeholder should never be mutated
        for seed in 0..100 {
            let mut generator = Generator::builder(&grammar)
                .seed(seed)
                .substitute("placeholder", "{{EXACT}}")
                .build();

            let output = generator.generate_invalid(Temperature::CHAOS).unwrap();
            assert_eq!(output, "{{EXACT}}", "Placeholder was mutated at seed {}", seed);
        }
    }

    #[test]
    fn non_substituted_rules_expand_normally() {
        let grammar_src = r#"
            statement = "SELECT " , column_name , " FROM " , table_name ;
            column_name = "id" | "name" ;
            table_name = "users" | "orders" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        // Only substitute column_name, table_name should expand normally
        let mut generator = Generator::builder(&grammar)
            .seed(42)
            .substitute("column_name", "{{column}}")
            .build();

        let output = generator.generate().unwrap();
        assert!(output.contains("{{column}}"));
        // table_name should be either "users" or "orders"
        assert!(output.contains("users") || output.contains("orders"));
    }

    #[test]
    fn substitution_of_non_existent_rule_is_ignored() {
        let grammar_src = r#"
            statement = "hello" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        // Substituting a rule that doesn't exist should not cause an error
        // (it's just never matched)
        let mut generator = Generator::builder(&grammar)
            .seed(42)
            .substitute("nonexistent", "{{placeholder}}")
            .build();

        let output = generator.generate().unwrap();
        assert_eq!(output, "hello");
    }

    #[test]
    fn empty_placeholder_removes_rule_output() {
        let grammar_src = r#"
            statement = "hello" , optional_part , "world" ;
            optional_part = " " ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        let mut generator = Generator::builder(&grammar)
            .seed(42)
            .substitute("optional_part", "")
            .build();

        let output = generator.generate().unwrap();
        assert_eq!(output, "helloworld");
    }

    #[test]
    fn determinism_preserved_with_substitutions() {
        let grammar_src = r#"
            statement = "SELECT " , column , " FROM " , table ;
            column = "a" | "b" | "c" ;
            table = "x" | "y" | "z" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        // Same seed + same substitutions = same output
        let mut gen1 = Generator::builder(&grammar)
            .seed(42)
            .substitute("column", "{{col}}")
            .build();
        let mut gen2 = Generator::builder(&grammar)
            .seed(42)
            .substitute("column", "{{col}}")
            .build();

        let output1 = gen1.generate().unwrap();
        let output2 = gen2.generate().unwrap();
        assert_eq!(output1, output2);
    }

    #[test]
    fn builder_chaining_works_in_any_order() {
        let grammar_src = r#"
            statement = "SELECT " , col , " FROM " , tbl ;
            col = "a" ;
            tbl = "b" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        // Test different orderings of builder methods
        let mut gen1 = Generator::builder(&grammar)
            .substitute("col", "{{c}}")
            .seed(42)
            .substitute("tbl", "{{t}}")
            .max_depth(100)
            .build();

        let mut gen2 = Generator::builder(&grammar)
            .max_depth(100)
            .seed(42)
            .substitute("tbl", "{{t}}")
            .substitute("col", "{{c}}")
            .build();

        let output1 = gen1.generate().unwrap();
        let output2 = gen2.generate().unwrap();
        assert_eq!(output1, output2);
        assert_eq!(output1, "SELECT {{c}} FROM {{t}}");
    }

    #[test]
    fn with_substitutions_constructor_works() {
        let grammar_src = r#"
            statement = "SELECT " , col ;
            col = "a" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        let mut subs = HashMap::new();
        subs.insert("col".to_string(), "{{column}}".to_string());

        let mut generator = Generator::with_substitutions(
            &grammar,
            ChaChaRng::from_seed(42),
            GeneratorConfig::default(),
            subs,
        );

        let output = generator.generate().unwrap();
        assert_eq!(output, "SELECT {{column}}");
    }

    #[test]
    fn substitution_in_nested_rules() {
        let grammar_src = r#"
            outer = "(" , inner , ")" ;
            inner = "A" , deep , "B" ;
            deep = value ;
            value = "x" | "y" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        let mut generator = Generator::builder(&grammar)
            .seed(42)
            .substitute("value", "{{v}}")
            .build();

        let output = generator.generate().unwrap();
        assert_eq!(output, "(A{{v}}B)");
    }

    #[test]
    fn substitution_overrides_rule_expansion() {
        let grammar_src = r#"
            statement = recursive ;
            recursive = "START" , [ recursive ] , "END" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        // Substituting a recursive rule should output the placeholder
        // and NOT recurse
        let mut generator = Generator::builder(&grammar)
            .seed(42)
            .substitute("recursive", "{{BLOCK}}")
            .build();

        let output = generator.generate().unwrap();
        // Should be just the placeholder, no recursion
        assert_eq!(output, "{{BLOCK}}");
    }
}
