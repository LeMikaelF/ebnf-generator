# Remaining Improvements Plan for ebnf-generator

This document outlines remaining improvements identified during code review that were not yet implemented.

---

## Completed ✓

The following high-priority items have been implemented:

- ~~**Item 1:** Rename `get_random()` to `next_u64()`~~ ✓
- ~~**Item 8:** Add crate-level documentation~~ ✓
- ~~**Item 9:** Add examples to public methods~~ ✓
- ~~**Item 10:** Document `ChaChaRng::from_seed()`~~ ✓

---

## API Design Improvements

### 2. Add Builder Pattern for Generator
**File:** `src/lib.rs`

Add a builder for ergonomic construction:

```rust
impl<'g> Generator<'g, ChaChaRng> {
    pub fn builder(grammar: &'g Grammar) -> GeneratorBuilder<'g> {
        GeneratorBuilder::new(grammar)
    }
}

pub struct GeneratorBuilder<'g> {
    grammar: &'g Grammar,
    seed: Option<u64>,
    config: GeneratorConfig,
}

impl<'g> GeneratorBuilder<'g> {
    pub fn new(grammar: &'g Grammar) -> Self { ... }
    pub fn seed(mut self, seed: u64) -> Self { ... }
    pub fn max_depth(mut self, depth: usize) -> Self { ... }
    pub fn max_repetitions(mut self, reps: usize) -> Self { ... }
    pub fn build(self) -> Generator<'g, ChaChaRng> { ... }
}
```

### 3. Add `from_entropy()` Constructor
**File:** `src/lib.rs`

Add non-deterministic generation option:

```rust
impl<'g> Generator<'g, ChaChaRng> {
    pub fn from_entropy(grammar: &'g Grammar) -> Self {
        use rand::RngCore;
        Self::with_seed(grammar, rand::thread_rng().next_u64())
    }
}
```

### 4. Rename `generate_invalid_from_rule` to `generate_invalid_rule`
**File:** `src/lib.rs:325`

For consistency with `generate_rule()`.

---

## Robustness Improvements

### 5. Add Config Validation
**File:** `src/lib.rs:119`

Validate configuration in `with_config()`:

```rust
pub fn with_config(grammar: &'g Grammar, rng: R, config: GeneratorConfig) -> Self {
    assert!(config.max_depth > 0, "max_depth must be positive");
    assert!(config.max_repetitions > 0, "max_repetitions must be positive");
    // ... rest of constructor
}
```

Or return `Result<Self, ConfigError>` for a non-panicking API.

### 6. Add LRU Eviction to Regex Cache
**File:** `src/lib.rs:102`

The `regex_cache: HashMap<String, rand_regex::Regex>` grows unboundedly. Consider using `lru` crate:

```rust
use lru::LruCache;

regex_cache: LruCache<String, rand_regex::Regex>,

// In constructor:
regex_cache: LruCache::new(NonZeroUsize::new(100).unwrap()),
```

### 7. Add Depth Limit to Arithmetic Validator
**File:** `src/lib.rs:1229`

The recursive descent parser in `arithmetic` module has no depth limit. Add a depth parameter:

```rust
fn parse_expression(&mut self, depth: usize) -> Result<(), ValidationError> {
    if depth > MAX_PARSE_DEPTH {
        return Err(ValidationError::TooDeep);
    }
    // ... rest with depth + 1 passed to recursive calls
}
```

---

## Testing Improvements

### 11. Add Missing Error Path Tests
**File:** `src/lib.rs` (test module)

```rust
#[test]
fn invalid_regex_error() {
    let grammar = ebnf::get_grammar(r#"test = #'[' ;"#).unwrap();
    let mut generator = Generator::with_seed(&grammar, 42);
    let result = generator.generate();
    assert!(matches!(result, Err(GeneratorError::InvalidRegex(_))));
}

#[test]
fn empty_grammar_error() {
    let grammar = ebnf::Grammar { expressions: vec![] };
    let mut generator = Generator::with_seed(&grammar, 42);
    let result = generator.generate();
    assert!(matches!(result, Err(GeneratorError::UnknownRule(_))));
}

#[test]
fn max_depth_zero_config() {
    let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
    let config = GeneratorConfig { max_depth: 1, max_repetitions: 5 };
    let mut gen = Generator::with_config(&grammar, ChaChaRng::from_seed(42), config);
    // Should succeed since "a" only needs depth 1
    assert!(gen.generate().is_ok());
}

#[test]
fn unclosed_comment_handling() {
    let input = "(* unclosed comment\nrule = \"a\" ;";
    let result = strip_comments(input);
    // Should consume rest as comment
    assert!(!result.contains("rule"));
}
```

### 12. Add Benchmark for Invalid Generation
**File:** `benches/benchmarks.rs`

```rust
#[divan::bench]
fn generate_invalid_low_temp(bencher: Bencher) {
    let grammar = ebnf::get_grammar(ARITHMETIC_GRAMMAR).unwrap();
    bencher
        .with_inputs(|| Generator::with_seed(&grammar, 42))
        .bench_values(|mut g| black_box(g.generate_invalid(0.1).unwrap()));
}

#[divan::bench]
fn generate_invalid_high_temp(bencher: Bencher) {
    let grammar = ebnf::get_grammar(ARITHMETIC_GRAMMAR).unwrap();
    bencher
        .with_inputs(|| Generator::with_seed(&grammar, 42))
        .bench_values(|mut g| black_box(g.generate_invalid(0.9).unwrap()));
}
```

---

## Lower Priority

### 13. Move `strip_comments` to Submodule
Consider `ebnf_generator::preprocess::strip_comments` for better organization.

### 14. Move `arithmetic` Module to Examples
The arithmetic validator is test-specific. Consider moving to `examples/` or feature-gating it.

### 15. Add `Temperature` Newtype
For self-documenting API:

```rust
pub struct Temperature(f64);

impl Temperature {
    pub fn new(value: f64) -> Self {
        Self(value.clamp(0.0, 1.0))
    }
}
```

### 16. Add Iterator API
```rust
pub fn iter(&mut self) -> GeneratorIter<'_, 'g, R> { ... }

// Usage:
generator.iter().take(100).collect::<Result<Vec<_>, _>>()
```

---

## Priority Order

1. **High (Do before 1.0):** ~~Items 1, 8, 9, 10~~ ✓ COMPLETED
2. **Medium:** Items 2, 3, 5, 11, 12
3. **Low:** Items 4, 6, 7, 13, 14, 15, 16
