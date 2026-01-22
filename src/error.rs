//! Error types for the ebnf-generator library.

use thiserror::Error;

/// Errors that can occur during generation.
#[derive(Error, Debug, PartialEq)]
#[non_exhaustive]
pub enum GeneratorError {
    #[error("unknown rule: {0}")]
    UnknownRule(String),
    #[error("maximum depth exceeded (reached {depth_reached}, limit {max_depth})")]
    MaxDepthExceeded {
        /// The depth at which the limit was exceeded.
        depth_reached: usize,
        /// The configured maximum depth.
        max_depth: usize,
    },
    #[error("unknown node type encountered")]
    UnknownNode,
    #[error("invalid regex pattern: {0}")]
    InvalidRegex(String),
}

/// Errors that can occur during comment stripping.
#[derive(Error, Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum CommentError {
    /// An opening `(*` was found without a matching `*)`.
    #[error("unclosed comment starting at byte position {position}")]
    UnclosedComment {
        /// The byte position where the unclosed comment starts.
        position: usize,
    },
}

/// Errors that can occur during configuration validation.
#[derive(Error, Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ConfigError {
    /// max_depth was set to zero.
    #[error("max_depth must be positive")]
    InvalidMaxDepth,
    /// max_repetitions was set to zero.
    #[error("max_repetitions must be positive")]
    InvalidMaxRepetitions,
    /// max_generation_attempts was set to zero.
    #[error("max_generation_attempts must be positive")]
    InvalidMaxGenerationAttempts,
}
