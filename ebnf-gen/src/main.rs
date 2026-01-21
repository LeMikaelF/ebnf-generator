use clap::{Parser, ValueEnum};
use ebnf_generator::{strip_comments, Generator, GeneratorConfig, Temperature};
use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

#[derive(Parser)]
#[command(name = "ebnf-gen", about = "Generate random strings from EBNF grammars")]
struct Args {
    /// Path to the EBNF grammar file
    grammar: PathBuf,

    /// Seed for deterministic generation (random if omitted)
    #[arg(short, long)]
    seed: Option<u64>,

    /// Number of strings to generate
    #[arg(short = 'n', long, default_value_t = 1)]
    count: usize,

    /// Rule to generate from (default: first rule)
    #[arg(short, long)]
    rule: Option<String>,

    /// Generate malformed strings for fuzzing (subtle/moderate/chaos/0.0-1.0)
    #[arg(long)]
    invalid: Option<String>,

    /// Configuration preset
    #[arg(long, value_enum)]
    preset: Option<Preset>,

    /// Maximum recursion depth
    #[arg(long)]
    max_depth: Option<usize>,

    /// Maximum repetitions for {…} repeats
    #[arg(long)]
    max_repetitions: Option<usize>,

    /// Maximum generation attempts before failing
    #[arg(long)]
    max_attempts: Option<usize>,

    /// Depth at which to start reducing expansion probability
    #[arg(long)]
    backpressure_start: Option<usize>,

    /// Depth at which to stop expanding optional/repeat entirely
    #[arg(long)]
    backpressure_cutoff: Option<usize>,

    /// Output separator between generated strings
    #[arg(long, default_value = "\n")]
    separator: String,

    /// Suppress error messages
    #[arg(short, long)]
    quiet: bool,
}

#[derive(Copy, Clone, PartialEq, Eq, ValueEnum)]
enum Preset {
    Quick,
    Testing,
    Fuzzing,
}

fn parse_temperature(s: &str) -> Option<Temperature> {
    match s.to_lowercase().as_str() {
        "subtle" => Some(Temperature::SUBTLE),
        "moderate" => Some(Temperature::MODERATE),
        "chaos" => Some(Temperature::CHAOS),
        _ => s.parse::<f64>().ok().map(Temperature::new),
    }
}

fn run(args: Args) -> Result<(), String> {
    // Read and parse grammar
    let grammar_src = fs::read_to_string(&args.grammar)
        .map_err(|e| format!("failed to read grammar file: {e}"))?;

    // Strip comments before parsing
    let grammar_src = strip_comments(&grammar_src)
        .map_err(|e| format!("failed to strip comments: {e}"))?;

    let grammar = ebnf::get_grammar(&grammar_src)
        .map_err(|e| format!("failed to parse grammar: {e}"))?;

    // Build configuration
    let mut config = match args.preset {
        Some(Preset::Quick) => GeneratorConfig::quick(),
        Some(Preset::Testing) => GeneratorConfig::testing(),
        Some(Preset::Fuzzing) => GeneratorConfig::fuzzing(),
        None => GeneratorConfig::default(),
    };

    if let Some(depth) = args.max_depth {
        config.max_depth = depth;
    }
    if let Some(reps) = args.max_repetitions {
        config.max_repetitions = reps;
    }
    if let Some(attempts) = args.max_attempts {
        config.max_generation_attempts = attempts;
    }
    if let Some(start) = args.backpressure_start {
        config.backpressure_start = start;
    }
    if let Some(cutoff) = args.backpressure_cutoff {
        config.backpressure_cutoff = cutoff;
    }

    // Parse temperature for invalid generation
    let temperature = match &args.invalid {
        Some(temp_str) => Some(
            parse_temperature(temp_str)
                .ok_or_else(|| format!("invalid temperature: {temp_str}"))?
        ),
        None => None,
    };

    // Create generator
    let mut generator = match args.seed {
        Some(seed) => {
            Generator::builder(&grammar)
                .seed(seed)
                .max_depth(config.max_depth)
                .max_repetitions(config.max_repetitions)
                .max_generation_attempts(config.max_generation_attempts)
                .backpressure_start(config.backpressure_start)
                .backpressure_cutoff(config.backpressure_cutoff)
                .build()
        }
        None => {
            Generator::builder(&grammar)
                .max_depth(config.max_depth)
                .max_repetitions(config.max_repetitions)
                .max_generation_attempts(config.max_generation_attempts)
                .backpressure_start(config.backpressure_start)
                .backpressure_cutoff(config.backpressure_cutoff)
                .build()
        }
    };

    // Generate strings
    let mut first = true;
    for _ in 0..args.count {
        let result = match (&args.rule, temperature) {
            (Some(rule), Some(temp)) => generator.generate_invalid_rule(rule, temp),
            (Some(rule), None) => generator.generate_rule(rule),
            (None, Some(temp)) => generator.generate_invalid(temp),
            (None, None) => generator.generate(),
        };

        match result {
            Ok(s) => {
                if first {
                    first = false;
                } else {
                    print!("{}", args.separator);
                }
                print!("{s}");
            }
            Err(e) => {
                if !args.quiet {
                    eprintln!("Generation error: {e}");
                }
            }
        }
    }

    // Print final newline if separator doesn't end with one
    if !args.separator.ends_with('\n') {
        println!();
    }

    Ok(())
}

fn main() -> ExitCode {
    let args = Args::parse();
    match run(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("Error: {e}");
            ExitCode::FAILURE
        }
    }
}
