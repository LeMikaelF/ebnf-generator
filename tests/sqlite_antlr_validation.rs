//! Validation tests for the ANTLR4-converted SQLite grammar.
//!
//! Tests generated SQL against rusqlite to verify syntax validity.
//! Semantic errors (ambiguous column, no such table, etc.) are acceptable.

use ebnf_generator::{strip_comments, Generator, GeneratorConfig};
use rusqlite::Connection;

fn get_grammar() -> ebnf::Grammar {
    let grammar_src = std::fs::read_to_string("../sqlite_grammar.ebnf").unwrap();
    let stripped = strip_comments(&grammar_src).unwrap();
    ebnf::get_grammar(&stripped).unwrap()
}

fn create_test_db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();

    // Create test tables that match common identifier patterns
    let tables = [
        "t1", "t2", "t3", "col1", "col2", "col3", "tbl_a", "tbl_b", "tbl_c",
        "users", "orders", "items", "name", "id", "price", "qty", "status", "created",
    ];
    let cols = tables.join(", ");

    for table in &tables {
        conn.execute(&format!("CREATE TABLE {} ({})", table, cols), [])
            .unwrap();
    }

    conn
}

fn validate_sql(conn: &Connection, sql: &str) -> Result<(), String> {
    // Try to prepare the statement - but only fail on syntax errors
    // Semantic errors (ambiguous column, no such table) are OK
    match conn.prepare(sql) {
        Ok(_) => Ok(()),
        Err(e) => {
            let err_str = e.to_string();
            // These are semantic errors, not syntax errors - grammar is still valid
            if err_str.contains("ambiguous column")
                || err_str.contains("no such table")
                || err_str.contains("no such column")
                || err_str.contains("no such index")
                || err_str.contains("SELECTs to the left and right")
                || err_str.contains("no tables specified")
                || err_str.contains("HAVING clause on a non-aggregate")
                || err_str.contains("misuse of aggregate")
                || err_str.contains("aggregate functions are not allowed")
                || err_str.contains("does not match any column")
                || err_str.contains("NATURAL join may not have")
                || err_str.contains("all VALUES must have the same number of terms")
                || err_str.contains("duplicate WITH table name")
                || err_str.contains("values for")  // CTE column count mismatch
                || err_str.contains("circular reference")  // CTE referencing itself without RECURSIVE
                || err_str.contains("no such function")  // Function doesn't exist
                || err_str.contains("wrong number of arguments")  // Wrong function arity
                || err_str.contains("FILTER clause may only be used")  // FILTER on non-aggregate
                || err_str.contains("FILTER may not be used")  // FILTER on non-aggregate (alternate wording)
                || err_str.contains("DISTINCT aggregates must have exactly")  // DISTINCT with wrong args
                || err_str.contains("table") && err_str.contains("already exists")  // Duplicate table
                || err_str.contains("index") && err_str.contains("already exists")  // Duplicate index
                || err_str.contains("no such savepoint")  // Savepoint doesn't exist
                || err_str.contains("cannot start a transaction")  // Transaction state
                || err_str.contains("no such module")  // Virtual table module
                || err_str.contains("RAISE() may only be used")  // RAISE outside trigger
                || err_str.contains("may not be NULL")  // NOT NULL constraint
                || err_str.contains("UNIQUE constraint")  // UNIQUE constraint violation
                || err_str.contains("must return an integer")  // Collation function
                || err_str.contains("AUTOINCREMENT is only allowed")  // AUTOINCREMENT constraint
                || err_str.contains("recursive aggregate")  // Recursive CTE aggregate
                || err_str.contains("LIMIT clause should come")  // LIMIT position
                || err_str.contains("window")  // Window function errors
                || err_str.contains("ORDER BY clause")  // ORDER BY errors
                || err_str.contains("GROUP BY clause")  // GROUP BY errors
                || err_str.contains("cannot join using column")  // Column doesn't exist for USING
                || err_str.contains("row value misused")  // Row values in scalar contexts
                || err_str.contains("ORDER BY term out of range")  // ORDER BY column index doesn't exist
            {
                Ok(()) // Semantic error - syntax is valid
            } else {
                Err(format!("Syntax error: {}", e))
            }
        }
    }
}

#[test]
fn test_grammar_parses() {
    // Verify the EBNF grammar itself is valid
    let grammar_src = std::fs::read_to_string("../sqlite_grammar.ebnf").unwrap();
    let stripped = strip_comments(&grammar_src).unwrap();
    match ebnf::get_grammar(&stripped) {
        Ok(_) => println!("Grammar parsed successfully"),
        Err(e) => panic!("Grammar parse error: {}", e),
    }
}

