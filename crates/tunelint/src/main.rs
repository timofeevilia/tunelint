mod config;

use std::io::{self, BufWriter, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Args, Parser, Subcommand, ValueEnum};
use tunelint_core::{Diagnostic, Linter, Severity, Split, RULES};

use config::{Config, Level};

/// A fast linter for LLM fine-tuning datasets.
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Check JSONL files and report problems.
    Check(CheckArgs),
    /// List all rules.
    Rules,
}

#[derive(Args)]
struct CheckArgs {
    /// Training files.
    #[arg(required = true)]
    files: Vec<PathBuf>,

    /// Evaluation files; records shared with the training files are reported as leaks.
    #[arg(long, value_name = "FILE")]
    eval: Vec<PathBuf>,

    /// Rule codes to turn off, e.g. `--ignore DUP002,FMT003`.
    #[arg(long, value_delimiter = ',', value_name = "CODE")]
    ignore: Vec<String>,

    /// Similarity (0 to 1) from which two records count as near-duplicates [default: 0.8].
    #[arg(long, value_name = "RATIO")]
    near_threshold: Option<f64>,

    /// Exit with a failure on warnings too.
    #[arg(long)]
    strict: bool,

    /// Settings file [default: tunelint.toml in the current directory, if present].
    #[arg(long, value_name = "FILE")]
    config: Option<PathBuf>,

    #[arg(long, value_enum, default_value_t = Format::Text)]
    format: Format,
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    /// `file:line: CODE severity: message`
    Text,
    /// One JSON object per diagnostic.
    Json,
    /// GitHub Actions annotations, shown on the workflow run.
    Github,
}

/// Escapes text for a GitHub Actions workflow command. Property values
/// (`file=...`) need two more characters escaped than the message does.
fn escape_github(text: &str, property: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '%' => out.push_str("%25"),
            '\r' => out.push_str("%0D"),
            '\n' => out.push_str("%0A"),
            ':' if property => out.push_str("%3A"),
            ',' if property => out.push_str("%2C"),
            _ => out.push(c),
        }
    }
    out
}

fn main() -> ExitCode {
    match Cli::parse().command {
        Command::Rules => {
            for rule in RULES {
                println!(
                    "{:8} {:8} {:22} {}",
                    rule.code,
                    rule.severity.as_str(),
                    rule.name,
                    rule.summary
                );
            }
            ExitCode::SUCCESS
        }
        Command::Check(args) => match check(args) {
            Ok(code) => code,
            Err(message) => {
                eprintln!("tunelint: {message}");
                ExitCode::from(2)
            }
        },
    }
}

/// Builds a linter from the settings file, then the command line on top of it.
fn configure(args: &CheckArgs, config: &Config) -> Result<Linter, String> {
    let mut linter = Linter::new();

    let threshold = args
        .near_threshold
        .or(config.near_threshold)
        .unwrap_or(Linter::DEFAULT_NEAR_THRESHOLD);
    if !(0.0..=1.0).contains(&threshold) {
        return Err(format!(
            "near-threshold must be between 0 and 1, got {threshold}"
        ));
    }
    linter.set_near_threshold(threshold);

    for (code, level) in &config.severity {
        config::require_rule(code)?;
        match level {
            Level::Off => linter.ignore(code),
            Level::Warning => linter.set_severity(code, Severity::Warning),
            Level::Error => linter.set_severity(code, Severity::Error),
        }
    }
    for code in config.ignore.iter().chain(&args.ignore) {
        config::require_rule(code)?;
        linter.ignore(code);
    }
    Ok(linter)
}

fn check(args: CheckArgs) -> Result<ExitCode, String> {
    let config = Config::load(args.config.as_deref())?;
    let mut linter = configure(&args, &config)?;
    let strict = args.strict || config.strict.unwrap_or(false);
    let format = args.format;

    let mut out = BufWriter::new(io::stdout().lock());
    let mut errors = 0u64;
    let mut warnings = 0u64;
    let mut write_error = None;
    let mut sink = |d: Diagnostic| {
        match d.severity {
            Severity::Error => errors += 1,
            Severity::Warning => warnings += 1,
        }
        let result = match format {
            Format::Text => writeln!(
                out,
                "{}:{}: {} {}: {}",
                d.file,
                d.line,
                d.code,
                d.severity.as_str(),
                d.message
            ),
            Format::Github => writeln!(
                out,
                "::{} file={},line={},title={}::{}",
                d.severity.as_str(),
                escape_github(&d.file, true),
                d.line,
                d.code,
                escape_github(&d.message, false)
            ),
            Format::Json => serde_json::to_writer(&mut out, &d)
                .map_err(io::Error::from)
                .and_then(|()| writeln!(out)),
        };
        if let Err(e) = result {
            write_error.get_or_insert(e);
        }
    };

    let mut records = 0u64;
    let inputs = args
        .files
        .iter()
        .map(|p| (p, Split::Train))
        .chain(args.eval.iter().map(|p| (p, Split::Eval)));
    for (path, split) in inputs {
        records += linter
            .check_path(path, split, &mut sink)
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }
    linter.finish(&mut sink);

    match write_error {
        // A closed pipe (`tunelint check ... | head`) is not a failure worth reporting.
        Some(e) if e.kind() == io::ErrorKind::BrokenPipe => {}
        Some(e) => return Err(format!("cannot write output: {e}")),
        None => out
            .flush()
            .map_err(|e| format!("cannot write output: {e}"))?,
    }

    eprintln!("{records} records checked: {errors} errors, {warnings} warnings");
    let failed = errors > 0 || (strict && warnings > 0);
    Ok(if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}
