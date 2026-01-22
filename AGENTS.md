# AGENTS.md - Project Overview for AI Assistants

## Project Purpose

`ebnf-generator` is a Rust library that generates random but deterministic strings from EBNF (Extended Backus-Naur Form) grammars. Given a grammar definition and a seed, it produces the same output every time. It also supports generating intentionally malformed strings for parser fuzzing.

## Key Components

### Core Types (`src/lib.rs`)

- **`Generator<'g, R: SimpleRng>`**: Main generator struct, generic over RNG type
  - `with_seed(grammar, seed)` - Create with ChaCha8Rng for determinism
  - `from_entropy(grammar)` - Create with system entropy (non-deterministic)
  - `builder(grammar)` - Create via builder pattern
  - `new(grammar, rng)` - Create with any RNG implementing `SimpleRng`
  - `with_config(grammar, rng, config)` - Create with custom configuration
  - `generate()` - Generate from first rule (with retry on depth exceeded)
  - `generate_rule(name)` - Generate from specific rule
  - `generate_invalid(temperature)` - Generate malformed string for fuzzing
  - `generate_invalid_rule(name, temperature)` - Generate malformed string from specific rule
  - `iter()` - Returns infinite iterator over generated strings

- **`GeneratorBuilder<'g>`**: Builder for configuring generators
  - `seed(u64)` - Set RNG seed
  - `max_depth(usize)` - Set max recursion depth
  - `max_repetitions(usize)` - Set max repetitions
  - `max_generation_attempts(usize)` - Set retry count
  - `build()` - Build the generator

- **`GeneratorConfig`**: Configuration struct
  - `max_depth: usize` (default: 500) - Safety limit for recursion
  - `max_repetitions: usize` (default: 5) - Max iterations for `{...}`
  - `max_generation_attempts: usize` (default: 10) - Retries on depth exceeded
  - Presets: `fuzzing()`, `testing()`, `quick()`

- **`Temperature`**: Controls fault injection intensity for invalid generation
  - `SUBTLE` (0.1) - ~2-5% of decision points affected
  - `MODERATE` (0.5) - ~10-25% affected
  - `CHAOS` (1.0) - Maximum fault injection
  - `new(f64)` - Custom value (clamped to 0.0..=1.0)

- **`GeneratorError`**: Error enum (marked `#[non_exhaustive]`)
  - `UnknownRule(String)`
  - `MaxDepthExceeded { depth_reached, max_depth }` - Includes context
  - `UnknownNode`
  - `InvalidRegex(String)`

- **`SimpleRng`**: Trait for RNG implementations (requires `next_u64()`)

- **`ChaChaRng`**: ChaCha8-based RNG implementing `SimpleRng`

### Node Handling

The generator handles all `ebnf::Node` variants:
- `String(s)` - literal string
- `Terminal(name)` - lookup and recurse into rule
- `Multiple(nodes)` - concatenate all children
- `Symbol(l, Concat, r)` - concatenate left + right
- `Symbol(l, Alt, r)` - randomly pick one alternative
- `Group(inner)` - recurse
- `Optional(inner)` - 50% chance (reduced by backpressure)
- `Repeat(inner)` - 0 to max_repetitions times (reduced by backpressure)
- `RegexExt(inner, *)` / `+` / `?` - repetition modifiers
- `RegexString(pattern)` - uses `rand_regex` to generate matching string

### Backpressure Mechanism

To prevent infinite recursion in recursive grammars:
- After depth 30: Start linearly reducing expansion probability
- After depth 80: Stop all optional/repeat expansions
- `generate()` retries up to `max_generation_attempts` times on `MaxDepthExceeded`

### Invalid Generation

For parser fuzzing, `generate_invalid()` injects faults controlled by temperature:
- Literal mutations (typos, deletions, insertions)
- Unicode faults (zero-width chars, homoglyphs)
- Structural faults (missing elements, duplicates, swaps)
- Boundary violations (wrong repetition counts)

Fault probabilities are defined as constants (`FAULT_PROB_*`) and reduced at higher depths to prevent stack overflow.

## Dependencies

