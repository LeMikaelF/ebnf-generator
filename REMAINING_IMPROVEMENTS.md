# Remaining Improvements Plan for ebnf-generator

This document outlines remaining improvements identified during code review that were not yet implemented.

---

## Completed ✓

The following items have been implemented:

**High Priority:**
- ~~**Item 1:** Rename `get_random()` to `next_u64()`~~ ✓
- ~~**Item 8:** Add crate-level documentation~~ ✓
- ~~**Item 9:** Add examples to public methods~~ ✓
- ~~**Item 10:** Document `ChaChaRng::from_seed()`~~ ✓

**Medium Priority:**
- ~~**Item 2:** Add Builder Pattern for Generator~~ ✓
- ~~**Item 3:** Add `from_entropy()` Constructor~~ ✓
- ~~**Item 5:** Add Config Validation~~ ✓
- ~~**Item 11:** Add Missing Error Path Tests~~ ✓
- ~~**Item 12:** Add Benchmark for Invalid Generation~~ ✓

---

## API Design Improvements

### ~~2. Add Builder Pattern for Generator~~ ✓
*Implemented: `Generator::builder()` with `GeneratorBuilder` supporting `seed()`, `max_depth()`, `max_repetitions()`, and `build()`.*

### ~~3. Add `from_entropy()` Constructor~~ ✓
*Implemented: `Generator::from_entropy()` uses `rand::random()` for system entropy.*

### 4. Rename `generate_invalid_from_rule` to `generate_invalid_rule`
**File:** `src/lib.rs:325`

For consistency with `generate_rule()`.

---

## Robustness Improvements

### ~~5. Add Config Validation~~ ✓
*Implemented: `with_config()` now asserts `max_depth > 0` and `max_repetitions > 0`. Includes `#[should_panic]` tests.*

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

### ~~11. Add Missing Error Path Tests~~ ✓
*Implemented: Added tests for `invalid_regex_error`, `empty_grammar_error`, `max_depth_config_edge`, `unclosed_comment_handling`, `with_config_panics_on_zero_max_depth`, `with_config_panics_on_zero_max_repetitions`, and `invalid_from_unknown_rule_error`.*

### ~~12. Add Benchmark for Invalid Generation~~ ✓
*Implemented: Added `invalid_generation` benchmark module with `generate_invalid_low_temp` (0.1), `generate_invalid_medium_temp` (0.5), `generate_invalid_high_temp` (0.9), and `generate_invalid_from_rule`.*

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

1. ~~**Medium:** Items 2, 3, 5, 11, 12~~ ✓ (All completed)
2. **Low:** Items 4, 6, 7, 13, 14, 15, 16
