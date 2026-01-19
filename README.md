# EBNF generator

This crate creates random but deterministic expressions from an EBNF grammar.

## Features

- **Deterministic generation**: Uses ChaCha8Rng for portable, reproducible output
- **Handles all EBNF node types**: String literals, terminals, concatenation, alternation, optionals, repetition, groups, and regex patterns
- **Backpressure mechanism**: Automatically reduces expansion probability at depth to prevent infinite recursion
- **Comment preprocessing**: Strips `(* ... *)` (ISO EBNF, nestable) and `// ...` (C-style) comments
- **Configurable**: Adjust max depth and repetition limits

## Usage

```rust
use ebnf_generator::{Generator, GeneratorConfig, strip_comments};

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

## Benchmarks

Run benchmarks with:

```bash
cargo bench
```

Benchmarks cover:
- Generator performance with simple and complex grammars
- Individual EBNF node type performance (string, terminal, concatenation, alternation, group, optional, repeat, regex)
- Comment stripping at various input sizes
- Arithmetic expression validation
