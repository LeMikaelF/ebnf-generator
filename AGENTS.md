# AGENTS.md - Project Overview for AI Assistants

## Project Purpose

`ebnf-generator` is a Rust library that generates random but deterministic strings from EBNF (Extended Backus-Naur Form) grammars. Given a grammar definition and a seed, it produces the same output every time.

## Key Components

### Core Types (`src/lib.rs`)

- **`Generator<'g, R: Rng>`**: Main generator struct, generic over RNG type
  - `with_seed(grammar, seed)` - Create with ChaCha8Rng for determinism
  - `new(grammar, rng)` - Create with any RNG
  - `generate()` - Generate from first rule (with retry on depth exceeded)
  - `generate_rule(name)` - Generate from specific rule

- **`GeneratorConfig`**: Configuration struct
  - `max_depth: usize` (default: 500) - Safety limit for recursion
  - `max_repetitions: usize` (default: 5) - Max iterations for `{...}`

- **`GeneratorError`**: Error enum with `UnknownRule`, `MaxDepthExceeded`, `UnknownNode`, `InvalidRegex`

### Node Handling

The generator handles all `ebnf::Node` variants:
- `String(s)` → literal string
- `Terminal(name)` → lookup and recurse into rule
- `Multiple(nodes)` → concatenate all children
- `Symbol(l, Concat, r)` → concatenate left + right
- `Symbol(l, Alt, r)` → randomly pick one alternative
- `Group(inner)` → recurse
- `Optional(inner)` → 50% chance (reduced by backpressure)
- `Repeat(inner)` → 0 to max_repetitions times (reduced by backpressure)
- `RegexExt(inner, *)` / `+` / `?` → repetition modifiers
- `RegexString(pattern)` → uses `rand_regex` to generate matching string

### Backpressure Mechanism

To prevent infinite recursion in recursive grammars:
- After depth 30: Start linearly reducing expansion probability
- After depth 80: Stop all optional/repeat expansions
- `generate()` retries up to 10 times on `MaxDepthExceeded`

### Supporting Functions

- `strip_comments(input)` → Removes `(* ... *)` (nestable) and `// ...` comments
- `arithmetic::is_valid(expr)` → Validates arithmetic expressions (for testing)

## Dependencies

- `ebnf` (0.1.4) - Parses EBNF grammar into AST
- `rand` (0.8) - Random number generation
- `rand_chacha` (0.3) - Deterministic ChaCha8Rng
- `rand_regex` (0.17) - Generate strings from regex patterns
- `thiserror` (2.0) - Error derive macro

Dev dependencies: `proptest`, `regex`

## Testing

37 tests covering:
- Validator tests (arithmetic expression validation)
- Generator tests (determinism, variation, error handling)
- Node tests (each node type individually)
- Regex tests (identifier, product code, hex patterns)
- Preprocessor tests (comment stripping)
- Integration tests (1000+ expressions, grammar with comments)
- Property-based tests (proptest for determinism and validity)

Run tests: `cargo test`

## Common Tasks

### Adding a new node type
1. Add match arm in `generate_node()` in `src/lib.rs`
2. Add unit test in `mod node_tests`

### Adjusting backpressure
Edit the depth thresholds (30 and 80) in `generate_node()`

### Testing with a new grammar
Add to `mod integration_tests` with appropriate validator
