use std::io::{self, BufWriter, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use tunelint_core::{find_rule, Diagnostic, Linter, Severity, Split, RULES};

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
    Check {
        /// Training files.
        #[arg(required = true)]
        files: Vec<PathBuf>,

        /// Evaluation files; records shared with the training files are reported as leaks.
        #[arg(long, value_name = "FILE")]
        eval: Vec<PathBuf>,

        /// Rule codes to turn off, e.g. `--ignore DUP002,FMT003`.
        #[arg(long, value_delimiter = ',', value_name = "CODE")]
        ignore: Vec<String>,

        /// Exit with a failure on warnings too.
        #[arg(long)]
        strict: bool,

        #[arg(long, value_enum, default_value_t = Format::Text)]
        format: Format,
    },
    /// List all rules.
    Rules,
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    /// `file:line: CODE severity: message`
    Text,
    /// One JSON object per diagnostic.
    Json,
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
        Command::Check {
            files,
            eval,
            ignore,
            strict,
            format,
        } => match check(files, eval, ignore, strict, format) {
            Ok(code) => code,
            Err(message) => {
                eprintln!("tunelint: {message}");
                ExitCode::from(2)
            }
        },
    }
}

fn check(
    files: Vec<PathBuf>,
    eval: Vec<PathBuf>,
    ignore: Vec<String>,
    strict: bool,
    format: Format,
) -> Result<ExitCode, String> {
    let mut linter = Linter::new();
    for code in &ignore {
        if find_rule(&code.to_ascii_uppercase()).is_none() {
            return Err(format!(
                "unknown rule `{code}`; run `tunelint rules` for the list"
            ));
        }
        linter.ignore(code);
    }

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
            Format::Json => serde_json::to_writer(&mut out, &d)
                .map_err(io::Error::from)
                .and_then(|()| writeln!(out)),
        };
        if let Err(e) = result {
            write_error.get_or_insert(e);
        }
    };

    let mut records = 0u64;
    let inputs = files
        .iter()
        .map(|p| (p, Split::Train))
        .chain(eval.iter().map(|p| (p, Split::Eval)));
    for (path, split) in inputs {
        records += linter
            .check_path(path, split, &mut sink)
            .map_err(|e| format!("{}: {e}", path.display()))?;
    }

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
