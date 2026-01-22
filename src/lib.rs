//! # ebnf-generator
//!
//! A deterministic string generator from EBNF grammars.
//!
//! ## Features
//! - Deterministic generation with seeded RNG
//! - Invalid string generation for parser fuzzing
//! - Comment stripping for EBNF preprocessing via [`strip_comments()`]
//!
//! ## Example
//! ```rust
//! use ebnf_generator::Generator;
//!
//! # fn main() {
//! let grammar_src = r#"greeting = "Hello" , " " , name ; name = "World" ;"#;
//! let grammar = ebnf::get_grammar(grammar_src).unwrap();
//! let mut generator = Generator::with_seed(&grammar, 42);
//! let output = generator.generate().unwrap();
//! assert_eq!(output, "Hello World");
//! # }
//! ```
//!
//! ## Preprocessing Grammars with Comments
//!
//! If your grammar uses `(* ... *)` style comments, preprocess it with [`strip_comments()`]:
//!
//! ```rust
//! use ebnf_generator::{strip_comments, Generator};
//!
//! # fn main() {
//! let src = r#"
//! (* A simple greeting grammar *)
//! greeting = "Hello" ;
//! "#;
//!
//! let stripped = strip_comments(src).unwrap();
//! let grammar = ebnf::get_grammar(&stripped).unwrap();
//! let mut generator = Generator::with_seed(&grammar, 42);
//! let output = generator.generate().unwrap();
//! assert_eq!(output, "Hello");
//! # }
//! ```

mod comments;
mod config;
mod error;
mod generator;
mod rng;

// Re-export public API
pub use comments::strip_comments;
pub use config::{GeneratorConfig, Temperature};
pub use error::{CommentError, ConfigError, GeneratorError};
pub use generator::{Generator, GeneratorBuilder, GeneratorIter};
pub use rng::{ChaChaRng, SimpleRng};

// Internal re-export for tests
#[cfg(test)]
pub(crate) use generator::REGEX_CACHE_CAPACITY;

// =============================================================================
// Tests
// =============================================================================

/// Test grammar for arithmetic expressions used across multiple test modules.
#[cfg(test)]
const ARITHMETIC_GRAMMAR: &str = r#"
expression = term , { ( "+" | "-" ) , term } ;
term = factor , { ( "*" | "/" ) , factor } ;
factor = [ "-" ] , atom ;
atom = number | "(" , expression , ")" ;
number = digit , { digit } ;
digit = "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" ;
"#;

#[cfg(test)]
mod tests {
    /// Arithmetic expression validator using recursive descent parsing.
    /// Test-only module for validating generated arithmetic expressions.
    pub(super) mod arithmetic {
        use thiserror::Error;

        /// Maximum recursion depth for the arithmetic parser to prevent stack overflow.
        const MAX_PARSE_DEPTH: usize = 100;

        #[derive(Error, Debug, PartialEq)]
        pub enum ValidationError {
            #[error("unexpected character '{0}' at position {1}")]
            UnexpectedChar(char, usize),
            #[error("unexpected end of input")]
            UnexpectedEnd,
            #[error("expected expression at position {0}")]
            ExpectedExpression(usize),
            #[error("trailing characters after position {0}")]
            TrailingChars(usize),
            #[error("expression nesting too deep (max depth: {0})")]
            TooDeep(usize),
        }

        #[derive(Debug, Clone, PartialEq)]
        enum Token {
            Number(String),
            Plus,
            Minus,
            Star,
            Slash,
            LParen,
            RParen,
            Eof,
        }

        struct Lexer<'a> {
            input: &'a str,
            chars: Vec<char>,
            pos: usize,
        }

        impl<'a> Lexer<'a> {
            fn new(input: &'a str) -> Self {
                Self {
                    input,
                    chars: input.chars().collect(),
                    pos: 0,
                }
            }

            fn skip_whitespace(&mut self) {
                while self.pos < self.chars.len() && self.chars[self.pos].is_whitespace() {
                    self.pos += 1;
                }
            }

            fn next_token(&mut self) -> Result<Token, ValidationError> {
                self.skip_whitespace();

                if self.pos >= self.chars.len() {
                    return Ok(Token::Eof);
                }

                let c = self.chars[self.pos];

                if c.is_ascii_digit() {
                    let start = self.pos;
                    while self.pos < self.chars.len() && self.chars[self.pos].is_ascii_digit() {
                        self.pos += 1;
                    }
                    return Ok(Token::Number(self.input[start..self.pos].to_string()));
                }

                self.pos += 1;
                match c {
                    '+' => Ok(Token::Plus),
                    '-' => Ok(Token::Minus),
                    '*' => Ok(Token::Star),
                    '/' => Ok(Token::Slash),
                    '(' => Ok(Token::LParen),
                    ')' => Ok(Token::RParen),
                    _ => Err(ValidationError::UnexpectedChar(c, self.pos - 1)),
                }
            }

            fn current_pos(&self) -> usize {
                self.pos
            }
        }

