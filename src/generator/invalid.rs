//! Invalid string generation logic with fault injection.

use ebnf::{Node, RegexExtKind, SymbolKind};

use super::{collect_alternatives, node_contains_terminal, Generator};
use crate::error::GeneratorError;
use crate::rng::SimpleRng;

// =============================================================================
// Fault Injection Constants
// =============================================================================

/// Base probability for injecting faults in string literals (15%).
const FAULT_PROB_LITERAL: f64 = 0.15;

/// Base probability for injecting faults in terminal references (5%).
/// Kept low because terminal faults can cause cascading chaos.
const FAULT_PROB_TERMINAL: f64 = 0.05;

/// Base probability for injecting faults in concatenation nodes (20%).
const FAULT_PROB_CONCATENATION: f64 = 0.20;

/// Base probability for injecting faults in alternation nodes (10%).
/// Kept lower because alternation faults are often too destructive.
const FAULT_PROB_ALTERNATION: f64 = 0.10;

/// Base probability for injecting faults in group nodes (15%).
const FAULT_PROB_GROUP: f64 = 0.15;

/// Base probability for injecting faults in optional nodes (10%).
const FAULT_PROB_OPTIONAL: f64 = 0.10;

/// Base probability for injecting faults in repeat nodes (25%).
/// Higher because repetition bugs are valuable for parser testing.
const FAULT_PROB_REPEAT: f64 = 0.25;

/// Base probability for injecting faults in regex extension nodes (25%).
const FAULT_PROB_REGEX_EXT: f64 = 0.25;

/// Base probability for injecting faults in regex string nodes (15%).
const FAULT_PROB_REGEX_STRING: f64 = 0.15;

/// Depth at which fault injection probability starts decreasing.
const FAULT_DEPTH_REDUCE_START: usize = 10;

/// Depth at which fault injection stops entirely to prevent stack overflow.
const FAULT_DEPTH_CUTOFF: usize = 25;

/// Depth at which invalid generation falls back to valid generation.
const INVALID_GEN_FALLBACK_DEPTH: usize = 30;

/// Maximum depth for terminal fault injection (shallow only to avoid infinite recursion).
const TERMINAL_FAULT_MAX_DEPTH: usize = 20;

impl<'g, R: SimpleRng> Generator<'g, R> {
    /// Check if a fault should be injected at this decision point.
    /// Fault probability is reduced at higher depths to prevent stack overflow.
    #[inline]
    fn should_inject_fault(&mut self, temperature: f64, base_prob: f64, depth: usize) -> bool {
        if temperature == 0.0 || depth > FAULT_DEPTH_CUTOFF {
            return false;
        }
        // Reduce fault injection probability after FAULT_DEPTH_REDUCE_START
        let depth_factor = if depth > FAULT_DEPTH_REDUCE_START {
            ((FAULT_DEPTH_CUTOFF - depth) as f64) / (FAULT_DEPTH_CUTOFF - FAULT_DEPTH_REDUCE_START) as f64
        } else {
            1.0
        };
        if depth_factor <= 0.0 {
            return false;
        }
        self.rng.random_bool(temperature * base_prob * depth_factor)
    }

    /// Get a severity value (0.0 to temperature) for fault intensity.
    #[inline]
    fn fault_severity(&mut self, temperature: f64) -> f64 {
        let roll = self.rng.next_u64() as f64 / u64::MAX as f64;
        roll * temperature
    }