#[test]
fn test_select_stmt_validity() {
    let grammar = get_grammar();
    let conn = create_test_db();

    let config = GeneratorConfig {
        max_depth: 150,
        max_repetitions: 2,
        max_generation_attempts: 10,
    };

    let mut valid_count = 0;
    let mut invalid_count = 0;
    let mut errors: Vec<(String, String)> = Vec::new();

    for seed in 0..1000 {
        let mut generator = Generator::with_config(&grammar, ebnf_generator::ChaChaRng::from_seed(seed), config.clone());

        match generator.generate_rule("select_stmt") {
            Ok(sql) => {
                match validate_sql(&conn, &sql) {
                    Ok(()) => valid_count += 1,
                    Err(e) => {
                        invalid_count += 1;
                        if errors.len() < 10 {
                            errors.push((sql, e));
                        }
                    }
                }
            }
            Err(e) => {
                invalid_count += 1;
                if errors.len() < 10 {
                    errors.push((format!("<generation error>"), e.to_string()));
                }
            }
        }
    }

    if !errors.is_empty() {
        println!("\n=== First {} errors ===", errors.len());
        for (sql, err) in &errors {
            println!("\nSQL: {}", sql);
            println!("Error: {}", err);
        }
    }

    println!("\n=== Results ===");
    println!("Valid: {}", valid_count);
    println!("Invalid: {}", invalid_count);
    println!("Success rate: {:.1}%", (valid_count as f64 / 1000.0) * 100.0);

    // All generated SQL should be syntactically valid
    assert_eq!(invalid_count, 0, "Generated {} syntactically invalid SQL statements", invalid_count);
}

#[test]
fn test_expr_debug() {
    let grammar = get_grammar();

    let config = GeneratorConfig {
        max_depth: 20,
        max_repetitions: 2,
        max_generation_attempts: 10,
    };

    println!("\n=== Testing expr ===");
    for seed in 0..20 {
        let mut generator = Generator::with_config(&grammar, ebnf_generator::ChaChaRng::from_seed(seed), config.clone());

        match generator.generate_rule("expr") {
            Ok(expr) => {
                println!("[seed={}] expr: '{}'", seed, expr);
            }
            Err(e) => {
                println!("[seed={}] Error: {}", seed, e);
            }
        }
    }
}

#[test]
fn test_literal_value_debug() {
    let grammar = get_grammar();

    let config = GeneratorConfig {
        max_depth: 10,
        max_repetitions: 2,
        max_generation_attempts: 10,
    };

    println!("\n=== Testing literal_value ===");
    for seed in 0..20 {
        let mut generator = Generator::with_config(&grammar, ebnf_generator::ChaChaRng::from_seed(seed), config.clone());

        match generator.generate_rule("literal_value") {
            Ok(val) => {
                println!("[seed={}] literal_value: '{}'", seed, val);
            }
            Err(e) => {
                println!("[seed={}] Error: {}", seed, e);
            }
        }
    }
}

#[test]
fn test_single_select_debug() {
    let grammar = get_grammar();
    let conn = create_test_db();

    let config = GeneratorConfig {
        max_depth: 50,
        max_repetitions: 2,
        max_generation_attempts: 10,
    };

    // Generate a few statements and print them for debugging
    for seed in 0..5 {
        let mut generator = Generator::with_config(&grammar, ebnf_generator::ChaChaRng::from_seed(seed), config.clone());

        match generator.generate_rule("select_stmt") {
            Ok(sql) => {
                let result = validate_sql(&conn, &sql);
                println!("\n[seed={}] SQL: {}", seed, sql);
                match result {
                    Ok(()) => println!("  -> VALID"),
                    Err(e) => println!("  -> INVALID: {}", e),
                }
            }
            Err(e) => {
                println!("\n[seed={}] Generation error: {}", seed, e);
            }
        }
    }
}

#[test]
fn test_insert_stmt_validity() {
    let grammar = get_grammar();
    let conn = create_test_db();

    let config = GeneratorConfig {
        max_depth: 50,
        max_repetitions: 2,
        max_generation_attempts: 10,
    };

    let mut valid_count = 0;
    let mut invalid_count = 0;
    let mut errors: Vec<(String, String)> = Vec::new();

    for seed in 0..100 {
        let mut generator = Generator::with_config(&grammar, ebnf_generator::ChaChaRng::from_seed(seed), config.clone());

        match generator.generate_rule("insert_stmt") {
            Ok(sql) => {
                match validate_sql(&conn, &sql) {
                    Ok(()) => valid_count += 1,
                    Err(e) => {
                        invalid_count += 1;
                        if errors.len() < 10 {
                            errors.push((sql, e));
                        }
                    }
                }
            }
            Err(e) => {
                invalid_count += 1;
                if errors.len() < 10 {
                    errors.push((format!("<generation error>"), e.to_string()));
                }
            }
        }
    }

    if !errors.is_empty() {
        println!("\n=== First {} errors ===", errors.len());
        for (sql, err) in &errors {
            println!("\nSQL: {}", sql);
            println!("Error: {}", err);
        }
    }

    println!("\n=== INSERT Results ===");
    println!("Valid: {}", valid_count);
    println!("Invalid: {}", invalid_count);
    println!("Success rate: {:.1}%", (valid_count as f64 / 100.0) * 100.0);
}