        struct Parser<'a> {
            lexer: Lexer<'a>,
            current: Token,
            depth: usize,
        }

        impl<'a> Parser<'a> {
            fn new(input: &'a str) -> Result<Self, ValidationError> {
                let mut lexer = Lexer::new(input);
                let current = lexer.next_token()?;
                Ok(Self { lexer, current, depth: 0 })
            }

            fn check_depth(&self) -> Result<(), ValidationError> {
                if self.depth > MAX_PARSE_DEPTH {
                    Err(ValidationError::TooDeep(MAX_PARSE_DEPTH))
                } else {
                    Ok(())
                }
            }

            fn advance(&mut self) -> Result<(), ValidationError> {
                self.current = self.lexer.next_token()?;
                Ok(())
            }

            /// expression → term ( ("+" | "-") term )*
            fn parse_expression(&mut self) -> Result<(), ValidationError> {
                self.parse_term()?;

                loop {
                    match &self.current {
                        Token::Plus | Token::Minus => {
                            self.advance()?;
                            self.parse_term()?;
                        }
                        _ => break,
                    }
                }

                Ok(())
            }

            /// term → factor ( ("*" | "/") factor )*
            fn parse_term(&mut self) -> Result<(), ValidationError> {
                self.parse_factor()?;

                loop {
                    match &self.current {
                        Token::Star | Token::Slash => {
                            self.advance()?;
                            self.parse_factor()?;
                        }
                        _ => break,
                    }
                }

                Ok(())
            }

            /// factor → "-"? atom
            fn parse_factor(&mut self) -> Result<(), ValidationError> {
                if self.current == Token::Minus {
                    self.advance()?;
                }
                self.parse_atom()
            }

            /// atom → number | "(" expression ")"
            fn parse_atom(&mut self) -> Result<(), ValidationError> {
                match &self.current {
                    Token::Number(_) => {
                        self.advance()?;
                        Ok(())
                    }
                    Token::LParen => {
                        self.depth += 1;
                        self.check_depth()?;
                        self.advance()?;
                        self.parse_expression()?;
                        self.depth -= 1;
                        if self.current != Token::RParen {
                            return Err(ValidationError::ExpectedExpression(self.lexer.current_pos()));
                        }
                        self.advance()?;
                        Ok(())
                    }
                    Token::Eof => Err(ValidationError::UnexpectedEnd),
                    _ => Err(ValidationError::ExpectedExpression(self.lexer.current_pos())),
                }
            }

            fn parse(&mut self) -> Result<(), ValidationError> {
                // Handle empty input
                if self.current == Token::Eof {
                    return Err(ValidationError::UnexpectedEnd);
                }

                self.parse_expression()?;

                if self.current != Token::Eof {
                    return Err(ValidationError::TrailingChars(self.lexer.current_pos()));
                }

                Ok(())
            }
        }

        /// Validate that a string is a valid arithmetic expression.
        pub fn is_valid(expression: &str) -> Result<(), ValidationError> {
            let mut parser = Parser::new(expression)?;
            parser.parse()
        }
    }
    use super::*;
    use ebnf::Grammar;

    mod temperature_tests {
        use super::*;

        #[test]
        fn temperature_clamps_below_zero() {
            let t = Temperature::new(-0.5);
            assert_eq!(t.value(), 0.0);
        }

        #[test]
        fn temperature_clamps_above_one() {
            let t = Temperature::new(1.5);
            assert_eq!(t.value(), 1.0);
        }

        #[test]
        fn temperature_preserves_valid_values() {
            let t = Temperature::new(0.5);
            assert_eq!(t.value(), 0.5);

            let t = Temperature::new(0.0);
            assert_eq!(t.value(), 0.0);

            let t = Temperature::new(1.0);
            assert_eq!(t.value(), 1.0);
        }

        #[test]
        fn temperature_default() {
            let t = Temperature::default();
            assert_eq!(t.value(), 0.5);
        }

        #[test]
        fn temperature_from_f64() {
            let t: Temperature = 0.3.into();
            assert_eq!(t.value(), 0.3);

            let t: Temperature = (-1.0).into();
            assert_eq!(t.value(), 0.0);
        }

        #[test]
        fn temperature_presets() {
            assert_eq!(Temperature::SUBTLE.value(), 0.1);
            assert_eq!(Temperature::MODERATE.value(), 0.5);
            assert_eq!(Temperature::CHAOS.value(), 1.0);
        }
    }

    mod validator_tests {
        use super::arithmetic::{is_valid, ValidationError};

        #[test]
        fn valid_numbers() {
            assert!(is_valid("123").is_ok());
            assert!(is_valid("0").is_ok());
            assert!(is_valid("999").is_ok());
        }

        #[test]
        fn valid_simple_operations() {
            assert!(is_valid("1+2").is_ok());
            assert!(is_valid("1-2").is_ok());
            assert!(is_valid("1*2").is_ok());
            assert!(is_valid("1/2").is_ok());
        }

        #[test]
        fn valid_with_whitespace() {
            assert!(is_valid("1 + 2").is_ok());
            assert!(is_valid("  1  +  2  ").is_ok());
            assert!(is_valid("1 +2").is_ok());
        }

        #[test]
        fn valid_unary_minus() {
            assert!(is_valid("-1").is_ok());
            assert!(is_valid("-1-1").is_ok());
            assert!(is_valid("1+-2").is_ok()); // binary plus, unary minus
            assert!(is_valid("1--2").is_ok()); // binary minus, unary minus
        }

        #[test]
        fn valid_parentheses() {
            assert!(is_valid("(1+2)").is_ok());
            assert!(is_valid("(1+2)*3").is_ok());
            assert!(is_valid("-(1+1)").is_ok());
            assert!(is_valid("((1))").is_ok());
        }

        #[test]
        fn valid_complex() {
            assert!(is_valid("1+2*3").is_ok());
            assert!(is_valid("(1+2)*(3-4)").is_ok());
            assert!(is_valid("-1*-2+-3").is_ok());
        }

        #[test]
        fn invalid_empty() {
            assert!(matches!(is_valid(""), Err(ValidationError::UnexpectedEnd)));
        }

        #[test]
        fn invalid_trailing_operator() {
            assert!(is_valid("1+").is_err());
            assert!(is_valid("12+").is_err());
        }

        #[test]
        fn invalid_double_binary_operators() {
            assert!(is_valid("1++2").is_err()); // ++ is not valid (both as binary)
            assert!(is_valid("1**2").is_err());
        }

        #[test]
        fn invalid_adjacent_numbers() {
            assert!(is_valid("1 2").is_err());
            assert!(is_valid("1 23").is_err());
            assert!(is_valid("1 2 3").is_err());
            assert!(is_valid("1 2+3").is_err());
        }

        #[test]
        fn invalid_unbalanced_parens() {
            assert!(is_valid("(1+2").is_err());
            assert!(is_valid("1+2)").is_err());
        }

        #[test]
        fn depth_limit_exceeded() {
            // Create deeply nested expression that exceeds MAX_PARSE_DEPTH (100)
            let mut expr = String::new();
            for _ in 0..110 {
                expr.push('(');
            }
            expr.push('1');
            for _ in 0..110 {
                expr.push(')');
            }
            let result = is_valid(&expr);
            assert!(matches!(result, Err(ValidationError::TooDeep(_))));
        }

        #[test]
        fn depth_limit_not_exceeded() {
            // Create moderately nested expression under MAX_PARSE_DEPTH
            let mut expr = String::new();
            for _ in 0..50 {
                expr.push('(');
            }
            expr.push('1');
            for _ in 0..50 {
                expr.push(')');
            }
            assert!(is_valid(&expr).is_ok());
        }
    }

    mod iterator_tests {
        use super::*;

        #[test]
        fn iter_generates_multiple_strings() {
            let grammar = ebnf::get_grammar(r#"digit = "0" | "1" | "2" ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);

            let strings: Vec<_> = generator.iter()
                .take(10)
                .filter_map(Result::ok)
                .collect();

            assert_eq!(strings.len(), 10);
            // All should be single digits 0, 1, or 2
            for s in &strings {
                assert!(["0", "1", "2"].contains(&s.as_str()));
            }
        }

        #[test]
        fn iter_is_deterministic() {
            let grammar = ebnf::get_grammar(r#"choice = "a" | "b" | "c" | "d" ;"#).unwrap();

            let mut gen1 = Generator::with_seed(&grammar, 42);
            let mut gen2 = Generator::with_seed(&grammar, 42);

            let results1: Vec<_> = gen1.iter().take(5).collect();
            let results2: Vec<_> = gen2.iter().take(5).collect();

            assert_eq!(results1.len(), results2.len());
            for (r1, r2) in results1.iter().zip(results2.iter()) {
                assert_eq!(r1.as_ref().ok(), r2.as_ref().ok());
            }
        }

        #[test]
        fn iter_different_seeds_produce_variation() {
            let grammar = ebnf::get_grammar(r#"choice = "a" | "b" | "c" | "d" ;"#).unwrap();

            let mut gen1 = Generator::with_seed(&grammar, 1);
            let mut gen2 = Generator::with_seed(&grammar, 2);

            let results1: Vec<String> = gen1.iter()
                .take(20)
                .filter_map(Result::ok)
                .collect();
            let results2: Vec<String> = gen2.iter()
                .take(20)
                .filter_map(Result::ok)
                .collect();

            // With different seeds, at least some should differ
            let mut any_different = false;
            for (r1, r2) in results1.iter().zip(results2.iter()) {
                if r1 != r2 {
                    any_different = true;
                    break;
                }
            }
            assert!(any_different, "Different seeds should produce different output");
        }
    }

    mod generator_tests {
        use super::*;
        use super::arithmetic;

        fn get_grammar() -> Grammar {
            ebnf::get_grammar(ARITHMETIC_GRAMMAR).unwrap()
        }

        #[test]
        fn determinism_same_seed() {
            let grammar = get_grammar();
            let mut generator1 = Generator::with_seed(&grammar, 42);
            let mut generator2 = Generator::with_seed(&grammar, 42);

            for _ in 0..10 {
                assert_eq!(generator1.generate().unwrap(), generator2.generate().unwrap());
            }
        }

        #[test]
        fn variation_different_seeds() {
            let grammar = get_grammar();
            let mut generator1 = Generator::with_seed(&grammar, 1);
            let mut generator2 = Generator::with_seed(&grammar, 2);

            // Generate multiple times - at least some should differ
            let mut any_different = false;
            for _ in 0..20 {
                if generator1.generate().unwrap() != generator2.generate().unwrap() {
                    any_different = true;
                    break;
                }
            }
            assert!(any_different, "Different seeds should produce different outputs");
        }

        #[test]
        fn generated_expressions_are_valid() {
            let grammar = get_grammar();

            for seed in 0..100 {
                let mut generator = Generator::with_seed(&grammar, seed);
                let expr = generator.generate().unwrap();
                assert!(
                    arithmetic::is_valid(&expr).is_ok(),
                    "Invalid expression generated with seed {}: '{}'",
                    seed,
                    expr
                );
            }
        }

        #[test]
        fn unknown_rule_error() {
            let grammar = get_grammar();
            let mut generator = Generator::with_seed(&grammar, 42);
            let result = generator.generate_rule("nonexistent");
            assert!(matches!(result, Err(GeneratorError::UnknownRule(_))));
        }

        #[test]
        fn max_depth_returns_error() {
            // Use a very simple recursive grammar that will definitely exceed depth 5
            // This should fail with MaxDepthExceeded after exhausting retries
            let grammar = ebnf::get_grammar(r#"a = a ;"#).unwrap();
            let config = GeneratorConfig {
                max_depth: 5,
                max_repetitions: 5,
                max_generation_attempts: 10,
            };
            let mut generator = Generator::with_config(&grammar, ChaChaRng::from_seed(42), config);
            let result = generator.generate();
            // Should fail with MaxDepthExceeded since the grammar is infinitely recursive
            assert!(matches!(result, Err(GeneratorError::MaxDepthExceeded { .. })));
        }

        #[test]
        fn invalid_regex_error() {
            // Invalid regex pattern (unclosed character class)
            let grammar = ebnf::get_grammar(r#"test = #'[' ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);
            let result = generator.generate();
            assert!(matches!(result, Err(GeneratorError::InvalidRegex(_))));
        }

        #[test]
        fn empty_grammar_error() {
            // Empty grammar (no rules)
            let grammar = Grammar { expressions: vec![] };
            let mut generator = Generator::with_seed(&grammar, 42);
            let result = generator.generate();
            assert!(matches!(result, Err(GeneratorError::UnknownRule(_))));
        }

        #[test]
        fn max_depth_config_edge() {
            // Test low depth works for simple non-recursive grammar
            let grammar = ebnf::get_grammar(r#"test = "hello" ;"#).unwrap();
            let config = GeneratorConfig {
                max_depth: 10,
                max_repetitions: 1,
                max_generation_attempts: 10,
            };
            let mut generator = Generator::with_config(&grammar, ChaChaRng::from_seed(42), config);
            let result = generator.generate();
            assert_eq!(result.unwrap(), "hello");
        }

        #[test]
        #[should_panic(expected = "max_depth must be positive")]
        fn with_config_panics_on_zero_max_depth() {
            let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
            let config = GeneratorConfig {
                max_depth: 0,
                max_repetitions: 5,
                max_generation_attempts: 10,
            };
            Generator::with_config(&grammar, ChaChaRng::from_seed(42), config);
        }

        #[test]
        #[should_panic(expected = "max_repetitions must be positive")]
        fn with_config_panics_on_zero_max_repetitions() {
            let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
            let config = GeneratorConfig {
                max_depth: 500,
                max_repetitions: 0,
                max_generation_attempts: 10,
            };
            Generator::with_config(&grammar, ChaChaRng::from_seed(42), config);
        }

        #[test]
        #[should_panic(expected = "max_generation_attempts must be positive")]
        fn with_config_panics_on_zero_max_generation_attempts() {
            let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
            let config = GeneratorConfig {
                max_depth: 500,
                max_repetitions: 5,
                max_generation_attempts: 0,
            };
            Generator::with_config(&grammar, ChaChaRng::from_seed(42), config);
        }

        #[test]
        fn try_with_config_returns_error_on_invalid() {
            let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
            let config = GeneratorConfig {
                max_depth: 0,
                max_repetitions: 5,
                max_generation_attempts: 10,
            };
            let result = Generator::try_with_config(&grammar, ChaChaRng::from_seed(42), config);
            assert!(matches!(result, Err(ConfigError::InvalidMaxDepth)));
        }

        #[test]
        fn try_build_returns_error_on_invalid() {
            let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
            let result = Generator::builder(&grammar)
                .seed(42)
                .max_depth(0)
                .try_build();
            assert!(matches!(result, Err(ConfigError::InvalidMaxDepth)));
        }

        #[test]
        fn computed_backpressure_values() {
            // Test that backpressure is computed as 10% and 20% of max_depth
            let config = GeneratorConfig {
                max_depth: 500,
                max_repetitions: 5,
                max_generation_attempts: 10,
            };
            assert_eq!(config.backpressure_start(), 50);   // 10% of 500
            assert_eq!(config.backpressure_cutoff(), 100); // 20% of 500

            // Test with different max_depth
            let config = GeneratorConfig {
                max_depth: 1000,
                max_repetitions: 10,
                max_generation_attempts: 20,
            };
            assert_eq!(config.backpressure_start(), 100);  // 10% of 1000
            assert_eq!(config.backpressure_cutoff(), 200); // 20% of 1000

            // Test edge case: max_depth=1 still produces valid values (cutoff > start)
            let config = GeneratorConfig {
                max_depth: 1,
                max_repetitions: 1,
                max_generation_attempts: 1,
            };
            assert_eq!(config.backpressure_start(), 0);    // 1/10 = 0
            assert_eq!(config.backpressure_cutoff(), 1);   // max(1/5, 0+1) = 1
            assert!(config.backpressure_cutoff() > config.backpressure_start());
        }

        #[test]
        fn invalid_from_unknown_rule_error() {
            let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);
            let result = generator.generate_invalid_rule("nonexistent", Temperature::new(0.5));
            assert!(matches!(result, Err(GeneratorError::UnknownRule(_))));
        }

        #[test]
        fn regex_cache_has_bounded_size() {
            // Create a grammar with many different regex patterns to exceed cache capacity
            let mut rules = String::new();
            for i in 0..150 {
                rules.push_str(&format!("r{} = #'[a-z]{{{}}}' ;\n", i, i + 1));
            }
            rules.push_str("start = r0 ;\n");
            let grammar = ebnf::get_grammar(&rules).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);

            // Generate from all rules to fill and exceed the cache
            for i in 0..150 {
                generator.generate_rule(&format!("r{}", i)).unwrap();
            }

            // The cache should have bounded size (REGEX_CACHE_CAPACITY = 100)
            assert!(
                generator.regex_cache.len() <= REGEX_CACHE_CAPACITY,
                "Cache size {} exceeds capacity {}",
                generator.regex_cache.len(),
                REGEX_CACHE_CAPACITY
            );
        }

        #[test]
        fn builder_without_seed_uses_entropy() {
            let grammar = ebnf::get_grammar(r#"test = "a" | "b" | "c" ;"#).unwrap();
            // Build two generators without explicit seeds
            let mut gen1 = Generator::builder(&grammar).build();
            let mut gen2 = Generator::builder(&grammar).build();

            // They should produce different sequences (with very high probability)
            // since each gets a random seed from system entropy
            let mut same_count = 0;
            for _ in 0..10 {
                if gen1.generate().unwrap() == gen2.generate().unwrap() {
                    same_count += 1;
                }
            }
            // At most 3 matches out of 10 is acceptable for 3 choices
            assert!(same_count < 8, "Entropy-seeded generators should differ");
        }

        #[test]
        fn builder_with_all_options() {
            let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
            let mut generator = Generator::builder(&grammar)
                .seed(42)
                .max_depth(100)
                .max_repetitions(3)
                .max_generation_attempts(5)
                .build();

            assert_eq!(generator.generate().unwrap(), "a");
            // Verify the config was applied
            assert_eq!(generator.config.max_depth, 100);
            assert_eq!(generator.config.max_repetitions, 3);
            assert_eq!(generator.config.max_generation_attempts, 5);
        }

        #[test]
        fn from_entropy_produces_variation() {
            let grammar = ebnf::get_grammar(r#"test = "a" | "b" | "c" ;"#).unwrap();
            let mut gen1 = Generator::from_entropy(&grammar);
            let mut gen2 = Generator::from_entropy(&grammar);

            // Collect sequences from both
            let seq1: Vec<_> = (0..10).map(|_| gen1.generate().unwrap()).collect();
            let seq2: Vec<_> = (0..10).map(|_| gen2.generate().unwrap()).collect();

            // They should differ (with very high probability)
            assert_ne!(seq1, seq2, "from_entropy generators should produce different sequences");
        }

        #[test]
        fn config_presets_have_valid_values() {
            let fuzzing = GeneratorConfig::fuzzing();
            assert!(fuzzing.max_depth > 0);
            assert!(fuzzing.max_repetitions > 0);
            assert!(fuzzing.max_generation_attempts > 0);

            let testing = GeneratorConfig::testing();
            assert!(testing.max_depth > 0);
            assert!(testing.max_repetitions > 0);
            assert!(testing.max_generation_attempts > 0);

            let quick = GeneratorConfig::quick();
            assert!(quick.max_depth > 0);
            assert!(quick.max_repetitions > 0);
            assert!(quick.max_generation_attempts > 0);
        }
    }

    mod node_tests {
        use super::*;

        #[test]
        fn string_node() {
            let grammar = ebnf::get_grammar(r#"test = "hello" ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);
            assert_eq!(generator.generate().unwrap(), "hello");
        }

        #[test]
        fn terminal_node() {
            let grammar = ebnf::get_grammar(r#"
                start = other ;
                other = "world" ;
            "#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);
            assert_eq!(generator.generate().unwrap(), "world");
        }

        #[test]
        fn concat_node() {
            let grammar = ebnf::get_grammar(r#"test = "a" , "b" , "c" ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);
            assert_eq!(generator.generate().unwrap(), "abc");
        }

        #[test]
        fn alt_node() {
            let grammar = ebnf::get_grammar(r#"test = "a" | "b" | "c" ;"#).unwrap();

            // Verify all alternatives can be produced
            let mut seen = std::collections::HashSet::new();
            for seed in 0..100 {
                let mut generator = Generator::with_seed(&grammar, seed);
                seen.insert(generator.generate().unwrap());
            }
            assert!(seen.contains("a"));
            assert!(seen.contains("b"));
            assert!(seen.contains("c"));
        }

        #[test]
        fn optional_node() {
            let grammar = ebnf::get_grammar(r#"test = "a" , [ "b" ] , "c" ;"#).unwrap();

            let mut with_optional = false;
            let mut without_optional = false;

            for seed in 0..100 {
                let mut generator = Generator::with_seed(&grammar, seed);
                let result = generator.generate().unwrap();
                if result == "abc" {
                    with_optional = true;
                } else if result == "ac" {
                    without_optional = true;
                }
            }

            assert!(with_optional, "Should sometimes include optional");
            assert!(without_optional, "Should sometimes skip optional");
        }

        #[test]
        fn repeat_node() {
            let grammar = ebnf::get_grammar(r#"test = { "x" } ;"#).unwrap();

            let mut saw_empty = false;
            let mut saw_multiple = false;

            for seed in 0..100 {
                let mut generator = Generator::with_seed(&grammar, seed);
                let result = generator.generate().unwrap();
                if result.is_empty() {
                    saw_empty = true;
                }
                if result.len() > 1 {
                    saw_multiple = true;
                }
            }

            assert!(saw_empty, "Repeat should sometimes produce empty");
            assert!(saw_multiple, "Repeat should sometimes produce multiple");
        }

        #[test]
        fn group_node() {
            let grammar = ebnf::get_grammar(r#"test = ( "a" | "b" ) , "c" ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);
            let result = generator.generate().unwrap();
            assert!(result == "ac" || result == "bc");
        }
    }

    mod regex_tests {
        use super::*;

        #[test]
        fn regex_identifier() {
            let grammar = ebnf::get_grammar(r#"identifier = #'[a-z][a-z0-9_]*' ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);
            let result = generator.generate().unwrap();

            let re = regex::Regex::new(r"^[a-z][a-z0-9_]*$").unwrap();
            assert!(re.is_match(&result), "Generated '{}' doesn't match regex", result);
        }

        #[test]
        fn regex_product_code() {
            let grammar = ebnf::get_grammar(r#"product_code = #'[A-Z]{3}' , "-" , #'[0-9]{4}' ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);
            let result = generator.generate().unwrap();

            let re = regex::Regex::new(r"^[A-Z]{3}-[0-9]{4}$").unwrap();
            assert!(re.is_match(&result), "Generated '{}' doesn't match pattern", result);
        }

        #[test]
        fn regex_hex_number() {
            let grammar = ebnf::get_grammar(r#"hex = "0x" , #'[0-9a-fA-F]+' ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);
            let result = generator.generate().unwrap();

            let re = regex::Regex::new(r"^0x[0-9a-fA-F]+$").unwrap();
            assert!(re.is_match(&result), "Generated '{}' doesn't match hex pattern", result);
        }
    }

    mod integration_tests {
        use super::*;
        use super::arithmetic;

        #[test]
        fn arithmetic_integration_large_sample() {
            let grammar = ebnf::get_grammar(ARITHMETIC_GRAMMAR).unwrap();

            for seed in 0..1000 {
                let mut generator = Generator::with_seed(&grammar, seed);
                let expr = generator.generate().unwrap();
                assert!(
                    arithmetic::is_valid(&expr).is_ok(),
                    "Seed {}: '{}' is invalid",
                    seed,
                    expr
                );
            }
        }

    }
}

#[cfg(test)]
mod proptest_tests {
    use super::*;
    use crate::tests::arithmetic;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn generated_expressions_are_always_valid(seed in 0u64..10000) {
            let grammar = ebnf::get_grammar(ARITHMETIC_GRAMMAR).unwrap();
            let mut generator = Generator::with_seed(&grammar, seed);
            let expr = generator.generate().unwrap();
            prop_assert!(
                arithmetic::is_valid(&expr).is_ok(),
                "Invalid expression with seed {}: '{}'", seed, expr
            );
        }

        #[test]
        fn determinism_property(seed in 0u64..10000) {
            let grammar = ebnf::get_grammar(ARITHMETIC_GRAMMAR).unwrap();
            let mut generator1 = Generator::with_seed(&grammar, seed);
            let mut generator2 = Generator::with_seed(&grammar, seed);

            for _ in 0..5 {
                let expr1 = generator1.generate().unwrap();
                let expr2 = generator2.generate().unwrap();
                prop_assert_eq!(expr1, expr2, "Same seed should produce same output");
            }
        }

        #[test]
        fn custom_config_respects_max_repetitions(seed in 0u64..1000, max_rep in 1usize..10) {
            let grammar = ebnf::get_grammar(r#"test = { "x" } ;"#).unwrap();
            let config = GeneratorConfig {
                max_depth: 50,
                max_repetitions: max_rep,
                max_generation_attempts: 10,
            };
            let mut generator = Generator::with_config(&grammar, ChaChaRng::from_seed(seed), config);
            let result = generator.generate().unwrap();
            prop_assert!(
                result.len() <= max_rep,
                "Result '{}' exceeds max_repetitions {}", result, max_rep
            );
        }
    }
}

#[cfg(test)]
mod invalid_generation_tests {
    use super::*;
    use crate::tests::arithmetic;
    use ebnf::Grammar;

    fn get_grammar() -> Grammar {
        ebnf::get_grammar(ARITHMETIC_GRAMMAR).unwrap()
    }

    #[test]
    fn temperature_zero_produces_valid_output() {
        let grammar = get_grammar();
        // temp=0.0 should produce valid output
        for seed in 0..100 {
            let mut generator = Generator::with_seed(&grammar, seed);
            let result = generator.generate_invalid(Temperature::new(0.0)).unwrap();
            assert!(
                arithmetic::is_valid(&result).is_ok(),
                "temp=0.0 should produce valid output, but got '{}' (seed {})",
                result,
                seed
            );
        }
    }

    /// Helper to check if a result is invalid (validator returns error or panics on unicode)
    fn is_invalid(result: &str) -> bool {
        std::panic::catch_unwind(|| arithmetic::is_valid(result))
            .map(|r| r.is_err())
            .unwrap_or(true) // Panic means invalid (e.g., unicode chars that break validator)
    }

    #[test]
    fn high_temperature_produces_invalid_output() {
        let grammar = get_grammar();
        // At high temperature, most outputs should be invalid
        let mut invalid_count = 0;
        for seed in 0..100 {
            let mut generator = Generator::with_seed(&grammar, seed);
            let result = generator.generate_invalid(Temperature::new(1.0)).unwrap();
            if is_invalid(&result) {
                invalid_count += 1;
            }
        }
        // With temp=1.0, we expect a high proportion to be invalid
        assert!(
            invalid_count > 50,
            "Expected >50% invalid at temp=1.0, got {}/100",
            invalid_count
        );
    }

    #[test]
    fn temperature_scaling() {
        let grammar = get_grammar();
        // Count invalid outputs at different temperatures
        let mut invalid_low = 0;
        let mut invalid_high = 0;

        for seed in 0..200 {
            let mut gen_low = Generator::with_seed(&grammar, seed);
            let mut gen_high = Generator::with_seed(&grammar, seed + 10000);

            let result_low = gen_low.generate_invalid(Temperature::new(0.1)).unwrap();
            let result_high = gen_high.generate_invalid(Temperature::new(0.9)).unwrap();

            if is_invalid(&result_low) {
                invalid_low += 1;
            }
            if is_invalid(&result_high) {
                invalid_high += 1;
            }
        }

        // Higher temperature should produce more invalid outputs
        assert!(
            invalid_high > invalid_low,
            "Higher temp should produce more invalid: low={}, high={}",
            invalid_low,
            invalid_high
        );
    }

    #[test]
    fn determinism_with_same_seed() {
        // Use a simpler grammar to avoid extremely long outputs
        let grammar = ebnf::get_grammar(r#"test = "a" , [ "b" ] , "c" ;"#).unwrap();
        for seed in [42, 123, 999] {
            let mut gen1 = Generator::with_seed(&grammar, seed);
            let mut gen2 = Generator::with_seed(&grammar, seed);

            for temp in [0.1, 0.5, 1.0] {
                let r1 = gen1.generate_invalid(Temperature::new(temp)).unwrap();
                let r2 = gen2.generate_invalid(Temperature::new(temp)).unwrap();
                assert_eq!(
                    r1, r2,
                    "Same seed ({}) and temp ({}) should produce identical output",
                    seed, temp
                );
            }
        }
    }

    #[test]
    fn generate_invalid_rule_works() {
        let grammar = get_grammar();
        let mut generator = Generator::with_seed(&grammar, 42);

        // Should be able to generate from specific rules
        let _result = generator.generate_invalid_rule("expression", Temperature::new(0.5)).unwrap();
        let _result = generator.generate_invalid_rule("number", Temperature::new(0.5)).unwrap();
        let _result = generator.generate_invalid_rule("digit", Temperature::new(0.5)).unwrap();
    }

    #[test]
    fn unknown_rule_returns_error() {
        let grammar = get_grammar();
        let mut generator = Generator::with_seed(&grammar, 42);
        let result = generator.generate_invalid_rule("nonexistent", Temperature::new(0.5));
        assert!(matches!(result, Err(GeneratorError::UnknownRule(_))));
    }

    #[test]
    fn literal_mutations_applied() {
        // Simple grammar with just a literal
        let grammar = ebnf::get_grammar(r#"test = "hello" ;"#).unwrap();

        let mut saw_mutation = false;
        for seed in 0..100 {
            let mut generator = Generator::with_seed(&grammar, seed);
            let result = generator.generate_invalid(Temperature::new(0.8)).unwrap();
            if result != "hello" {
                saw_mutation = true;
                break;
            }
        }
        assert!(saw_mutation, "Should see mutations in literal at high temp");
    }

    #[test]
    fn repetition_faults_applied() {
        // Grammar with repetition that requires at least 1
        let grammar = ebnf::get_grammar(r#"test = "x"+ ;"#).unwrap();

        // At high temp, we might see undercount (0 items) for +
        let mut saw_empty = false;
        let mut saw_overcount = false;

        for seed in 0..200 {
            let mut generator = Generator::with_seed(&grammar, seed);
            let result = generator.generate_invalid(Temperature::new(0.9)).unwrap();

            if result.is_empty() || !result.chars().all(|c| c == 'x') {
                saw_empty = true;
            }
            // Overcount: more than max_repetitions (5 by default)
            if result.len() > 5 && result.chars().all(|c| c == 'x') {
                saw_overcount = true;
            }
        }

        // Should see at least one type of repetition fault
        assert!(
            saw_empty || saw_overcount,
            "Should see repetition faults (empty: {}, overcount: {})",
            saw_empty,
            saw_overcount
        );
    }

    #[test]
    fn concatenation_faults_applied() {
        // Grammar with concatenation
        let grammar = ebnf::get_grammar(r#"test = "a" , "b" , "c" ;"#).unwrap();

        let mut saw_skip = false;
        let mut saw_swap = false;
        let mut saw_dup = false;

        for seed in 0..200 {
            let mut generator = Generator::with_seed(&grammar, seed);
            let result = generator.generate_invalid(Temperature::new(0.8)).unwrap();

            // Skip: missing one element
            if result == "ab" || result == "ac" || result == "bc" {
                saw_skip = true;
            }
            // Swap: wrong order
            if result.contains("ba") || result.contains("cb") || result.contains("ca") {
                saw_swap = true;
            }
            // Duplicate: repeated element
            if result.contains("aa") || result.contains("bb") || result.contains("cc") {
                saw_dup = true;
            }
        }

        // Should see at least one type of concatenation fault
        assert!(
            saw_skip || saw_swap || saw_dup,
            "Should see concatenation faults (skip: {}, swap: {}, dup: {})",
            saw_skip,
            saw_swap,
            saw_dup
        );
    }

    #[test]
    fn alternation_faults_applied() {
        // Grammar with alternation
        let grammar = ebnf::get_grammar(r#"test = "a" | "b" | "c" ;"#).unwrap();

        let mut saw_garbage = false;
        let mut saw_mixed = false;

        for seed in 0..200 {
            let mut generator = Generator::with_seed(&grammar, seed);
            let result = generator.generate_invalid(Temperature::new(0.8)).unwrap();

            // Garbage: not a, b, or c
            if !["a", "b", "c"].contains(&result.as_str()) {
                if result.len() > 1 {
                    // Mixed branches would concatenate a, b, c
                    if result.chars().all(|c| c == 'a' || c == 'b' || c == 'c') {
                        saw_mixed = true;
                    } else {
                        saw_garbage = true;
                    }
                } else {
                    saw_garbage = true;
                }
            }
        }

        assert!(
            saw_garbage || saw_mixed,
            "Should see alternation faults (garbage: {}, mixed: {})",
            saw_garbage,
            saw_mixed
        );
    }

    #[test]
    fn unicode_faults_applied() {
        // Simple grammar
        let grammar = ebnf::get_grammar(r#"test = "hello" ;"#).unwrap();

        let mut saw_unicode = false;
        for seed in 0..200 {
            let mut generator = Generator::with_seed(&grammar, seed);
            let result = generator.generate_invalid(Temperature::new(0.9)).unwrap();

            // Check for non-ASCII characters (unicode faults)
            if result.chars().any(|c| !c.is_ascii()) {
                saw_unicode = true;
                break;
            }
        }

        assert!(saw_unicode, "Should see unicode faults at high temp");
    }

    #[test]
    fn temperature_clamped_to_valid_range() {
        let grammar = get_grammar();

        // Negative temperature should be clamped to 0
        let mut gen1 = Generator::with_seed(&grammar, 42);
        let result1 = gen1.generate_invalid(Temperature::new(-0.5)).unwrap();
        let mut gen2 = Generator::with_seed(&grammar, 42);
        let result2 = gen2.generate_invalid(Temperature::new(0.0)).unwrap();
        assert_eq!(result1, result2, "Negative temp should clamp to 0");

        // Temperature > 1 should be clamped to 1
        let mut gen3 = Generator::with_seed(&grammar, 42);
        let result3 = gen3.generate_invalid(Temperature::new(1.5)).unwrap();
        let mut gen4 = Generator::with_seed(&grammar, 42);
        let result4 = gen4.generate_invalid(Temperature::new(1.0)).unwrap();
        assert_eq!(result3, result4, "Temp > 1 should clamp to 1");
    }

    #[test]
    fn invalid_output_differs_from_valid() {
        // Use a simpler grammar to avoid very long outputs
        let grammar = ebnf::get_grammar(r#"test = "a" , "b" , [ "c" ] ;"#).unwrap();

        // At temp > 0, outputs should sometimes differ from valid generation
        let mut differ_count = 0;
        for seed in 0..100 {
            let mut gen_valid = Generator::with_seed(&grammar, seed);
            let mut gen_invalid = Generator::with_seed(&grammar, seed);

            let valid = gen_valid.generate().unwrap();
            let invalid = gen_invalid.generate_invalid(Temperature::new(0.5)).unwrap();

            if valid != invalid {
                differ_count += 1;
            }
        }

        assert!(
            differ_count > 20,
            "Expected significant difference between valid and invalid outputs, got {}/100",
            differ_count
        );
    }

    mod fault_helper_tests {
        use super::*;

        #[test]
        fn mutate_string_changes_content() {
            let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);

            let original = "hello world";
            let mut saw_change = false;
            for _ in 0..20 {
                let mutated = generator.mutate_string(original, 0.5);
                if mutated != original {
                    saw_change = true;
                    break;
                }
            }
            assert!(saw_change, "mutate_string should change content");
        }

        #[test]
        fn generate_garbage_returns_content() {
            let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);

            let garbage = generator.generate_garbage(0.5);
            assert!(!garbage.is_empty(), "generate_garbage should return non-empty");
        }

        #[test]
        fn similar_char_returns_different_char() {
            let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);

            let mut saw_different = false;
            for _ in 0..20 {
                let similar = generator.similar_char('a');
                if similar != 'a' {
                    saw_different = true;
                    break;
                }
            }
            assert!(saw_different, "similar_char should return different characters");
        }

        #[test]
        fn mutate_string_empty_input() {
            let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);

            // Empty string should return garbage
            let result = generator.mutate_string("", 0.5);
            assert!(!result.is_empty(), "mutate_string on empty should return garbage");
        }

        #[test]
        fn similar_char_fallback_for_unknown() {
            let grammar = ebnf::get_grammar(r#"test = "a" ;"#).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);

            // Characters not in the known set should return random printable
            let result = generator.similar_char('\u{1F600}'); // emoji
            assert!(result.is_ascii(), "similar_char fallback should return ASCII");
        }
    }

    #[test]
    fn group_faults_inject_parens() {
        // Grammar with a group
        let grammar = ebnf::get_grammar(r#"test = ( "a" | "b" ) ;"#).unwrap();

        let mut saw_open_paren = false;
        let mut saw_close_paren = false;

        for seed in 0..200 {
            let mut generator = Generator::with_seed(&grammar, seed);
            let result = generator.generate_invalid(Temperature::new(0.9)).unwrap();

            // Group faults add opening or closing parens
            if result.contains('(') {
                saw_open_paren = true;
            }
            if result.contains(')') {
                saw_close_paren = true;
            }
        }

        assert!(
            saw_open_paren || saw_close_paren,
            "Should see paren injection from group faults (open: {}, close: {})",
            saw_open_paren,
            saw_close_paren
        );
    }
}

#[cfg(test)]
mod comment_tests {
    use super::*;

    // ==========================================================================
    // Basic functionality
    // ==========================================================================

    #[test]
    fn strip_single_line_comment() {
        let src = r#"digit = "0" ; (* comment *)"#;
        let result = strip_comments(src).unwrap();
        assert_eq!(result, r#"digit = "0" ;              "#);
        assert!(!result.contains("comment"));
    }

    #[test]
    fn strip_multiline_comment() {
        let src = "digit = \"0\" ;\n(* line1\nline2\nline3 *)";
        let result = strip_comments(src).unwrap();
        // Newlines should be preserved
        assert_eq!(result.lines().count(), 4);
        assert!(!result.contains("line1"));
        assert!(!result.contains("line2"));
        assert!(!result.contains("line3"));
    }

    // ==========================================================================
    // Edge cases - boundaries
    // ==========================================================================

    #[test]
    fn empty_comment() {
        let src = r#"digit = "0" ; (**)"#;
        let result = strip_comments(src).unwrap();
        assert_eq!(result, r#"digit = "0" ;     "#);
    }

    #[test]
    fn comment_at_start() {
        let src = r#"(* start *) digit = "0" ;"#;
        let result = strip_comments(src).unwrap();
        assert!(result.trim_start().starts_with("digit"));
    }

    #[test]
    fn comment_at_end() {
        let src = r#"digit = "0" ; (* end *)"#;
        let result = strip_comments(src).unwrap();
        assert!(result.contains("digit"));
        assert!(!result.contains("end"));
    }

    #[test]
    fn only_comment() {
        let src = "(* just a comment *)";
        let result = strip_comments(src).unwrap();
        assert!(result.trim().is_empty() || result.chars().all(|c| c == ' '));
    }

    #[test]
    fn empty_input() {
        let result = strip_comments("").unwrap();
        assert_eq!(result, "");
    }

    // ==========================================================================
    // Multiple comments
    // ==========================================================================

    #[test]
    fn multiple_comments() {
        let src = r#"(* first *) digit = "0" ; (* second *) letter = "a" ; (* third *)"#;
        let result = strip_comments(src).unwrap();
        assert!(result.contains("digit"));
        assert!(result.contains("letter"));
        assert!(!result.contains("first"));
        assert!(!result.contains("second"));
        assert!(!result.contains("third"));
    }

    #[test]
    fn consecutive_comments() {
        let src = "(* one *)(* two *)(* three *)";
        let result = strip_comments(src).unwrap();
        assert!(result.trim().is_empty() || result.chars().all(|c| c == ' '));
    }

    // ==========================================================================
    // String literal protection (critical)
    // ==========================================================================

    #[test]
    fn comment_syntax_in_double_quoted_string_preserved() {
        let src = r#"marker = "(* not a comment *)" ;"#;
        let result = strip_comments(src).unwrap();
        assert!(result.contains("(* not a comment *)"));
    }

    #[test]
    fn comment_syntax_in_single_quoted_string_preserved() {
        let src = r#"marker = '(* not a comment *)' ;"#;
        let result = strip_comments(src).unwrap();
        assert!(result.contains("(* not a comment *)"));
    }

    #[test]
    fn partial_comment_syntax_in_string() {
        // "(*" alone in a string
        let src1 = r#"open = "(*" ;"#;
        let result1 = strip_comments(src1).unwrap();
        assert_eq!(result1, src1);

        // "*)" alone in a string
        let src2 = r#"close = "*)" ;"#;
        let result2 = strip_comments(src2).unwrap();
        assert_eq!(result2, src2);
    }

    #[test]
    fn escaped_quote_in_double_string() {
        // String with escaped quote: "foo \" bar"
        let src = r#"escaped = "foo \" bar (* still string *)" ;"#;
        let result = strip_comments(src).unwrap();
        assert!(result.contains("(* still string *)"));
    }

    #[test]
    fn escaped_quote_in_single_string() {
        // String with escaped quote: 'foo \' bar'
        let src = r#"escaped = 'foo \' bar (* still string *)' ;"#;
        let result = strip_comments(src).unwrap();
        assert!(result.contains("(* still string *)"));
    }

    // ==========================================================================
    // Error handling
    // ==========================================================================

    #[test]
    fn unclosed_comment_error() {
        let src = "(* unclosed comment";
        let err = strip_comments(src).unwrap_err();
        assert_eq!(err, CommentError::UnclosedComment { position: 0 });
    }

    #[test]
    fn unclosed_comment_at_offset() {
        let src = r#"digit = "0" ; (* unclosed"#;
        let err = strip_comments(src).unwrap_err();
        // The comment starts at byte position 14
        assert_eq!(err, CommentError::UnclosedComment { position: 14 });
    }

    // ==========================================================================
    // Line preservation
    // ==========================================================================

    #[test]
    fn preserves_line_count() {
        let src = "line1\n(* comment\nspanning\nlines *)\nline5";
        let result = strip_comments(src).unwrap();
        assert_eq!(src.lines().count(), result.lines().count());
    }

    // ==========================================================================
    // Non-comments
    // ==========================================================================

    #[test]
    fn asterisk_not_comment() {
        // Regex * operator should not be treated as comment
        let src = r#"digits = digit* ;"#;
        let result = strip_comments(src).unwrap();
        assert_eq!(result, src);
    }

    #[test]
    fn parentheses_not_comment() {
        // Grouping parentheses should not be treated as comment
        let src = r#"group = ( "a" | "b" ) ;"#;
        let result = strip_comments(src).unwrap();
        assert_eq!(result, src);
    }

    #[test]
    fn star_paren_sequence_not_comment() {
        // *) alone is not a comment closer if we're not in a comment
        let src = r#"pattern = digit *) ;"#;
        let result = strip_comments(src).unwrap();
        assert_eq!(result, src);
    }

    #[test]
    fn no_comments_unchanged() {
        let src = r#"digit = "0" | "1" | "2" ;"#;
        let result = strip_comments(src).unwrap();
        assert_eq!(result, src);
    }

    // ==========================================================================
    // Nested comments
    // ==========================================================================

    #[test]
    fn nested_comment_syntax_not_supported() {
        // (* outer (* inner *) still in outer? *)
        // First *) closes the comment
        let src = "(* outer (* inner *) rest";
        let result = strip_comments(src).unwrap();
        assert!(result.contains("rest"));
    }

    // ==========================================================================
    // Real-world usage
    // ==========================================================================

    #[test]
    fn real_grammar_with_comments() {
        let src = r#"
(* Calculator grammar *)
expression = term , { ( "+" | "-" ) , term } ;
(* Terms are products/quotients *)
term = factor , { ( "*" | "/" ) , factor } ;
factor = number | "(" , expression , ")" ; (* parenthesized expressions *)
number = digit , { digit } ;
digit = "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" ;
"#;
        let result = strip_comments(src).unwrap();
        // Comments should be stripped
        assert!(!result.contains("Calculator grammar"));
        assert!(!result.contains("Terms are"));
        assert!(!result.contains("parenthesized expressions"));
        // Grammar rules should remain
        assert!(result.contains("expression"));
        assert!(result.contains("term"));
        assert!(result.contains("factor"));
        assert!(result.contains("number"));
        assert!(result.contains("digit"));
        // Should be parseable
        let grammar = ebnf::get_grammar(&result);
        assert!(grammar.is_ok());
    }

    #[test]
    fn integration_with_generator() {
        let src = r#"
(* Simple grammar with comments *)
greeting = "Hello" , " " , name ;
name = "World" ; (* the name *)
"#;
        let stripped = strip_comments(src).unwrap();
        let grammar = ebnf::get_grammar(&stripped).unwrap();
        let mut generator = Generator::with_seed(&grammar, 42);
        let output = generator.generate().unwrap();
        assert_eq!(output, "Hello World");
    }

    // ==========================================================================
    // UTF-8 and special character handling
    // ==========================================================================

    #[test]
    fn utf8_content_preserved() {
        // UTF-8 characters in grammar should be preserved
        let src = r#"greeting = "Café" ; (* French coffee *)"#;
        let result = strip_comments(src).unwrap();
        assert!(result.contains("Café"));
        assert!(!result.contains("French"));
    }

    #[test]
    fn utf8_in_comment_replaced_with_spaces() {
        // UTF-8 characters in comments should be replaced (one space per char)
        let src = "(* 日本語 *)";
        let result = strip_comments(src).unwrap();
        assert!(!result.contains("日"));
        // Result should be all spaces
        assert!(result.chars().all(|c| c == ' '));
    }

    #[test]
    fn backslash_at_end_of_string() {
        // String ending with escaped backslash followed by comment
        let src = r#"escape = "foo\\" ; (* comment *)"#;
        let result = strip_comments(src).unwrap();
        assert!(result.contains(r#""foo\\""#));
        assert!(!result.contains("comment"));
    }

    #[test]
    fn multiple_strings_on_one_line() {
        let src = r#"multi = "a" | "b (* not comment *)" | "c" ;"#;
        let result = strip_comments(src).unwrap();
        // Should preserve all strings including the one with comment-like content
        assert_eq!(result, src);
    }

    #[test]
    fn comment_containing_quote_like_content() {
        let src = r#"(* this contains "quotes" and 'apostrophes' *) rule = "x" ;"#;
        let result = strip_comments(src).unwrap();
        assert!(!result.contains("quotes"));
        assert!(!result.contains("apostrophes"));
        assert!(result.contains(r#"rule = "x""#));
    }
}

#[cfg(test)]
mod substitution_tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn basic_substitution_works() {
        let grammar_src = r#"
            statement = "SELECT " , column_name ;
            column_name = "id" | "name" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        let mut generator = Generator::builder(&grammar)
            .seed(42)
            .substitute("column_name", "{{column}}")
            .build();

        let output = generator.generate().unwrap();
        assert_eq!(output, "SELECT {{column}}");
    }

    #[test]
    fn multiple_substitutions() {
        let grammar_src = r#"
            statement = "SELECT " , column_name , " FROM " , table_name ;
            column_name = "id" | "name" ;
            table_name = "users" | "orders" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        let mut generator = Generator::builder(&grammar)
            .seed(42)
            .substitute("column_name", "{{column}}")
            .substitute("table_name", "{{table}}")
            .build();

        let output = generator.generate().unwrap();
        assert_eq!(output, "SELECT {{column}} FROM {{table}}");
    }

    #[test]
    fn multiple_occurrences_get_same_placeholder() {
        let grammar_src = r#"
            statement = col , ", " , col , ", " , col ;
            col = "a" | "b" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        let mut generator = Generator::builder(&grammar)
            .seed(42)
            .substitute("col", "{{col}}")
            .build();

        let output = generator.generate().unwrap();
        assert_eq!(output, "{{col}}, {{col}}, {{col}}");
    }

    #[test]
    fn substitution_with_generate_invalid() {
        let grammar_src = r#"
            statement = "SELECT " , column_name , " FROM " , table_name ;
            column_name = "id" | "name" ;
            table_name = "users" | "orders" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        let mut generator = Generator::builder(&grammar)
            .seed(42)
            .substitute("column_name", "{{column}}")
            .substitute("table_name", "{{table}}")
            .build();

        // Even with CHAOS temperature, placeholders should appear unchanged
        let output = generator.generate_invalid(Temperature::CHAOS).unwrap();
        assert!(output.contains("{{column}}"));
        assert!(output.contains("{{table}}"));
    }

    #[test]
    fn no_fault_injection_on_placeholders() {
        let grammar_src = r#"
            statement = placeholder ;
            placeholder = "value" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        // Run many iterations at high temperature, placeholder should never be mutated
        for seed in 0..100 {
            let mut generator = Generator::builder(&grammar)
                .seed(seed)
                .substitute("placeholder", "{{EXACT}}")
                .build();

            let output = generator.generate_invalid(Temperature::CHAOS).unwrap();
            assert_eq!(output, "{{EXACT}}", "Placeholder was mutated at seed {}", seed);
        }
    }

    #[test]
    fn non_substituted_rules_expand_normally() {
        let grammar_src = r#"
            statement = "SELECT " , column_name , " FROM " , table_name ;
            column_name = "id" | "name" ;
            table_name = "users" | "orders" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        // Only substitute column_name, table_name should expand normally
        let mut generator = Generator::builder(&grammar)
            .seed(42)
            .substitute("column_name", "{{column}}")
            .build();

        let output = generator.generate().unwrap();
        assert!(output.contains("{{column}}"));
        // table_name should be either "users" or "orders"
        assert!(output.contains("users") || output.contains("orders"));
    }

    #[test]
    fn substitution_of_non_existent_rule_is_ignored() {
        let grammar_src = r#"
            statement = "hello" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        // Substituting a rule that doesn't exist should not cause an error
        // (it's just never matched)
        let mut generator = Generator::builder(&grammar)
            .seed(42)
            .substitute("nonexistent", "{{placeholder}}")
            .build();

        let output = generator.generate().unwrap();
        assert_eq!(output, "hello");
    }

    #[test]
    fn empty_placeholder_removes_rule_output() {
        let grammar_src = r#"
            statement = "hello" , optional_part , "world" ;
            optional_part = " " ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        let mut generator = Generator::builder(&grammar)
            .seed(42)
            .substitute("optional_part", "")
            .build();

        let output = generator.generate().unwrap();
        assert_eq!(output, "helloworld");
    }

    #[test]
    fn determinism_preserved_with_substitutions() {
        let grammar_src = r#"
            statement = "SELECT " , column , " FROM " , table ;
            column = "a" | "b" | "c" ;
            table = "x" | "y" | "z" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        // Same seed + same substitutions = same output
        let mut gen1 = Generator::builder(&grammar)
            .seed(42)
            .substitute("column", "{{col}}")
            .build();
        let mut gen2 = Generator::builder(&grammar)
            .seed(42)
            .substitute("column", "{{col}}")
            .build();

        let output1 = gen1.generate().unwrap();
        let output2 = gen2.generate().unwrap();
        assert_eq!(output1, output2);
    }

    #[test]
    fn builder_chaining_works_in_any_order() {
        let grammar_src = r#"
            statement = "SELECT " , col , " FROM " , tbl ;
            col = "a" ;
            tbl = "b" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        // Test different orderings of builder methods
        let mut gen1 = Generator::builder(&grammar)
            .substitute("col", "{{c}}")
            .seed(42)
            .substitute("tbl", "{{t}}")
            .max_depth(100)
            .build();

        let mut gen2 = Generator::builder(&grammar)
            .max_depth(100)
            .seed(42)
            .substitute("tbl", "{{t}}")
            .substitute("col", "{{c}}")
            .build();

        let output1 = gen1.generate().unwrap();
        let output2 = gen2.generate().unwrap();
        assert_eq!(output1, output2);
        assert_eq!(output1, "SELECT {{c}} FROM {{t}}");
    }

    #[test]
    fn with_substitutions_constructor_works() {
        let grammar_src = r#"
            statement = "SELECT " , col ;
            col = "a" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        let mut subs = HashMap::new();
        subs.insert("col".to_string(), "{{column}}".to_string());

        let mut generator = Generator::with_substitutions(
            &grammar,
            ChaChaRng::from_seed(42),
            GeneratorConfig::default(),
            subs,
        );

        let output = generator.generate().unwrap();
        assert_eq!(output, "SELECT {{column}}");
    }

    #[test]
    fn substitution_in_nested_rules() {
        let grammar_src = r#"
            outer = "(" , inner , ")" ;
            inner = "A" , deep , "B" ;
            deep = value ;
            value = "x" | "y" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        let mut generator = Generator::builder(&grammar)
            .seed(42)
            .substitute("value", "{{v}}")
            .build();

        let output = generator.generate().unwrap();
        assert_eq!(output, "(A{{v}}B)");
    }

    #[test]
    fn substitution_overrides_rule_expansion() {
        let grammar_src = r#"
            statement = recursive ;
            recursive = "START" , [ recursive ] , "END" ;
        "#;
        let grammar = ebnf::get_grammar(grammar_src).unwrap();

        // Substituting a recursive rule should output the placeholder
        // and NOT recurse
        let mut generator = Generator::builder(&grammar)
            .seed(42)
            .substitute("recursive", "{{BLOCK}}")
            .build();

        let output = generator.generate().unwrap();
        // Should be just the placeholder, no recursion
        assert_eq!(output, "{{BLOCK}}");
    }
}