- `ebnf` (0.1.4) - Parses EBNF grammar into AST
- `rand` (0.8) - Random number generation traits
- `rand_chacha` (0.3) - Deterministic ChaCha8Rng
- `rand_regex` (0.17) - Generate strings from regex patterns
- `lru` (0.12) - LRU cache for compiled regex patterns
- `thiserror` (2.0) - Error derive macro

Dev dependencies: `proptest`, `regex`, `divan` (benchmarks)

## Testing

72 tests covering:
- Validator tests (arithmetic expression validation)
- Generator tests (determinism, variation, error handling, builder, config presets)
- Node tests (each node type individually)
- Regex tests (identifier, product code, hex patterns)
- Temperature tests (clamping, presets, defaults)
- Iterator tests (generation, determinism, variation)
- Integration tests (1000+ expressions)
- Invalid generation tests (fault injection, temperature scaling)
- Property-based tests (proptest for determinism and validity)

Run tests: `cargo test`

Debug tests (verbose output for grammar debugging) are behind a feature flag:
```bash
cargo test --features debug-tests
```

## Benchmarks

Run with `cargo bench`. Covers:
- Simple and complex grammar generation
- Individual node type performance
- Invalid generation at various temperatures
- Configuration variants

## Common Tasks

### Adding a new node type
1. Add match arm in `generate_node_into()` in `src/lib.rs`
2. Add match arm in `generate_invalid_node_into()` for fault injection
3. Add unit test in `mod node_tests`

### Adjusting backpressure
Edit the depth constants at the top of `src/lib.rs`:
- `FAULT_DEPTH_REDUCE_START` (10) - When fault injection starts decreasing
- `FAULT_DEPTH_CUTOFF` (25) - When fault injection stops
- `INVALID_GEN_FALLBACK_DEPTH` (30) - When invalid gen falls back to valid
- Expansion probability thresholds in `expansion_probability()` (30, 80)

### Adjusting fault probabilities
Edit the `FAULT_PROB_*` constants at the top of `src/lib.rs`

### Testing with a new grammar
Add to `mod integration_tests` with appropriate validator

## Working with Complex Grammars (e.g., SQLite)

There are two SQLite grammar files demonstrating different approaches:

- **`sqlite_grammar.ebnf`** - Hand-crafted simplified grammar (original)
- **`sqlite_antlr.ebnf`** - Full ANTLR4 grammar conversion with 100% syntax validity

### SQLite ANTLR Grammar (`sqlite_antlr.ebnf`)

The ANTLR grammar is a comprehensive 1:1 conversion from the official SQLite ANTLR4 grammar. It includes:

**Fuzzing Literals** (for edge case testing):
- `EXTREME_NUMBER` - Edge case numerics: `1e308`, `9223372036854775807`, `0xFFFFFFFFFFFFFFFF`
- `INTERESTING_STRING` - Edge case strings: `''`, `''''`, `'NULL'`, `'SELECT'`, `'\\'`

**Datetime Functions**:
- `datetime_function_call` - Full support for `date()`, `time()`, `datetime()`, `julianday()`, `strftime()`, `unixepoch()`
- `datetime_modifier` - Modifiers like `'+1 day'`, `'start of month'`, `'unixepoch'`

**Pattern Matching**:
- `like_pattern` - LIKE patterns with `%` and `_` wildcards
- `glob_pattern` - GLOB patterns with `*`, `?`, and character classes
- `regexp_pattern` - Common regex patterns for REGEXP operator

**Window Functions**:
- `window_function_call` - Window functions (`row_number`, `rank`, `lag`, `lead`, etc.) with mandatory OVER clause

**JSON Functions**:
- `preset_function_name` includes `json`, `json_array`, `json_object`, `json_extract`, etc.

### Key Lessons for Recursive Grammars

1. **Avoid direct recursion in subqueries**: When adding subquery support (e.g., `SELECT * FROM (SELECT ...)`), don't reference the full `select` rule directly. Create a simpler non-recursive variant:
   ```ebnf
   (* Bad - causes infinite depth *)
   from_source ::= LP select RP ;

   (* Good - use a non-recursive variant *)
   from_source ::= LP simple_select RP ;
   simple_select ::= SELECT _ STAR _ FROM _ nm ;
   ```