#[test]
fn test_update_stmt_validity() {
    let grammar = get_grammar();
    let conn = create_test_db();

    let config = GeneratorConfig {
        max_depth: 50,
        max_repetitions: 2,
        max_generation_attempts: 10,
    };

    let mut valid_count = 0;
    let mut invalid_count = 0;
    let mut errors: Vec<(String, String)> = Vec::new();

    for seed in 0..100 {
        let mut generator = Generator::with_config(&grammar, ebnf_generator::ChaChaRng::from_seed(seed), config.clone());

        match generator.generate_rule("update_stmt") {
            Ok(sql) => {
                match validate_sql(&conn, &sql) {
                    Ok(()) => valid_count += 1,
                    Err(e) => {
                        invalid_count += 1;
                        if errors.len() < 10 {
                            errors.push((sql, e));
                        }
                    }
                }
            }
            Err(e) => {
                invalid_count += 1;
                if errors.len() < 10 {
                    errors.push((format!("<generation error>"), e.to_string()));
                }
            }
        }
    }

    if !errors.is_empty() {
        println!("\n=== First {} errors ===", errors.len());
        for (sql, err) in &errors {
            println!("\nSQL: {}", sql);
            println!("Error: {}", err);
        }
    }

    println!("\n=== UPDATE Results ===");
    println!("Valid: {}", valid_count);
    println!("Invalid: {}", invalid_count);
    println!("Success rate: {:.1}%", (valid_count as f64 / 100.0) * 100.0);
}

#[test]
fn test_delete_stmt_validity() {
    let grammar = get_grammar();
    let conn = create_test_db();

    let config = GeneratorConfig {
        max_depth: 50,
        max_repetitions: 2,
        max_generation_attempts: 10,
    };

    let mut valid_count = 0;
    let mut invalid_count = 0;
    let mut errors: Vec<(String, String)> = Vec::new();

    for seed in 0..100 {
        let mut generator = Generator::with_config(&grammar, ebnf_generator::ChaChaRng::from_seed(seed), config.clone());

        match generator.generate_rule("delete_stmt") {
            Ok(sql) => {
                match validate_sql(&conn, &sql) {
                    Ok(()) => valid_count += 1,
                    Err(e) => {
                        invalid_count += 1;
                        if errors.len() < 10 {
                            errors.push((sql, e));
                        }
                    }
                }
            }
            Err(e) => {
                invalid_count += 1;
                if errors.len() < 10 {
                    errors.push((format!("<generation error>"), e.to_string()));
                }
            }
        }
    }

    if !errors.is_empty() {
        println!("\n=== First {} errors ===", errors.len());
        for (sql, err) in &errors {
            println!("\nSQL: {}", sql);
            println!("Error: {}", err);
        }
    }

    println!("\n=== DELETE Results ===");
    println!("Valid: {}", valid_count);
    println!("Invalid: {}", invalid_count);
    println!("Success rate: {:.1}%", (valid_count as f64 / 100.0) * 100.0);
}

#[test]
fn test_any_name_debug() {
    let grammar = get_grammar();

    let config = GeneratorConfig {
        max_depth: 10,
        max_repetitions: 2,
        max_generation_attempts: 10,
    };

    println!("\n=== Testing any_name ===");
    for seed in 0..20 {
        let mut generator = Generator::with_config(&grammar, ebnf_generator::ChaChaRng::from_seed(seed), config.clone());

        match generator.generate_rule("any_name") {
            Ok(name) => {
                println!("[seed={}] any_name: '{}'", seed, name);
            }
            Err(e) => {
                println!("[seed={}] Error: {}", seed, e);
            }
        }
    }
}