    /// Mutate a string with various character-level faults.
    pub(crate) fn mutate_string(&mut self, s: &str, severity: f64) -> String {
        if s.is_empty() {
            return self.generate_garbage(severity);
        }

        let chars: Vec<char> = s.chars().collect();
        let mut result: Vec<char> = Vec::with_capacity(chars.len() + 4);

        // Fault type selection based on severity
        let fault_roll = self.rng.next_u64() as f64 / u64::MAX as f64;

        if fault_roll < 0.3 {
            // Deletion: remove some characters
            let delete_count = ((chars.len() as f64 * severity).ceil() as usize).max(1).min(chars.len());
            let start_idx = if chars.len() > delete_count {
                self.rng.random_index(chars.len() - delete_count + 1)
            } else {
                0
            };
            for (i, &c) in chars.iter().enumerate() {
                if i < start_idx || i >= start_idx + delete_count {
                    result.push(c);
                }
            }
        } else if fault_roll < 0.6 {
            // Insertion: add random characters
            let insert_count = ((4.0 * severity).ceil() as usize).max(1);
            let insert_pos = self.rng.random_index(chars.len() + 1);
            for (i, &c) in chars.iter().enumerate() {
                if i == insert_pos {
                    for _ in 0..insert_count {
                        result.push(self.random_printable_char());
                    }
                }
                result.push(c);
            }
            if insert_pos == chars.len() {
                for _ in 0..insert_count {
                    result.push(self.random_printable_char());
                }
            }
        } else {
            // Mutation: change some characters
            let mutate_count = ((chars.len() as f64 * severity).ceil() as usize).max(1);
            let mut mutated = 0;
            for &c in &chars {
                if mutated < mutate_count && self.rng.next_u64() % 3 == 0 {
                    result.push(self.similar_char(c));
                    mutated += 1;
                } else {
                    result.push(c);
                }
            }
            // Ensure at least one mutation
            if mutated == 0 && !result.is_empty() {
                let idx = self.rng.random_index(result.len());
                result[idx] = self.similar_char(result[idx]);
            }
        }

        result.into_iter().collect()
    }

    /// Generate garbage characters into a buffer.
    #[inline]
    fn generate_garbage_into(&mut self, severity: f64, buf: &mut String) {
        let len = ((10.0 * severity).ceil() as usize).max(1);
        for _ in 0..len {
            buf.push(self.random_printable_char());
        }
    }

    /// Generate garbage characters.
    pub(crate) fn generate_garbage(&mut self, severity: f64) -> String {
        let mut result = String::new();
        self.generate_garbage_into(severity, &mut result);
        result
    }

    /// Get a random printable ASCII character.
    #[inline]
    fn random_printable_char(&mut self) -> char {
        const PRINTABLE: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz!@#$%^&*()-_=+[]{}|;:',.<>?/~`";
        PRINTABLE[self.rng.random_index(PRINTABLE.len())] as char
    }

    /// Get a similar character (for typo-like mutations).
    pub(crate) fn similar_char(&mut self, c: char) -> char {
        // Common typo substitutions
        let similar = match c {
            'a' => ['s', 'q', 'z', 'A'],
            'b' => ['v', 'n', 'g', 'B'],
            'c' => ['x', 'v', 'd', 'C'],
            'd' => ['s', 'f', 'e', 'D'],
            'e' => ['w', 'r', 'd', 'E'],
            'f' => ['d', 'g', 'r', 'F'],
            'g' => ['f', 'h', 't', 'G'],
            'h' => ['g', 'j', 'y', 'H'],
            'i' => ['u', 'o', 'k', 'I'],
            'j' => ['h', 'k', 'u', 'J'],
            'k' => ['j', 'l', 'i', 'K'],
            'l' => ['k', ';', 'o', 'L'],
            'm' => ['n', ',', 'j', 'M'],
            'n' => ['b', 'm', 'h', 'N'],
            'o' => ['i', 'p', 'l', 'O'],
            'p' => ['o', '[', ';', 'P'],
            'q' => ['w', 'a', '1', 'Q'],
            'r' => ['e', 't', 'f', 'R'],
            's' => ['a', 'd', 'w', 'S'],
            't' => ['r', 'y', 'g', 'T'],
            'u' => ['y', 'i', 'j', 'U'],
            'v' => ['c', 'b', 'f', 'V'],
            'w' => ['q', 'e', 's', 'W'],
            'x' => ['z', 'c', 's', 'X'],
            'y' => ['t', 'u', 'h', 'Y'],
            'z' => ['a', 'x', 's', 'Z'],
            '0' => ['9', '1', 'o', 'O'],
            '1' => ['2', '0', 'l', 'I'],
            '2' => ['1', '3', 'w', '@'],
            '3' => ['2', '4', 'e', '#'],
            '4' => ['3', '5', 'r', '$'],
            '5' => ['4', '6', 't', '%'],
            '6' => ['5', '7', 'y', '^'],
            '7' => ['6', '8', 'u', '&'],
            '8' => ['7', '9', 'i', '*'],
            '9' => ['8', '0', 'o', '('],
            '+' => ['-', '=', '*', '1'],
            '-' => ['+', '_', '=', '0'],
            '*' => ['/', '+', '8', 'x'],
            '/' => ['*', '\\', '?', '.'],
            '(' => [')', '[', '{', '9'],
            ')' => ['(', ']', '}', '0'],
            _ => return self.random_printable_char(),
        };
        similar[self.rng.random_index(similar.len())]
    }

