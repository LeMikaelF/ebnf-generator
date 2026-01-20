use divan::{black_box, Bencher};
use ebnf_generator::{arithmetic, strip_comments, ChaChaRng, Generator, GeneratorConfig};

fn main() {
    divan::main();
}

// ============================================================================
// Generator Benchmarks - Macro level
// ============================================================================

const SIMPLE_GRAMMAR: &str = r#"greeting = "Hello, World!" ;"#;

const ARITHMETIC_GRAMMAR: &str = r#"
expression = term , { ( "+" | "-" ) , term } ;
term = factor , { ( "*" | "/" ) , factor } ;
factor = [ "-" ] , atom ;
atom = number | "(" , expression , ")" ;
number = digit , { digit } ;
digit = "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" ;
"#;

const DEEP_RECURSION_GRAMMAR: &str = r#"
a = b | "end" ;
b = c | "end" ;
c = d | "end" ;
d = e | "end" ;
e = a | "end" ;
"#;

#[divan::bench]
fn generate_simple(bencher: Bencher) {
    let grammar = ebnf::get_grammar(SIMPLE_GRAMMAR).unwrap();
    bencher
        .with_inputs(|| Generator::with_seed(&grammar, 42))
        .bench_values(|mut g| black_box(g.generate().unwrap()));
}

#[divan::bench]
fn generate_arithmetic(bencher: Bencher) {
    let grammar = ebnf::get_grammar(ARITHMETIC_GRAMMAR).unwrap();
    bencher
        .with_inputs(|| Generator::with_seed(&grammar, 42))
        .bench_values(|mut g| black_box(g.generate().unwrap()));
}

#[divan::bench]
fn generate_deep_recursion(bencher: Bencher) {
    let grammar = ebnf::get_grammar(DEEP_RECURSION_GRAMMAR).unwrap();
    bencher
        .with_inputs(|| Generator::with_seed(&grammar, 42))
        .bench_values(|mut g| black_box(g.generate().unwrap()));
}

#[divan::bench]
fn generate_rule_specific(bencher: Bencher) {
    let grammar = ebnf::get_grammar(ARITHMETIC_GRAMMAR).unwrap();
    bencher
        .with_inputs(|| Generator::with_seed(&grammar, 42))
        .bench_values(|mut g| black_box(g.generate_rule("term").unwrap()));
}

// ============================================================================
// Node Type Micro-benchmarks
// ============================================================================

mod node_types {
    use super::*;

