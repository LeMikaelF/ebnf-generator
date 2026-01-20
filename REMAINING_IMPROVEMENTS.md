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

**Low Priority:**
- ~~**Item 4:** Rename `generate_invalid_from_rule` to `generate_invalid_rule`~~ ✓
- ~~**Item 6:** Add LRU Eviction to Regex Cache~~ ✓
- ~~**Item 7:** Add Depth Limit to Arithmetic Validator~~ ✓
- ~~**Item 13:** Make `strip_comments` Non-Public~~ ✓
- ~~**Item 14:** Move `arithmetic` Module Inside Tests~~ ✓
- ~~**Item 15:** Add `Temperature` Newtype~~ ✓
- ~~**Item 16:** Add Iterator API~~ ✓

---

## API Design Improvements

### ~~2. Add Builder Pattern for Generator~~ ✓
*Implemented: `Generator::builder()` with `GeneratorBuilder` supporting `seed()`, `max_depth()`, `max_repetitions()`, and `build()`.*

### ~~3. Add `from_entropy()` Constructor~~ ✓
*Implemented: `Generator::from_entropy()` uses `rand::random()` for system entropy.*

### ~~4. Rename `generate_invalid_from_rule` to `generate_invalid_rule`~~ ✓
*Implemented: Method renamed to `generate_invalid_rule()` for consistency with `generate_rule()`.*

---

## Robustness Improvements

### ~~5. Add Config Validation~~ ✓
*Implemented: `with_config()` now asserts `max_depth > 0` and `max_repetitions > 0`. Includes `#[should_panic]` tests.*

### ~~6. Add LRU Eviction to Regex Cache~~ ✓
*Implemented: `regex_cache` now uses `LruCache` with capacity 100 entries to prevent unbounded memory growth.*

### ~~7. Add Depth Limit to Arithmetic Validator~~ ✓
*Implemented: Added `MAX_PARSE_DEPTH` (100) constant and depth tracking in the recursive descent parser. Returns `ValidationError::TooDeep` when exceeded.*

---

## Testing Improvements

### ~~11. Add Missing Error Path Tests~~ ✓
*Implemented: Added tests for `invalid_regex_error`, `empty_grammar_error`, `max_depth_config_edge`, `unclosed_comment_handling`, `with_config_panics_on_zero_max_depth`, `with_config_panics_on_zero_max_repetitions`, and `invalid_from_unknown_rule_error`.*

### ~~12. Add Benchmark for Invalid Generation~~ ✓
*Implemented: Added `invalid_generation` benchmark module with `generate_invalid_low_temp` (0.1), `generate_invalid_medium_temp` (0.5), `generate_invalid_high_temp` (0.9), and `generate_invalid_rule`.*

---

## Lower Priority (All Completed)

### ~~13. Make `strip_comments` Non-Public~~ ✓
*Implemented: `strip_comments` is now an internal helper function, removed from public API.*

### ~~14. Move `arithmetic` Module Inside Tests~~ ✓
*Implemented: The `arithmetic` module is now inside `#[cfg(test)] mod tests` with `pub(super)` visibility.*

### ~~15. Add `Temperature` Newtype~~ ✓
*Implemented: `Temperature` struct with clamping constructor, `Default` (0.5), `From<f64>`, and `value()` method. `generate_invalid()` and `generate_invalid_rule()` now take `Temperature` instead of `f64`.*

### ~~16. Add Iterator API~~ ✓
*Implemented: `GeneratorIter` struct and `iter()` method for ergonomic iteration over generated strings.*

---

## Summary

All improvement items have been completed! The crate now has:
- Clean API with builder pattern and ergonomic constructors
- Bounded memory usage via LRU cache for regex patterns
- Safety via depth limits in the arithmetic validator
- Type-safe temperature parameter via newtype
- Ergonomic iterator API for continuous generation
- Comprehensive test coverage including error paths
