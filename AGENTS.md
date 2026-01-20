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