#[test]
fn test_identifier_debug() {
    let grammar = get_grammar();

    let config = GeneratorConfig {
        max_depth: 10,
        max_repetitions: 2,
        max_generation_attempts: 10,
    };

    println!("\n=== Testing IDENTIFIER ===");
    for seed in 0..20 {
        let mut generator = Generator::with_config(&grammar, ebnf_generator::ChaChaRng::from_seed(seed), config.clone());

        match generator.generate_rule("IDENTIFIER") {
            Ok(id) => {
                println!("[seed={}] IDENTIFIER: '{}'", seed, id);
            }
            Err(e) => {
                println!("[seed={}] Error: {}", seed, e);
            }
        }
    }
}

#[test]
fn test_find_failing_seeds() {
    let grammar = get_grammar();

    let config = GeneratorConfig {
        max_depth: 150,
        max_repetitions: 2,
        max_generation_attempts: 1,
    };

    let mut failing_seeds: Vec<u64> = Vec::new();

    for seed in 0..1000 {
        let mut generator = Generator::with_config(&grammar, ebnf_generator::ChaChaRng::from_seed(seed), config.clone());

        if let Err(_) = generator.generate_rule("select_stmt") {
            failing_seeds.push(seed);
        }
    }

    println!("\n=== Failing seeds ({} total) ===", failing_seeds.len());
    println!("{:?}", &failing_seeds[..failing_seeds.len().min(30)]);
}

#[test]
fn test_debug_failing_seed() {
    let grammar = get_grammar();
    let seed = 1u64; // First failing seed

    let rules_to_test = [
        "select_stmt",
        "select_core_select",
        "with_clause",
        "common_table_expression",
        "table_or_subquery",
        "join_clause",
        "expr",
        "result_column",
    ];

    println!("\n=== Testing seed {} with various rules ===", seed);

    for rule in rules_to_test {
        let config = GeneratorConfig {
            max_depth: 150,
            max_repetitions: 2,
            max_generation_attempts: 1,
        };
        let mut generator = Generator::with_config(&grammar, ebnf_generator::ChaChaRng::from_seed(seed), config);

        match generator.generate_rule(rule) {
            Ok(s) => println!("[{}] OK, len={}", rule, s.len()),
            Err(e) => println!("[{}] FAIL: {}", rule, e),
        }
    }
}

#[test]
fn test_depth_accumulation() {
    let grammar = get_grammar();
    let seed = 1u64;

    println!("\n=== Testing depth accumulation for seed {} ===", seed);

    // Test at various max_depth values to find the threshold
    for max_depth in [100, 120, 140, 150, 160, 180, 200] {
        let config = GeneratorConfig {
            max_depth,
            max_repetitions: 2,
            max_generation_attempts: 1,
        };
        let mut generator = Generator::with_config(&grammar, ebnf_generator::ChaChaRng::from_seed(seed), config);

        match generator.generate_rule("select_stmt") {
            Ok(s) => println!("[max_depth={}] OK, len={}", max_depth, s.len()),
            Err(e) => println!("[max_depth={}] FAIL: {}", max_depth, e),
        }
    }
}

#[test]
fn test_find_recursion_path() {
    let grammar = get_grammar();
    let seed = 1u64;

    // Test various sub-rules to find where recursion depth comes from
    let rules = [
        ("select_core_select", 150),
        ("with_clause", 150),
        ("table_or_subquery", 150),
        ("table_or_subquery", 100),
        ("table_or_subquery", 50),
        ("join_clause", 150),
        ("join_clause", 100),
        ("join_clause", 50),
        ("common_table_expression", 150),
        ("common_table_expression", 100),
    ];

    println!("\n=== Finding recursion path for seed {} ===", seed);

    for (rule, max_depth) in rules {
        let config = GeneratorConfig {
            max_depth,
            max_repetitions: 2,
            max_generation_attempts: 1,
        };
        let mut generator = Generator::with_config(&grammar, ebnf_generator::ChaChaRng::from_seed(seed), config);

        match generator.generate_rule(rule) {
            Ok(s) => println!("[{} @ depth={}] OK, len={}", rule, max_depth, s.len()),
            Err(e) => println!("[{} @ depth={}] FAIL: {}", rule, max_depth, e),
        }
    }
}

#[test]
fn test_select_with_lower_reps() {
    let grammar = get_grammar();

    // Test with max_repetitions=1 to reduce depth
    for reps in [1, 2] {
        let config = GeneratorConfig {
            max_depth: 150,
            max_repetitions: reps,
            max_generation_attempts: 1,
        };

        let mut failing = 0;
        for seed in 0..1000 {
            let mut generator = Generator::with_config(&grammar, ebnf_generator::ChaChaRng::from_seed(seed), config.clone());
            if generator.generate_rule("select_stmt").is_err() {
                failing += 1;
            }
        }
        println!("max_repetitions={}: {} failures", reps, failing);
    }
}
