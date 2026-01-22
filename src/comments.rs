//! Comment stripping utilities for EBNF grammars.

use crate::error::CommentError;

/// Strip `(* ... *)` style comments from an EBNF grammar source.
///
/// This function preprocesses EBNF source by removing comments while preserving
/// line numbers (newlines within comments are kept as whitespace). Comments
/// inside string literals (`"..."` or `'...'`) are not treated as comments.
///
/// # Syntax
/// - Comments start with `(*` and end with `*)`
/// - Nested comments are not supported (the first `*)` closes the comment)
/// - Escape sequences (`\"`, `\'`) inside strings are handled correctly
///
/// # Errors
/// Returns [`CommentError::UnclosedComment`] if an opening `(*` has no matching `*)`.
///
/// # Examples
/// ```rust
/// use ebnf_generator::strip_comments;
///
/// let src = r#"
/// (* This is a comment *)
/// digit = "0" | "1" | "2" ;
/// "#;
/// let stripped = strip_comments(src).unwrap();
/// assert!(!stripped.contains("This is a comment"));
///
/// // Comments inside strings are preserved
/// let src2 = r#"comment_marker = "(* not a comment *)" ;"#;
/// let stripped2 = strip_comments(src2).unwrap();
/// assert!(stripped2.contains("(* not a comment *)"));
/// ```
pub fn strip_comments(source: &str) -> Result<String, CommentError> {
    #[derive(Clone, Copy, PartialEq)]
    enum State {
        Normal,
        InDoubleQuotedString,
        InSingleQuotedString,
        InComment { start_pos: usize },
    }

    let mut result = String::with_capacity(source.len());
    let mut state = State::Normal;
    let mut chars = source.char_indices().peekable();

    while let Some((pos, ch)) = chars.next() {
        match state {
            State::Normal => {
                // Check for comment start: (*
                if ch == '(' && let Some(&(_, '*')) = chars.peek() {
                    chars.next(); // consume '*'
                    state = State::InComment { start_pos: pos };
                    // Push spaces for the opening delimiter
                    result.push(' ');
                    result.push(' ');
                    continue;
                }
                // Check for string start
                if ch == '"' {
                    state = State::InDoubleQuotedString;
                }
                if ch == '\'' {
                    state = State::InSingleQuotedString;
                }
                // Copy character (including string delimiters)
                result.push(ch);
            }
            State::InDoubleQuotedString => {
                // Handle escape sequence
                if ch == '\\' {
                    result.push(ch);
                    if let Some((_, escaped)) = chars.next() {
                        result.push(escaped);
                    }
                    continue;
                }
                // Check for string end
                if ch == '"' {
                    state = State::Normal;
                }
                // Copy string content (including closing quote)
                result.push(ch);
            }
            State::InSingleQuotedString => {
                // Handle escape sequence
                if ch == '\\' {
                    result.push(ch);
                    if let Some((_, escaped)) = chars.next() {
                        result.push(escaped);
                    }
                    continue;
                }
                // Check for string end
                if ch == '\'' {
                    state = State::Normal;
                }
                // Copy string content (including closing quote)
                result.push(ch);
            }
            State::InComment { .. } => {
                // Check for comment end: *)
                if ch == '*' && let Some(&(_, ')')) = chars.peek() {
                    chars.next(); // consume ')'
                    // Push spaces for the closing delimiter
                    result.push(' ');
                    result.push(' ');
                    state = State::Normal;
                    continue;
                }
                // Preserve newlines to maintain line numbers, replace other chars with space
                if ch == '\n' {
                    result.push('\n');
                } else {
                    result.push(' ');
                }
            }
        }
    }

    // Check if we ended in an unclosed comment
    if let State::InComment { start_pos } = state {
        return Err(CommentError::UnclosedComment { position: start_pos });
    }

    Ok(result)
}
