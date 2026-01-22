# EBNF generator

This crate creates random but deterministic expressions from an EBNF grammar.

## Features

- **Deterministic generation**: Uses ChaCha8Rng for portable, reproducible output
- **Handles all EBNF node types**: String literals, terminals, concatenation, alternation, optionals, repetition, groups, and regex patterns
- **Backpressure mechanism**: Automatically reduces expansion probability at depth to prevent infinite recursion
- **Invalid string generation**: Generate malformed strings with configurable "temperature" for parser fuzzing
- **Iterator API**: Generate continuous streams of strings
- **Configurable**: Adjust max depth, repetition limits, and retry attempts with presets for common use cases

## Usage

### Basic Generation

```rust
use ebnf_generator::Generator;

// Parse a grammar
let grammar_src = r#"
expression = term , { ( "+" | "-" ) , term } ;
term = factor , { ( "*" | "/" ) , factor } ;
factor = [ "-" ] , atom ;
atom = number | "(" , expression , ")" ;
number = digit , { digit } ;
digit = "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" ;
"#;
let grammar = ebnf::get_grammar(grammar_src).unwrap();

// Generate deterministically with a seed
let mut generator = Generator::with_seed(&grammar, 42);
let expr = generator.generate().unwrap();
println!("{}", expr);  // Same output every time with seed 42
```

### Builder Pattern

```rust
use ebnf_generator::Generator;

let grammar = ebnf::get_grammar(r#"digit = "0" | "1" | "2" ;"#).unwrap();

let mut generator = Generator::builder(&grammar)
    .seed(42)
    .max_depth(100)
    .max_repetitions(3)
    .max_generation_attempts(5)
    .build();
```

### Rule Substitution

Substitute grammar rules with placeholder strings for template generation:

```rust
use ebnf_generator::Generator;

let grammar_src = r#"
statement = "SELECT " , column_name , " FROM " , table_name ;
column_name = "id" | "name" | "email" ;
table_name = "users" | "orders" ;
"#;
let grammar = ebnf::get_grammar(grammar_src).unwrap();

// Substitute rules with placeholders for later replacement
let mut generator = Generator::builder(&grammar)
    .seed(42)
    .substitute("column_name", "{{column}}")
    .substitute("table_name", "{{table}}")
    .build();

let output = generator.generate().unwrap();
// Output: "SELECT {{column}} FROM {{table}}"

// You can then replace placeholders with your own values
let final_sql = output
    .replace("{{column}}", "email")
    .replace("{{table}}", "customers");
// Result: "SELECT email FROM customers"
```

Substitution also works with `generate_invalid()` - placeholders are never mutated by fault injection, preserving them for reliable post-processing.

### Configuration Presets

```rust
use ebnf_generator::GeneratorConfig;

// For fuzzing - higher limits for complex output
let config = GeneratorConfig::fuzzing();

// For testing - balanced defaults
let config = GeneratorConfig::testing();

// For quick generation - minimal output
let config = GeneratorConfig::quick();
```

### Iterator API

```rust
use ebnf_generator::Generator;

let grammar = ebnf::get_grammar(r#"digit = "0" | "1" | "2" ;"#).unwrap();
let mut generator = Generator::with_seed(&grammar, 42);

// Generate 10 strings
for result in generator.iter().take(10) {
    println!("{}", result.unwrap());
}
```

### Invalid String Generation

Generate malformed strings for parser fuzzing with temperature-controlled chaos:

```rust
use ebnf_generator::{Generator, Temperature};

let grammar = ebnf::get_grammar(r#"test = "hello" , " " , "world" ;"#).unwrap();
let mut generator = Generator::with_seed(&grammar, 42);

// Use preset temperatures
let subtle = generator.generate_invalid(Temperature::SUBTLE).unwrap();   // ~2-5% faults
let moderate = generator.generate_invalid(Temperature::MODERATE).unwrap(); // ~10-25% faults
let chaotic = generator.generate_invalid(Temperature::CHAOS).unwrap();   // maximum faults

// Or specify a custom temperature (0.0 to 1.0)
let custom = generator.generate_invalid(Temperature::new(0.3)).unwrap();
```

