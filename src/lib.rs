use std::collections::HashMap;

use ebnf::{Expression, Grammar, Node, RegexExtKind, SymbolKind};
use rand_chacha::ChaCha8Rng;
use rand::SeedableRng;
use thiserror::Error;

/// Simple RNG trait requiring only two core operations.
pub trait SimpleRng {
    /// Get a random u64.
    fn get_random(&mut self) -> u64;

    /// Choose a random element from a slice.
    fn random_choice<'a, T>(&mut self, slice: &'a [T]) -> Option<&'a T> {
        if slice.is_empty() {
            None
        } else {
            let idx = (self.get_random() as usize) % slice.len();
            Some(&slice[idx])
        }
    }
}

/// ChaCha8-based RNG implementing SimpleRng.
pub struct ChaChaRng(ChaCha8Rng);

impl ChaChaRng {
    pub fn from_seed(seed: u64) -> Self {
        Self(ChaCha8Rng::seed_from_u64(seed))
    }
}

impl SimpleRng for ChaChaRng {
    fn get_random(&mut self) -> u64 {
        use rand::RngCore;
        self.0.next_u64()
    }
}

// Adapter for rand_regex compatibility
struct RngAdapter<'a, R: SimpleRng>(&'a mut R);

impl<R: SimpleRng> rand::RngCore for RngAdapter<'_, R> {
    fn next_u32(&mut self) -> u32 {
        self.0.get_random() as u32
    }

    fn next_u64(&mut self) -> u64 {
        self.0.get_random()
    }

    fn fill_bytes(&mut self, dest: &mut [u8]) {
        for chunk in dest.chunks_mut(8) {
            let bytes = self.0.get_random().to_le_bytes();
            chunk.copy_from_slice(&bytes[..chunk.len()]);
        }
    }

    fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), rand::Error> {
        self.fill_bytes(dest);
        Ok(())
    }
}

/// Configuration for the generator.
#[derive(Debug, Clone)]
pub struct GeneratorConfig {
    /// Maximum recursion depth to prevent infinite recursion (default: 50)
    pub max_depth: usize,
    /// Maximum number of repetitions for `{...}` repeats (default: 5)
    pub max_repetitions: usize,
}

impl Default for GeneratorConfig {
    fn default() -> Self {
        Self {
            max_depth: 500,
            max_repetitions: 5,
        }
    }
}

/// Errors that can occur during generation.
#[derive(Error, Debug, PartialEq)]
pub enum GeneratorError {
    #[error("unknown rule: {0}")]
    UnknownRule(String),
    #[error("maximum depth exceeded")]
    MaxDepthExceeded,
    #[error("unknown node type encountered")]
    UnknownNode,
    #[error("invalid regex pattern: {0}")]
    InvalidRegex(String),
}

/// A deterministic string generator from EBNF grammars.
pub struct Generator<'g, R: SimpleRng> {
    grammar: &'g Grammar,
    rules: HashMap<&'g str, &'g Expression>,
    rng: R,
    config: GeneratorConfig,
    regex_cache: HashMap<String, rand_regex::Regex>,
}

impl<'g> Generator<'g, ChaChaRng> {
    /// Create a generator with a seed (uses ChaChaRng for determinism).
    pub fn with_seed(grammar: &'g Grammar, seed: u64) -> Self {
        Self::new(grammar, ChaChaRng::from_seed(seed))
    }
}

impl<'g, R: SimpleRng> Generator<'g, R> {
    /// Create a generator with any RNG implementing SimpleRng.
    pub fn new(grammar: &'g Grammar, rng: R) -> Self {
        Self::with_config(grammar, rng, GeneratorConfig::default())
    }

    /// Create a generator with custom configuration.
    pub fn with_config(grammar: &'g Grammar, rng: R, config: GeneratorConfig) -> Self {
        let rules = grammar
            .expressions
            .iter()
            .map(|expr| (expr.lhs.as_str(), expr))
            .collect();

        Self {
            grammar,
            rules,
            rng,
            config,
            regex_cache: HashMap::new(),
        }
    }