    #[divan::bench]
    fn string_literal(bencher: Bencher) {
        let grammar = ebnf::get_grammar(r#"rule = "hello" ;"#).unwrap();
        bencher
            .with_inputs(|| Generator::with_seed(&grammar, 42))
            .bench_values(|mut g| black_box(g.generate().unwrap()));
    }

    #[divan::bench]
    fn terminal_reference(bencher: Bencher) {
        let grammar = ebnf::get_grammar(r#"
            a = b ;
            b = "x" ;
        "#).unwrap();
        bencher
            .with_inputs(|| Generator::with_seed(&grammar, 42))
            .bench_values(|mut g| black_box(g.generate().unwrap()));
    }

    #[divan::bench]
    fn concatenation(bencher: Bencher) {
        let grammar = ebnf::get_grammar(r#"rule = "a" , "b" , "c" ;"#).unwrap();
        bencher
            .with_inputs(|| Generator::with_seed(&grammar, 42))
            .bench_values(|mut g| black_box(g.generate().unwrap()));
    }

    #[divan::bench]
    fn alternation(bencher: Bencher) {
        let grammar = ebnf::get_grammar(r#"rule = "a" | "b" | "c" | "d" ;"#).unwrap();
        bencher
            .with_inputs(|| Generator::with_seed(&grammar, 42))
            .bench_values(|mut g| black_box(g.generate().unwrap()));
    }

    #[divan::bench]
    fn group(bencher: Bencher) {
        let grammar = ebnf::get_grammar(r#"rule = ( "a" , "b" ) ;"#).unwrap();
        bencher
            .with_inputs(|| Generator::with_seed(&grammar, 42))
            .bench_values(|mut g| black_box(g.generate().unwrap()));
    }

    #[divan::bench]
    fn optional(bencher: Bencher) {
        let grammar = ebnf::get_grammar(r#"rule = [ "opt" ] , "req" ;"#).unwrap();
        bencher
            .with_inputs(|| Generator::with_seed(&grammar, 42))
            .bench_values(|mut g| black_box(g.generate().unwrap()));
    }

    #[divan::bench]
    fn repeat(bencher: Bencher) {
        let grammar = ebnf::get_grammar(r#"rule = { "x" } ;"#).unwrap();
        bencher
            .with_inputs(|| Generator::with_seed(&grammar, 42))
            .bench_values(|mut g| black_box(g.generate().unwrap()));
    }

    #[divan::bench]
    fn regex_string(bencher: Bencher) {
        let grammar = ebnf::get_grammar(r#"rule = #'[a-z]{5}' ;"#).unwrap();
        bencher
            .with_inputs(|| Generator::with_seed(&grammar, 42))
            .bench_values(|mut g| black_box(g.generate().unwrap()));
    }

    #[divan::bench]
    fn regex_ext_repeat0(bencher: Bencher) {
        let grammar = ebnf::get_grammar(r#"rule = "x"* ;"#).unwrap();
        bencher
            .with_inputs(|| Generator::with_seed(&grammar, 42))
            .bench_values(|mut g| black_box(g.generate().unwrap()));
    }

    #[divan::bench]
    fn regex_ext_repeat1(bencher: Bencher) {
        let grammar = ebnf::get_grammar(r#"rule = "x"+ ;"#).unwrap();
        bencher
            .with_inputs(|| Generator::with_seed(&grammar, 42))
            .bench_values(|mut g| black_box(g.generate().unwrap()));
    }

    #[divan::bench]
    fn regex_ext_optional(bencher: Bencher) {
        let grammar = ebnf::get_grammar(r#"rule = "x"? , "y" ;"#).unwrap();
        bencher
            .with_inputs(|| Generator::with_seed(&grammar, 42))
            .bench_values(|mut g| black_box(g.generate().unwrap()));
    }
}

// ============================================================================
// Preprocessor Benchmarks
// ============================================================================

mod preprocessor {
    use super::*;

    const SMALL_INPUT: &str = r#"
(* A simple grammar *)
rule = "a" ;  // line comment
"#;

    const LARGE_INPUT_WITH_COMMENTS: &str = r#"
(* This is a comprehensive grammar for arithmetic expressions *)
(* It supports basic operations: addition, subtraction, multiplication, division *)

expression = term , { ( "+" | "-" ) , term } ;  // handles addition and subtraction
term = factor , { ( "*" | "/" ) , factor } ;     // handles multiplication and division

(* Factor handles unary minus for negative numbers *)
factor = [ "-" ] , atom ;

(* Atom is the base unit: either a number or a parenthesized expression *)
atom = number | "(" , expression , ")" ;

// Number is one or more digits
number = digit , { digit } ;

(* The ten decimal digits *)
digit = "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" ;

(* Additional rules for extended functionality *)
// These could be used for more complex expressions
whitespace = " " | "\t" | "\n" ;  // various whitespace characters

(* Nested comment test (* inner comment *) back to outer *)
identifier = letter , { letter | digit | "_" } ;  // variable names
letter = "a" | "b" | "c" | "d" | "e" | "f" | "g" | "h" | "i" | "j"
       | "k" | "l" | "m" | "n" | "o" | "p" | "q" | "r" | "s" | "t"
       | "u" | "v" | "w" | "x" | "y" | "z" ;  // lowercase letters only
"#;

    #[divan::bench]
    fn strip_comments_small(bencher: Bencher) {
        bencher.bench(|| black_box(strip_comments(SMALL_INPUT)));
    }

    #[divan::bench]
    fn strip_comments_large(bencher: Bencher) {
        bencher.bench(|| black_box(strip_comments(LARGE_INPUT_WITH_COMMENTS)));
    }
}

// ============================================================================
// Validation Benchmarks
// ============================================================================

mod validation {
    use super::*;

    #[divan::bench]
    fn validate_simple_expression(bencher: Bencher) {
        bencher.bench(|| black_box(arithmetic::is_valid("1+2*3")));
    }

    #[divan::bench]
    fn validate_complex_expression(bencher: Bencher) {
        let complex_expr = "((1+2)*(3-4))/((5+6)*(7-8))+-9*-10";
        bencher.bench(|| black_box(arithmetic::is_valid(complex_expr)));
    }

    #[divan::bench]
    fn validate_deeply_nested(bencher: Bencher) {
        let nested = "(((((((((1+2)))))))))";
        bencher.bench(|| black_box(arithmetic::is_valid(nested)));
    }
}

// ============================================================================
// Configuration Benchmarks
// ============================================================================

mod config {
    use super::*;

    #[divan::bench]
    fn with_low_max_repetitions(bencher: Bencher) {
        let grammar = ebnf::get_grammar(r#"rule = { "x" } ;"#).unwrap();
        let config = GeneratorConfig {
            max_depth: 500,
            max_repetitions: 2,
        };
        bencher
            .with_inputs(|| Generator::with_config(&grammar, ChaChaRng::from_seed(42), config.clone()))
            .bench_values(|mut g| black_box(g.generate().unwrap()));
    }

    #[divan::bench]
    fn with_high_max_repetitions(bencher: Bencher) {
        let grammar = ebnf::get_grammar(r#"rule = { "x" } ;"#).unwrap();
        let config = GeneratorConfig {
            max_depth: 500,
            max_repetitions: 10,
        };
        bencher
            .with_inputs(|| Generator::with_config(&grammar, ChaChaRng::from_seed(42), config.clone()))
            .bench_values(|mut g| black_box(g.generate().unwrap()));
    }
}

// ============================================================================
// Invalid Generation Benchmarks
// ============================================================================

mod invalid_generation {
    use super::*;

    #[divan::bench]
    fn generate_invalid_low_temp(bencher: Bencher) {
        let grammar = ebnf::get_grammar(super::ARITHMETIC_GRAMMAR).unwrap();
        bencher
            .with_inputs(|| Generator::with_seed(&grammar, 42))
            .bench_values(|mut g| black_box(g.generate_invalid(0.1).unwrap()));
    }

    #[divan::bench]
    fn generate_invalid_medium_temp(bencher: Bencher) {
        let grammar = ebnf::get_grammar(super::ARITHMETIC_GRAMMAR).unwrap();
        bencher
            .with_inputs(|| Generator::with_seed(&grammar, 42))
            .bench_values(|mut g| black_box(g.generate_invalid(0.5).unwrap()));
    }

    #[divan::bench]
    fn generate_invalid_high_temp(bencher: Bencher) {
        let grammar = ebnf::get_grammar(super::ARITHMETIC_GRAMMAR).unwrap();
        bencher
            .with_inputs(|| Generator::with_seed(&grammar, 42))
            .bench_values(|mut g| black_box(g.generate_invalid(0.9).unwrap()));
    }

    #[divan::bench]
    fn generate_invalid_from_rule(bencher: Bencher) {
        let grammar = ebnf::get_grammar(super::ARITHMETIC_GRAMMAR).unwrap();
        bencher
            .with_inputs(|| Generator::with_seed(&grammar, 42))
            .bench_values(|mut g| black_box(g.generate_invalid_from_rule("expression", 0.5).unwrap()));
    }
}