### Reducing Failed Generation

For complex recursive grammars, the generator may hit depth limits and fail with `MaxDepthExceeded`. Here are strategies to reduce failed generations:

#### 1. Add terminal fallbacks to recursive rules

If a rule recurses through many levels before reaching terminals, add a direct terminal alternative:

```ebnf
(* Before - must traverse 12 rules to reach a literal *)
expr = expr_binary ;
expr_binary = expr_unary , [ op , expr_unary ] ;
(* ... many intermediate rules ... *)
expr_base = literal | identifier ;

(* After - add fallback at the top level *)
expr = expr_binary | literal ;
```

#### 2. Increase max_depth for deep grammars

```rust
let mut generator = Generator::builder(&grammar)
    .max_depth(1000)  // Default is 500
    .build();
```

#### 3. Increase retry attempts

```rust
let mut generator = Generator::builder(&grammar)
    .max_generation_attempts(20)  // Default is 10
    .build();
```

#### 4. Use the fuzzing preset for complex grammars

```rust
use ebnf_generator::GeneratorConfig;

let config = GeneratorConfig::fuzzing();  // max_depth: 1000, attempts: 20
```

## Real-World Example: SQLite Grammar

The repository includes a comprehensive SQLite grammar (`sqlite_antlr.ebnf`) converted from the official ANTLR4 grammar. It achieves 100% syntax validity when tested against rusqlite.

```rust
use ebnf_generator::{Generator, GeneratorConfig, ChaChaRng, strip_comments};

// Load the SQLite grammar
let grammar_src = std::fs::read_to_string("sqlite_grammar.ebnf").unwrap();
let stripped = strip_comments(&grammar_src).unwrap();
let grammar = ebnf::get_grammar(&stripped).unwrap();

// Generate valid SQL statements
let config = GeneratorConfig {
    max_depth: 150,
    max_repetitions: 2,
    max_generation_attempts: 10,
};
let mut generator = Generator::with_config(&grammar, ChaChaRng::from_seed(42), config);

// Generate from a specific rule
let sql = generator.generate_rule("select_stmt").unwrap();
println!("{}", sql);  // Produces valid SELECT statements
```

The SQLite grammar includes:
- Full SELECT/INSERT/UPDATE/DELETE statement support
- Window functions with mandatory OVER clauses
- Datetime functions with modifiers (`date('now', '+1 day')`)
- JSON functions (`json_extract`, `json_array`, etc.)
- LIKE/GLOB/REGEXP with proper pattern syntax
- Edge case literals for fuzzing (extreme numbers, interesting strings)

## Benchmarks

Run benchmarks with:

```bash
cargo bench
```

Benchmarks cover:
- Generator performance with simple and complex grammars
- Individual EBNF node type performance (string, terminal, concatenation, alternation, group, optional, repeat, regex)
- Invalid generation at various temperature levels
- Configuration variants

## Testing Grammars

For complex grammars, validate generated output against real parsers:

```bash
# Run SQLite grammar validation (1000 seeds, expects 100% validity)
cargo test test_select_stmt_validity --test sqlite_antlr_validation -- --nocapture
```

The validation tests distinguish between:
- **Syntax errors** - Grammar bugs that need fixing
- **Semantic errors** - Valid syntax but invalid semantics (expected and acceptable)

### Debug Tests

Debug tests print verbose output for grammar debugging. They're behind a feature flag to keep normal test output clean:

```bash
# Run debug tests with verbose output
cargo test --features debug-tests -- --nocapture

# Run a specific debug test
cargo test test_single_select_debug --test sqlite_antlr_validation --features debug-tests -- --nocapture
```