    /// Generate a string from the first rule in the grammar.
    /// Retries up to 10 times on MaxDepthExceeded errors.
    pub fn generate(&mut self) -> Result<String, GeneratorError> {
        let first_rule = self
            .grammar
            .expressions
            .first()
            .ok_or_else(|| GeneratorError::UnknownRule("no rules in grammar".to_string()))?;

        // Retry mechanism for depth exceeded (the RNG state changes between attempts)
        let max_attempts = 10;
        for _ in 0..max_attempts {
            match self.generate_rule(&first_rule.lhs) {
                Ok(result) => return Ok(result),
                Err(GeneratorError::MaxDepthExceeded) => continue,
                Err(e) => return Err(e),
            }
        }

        Err(GeneratorError::MaxDepthExceeded)
    }

    /// Generate a string from a specific rule.
    pub fn generate_rule(&mut self, rule_name: &str) -> Result<String, GeneratorError> {
        let expr = self
            .rules
            .get(rule_name)
            .ok_or_else(|| GeneratorError::UnknownRule(rule_name.to_string()))?;
        let mut buf = String::with_capacity(256);
        self.generate_node_into(&expr.rhs, 0, &mut buf)?;
        Ok(buf)
    }

    /// Internal buffer-passing generation method for better performance.
    #[inline]
    fn generate_node_into(&mut self, node: &Node, depth: usize, buf: &mut String) -> Result<(), GeneratorError> {
        if depth > self.config.max_depth {
            return Err(GeneratorError::MaxDepthExceeded);
        }

        match node {
            Node::String(s) => {
                buf.push_str(s);
                Ok(())
            }

            Node::Terminal(name) => {
                let expr = self
                    .rules
                    .get(name.as_str())
                    .ok_or_else(|| GeneratorError::UnknownRule(name.clone()))?;
                self.generate_node_into(&expr.rhs, depth + 1, buf)
            }

            Node::Multiple(nodes) => {
                for n in nodes {
                    self.generate_node_into(n, depth + 1, buf)?;
                }
                Ok(())
            }

            Node::Symbol(left, op, right) => match op {
                SymbolKind::Concatenation => {
                    self.generate_node_into(left, depth + 1, buf)?;
                    self.generate_node_into(right, depth + 1, buf)
                }
                SymbolKind::Alternation => {
                    let count = count_alternatives(node);
                    let idx = (self.rng.get_random() as usize) % count;
                    let chosen = select_alternative(node, idx);
                    self.generate_node_into(chosen, depth + 1, buf)
                }
            },

            Node::Group(inner) => self.generate_node_into(inner, depth + 1, buf),

            Node::Optional(inner) => {
                // Compute expansion probability only when needed
                let expansion_probability = Self::expansion_probability(depth);
                let threshold = (0.5 * expansion_probability * (u64::MAX as f64)) as u64;
                if expansion_probability > 0.0 && self.rng.get_random() < threshold {
                    self.generate_node_into(inner, depth + 1, buf)
                } else {
                    Ok(())
                }
            }

            Node::Repeat(inner) => {
                let expansion_probability = Self::expansion_probability(depth);
                if expansion_probability == 0.0 {
                    return Ok(());
                }
                let effective_max = ((self.config.max_repetitions as f64) * expansion_probability).ceil() as usize;
                let count = (self.rng.get_random() as usize) % (effective_max + 1);
                for _ in 0..count {
                    self.generate_node_into(inner, depth + 1, buf)?;
                }
                Ok(())
            }

            Node::RegexExt(inner, kind) => {
                let expansion_probability = Self::expansion_probability(depth);
                if expansion_probability == 0.0 {
                    return match kind {
                        RegexExtKind::Repeat1 => self.generate_node_into(inner, depth + 1, buf),
                        _ => Ok(()),
                    };
                }
                let effective_max = ((self.config.max_repetitions as f64) * expansion_probability).ceil() as usize;
                let (min, max) = match kind {
                    RegexExtKind::Repeat0 => (0, effective_max),
                    RegexExtKind::Repeat1 => (1, effective_max.max(1)),
                    RegexExtKind::Optional => (0, if expansion_probability > 0.5 { 1 } else { 0 }),
                };
                let range = max - min + 1;
                let count = min + (self.rng.get_random() as usize) % range;
                for _ in 0..count {
                    self.generate_node_into(inner, depth + 1, buf)?;
                }
                Ok(())
            }

            Node::RegexString(pattern) => {
                self.generate_from_regex_into(pattern, buf)
            }

            Node::Unknown => Err(GeneratorError::UnknownNode),
        }
    }

