//! Valid string generation logic.

use ebnf::{Node, RegexExtKind, SymbolKind};

use super::{collect_alternatives, node_contains_terminal, Generator};
use crate::error::GeneratorError;
use crate::rng::{RngAdapter, SimpleRng};

impl<'g, R: SimpleRng> Generator<'g, R> {
    /// Internal buffer-passing generation method for better performance.
    /// When depth exceeds max_depth, returns MaxDepthExceeded error.
    /// The generate() method will retry up to max_generation_attempts times.
    #[inline]
    pub(crate) fn generate_node_into(&mut self, node: &Node, depth: usize, buf: &mut String) -> Result<(), GeneratorError> {
        if depth > self.config.max_depth {
            return Err(GeneratorError::MaxDepthExceeded {
                depth_reached: depth,
                max_depth: self.config.max_depth,
            });
        }

        match node {
            Node::String(s) => {
                buf.push_str(s);
                Ok(())
            }

            Node::Terminal(name) => {
                // Check for substitution first - output placeholder verbatim if found
                if let Some(placeholder) = self.substitutions.get(name.as_str()) {
                    buf.push_str(placeholder);
                    return Ok(());
                }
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
                    let alternatives = collect_alternatives(node);

                    // When approaching depth limit, prefer shallow alternatives (no rule references)
                    // to avoid infinite recursion. Use backpressure thresholds for consistency.
                    let prefer_shallow_threshold = self.config.backpressure_start();
                    let force_shallow_threshold = self.config.backpressure_cutoff();

                    let chosen = if depth >= force_shallow_threshold {
                        // Must use shallow alternative if available
                        let shallow: Vec<_> = alternatives.iter()
                            .filter(|n| !node_contains_terminal(n))
                            .collect();
                        if !shallow.is_empty() {
                            let idx = self.rng.random_index(shallow.len());
                            shallow[idx]
                        } else {
                            // No shallow alternatives, pick any (may truncate later)
                            let idx = self.rng.random_index(alternatives.len());
                            alternatives[idx]
                        }
                    } else if depth >= prefer_shallow_threshold {
                        // Bias toward shallow alternatives based on depth
                        let shallow: Vec<_> = alternatives.iter()
                            .filter(|n| !node_contains_terminal(n))
                            .collect();
                        if !shallow.is_empty() {
                            // Probability of choosing shallow increases with depth
                            let progress = (depth - prefer_shallow_threshold) as f64
                                / (force_shallow_threshold - prefer_shallow_threshold) as f64;
                            let use_shallow = self.rng.random_bool(0.5 + 0.5 * progress);
                            if use_shallow {
                                let idx = self.rng.random_index(shallow.len());
                                shallow[idx]
                            } else {
                                let idx = self.rng.random_index(alternatives.len());
                                alternatives[idx]
                            }
                        } else {
                            let idx = self.rng.random_index(alternatives.len());
                            alternatives[idx]
                        }
                    } else {
                        // Normal random selection
                        let idx = self.rng.random_index(alternatives.len());
                        alternatives[idx]
                    };

                    self.generate_node_into(chosen, depth + 1, buf)
                }
            },

            Node::Group(inner) => self.generate_node_into(inner, depth + 1, buf),

            Node::Optional(inner) => {
                // Compute expansion probability only when needed
                let expansion_probability = self.expansion_probability(depth);
                let threshold = (0.5 * expansion_probability * (u64::MAX as f64)) as u64;
                if expansion_probability > 0.0 && self.rng.next_u64() < threshold {
                    self.generate_node_into(inner, depth + 1, buf)
                } else {
                    Ok(())
                }
            }

            Node::Repeat(inner) => {
                let expansion_probability = self.expansion_probability(depth);
                if expansion_probability == 0.0 {
                    return Ok(());
                }
                let effective_max = ((self.config.max_repetitions as f64) * expansion_probability).ceil() as usize;
                let count = self.rng.random_index(effective_max + 1);
                for _ in 0..count {
                    self.generate_node_into(inner, depth + 1, buf)?;
                }
                Ok(())
            }

            Node::RegexExt(inner, kind) => {
                let expansion_probability = self.expansion_probability(depth);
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
                let count = min + self.rng.random_index(range);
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

    pub(crate) fn generate_from_regex_into(&mut self, pattern: &str, buf: &mut String) -> Result<(), GeneratorError> {
        use rand::Rng;
        use rand_regex::Regex;

        // Fast path: cache hit with single lookup (also updates LRU order)
        if let Some(regex) = self.regex_cache.get(pattern) {
            let mut adapter = RngAdapter(&mut self.rng);
            buf.push_str(&adapter.sample::<String, _>(regex));
            return Ok(());
        }

        // Slow path: compile, cache (with LRU eviction if full), and generate
        let compiled = Regex::compile(pattern, self.config.max_repetitions as u32)
            .map_err(|err| GeneratorError::InvalidRegex(format!("{}: {}", pattern, err)))?;
        self.regex_cache.put(pattern.to_string(), compiled);

        // SAFETY: We just inserted the pattern above, so it must exist in the cache.
        // The LRU cache only evicts the *least* recently used entry on capacity overflow,
        // not the most recently inserted one.
        let regex = self.regex_cache.get(pattern).expect("just inserted");
        let mut adapter = RngAdapter(&mut self.rng);
        buf.push_str(&adapter.sample::<String, _>(regex));
        Ok(())
    }
}
