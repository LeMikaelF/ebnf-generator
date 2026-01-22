//! Generator types and implementation.

mod valid;
mod invalid;

use std::collections::{BTreeMap, HashMap};
use std::num::NonZeroUsize;

use ebnf::{Expression, Grammar, Node, SymbolKind};
use lru::LruCache;

use crate::config::{GeneratorConfig, Temperature};
use crate::error::{ConfigError, GeneratorError};
use crate::rng::{ChaChaRng, SimpleRng};

/// Default capacity for the regex cache (number of entries before LRU eviction).
pub(crate) const REGEX_CACHE_CAPACITY: usize = 100;

/// A deterministic string generator from EBNF grammars.
pub struct Generator<'g, R: SimpleRng> {
    pub(crate) grammar: &'g Grammar,
    /// BTreeMap ensures deterministic iteration order for reproducible generation.
    pub(crate) rules: BTreeMap<&'g str, &'g Expression>,
    pub(crate) rng: R,
    pub(crate) config: GeneratorConfig,
    /// LRU cache for compiled regex patterns with bounded memory usage.
    pub(crate) regex_cache: LruCache<String, rand_regex::Regex>,
    /// Rule substitutions: when a Terminal matches a key, output the value instead of expanding.
    pub(crate) substitutions: HashMap<String, String>,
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

    /// Build the generator with the configured options, returning an error on invalid config.
    ///
    /// # Errors
    /// Returns `ConfigError` if any configuration value is invalid (e.g., zero).
    pub fn try_build(self) -> Result<Generator<'g, ChaChaRng>, ConfigError> {
        self.config.validate()?;
        let seed = self.seed.unwrap_or_else(rand::random);
        Ok(Generator::with_substitutions_unchecked(
            self.grammar,
            ChaChaRng::from_seed(seed),
            self.config,
            self.substitutions,
        ))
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

    /// Create a generator with custom configuration, returning an error on invalid config.
    ///
    /// # Errors
    /// Returns `ConfigError` if any configuration value is invalid (e.g., zero).
    pub fn try_with_config(
        grammar: &'g Grammar,
        rng: R,
        config: GeneratorConfig,
    ) -> Result<Self, ConfigError> {
        config.validate()?;
        Ok(Self::with_substitutions_unchecked(grammar, rng, config, HashMap::new()))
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

        Self::with_substitutions_unchecked(grammar, rng, config, substitutions)
    }

    /// Create a generator without validating configuration.
    ///
    /// # Safety
    /// The caller must ensure that all config values are positive.
    fn with_substitutions_unchecked(
        grammar: &'g Grammar,
        rng: R,
        config: GeneratorConfig,
        substitutions: HashMap<String, String>,
    ) -> Self {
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

    /// Compute expansion probability based on depth and backpressure config.
    /// Start reducing after `backpressure_start`, stop entirely after `backpressure_cutoff`.
    #[inline]
    pub(crate) fn expansion_probability(&self, depth: usize) -> f64 {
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
}

/// Collects all leaf alternatives from a potentially nested alternation chain.
///
/// EBNF grammars express alternations like `a | b | c` which the parser may
/// represent as nested `Symbol(left, Alternation, right)` nodes. This function
/// flattens such chains into a single `Vec` of the actual alternatives.
///
/// # Algorithm
///
/// Uses iterative traversal with an explicit stack to avoid unbounded recursion
/// on deeply nested alternation chains. When encountering an `Alternation` node,
/// both children are pushed onto the stack (right first, so left is processed
/// first to maintain order). Non-alternation nodes are collected as leaves.
///
/// # Complexity
///
/// - Time: O(n) where n is the number of alternatives
/// - Space: O(n) for result vector plus O(d) stack space where d is nesting depth
///
/// # Returns
///
/// A vector of references to the leaf nodes. If the input is not an alternation,
/// returns a single-element vector containing that node.
#[inline]
pub(crate) fn collect_alternatives(node: &Node) -> Vec<&Node> {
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

/// Checks whether a node tree contains any `Terminal` (rule reference) nodes.
///
/// Used during generation to identify "shallow" alternatives that consist only
/// of literal content and don't recurse into other rules. When the generator
/// approaches its depth limit, it prefers shallow alternatives to avoid
/// exceeding the maximum recursion depth.
///
/// # Traversal
///
/// Recursively examines the node and all children:
/// - `Terminal(_)` -> `true` (rule reference found)
/// - `String(_)`, `RegexString(_)`, `Unknown` -> `false` (leaf nodes)
/// - Container nodes (`Group`, `Optional`, `Repeat`, `RegexExt`) -> checks inner
/// - `Multiple` -> checks all children
/// - `Symbol` -> checks both sides
///
/// # Performance Note
///
/// Uses direct recursion, acceptable because it examines only node structure
/// (not grammar rules), so depth is bounded by AST size, not grammar complexity.
pub(crate) fn node_contains_terminal(node: &Node) -> bool {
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
