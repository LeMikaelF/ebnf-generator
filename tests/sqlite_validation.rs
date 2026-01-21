use ebnf_generator::{strip_comments, Generator, GeneratorConfig};
use rusqlite::Connection;

fn get_grammar() -> ebnf::Grammar {
    let grammar_src = std::fs::read_to_string("sqlite_grammar.ebnf").unwrap();
    let stripped = strip_comments(&grammar_src).unwrap();
    ebnf::get_grammar(&stripped).unwrap()
}

fn create_test_db() -> Connection {
    let conn = Connection::open_in_memory().unwrap();

    // Create test tables that match the identifiers in the grammar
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
            {
                Ok(()) // Semantic error - syntax is valid
            } else {
                Err(format!("Syntax error: {}", e))
            }
        }
    }
}

#[test]
fn test_select_validity() {
    let grammar = get_grammar();
    let conn = create_test_db();

    let config = GeneratorConfig {
        max_depth: 50,
        max_repetitions: 2,
        max_generation_attempts: 10,
        backpressure_start: 20,
        backpressure_cutoff: 40,
    };

    let mut valid_count = 0;
    let mut invalid_count = 0;
    let mut errors: Vec<(String, String)> = Vec::new();

    for seed in 0..1000 {
        let mut generator = Generator::with_config(&grammar, ebnf_generator::ChaChaRng::from_seed(seed), config.clone());

        match generator.generate_rule("select") {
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
        max_depth: 15,
        max_repetitions: 2,
        max_generation_attempts: 10,
        backpressure_start: 5,
        backpressure_cutoff: 10,
    };

    // Generate expressions to see what's being produced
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

    // Also test nexprlist
    println!("\n=== Testing nexprlist ===");
    for seed in 0..20 {
        let mut generator = Generator::with_config(&grammar, ebnf_generator::ChaChaRng::from_seed(seed), config.clone());

        match generator.generate_rule("nexprlist") {
            Ok(expr) => {
                println!("[seed={}] nexprlist: '{}'", seed, expr);
            }
            Err(e) => {
                println!("[seed={}] Error: {}", seed, e);
            }
        }
    }

    // Test groupby_opt
    println!("\n=== Testing groupby_opt ===");
    for seed in 0..20 {
        let mut generator = Generator::with_config(&grammar, ebnf_generator::ChaChaRng::from_seed(seed), config.clone());

        match generator.generate_rule("groupby_opt") {
            Ok(expr) => {
                println!("[seed={}] groupby_opt: '{}'", seed, expr);
            }
            Err(e) => {
                println!("[seed={}] Error: {}", seed, e);
            }
        }
    }

    // Test qualified_name
    println!("\n=== Testing qualified_name ===");
    for seed in 0..10 {
        let mut generator = Generator::with_config(&grammar, ebnf_generator::ChaChaRng::from_seed(seed), config.clone());

        match generator.generate_rule("qualified_name") {
            Ok(expr) => {
                println!("[seed={}] qualified_name: '{}'", seed, expr);
            }
            Err(e) => {
                println!("[seed={}] Error: {}", seed, e);
            }
        }
    }

    // Test atom
    println!("\n=== Testing atom ===");
    for seed in 0..20 {
        let mut generator = Generator::with_config(&grammar, ebnf_generator::ChaChaRng::from_seed(seed), config.clone());

        match generator.generate_rule("atom") {
            Ok(expr) => {
                println!("[seed={}] atom: '{}'", seed, expr);
            }
            Err(e) => {
                println!("[seed={}] Error: {}", seed, e);
            }
        }
    }

    // Test funcname
    println!("\n=== Testing funcname ===");
    for seed in 0..10 {
        let mut generator = Generator::with_config(&grammar, ebnf_generator::ChaChaRng::from_seed(seed), config.clone());

        match generator.generate_rule("funcname") {
            Ok(expr) => {
                println!("[seed={}] funcname: '{}'", seed, expr);
            }
            Err(e) => {
                println!("[seed={}] Error: {}", seed, e);
            }
        }
    }

    // Test oneselect with deeper settings
    println!("\n=== Testing oneselect (deep) ===");
    let deep_config = GeneratorConfig {
        max_depth: 50,
        max_repetitions: 2,
        max_generation_attempts: 10,
        backpressure_start: 20,
        backpressure_cutoff: 40,
    };
    for seed in 0..10 {
        let mut generator = Generator::with_config(&grammar, ebnf_generator::ChaChaRng::from_seed(seed), deep_config.clone());

        match generator.generate_rule("oneselect") {
            Ok(expr) => {
                println!("[seed={}] oneselect: '{}'", seed, expr);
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
        backpressure_start: 20,
        backpressure_cutoff: 40,
    };

    // Generate a few statements and print them for debugging
    for seed in 0..5 {
        let mut generator = Generator::with_config(&grammar, ebnf_generator::ChaChaRng::from_seed(seed), config.clone());

        match generator.generate_rule("select") {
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
