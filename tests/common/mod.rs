//! Common test utilities for SQLite grammar validation.
//!
//! Shared helpers used by both `sqlite_validation.rs` and `sqlite_antlr_validation.rs`.

use rusqlite::Connection;

/// Table names used in the test database.
/// These match common identifier patterns in the SQLite grammars.
pub const TEST_TABLES: &[&str] = &[
    "t1", "t2", "t3", "col1", "col2", "col3", "tbl_a", "tbl_b", "tbl_c",
    "users", "orders", "items", "name", "id", "price", "qty", "status", "created",
];

/// Semantic error patterns that indicate valid syntax but invalid semantics.
/// These are acceptable errors - the grammar produced valid SQL syntax,
/// but the SQL references objects that don't exist or violates semantic rules.
pub const SEMANTIC_ERROR_PATTERNS: &[&str] = &[
    // Object reference errors
    "ambiguous column",
    "no such table",
    "no such column",
    "no such index",
    "no such function",
    "no such savepoint",
    "no such module",

    // Function errors
    "wrong number of arguments",
    "FILTER clause may only be used",
    "FILTER may not be used",
    "DISTINCT aggregates must have exactly",
    "must return an integer",

    // Aggregate/grouping errors
    "HAVING clause on a non-aggregate",
    "misuse of aggregate",
    "aggregate functions are not allowed",
    "recursive aggregate",

    // JOIN errors
    "does not match any column",
    "NATURAL join may not have",
    "cannot join using column",

    // UNION/compound errors
    "SELECTs to the left and right",
    "all VALUES must have the same number of terms",

    // CTE errors
    "duplicate WITH table name",
    "values for",  // CTE column count mismatch
    "circular reference",

    // Transaction/state errors
    "cannot start a transaction",

    // Constraint errors
    "may not be NULL",
    "UNIQUE constraint",
    "AUTOINCREMENT is only allowed",

    // Trigger errors
    "RAISE() may only be used",

    // Object existence errors
    "already exists",

    // Clause ordering errors
    "LIMIT clause should come",
    "ORDER BY clause",
    "GROUP BY clause",
    "ORDER BY term out of range",

    // Window function errors
    "window",

    // Misc semantic errors
    "no tables specified",
    "row value misused",
];

/// Creates an in-memory SQLite database with test tables.
/// Each table has columns matching all the table names.
pub fn create_test_db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();

    let cols = TEST_TABLES.join(", ");

    for table in TEST_TABLES {
        conn.execute(&format!("CREATE TABLE {} ({})", table, cols), [])
            .unwrap();
    }

    conn
}

/// Validates SQL against SQLite, distinguishing syntax errors from semantic errors.
///
/// Returns `Ok(())` for:
/// - Valid SQL that executes successfully
/// - SQL with semantic errors (valid syntax, but references non-existent objects etc.)
///
/// Returns `Err(...)` for:
/// - Syntax errors (grammar bugs that need fixing)
pub fn validate_sql(conn: &Connection, sql: &str) -> Result<(), String> {
    match conn.prepare(sql) {
        Ok(_) => Ok(()),
        Err(e) => {
            let err_str = e.to_string();

            // Check if this is a known semantic error pattern
            for pattern in SEMANTIC_ERROR_PATTERNS {
                if err_str.contains(pattern) {
                    return Ok(()); // Semantic error - syntax is valid
                }
            }

            Err(format!("Syntax error: {}", e))
        }
    }
}
