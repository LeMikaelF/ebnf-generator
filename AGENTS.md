# AGENTS.md - Project Overview for AI Assistants

## Project Purpose

`ebnf-generator` is a Rust library for **deterministic string generation from EBNF grammars**. Primary use cases:

1. **Parser fuzzing** - Generate valid inputs to test parsers
2. **Invalid input generation** - Generate controlled invalid inputs with configurable "temperature" for negative testing
3. **Reproducible test data** - Same seed always produces same output

## Architecture Overview

```
┌─────────────────────────────────────────────────────────────┐
│                      Generator<'g, R>                        │
│  ┌─────────────┐  ┌──────────────┐  ┌───────────────────┐  │
│  │ grammar: &Grammar │  │ rules: HashMap │  │ regex_cache: HashMap │  │
│  └─────────────┘  └──────────────┘  └───────────────────┘  │
│                           │                                  │
│              ┌────────────┴────────────┐                    │
│              ▼                         ▼                    │
│     generate_node_into()      generate_invalid_node_into()  │
│              │                         │                    │
│              └──────────┬──────────────┘                    │
│                         ▼                                   │
│                   SimpleRng trait                           │
│                    (ChaChaRng)                              │
└─────────────────────────────────────────────────────────────┘
```

## Key Components (`src/lib.rs`)

### RNG Abstraction

- **`SimpleRng` trait** (line 9): Custom RNG interface requiring only `get_random() -> u64`
  - Provides default `random_choice()` implementation
  - Allows custom RNG implementations for testing

- **`ChaChaRng`** (line 25): Wrapper around `ChaCha8Rng` for deterministic generation
  - `from_seed(u64)` - Create from 64-bit seed

- **`RngAdapter`** (line 41): Internal adapter to use `SimpleRng` with `rand` ecosystem (for `rand_regex`)

### Generator

- **`Generator<'g, R: SimpleRng>`** (line 97): Main generator struct
  - Lifetime `'g` tied to the `Grammar` reference
  - Generic over RNG type `R`

  **Construction:**
  - `with_seed(grammar, seed)` - Recommended for deterministic use
  - `new(grammar, rng)` - Use custom RNG
  - `with_config(grammar, rng, config)` - Full control

  **Valid generation:**
  - `generate()` - Generate from first rule (retries 10x on depth exceeded)
  - `generate_rule(name)` - Generate from specific rule

  **Invalid generation (fuzzing):**
  - `generate_invalid(temperature)` - Generate malformed output
  - `generate_invalid_from_rule(name, temperature)` - From specific rule

  Temperature controls fault severity:
  - `0.0` → Valid output (no faults)
  - `0.1` → Subtle faults (~2-5% of nodes affected)
  - `0.5` → Moderate faults
  - `1.0` → Maximum chaos

### Configuration

- **`GeneratorConfig`** (line 67):
  - `max_depth: usize` (default: 500) - Recursion safety limit
  - `max_repetitions: usize` (default: 5) - Max iterations for `{...}` and regex `*`/`+`

### Errors

- **`GeneratorError`** (line 84):
  - `UnknownRule(String)` - Rule not found in grammar
  - `MaxDepthExceeded` - Hit recursion limit (after 10 retries)
  - `UnknownNode` - Encountered `Node::Unknown`
  - `InvalidRegex(String)` - Regex pattern failed to compile

## Node Handling

`generate_node_into()` (line 170) handles all `ebnf::Node` variants:

| Node Type | Behavior |
|-----------|----------|
| `String(s)` | Emit literal |
| `Terminal(name)` | Lookup rule, recurse |
| `Multiple(nodes)` | Concatenate all |
| `Symbol(l, Concat, r)` | Concatenate left + right |
| `Symbol(l, Alt, r)` | Random selection (see alternation handling) |
| `Group(inner)` | Recurse into inner |
| `Optional(inner)` | 50% chance, reduced by backpressure |
| `Repeat(inner)` | 0 to max_repetitions, reduced by backpressure |
| `RegexExt(inner, kind)` | `*`, `+`, `?` modifiers |
| `RegexString(pattern)` | Uses `rand_regex` with caching |

### Alternation Handling

`count_alternatives()` (line 1032) and `select_alternative()` (line 1043) handle `|` chains:
- Counts alternatives by walking the tree
- Selects nth alternative by index
- **Note:** Currently O(n) counting + O(n) selection per alternation

### Backpressure Mechanism

`expansion_probability()` (line 268) prevents infinite recursion:

| Depth | Expansion Probability |
|-------|----------------------|
| 0-30  | 100% |
| 31-79 | Linear falloff: `(80-depth)/50` |
| 80+   | 0% (no optional/repeat expansion) |