    /// Inject unicode faults into a string.
    fn inject_unicode_fault(&mut self, s: &str, severity: f64) -> String {
        let chars: Vec<char> = s.chars().collect();
        let mut result = String::with_capacity(s.len() + 8);

        let fault_type = self.rng.random_index(3);

        match fault_type {
            0 => {
                // Zero-width character injection
                let zwchars = ['\u{200B}', '\u{200C}', '\u{200D}', '\u{FEFF}', '\u{00AD}'];
                let inject_count = ((chars.len() as f64 * severity).ceil() as usize).max(1);
                let mut injected = 0;
                for &c in &chars {
                    result.push(c);
                    if injected < inject_count && self.rng.next_u64() % 3 == 0 {
                        let zwc = zwchars[self.rng.random_index(zwchars.len())];
                        result.push(zwc);
                        injected += 1;
                    }
                }
            }
            1 => {
                // Homoglyph substitution (Cyrillic look-alikes)
                for &c in &chars {
                    let homoglyph = match c {
                        'a' => '\u{0430}', // Cyrillic а
                        'c' => '\u{0441}', // Cyrillic с
                        'e' => '\u{0435}', // Cyrillic е
                        'o' => '\u{043E}', // Cyrillic о
                        'p' => '\u{0440}', // Cyrillic р
                        'x' => '\u{0445}', // Cyrillic х
                        'y' => '\u{0443}', // Cyrillic у
                        'A' => '\u{0410}', // Cyrillic А
                        'B' => '\u{0412}', // Cyrillic В
                        'C' => '\u{0421}', // Cyrillic С
                        'E' => '\u{0415}', // Cyrillic Е
                        'H' => '\u{041D}', // Cyrillic Н
                        'K' => '\u{041A}', // Cyrillic К
                        'M' => '\u{041C}', // Cyrillic М
                        'O' => '\u{041E}', // Cyrillic О
                        'P' => '\u{0420}', // Cyrillic Р
                        'T' => '\u{0422}', // Cyrillic Т
                        'X' => '\u{0425}', // Cyrillic Х
                        _ => c,
                    };
                    if homoglyph != c && self.rng.random_bool(severity) {
                        result.push(homoglyph);
                    } else {
                        result.push(c);
                    }
                }
            }
            _ => {
                // Unusual whitespace injection
                let ws_chars = ['\t', '\u{00A0}', '\u{2003}', '\u{2009}'];
                let inject_count = ((chars.len() as f64 * severity / 2.0).ceil() as usize).max(1);
                let mut injected = 0;
                for &c in &chars {
                    result.push(c);
                    if injected < inject_count && self.rng.next_u64() % 4 == 0 {
                        let ws = ws_chars[self.rng.random_index(ws_chars.len())];
                        result.push(ws);
                        injected += 1;
                    }
                }
            }
        }

        result
    }