    /// Compute expansion probability based on depth.
    /// Start reducing after depth 30, stop entirely after depth 80.
    #[inline]
    fn expansion_probability(depth: usize) -> f64 {
        if depth > 80 {
            0.0
        } else if depth > 30 {
            (80 - depth) as f64 / 50.0
        } else {
            1.0
        }
    }

    fn generate_from_regex_into(&mut self, pattern: &str, buf: &mut String) -> Result<(), GeneratorError> {
        use rand::Rng;
        use rand_regex::Regex;

        // Check cache first, compile and cache if not present
        if !self.regex_cache.contains_key(pattern) {
            let regex = Regex::compile(pattern, self.config.max_repetitions as u32)
                .map_err(|e| GeneratorError::InvalidRegex(format!("{}: {}", pattern, e)))?;
            self.regex_cache.insert(pattern.to_string(), regex);
        }

        let regex = self.regex_cache.get(pattern).unwrap();
        let mut adapter = RngAdapter(&mut self.rng);
        buf.push_str(&adapter.sample::<String, _>(regex));
        Ok(())
    }
}

/// Count alternatives in an alternation chain without allocating.
#[inline]
fn count_alternatives(node: &Node) -> usize {
    match node {
        Node::Symbol(left, SymbolKind::Alternation, right) => {
            count_alternatives(left) + count_alternatives(right)
        }
        _ => 1,
    }
}

/// Select the nth alternative from an alternation chain by index.
#[inline]
fn select_alternative(node: &Node, index: usize) -> &Node {
    match node {
        Node::Symbol(left, SymbolKind::Alternation, right) => {
            let left_count = count_alternatives(left);
            if index < left_count {
                select_alternative(left, index)
            } else {
                select_alternative(right, index - left_count)
            }
        }
        _ => node,
    }
}

/// Strip comments from EBNF source.
/// Supports:
/// - `(* ... *)` (ISO EBNF style, nestable)
/// - `// ...` (C-style single line)
///
/// Uses byte-based iteration for efficiency. Safe because all comment
/// delimiters are ASCII, and we copy raw byte ranges from the input.
pub fn strip_comments(input: &str) -> String {
    let mut result = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut copy_start = 0;

    while i < len {
        let b = bytes[i];

        // Check for string literals - skip to end (don't process comment markers inside)
        if b == b'"' || b == b'\'' {
            let quote = b;
            i += 1;
            while i < len && bytes[i] != quote {
                i += 1;
            }
            if i < len {
                i += 1;
            }
            continue;
        }

        // Check for (* ... *) comments (nestable)
        if i + 1 < len && b == b'(' && bytes[i + 1] == b'*' {
            // Copy everything before this comment
            result.push_str(&input[copy_start..i]);
            i += 2;
            let mut nest_level = 1;
            while i < len && nest_level > 0 {
                if i + 1 < len && bytes[i] == b'(' && bytes[i + 1] == b'*' {
                    nest_level += 1;
                    i += 2;
                } else if i + 1 < len && bytes[i] == b'*' && bytes[i + 1] == b')' {
                    nest_level -= 1;
                    i += 2;
                } else {
                    i += 1;
                }
            }
            copy_start = i;
            continue;
        }

        // Check for // comments
        if i + 1 < len && b == b'/' && bytes[i + 1] == b'/' {
            // Copy everything before this comment
            result.push_str(&input[copy_start..i]);
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            copy_start = i;
            continue;
        }

        i += 1;
    }

    // Copy remaining content
    result.push_str(&input[copy_start..]);
    result
}