The `generate()` method retries up to 10 times on `MaxDepthExceeded`.

## Invalid Generation Faults

`generate_invalid_node_into()` (line 579) injects these fault types:

| Node Type | Fault Types |
|-----------|-------------|
| String literals | Mutation, unicode homoglyphs, zero-width chars, truncation |
| Terminals | Wrong rule substitution, empty, garbage |
| Concatenation | Skip element, duplicate, swap order, early termination |
| Alternation | Garbage, mixed branches (concatenate multiple alternatives) |
| Groups | Missing close paren, extra close paren |
| Optional | Duplicate (appear multiple times) |
| Repeat/RegexExt | Undercount, overcount, off-by-one |
| RegexString | Mutate output, truncate, inject chars |

Fault injection disabled after depth 25 (falls back to valid at depth 30).

## Supporting Functions

- **`strip_comments(input)`** (line 1064): Remove comments from EBNF source
  - `(* ... *)` - ISO EBNF style (nestable)
  - `// ...` - C-style line comments
  - Preserves content inside string literals

- **`arithmetic::is_valid(expr)`** (line 1308): Recursive descent validator for arithmetic expressions (used in tests)

## Known Issues & Gotchas

### Critical
1. **HashMap iteration non-determinism**: The `rules` HashMap can iterate in different orders across runs, affecting "wrong rule substitution" faults. Consider replacing with `BTreeMap`.

2. **Unbounded alternation recursion**: `count_alternatives()` and `select_alternative()` recurse without depth limits. Deeply nested alternations can overflow the stack.

### Important
3. **`strip_comments()` doesn't handle escapes**: `\"` inside strings is not recognized.

4. **`max_depth` default (500)** is excessive given expansion stops at 80. Consider 100-200.

5. **Regex cache unbounded**: `regex_cache` grows without limit.

6. **No config validation**: `max_depth=0` or `max_repetitions=0` produce confusing behavior.

## Dependencies

| Crate | Version | Purpose |
|-------|---------|---------|
| `ebnf` | 0.1.4 | Parse EBNF grammar to AST |
| `rand` | 0.8 | RNG traits |
| `rand_chacha` | 0.3 | Deterministic ChaCha8Rng |
| `rand_regex` | 0.17 | Generate strings from regex |
| `thiserror` | 2.0 | Error derive macro |

**Dev:** `proptest` (property testing), `regex` (validation), `divan` (benchmarks)

## Testing

**Run tests:** `cargo test`
**Run benchmarks:** `cargo bench`

### Test Organization

| Module | Coverage |
|--------|----------|
| `validator_tests` | Arithmetic expression validation |
| `generator_tests` | Determinism, variation, errors |
| `node_tests` | Each node type individually |
| `regex_tests` | Regex pattern generation |
| `preprocessor_tests` | Comment stripping |
| `integration_tests` | Large samples (1000+ seeds) |
| `proptest_tests` | Property-based (10000 seeds) |
| `invalid_generation_tests` | Fault injection |

### Test Gaps to Address
- `GeneratorError::InvalidRegex` never triggered
- `max_depth=0` and `max_repetitions=0` configs
- Unclosed comments in `strip_comments()`
- Empty grammar handling

## Benchmarks (`benches/benchmarks.rs`)

| Category | Benchmarks |
|----------|------------|
| Macro | simple, arithmetic, deep_recursion, rule_specific |
| Node types | All 11 node types |
| Preprocessor | small, large inputs |
| Validation | simple, complex, deeply_nested |
| Config | low/high max_repetitions |

**Gap:** No benchmarks for `generate_invalid()`.

## Common Tasks

### Adding a new node type
1. Add match arm in `generate_node_into()` (line 175)
2. Add match arm in `generate_invalid_node_into()` (line 596)
3. Add unit test in `mod node_tests`
4. Add benchmark in `benches/benchmarks.rs`

### Adjusting backpressure
Edit `expansion_probability()` (line 268) - thresholds are 30 and 80.

### Adding a new fault type
1. Add to appropriate match arm in `generate_invalid_node_into()`
2. Add test in `mod invalid_generation_tests`

### Testing with a new grammar
1. Define grammar string constant
2. Add validator function (like `arithmetic::is_valid`)
3. Add integration test verifying generated strings are valid

## Code Style

- Use `#[inline]` on small, hot functions (probability calculations, RNG calls)
- Prefer `generate_*_into(&mut String)` pattern for buffer reuse
- Error messages should identify the problematic input (e.g., rule name, pattern)
- All randomness must flow through `SimpleRng` for determinism