    /// Generate invalid content from a node with fault injection.
    pub(crate) fn generate_invalid_node_into(
        &mut self,
        node: &Node,
        depth: usize,
        temperature: f64,
        buf: &mut String,
    ) -> Result<(), GeneratorError> {
        // Soft depth limit: truncate instead of failing
        if depth > self.config.max_depth {
            return Ok(());
        }

        // After INVALID_GEN_FALLBACK_DEPTH, fall back to valid generation to prevent
        // stack overflow from compounding faults in recursive grammars
        if depth > INVALID_GEN_FALLBACK_DEPTH {
            return self.generate_node_into(node, depth, buf);
        }

        match node {
            Node::String(s) => {
                if self.should_inject_fault(temperature, FAULT_PROB_LITERAL, depth) {
                    let severity = self.fault_severity(temperature);
                    let fault_type = self.rng.random_index(10);
                    match fault_type {
                        0..=3 => {
                            // Mutation (40%)
                            buf.push_str(&self.mutate_string(s, severity));
                        }
                        4..=5 => {
                            // Unicode fault (20%)
                            buf.push_str(&self.inject_unicode_fault(s, severity));
                        }
                        6..=7 => {
                            // Intra-literal whitespace (20%)
                            let chars: Vec<char> = s.chars().collect();
                            for (i, &c) in chars.iter().enumerate() {
                                buf.push(c);
                                if i < chars.len() - 1 && self.rng.next_u64() % 3 == 0 {
                                    buf.push(' ');
                                }
                            }
                        }
                        8 => {
                            // Empty string (10%)
                            // Don't push anything
                        }
                        _ => {
                            // Garbage replacement (10%)
                            self.generate_garbage_into(severity, buf);
                        }
                    }
                } else {
                    buf.push_str(s);
                }
                Ok(())
            }

            Node::Terminal(name) => {
                // Substitutions are never faulted - user wants exact placeholder
                if let Some(placeholder) = self.substitutions.get(name.as_str()) {
                    buf.push_str(placeholder);
                    return Ok(());
                }
                // Only inject at shallow depth to avoid stack overflow from wrong rule substitution
                if self.should_inject_fault(temperature, FAULT_PROB_TERMINAL, depth) && temperature > 0.5 && depth < TERMINAL_FAULT_MAX_DEPTH {
                    let severity = self.fault_severity(temperature);
                    let fault_type = self.rng.random_index(10);
                    match fault_type {
                        0..=2 => {
                            // Wrong rule substitution (30% of faults, high temp only, shallow depth)
                            // Use valid generation to avoid infinite recursion
                            let rule_count = self.rules.len();
                            if rule_count > 1 {
                                // Select a random rule that isn't the current one
                                let skip_count = self.rng.random_index(rule_count - 1);
                                let other = self.rules.keys()
                                    .filter(|&&r| r != name.as_str())
                                    .nth(skip_count);
                                if let Some(&other_name) = other {
                                    // SAFETY: `other_name` comes from iterating `self.rules.keys()` with a filter,
                                    // so it must be a valid key in `self.rules`. The unwrap cannot fail.
                                    let expr = self.rules.get(other_name).unwrap();
                                    // Use valid generation for substituted rule to prevent recursion issues
                                    return self.generate_node_into(&expr.rhs, depth + 1, buf);
                                }
                            }
                            // Fallback: generate normally
                            let expr = self.rules.get(name.as_str())
                                .ok_or_else(|| GeneratorError::UnknownRule(name.clone()))?;
                            self.generate_invalid_node_into(&expr.rhs, depth + 1, temperature, buf)
                        }
                        3..=5 => {
                            // Empty (30% of faults)
                            Ok(())
                        }
                        _ => {
                            // Garbage (40% of faults)
                            self.generate_garbage_into(severity, buf);
                            Ok(())
                        }
                    }
                } else {
                    let expr = self.rules.get(name.as_str())
                        .ok_or_else(|| GeneratorError::UnknownRule(name.clone()))?;
                    self.generate_invalid_node_into(&expr.rhs, depth + 1, temperature, buf)
                }
            }

            Node::Multiple(nodes) => {
                if self.should_inject_fault(temperature, FAULT_PROB_CONCATENATION, depth) && nodes.len() > 1 {
                    let severity = self.fault_severity(temperature);
                    let fault_type = self.rng.random_index(10);
                    match fault_type {
                        0..=3 => {
                            // Skip element (40%)
                            let skip_idx = self.rng.random_index(nodes.len());
                            for (i, n) in nodes.iter().enumerate() {
                                if i != skip_idx {
                                    self.generate_invalid_node_into(n, depth + 1, temperature, buf)?;
                                }
                            }
                        }
                        4..=5 => {
                            // Duplicate element (20%)
                            let dup_idx = self.rng.random_index(nodes.len());
                            for (i, n) in nodes.iter().enumerate() {
                                self.generate_invalid_node_into(n, depth + 1, temperature, buf)?;
                                if i == dup_idx {
                                    self.generate_invalid_node_into(n, depth + 1, temperature, buf)?;
                                }
                            }
                        }
                        6..=7 => {
                            // Swap adjacent (20%)
                            let mut order: Vec<usize> = (0..nodes.len()).collect();
                            if nodes.len() >= 2 {
                                let swap_idx = self.rng.random_index(nodes.len() - 1);
                                order.swap(swap_idx, swap_idx + 1);
                            }
                            for &i in &order {
                                self.generate_invalid_node_into(&nodes[i], depth + 1, temperature, buf)?;
                            }
                        }
                        _ => {
                            // Early termination (20%)
                            let stop_at = ((nodes.len() as f64 * (1.0 - severity)).ceil() as usize).max(1);
                            for n in nodes.iter().take(stop_at) {
                                self.generate_invalid_node_into(n, depth + 1, temperature, buf)?;
                            }
                        }
                    }
                    Ok(())
                } else {
                    for n in nodes {
                        self.generate_invalid_node_into(n, depth + 1, temperature, buf)?;
                    }
                    Ok(())
                }
            }

            Node::Symbol(left, op, right) => match op {
                SymbolKind::Concatenation => {
                    if self.should_inject_fault(temperature, FAULT_PROB_CONCATENATION, depth) {
                        let fault_type = self.rng.random_index(10);
                        match fault_type {
                            0..=3 => {
                                // Skip one side (40%)
                                if self.rng.next_u64() % 2 == 0 {
                                    self.generate_invalid_node_into(left, depth + 1, temperature, buf)
                                } else {
                                    self.generate_invalid_node_into(right, depth + 1, temperature, buf)
                                }
                            }
                            4..=5 => {
                                // Swap order (20%)
                                self.generate_invalid_node_into(right, depth + 1, temperature, buf)?;
                                self.generate_invalid_node_into(left, depth + 1, temperature, buf)
                            }
                            6..=7 => {
                                // Duplicate one side (20%)
                                self.generate_invalid_node_into(left, depth + 1, temperature, buf)?;
                                self.generate_invalid_node_into(left, depth + 1, temperature, buf)?;
                                self.generate_invalid_node_into(right, depth + 1, temperature, buf)
                            }
                            _ => {
                                // Normal with children faulting (20%)
                                self.generate_invalid_node_into(left, depth + 1, temperature, buf)?;
                                self.generate_invalid_node_into(right, depth + 1, temperature, buf)
                            }
                        }
                    } else {
                        self.generate_invalid_node_into(left, depth + 1, temperature, buf)?;
                        self.generate_invalid_node_into(right, depth + 1, temperature, buf)
                    }
                }
                SymbolKind::Alternation => {
                    let alternatives = collect_alternatives(node);

                    // Choose alternative with shallow preference at depth
                    let prefer_shallow_threshold = self.config.max_depth / 2;
                    let force_shallow_threshold = self.config.max_depth * 4 / 5;

                    let choose_idx = |rng: &mut R, alts: &[&Node], depth: usize| -> usize {
                        if depth >= force_shallow_threshold {
                            let shallow_indices: Vec<_> = alts.iter().enumerate()
                                .filter(|(_, n)| !node_contains_terminal(n))
                                .map(|(i, _)| i)
                                .collect();
                            if !shallow_indices.is_empty() {
                                return shallow_indices[rng.random_index(shallow_indices.len())];
                            }
                        } else if depth >= prefer_shallow_threshold {
                            let shallow_indices: Vec<_> = alts.iter().enumerate()
                                .filter(|(_, n)| !node_contains_terminal(n))
                                .map(|(i, _)| i)
                                .collect();
                            if !shallow_indices.is_empty() {
                                let progress = (depth - prefer_shallow_threshold) as f64
                                    / (force_shallow_threshold - prefer_shallow_threshold) as f64;
                                let use_shallow = rng.random_bool(0.5 + 0.5 * progress);
                                if use_shallow {
                                    return shallow_indices[rng.random_index(shallow_indices.len())];
                                }
                            }
                        }
                        rng.random_index(alts.len())
                    };

                    if self.should_inject_fault(temperature, FAULT_PROB_ALTERNATION, depth) {
                        let severity = self.fault_severity(temperature);
                        let fault_type = self.rng.random_index(10);
                        match fault_type {
                            0..=4 => {
                                // Invalid branch (garbage) (50%)
                                self.generate_garbage_into(severity, buf);
                                Ok(())
                            }
                            5..=7 => {
                                // Mixed branches (concatenate outputs from multiple branches) (30%)
                                let idx1 = choose_idx(&mut self.rng, &alternatives, depth);
                                let idx2 = choose_idx(&mut self.rng, &alternatives, depth);
                                self.generate_invalid_node_into(alternatives[idx1], depth + 1, temperature, buf)?;
                                self.generate_invalid_node_into(alternatives[idx2], depth + 1, temperature, buf)
                            }
                            _ => {
                                // Normal selection with child faulting (20%)
                                let idx = choose_idx(&mut self.rng, &alternatives, depth);
                                self.generate_invalid_node_into(alternatives[idx], depth + 1, temperature, buf)
                            }
                        }
                    } else {
                        let idx = choose_idx(&mut self.rng, &alternatives, depth);
                        self.generate_invalid_node_into(alternatives[idx], depth + 1, temperature, buf)
                    }
                }
            },

            Node::Group(inner) => {
                if self.should_inject_fault(temperature, FAULT_PROB_GROUP, depth) {
                    let fault_type = self.rng.random_index(10);
                    match fault_type {
                        0..=3 => {
                            // Incomplete recursion simulation (missing close) - add opening marker (40%)
                            buf.push('(');
                            self.generate_invalid_node_into(inner, depth + 1, temperature, buf)
                        }
                        4..=5 => {
                            // Extra closing (20%)
                            self.generate_invalid_node_into(inner, depth + 1, temperature, buf)?;
                            buf.push(')');
                            Ok(())
                        }
                        _ => {
                            // Normal with child faulting (40%)
                            self.generate_invalid_node_into(inner, depth + 1, temperature, buf)
                        }
                    }
                } else {
                    self.generate_invalid_node_into(inner, depth + 1, temperature, buf)
                }
            }

            Node::Optional(inner) => {
                // Skip is valid, so we focus on duplication
                if self.should_inject_fault(temperature, FAULT_PROB_OPTIONAL, depth) {
                    // Duplicate content (make optional appear multiple times)
                    let dup_count = 1 + self.rng.random_index(3);
                    for _ in 0..dup_count {
                        self.generate_invalid_node_into(inner, depth + 1, temperature, buf)?;
                    }
                    Ok(())
                } else {
                    let expansion_probability = self.expansion_probability(depth);
                    let threshold = (0.5 * expansion_probability * (u64::MAX as f64)) as u64;
                    if expansion_probability > 0.0 && self.rng.next_u64() < threshold {
                        self.generate_invalid_node_into(inner, depth + 1, temperature, buf)
                    } else {
                        Ok(())
                    }
                }
            }

            Node::Repeat(inner) => {
                // Repetition bugs are valuable for parser testing
                if self.should_inject_fault(temperature, FAULT_PROB_REPEAT, depth) {
                    let fault_type = self.rng.random_index(10);
                    match fault_type {
                        0..=4 => {
                            // Overcount: generate 2x max_repetitions (50%)
                            let count = self.config.max_repetitions + 2;
                            for _ in 0..count {
                                self.generate_invalid_node_into(inner, depth + 1, temperature, buf)?;
                            }
                            Ok(())
                        }
                        _ => {
                            // Normal behavior with child faulting (50%)
                            let expansion_probability = self.expansion_probability(depth);
                            let effective_max = ((self.config.max_repetitions as f64) * expansion_probability).ceil() as usize;
                            let count = self.rng.random_index(effective_max + 1);
                            for _ in 0..count {
                                self.generate_invalid_node_into(inner, depth + 1, temperature, buf)?;
                            }
                            Ok(())
                        }
                    }
                } else {
                    let expansion_probability = self.expansion_probability(depth);
                    if expansion_probability == 0.0 {
                        return Ok(());
                    }
                    let effective_max = ((self.config.max_repetitions as f64) * expansion_probability).ceil() as usize;
                    let count = self.rng.random_index(effective_max + 1);
                    for _ in 0..count {
                        self.generate_invalid_node_into(inner, depth + 1, temperature, buf)?;
                    }
                    Ok(())
                }
            }

            Node::RegexExt(inner, kind) => {
                if self.should_inject_fault(temperature, FAULT_PROB_REGEX_EXT, depth) {
                    let fault_type = self.rng.random_index(10);
                    match fault_type {
                        0..=2 => {
                            // Undercount (30%): for + generate 0, for others go below min
                            match kind {
                                RegexExtKind::Repeat1 => {
                                    // Generate 0 items for + (which requires 1+)
                                    Ok(())
                                }
                                _ => {
                                    // Normal for optional/repeat0
                                    self.generate_invalid_node_into(inner, depth + 1, temperature, buf)
                                }
                            }
                        }
                        3..=5 => {
                            // Overcount (30%): 2x max
                            let count = self.config.max_repetitions + 2;
                            for _ in 0..count {
                                self.generate_invalid_node_into(inner, depth + 1, temperature, buf)?;
                            }
                            Ok(())
                        }
                        6..=7 => {
                            // Off-by-one bounds (20%)
                            let expansion_probability = self.expansion_probability(depth);
                            let effective_max = ((self.config.max_repetitions as f64) * expansion_probability).ceil() as usize;
                            let (min, max) = match kind {
                                RegexExtKind::Repeat0 => (0, effective_max),
                                RegexExtKind::Repeat1 => (1, effective_max.max(1)),
                                RegexExtKind::Optional => (0, 1),
                            };
                            // Off by one: either min-1 (if min > 0) or max+1
                            let count = if min > 0 && self.rng.next_u64() % 2 == 0 {
                                min - 1
                            } else {
                                max + 1
                            };
                            for _ in 0..count {
                                self.generate_invalid_node_into(inner, depth + 1, temperature, buf)?;
                            }
                            Ok(())
                        }
                        _ => {
                            // Normal with child faulting (20%)
                            let expansion_probability = self.expansion_probability(depth);
                            let effective_max = ((self.config.max_repetitions as f64) * expansion_probability).ceil() as usize;
                            let (min, max) = match kind {
                                RegexExtKind::Repeat0 => (0, effective_max),
                                RegexExtKind::Repeat1 => (1, effective_max.max(1)),
                                RegexExtKind::Optional => (0, if expansion_probability > 0.5 { 1 } else { 0 }),
                            };
                            let range = max - min + 1;
                            let count = min + self.rng.random_index(range);
                            for _ in 0..count {
                                self.generate_invalid_node_into(inner, depth + 1, temperature, buf)?;
                            }
                            Ok(())
                        }
                    }
                } else {
                    let expansion_probability = self.expansion_probability(depth);
                    if expansion_probability == 0.0 {
                        return match kind {
                            RegexExtKind::Repeat1 => self.generate_invalid_node_into(inner, depth + 1, temperature, buf),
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
                    let count = min + self.rng.random_index(range);
                    for _ in 0..count {
                        self.generate_invalid_node_into(inner, depth + 1, temperature, buf)?;
                    }
                    Ok(())
                }
            }

            Node::RegexString(pattern) => {
                if self.should_inject_fault(temperature, FAULT_PROB_REGEX_STRING, depth) {
                    let severity = self.fault_severity(temperature);
                    // Generate valid regex output, then mutate it
                    let mut temp_buf = String::new();
                    self.generate_from_regex_into(pattern, &mut temp_buf)?;

                    let fault_type = self.rng.random_index(10);
                    match fault_type {
                        0..=4 => {
                            // Mutate output (50%)
                            buf.push_str(&self.mutate_string(&temp_buf, severity));
                        }
                        5..=6 => {
                            // Truncate (20%)
                            let truncate_at = if temp_buf.is_empty() {
                                0
                            } else {
                                let chars: Vec<char> = temp_buf.chars().collect();
                                let keep = ((chars.len() as f64 * (1.0 - severity)).ceil() as usize).max(1);
                                chars.iter().take(keep).collect::<String>().len()
                            };
                            buf.push_str(&temp_buf[..truncate_at]);
                        }
                        7..=8 => {
                            // Inject chars (20%)
                            let chars: Vec<char> = temp_buf.chars().collect();
                            let inject_pos = if chars.is_empty() { 0 } else { self.rng.random_index(chars.len()) };
                            for (i, c) in chars.iter().enumerate() {
                                if i == inject_pos {
                                    buf.push(self.random_printable_char());
                                }
                                buf.push(*c);
                            }
                        }
                        _ => {
                            // Unicode fault (10%)
                            buf.push_str(&self.inject_unicode_fault(&temp_buf, severity));
                        }
                    }
                    Ok(())
                } else {
                    self.generate_from_regex_into(pattern, buf)
                }
            }

            Node::Unknown => Err(GeneratorError::UnknownNode),
        }
    }
}