2. **CTE (WITH clause) recursion**: CTEs are particularly prone to deep nesting. The `wqitem` rule should use a simplified select that doesn't allow nested WITH clauses:
   ```ebnf
   wqitem ::= nm _ wqas LP cte_select RP ;
   cte_select ::= cte_oneselect ;  (* No nested WITH *)
   ```

3. **Use terminals/literals at deep levels**: At positions that might be generated at deep depths, prefer using terminal literals directly instead of rules that might produce empty content:
   ```ebnf
   (* Safe - literal always produces content *)
   simple_select ::= VALUES _ LP INTEGER RP ;

   (* Risky - rule might produce empty at depth *)
   simple_select ::= VALUES _ LP atom RP ;
   ```

4. **Separate rules for different contexts**: Create context-specific variants to control recursion:
   - `select` - Full select with all features (top-level only)
   - `simple_select` - Non-recursive for subqueries
   - `cte_select` - For CTE bodies (no nested WITH)
   - `values_expr` - Simple expressions for VALUES rows

### SQLite Grammar Validation Tests

Two validation test files validate generated SQL against rusqlite:
- `tests/sqlite_validation.rs` - For the original hand-crafted grammar
- `tests/sqlite_antlr_validation.rs` - For the ANTLR conversion (run with `cargo test --test sqlite_antlr_validation`)

They distinguish between:
- **Syntax errors** - Grammar issues (test failures)
- **Semantic errors** - Valid syntax but invalid semantics (acceptable)

Semantic errors to allow (see `validate_sql()` function):
- "ambiguous column" - Multiple tables with same column name
- "no such table/column/index" - Reference to undefined object
- "no such function" - Function doesn't exist in SQLite build
- "wrong number of arguments" - Function arity mismatch
- "all VALUES must have the same number of terms" - Column count mismatch
- "duplicate WITH table name" - Same CTE name used twice
- "circular reference" - CTE referencing itself without RECURSIVE
- "FILTER clause may only be used" / "FILTER may not be used" - FILTER on non-aggregate
- "HAVING clause on a non-aggregate" - HAVING without GROUP BY
- "misuse of aggregate" - Aggregate in wrong context
- "window" - Various window function semantic errors
- And many more (see the full list in the test file)

### Adding New SQL Features

1. Identify the grammar rules that need modification
2. Check if the feature introduces recursion (subqueries, CTEs, etc.)
3. If recursive, create non-recursive variants for nested contexts
4. Run validation after each change:
   - Original grammar: `cargo test test_select_validity --test sqlite_validation`
   - ANTLR grammar: `cargo test test_select_stmt_validity --test sqlite_antlr_validation`
5. Target 100% syntax validity rate (1000/1000 seeds)

### Adding New Grammar Rules to ANTLR Grammar

When adding new rule types (e.g., datetime functions, pattern rules):

1. **Define the rule** in the appropriate section of `sqlite_antlr.ebnf`
2. **Integrate into expression hierarchy** - Add to `expr_recursive` or appropriate parent rule
3. **For literals** - Add to `literal_value` rule
4. **For functions** - Add to `preset_function_name` or create dedicated rule with mandatory clauses (e.g., window functions need OVER)
5. **Test incrementally** - Run validation after each change to catch issues early

Example: Adding datetime functions required:
- New rules: `datetime_modifier`, `strftime_format`, `datetime_function_call`
- Case-insensitive keywords: `DATE_FUNC_`, `TIME_FUNC_`, etc.
- Integration: Add `datetime_function_call` to `expr_recursive`

### Debugging Grammar Issues

Use debug tests to print generated SQL and validation results. These require the `debug-tests` feature:
```bash
# ANTLR grammar
cargo test test_single_select_debug --test sqlite_antlr_validation --features debug-tests -- --nocapture
cargo test test_expr_debug --test sqlite_antlr_validation --features debug-tests -- --nocapture
cargo test test_literal_value_debug --test sqlite_antlr_validation --features debug-tests -- --nocapture

# Original grammar
cargo test test_single_select_debug --test sqlite_validation --features debug-tests -- --nocapture
```

Common issues:
- Empty content at deep depth → Use terminal literals instead of rules
- `near ")" syntax error` → Something is producing empty parentheses
- `near "FROM" syntax error` → Missing columns/expressions before FROM
- Semantic error not caught → Add pattern to `validate_sql()` in test file