/// Arithmetic expression validator using recursive descent parsing.
pub mod arithmetic {
    use thiserror::Error;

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
    }

    impl<'a> Parser<'a> {
        fn new(input: &'a str) -> Result<Self, ValidationError> {
            let mut lexer = Lexer::new(input);
            let current = lexer.next_token()?;
            Ok(Self { lexer, current })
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
                    self.advance()?;
                    self.parse_expression()?;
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

#[cfg(test)]
mod tests {
    use super::*;

    const ARITHMETIC_GRAMMAR: &str = r#"
expression = term , { ( "+" | "-" ) , term } ;
term = factor , { ( "*" | "/" ) , factor } ;
factor = [ "-" ] , atom ;
atom = number | "(" , expression , ")" ;
number = digit , { digit } ;
digit = "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" ;
"#;

    mod validator_tests {
        use crate::arithmetic::{is_valid, ValidationError};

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
    }

    mod generator_tests {
        use super::*;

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
        fn max_depth_error() {
            // Use a very simple recursive grammar that will definitely exceed depth 5
            let grammar = ebnf::get_grammar(r#"a = a ;"#).unwrap();
            let config = GeneratorConfig {
                max_depth: 5,
                max_repetitions: 5,
            };
            let mut generator = Generator::with_config(&grammar, ChaChaRng::from_seed(42), config);
            let result = generator.generate();
            assert!(matches!(result, Err(GeneratorError::MaxDepthExceeded)));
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

    mod preprocessor_tests {
        use super::*;

        //TODO also test multi-line comments (I think they're supported in EBNF?)
        #[test]
        fn strip_iso_comments() {
            let input = "(* comment *)rule = \"a\" ;";
            assert_eq!(strip_comments(input), "rule = \"a\" ;");
        }

        #[test]
        fn strip_nested_iso_comments() {
            let input = "(* outer (* inner *) outer *)rule = \"a\" ;";
            assert_eq!(strip_comments(input), "rule = \"a\" ;");
        }

        #[test]
        fn strip_c_style_comments() {
            let input = "// comment\nrule = \"a\" ;";
            assert_eq!(strip_comments(input), "\nrule = \"a\" ;");
        }

        #[test]
        fn preserve_strings() {
            let input = r#"rule = "(* not a comment *)" ;"#;
            assert_eq!(strip_comments(input), r#"rule = "(* not a comment *)" ;"#);
        }

        #[test]
        fn preserve_strings_with_slashes() {
            let input = r#"rule = "// not a comment" ;"#;
            assert_eq!(strip_comments(input), r#"rule = "// not a comment" ;"#);
        }

        #[test]
        fn mixed_comments() {
            let input = "(* block *)\nrule = \"a\" ; // line comment\n";
            assert_eq!(strip_comments(input), "\nrule = \"a\" ; \n");
        }
    }

    mod integration_tests {
        use super::*;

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

        #[test]
        fn grammar_with_comments() {
            let grammar_with_comments = r#"
(* This is an arithmetic expression grammar *)
expression = term , { ( "+" | "-" ) , term } ;  // main entry point
term = factor , { ( "*" | "/" ) , factor } ;
(* factor handles unary minus *)
factor = [ "-" ] , atom ;
atom = number | "(" , expression , ")" ;
number = digit , { digit } ;
digit = "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" ;
"#;
            let stripped = strip_comments(grammar_with_comments);
            let grammar = ebnf::get_grammar(&stripped).unwrap();
            let mut generator = Generator::with_seed(&grammar, 42);
            let expr = generator.generate().unwrap();
            assert!(arithmetic::is_valid(&expr).is_ok());
        }
    }
}

#[cfg(test)]
mod proptest_tests {
    use super::*;
    use proptest::prelude::*;

    const ARITHMETIC_GRAMMAR: &str = r#"
expression = term , { ( "+" | "-" ) , term } ;
term = factor , { ( "*" | "/" ) , factor } ;
factor = [ "-" ] , atom ;
atom = number | "(" , expression , ")" ;
number = digit , { digit } ;
digit = "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" ;
"#;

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
