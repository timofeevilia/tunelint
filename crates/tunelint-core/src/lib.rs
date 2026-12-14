//! Rule engine behind `tunelint`, a linter for LLM fine-tuning datasets.
//!
//! Files are read as a stream, one JSONL record at a time. The only state kept
//! between records is a pair of 128-bit fingerprints per record, so memory use
//! grows with the number of records, not with the size of the file.

mod rules;
mod schema;

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufRead, BufReader};
use std::path::Path;

use serde::Serialize;
use serde_json::Value;
use xxhash_rust::xxh3::xxh3_128;

pub use rules::{find as find_rule, RuleInfo, Severity, RULES};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    pub code: &'static str,
    pub severity: Severity,
    pub file: String,
    /// 1-based line number.
    pub line: u64,
    pub message: String,
}

/// Which side of the train/eval boundary a file belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Split {
    Train,
    Eval,
}

#[derive(Debug, Clone, Copy)]
struct Loc {
    file: u32,
    line: u64,
}

#[derive(Default)]
struct Seen {
    exact: HashMap<u128, Loc>,
    normalized: HashMap<u128, Loc>,
}

/// Lints any number of files, remembering records across them so duplicates
/// and train/eval leaks are found between files as well as within one.
#[derive(Default)]
pub struct Linter {
    ignored: HashSet<String>,
    files: Vec<String>,
    train: Seen,
    eval: Seen,
}

impl Linter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Disables a rule by its code, e.g. `DUP002`.
    pub fn ignore(&mut self, code: &str) {
        self.ignored.insert(code.to_ascii_uppercase());
    }

    pub fn check_path(
        &mut self,
        path: &Path,
        split: Split,
        sink: &mut dyn FnMut(Diagnostic),
    ) -> io::Result<u64> {
        let reader = BufReader::with_capacity(1 << 20, File::open(path)?);
        self.check_reader(&path.display().to_string(), split, reader, sink)
    }

    /// Lints one file and returns the number of records read.
    pub fn check_reader(
        &mut self,
        name: &str,
        split: Split,
        mut reader: impl BufRead,
        sink: &mut dyn FnMut(Diagnostic),
    ) -> io::Result<u64> {
        let file = self.files.len() as u32;
        self.files.push(name.to_owned());

        let mut buf = Vec::new();
        let mut line = 0u64;
        let mut records = 0u64;

        loop {
            buf.clear();
            if reader.read_until(b'\n', &mut buf)? == 0 {
                break;
            }
            line += 1;

            let mut emit = |code: &'static str, message: String| {
                if self.ignored.contains(code) {
                    return;
                }
                let severity = rules::find(code).expect("code is in the catalog").severity;
                sink(Diagnostic {
                    code,
                    severity,
                    file: name.to_owned(),
                    line,
                    message,
                });
            };

            let Ok(text) = std::str::from_utf8(&buf) else {
                emit("FMT005", "line is not valid UTF-8".into());
                continue;
            };
            let text = text.trim();
            if text.is_empty() {
                // A single trailing newline never gets here; this is a real blank line.
                emit("FMT004", "blank line".into());
                continue;
            }
            let value: Value = match serde_json::from_str(text) {
                Ok(v) => v,
                Err(e) => {
                    emit("FMT001", format!("invalid JSON: {e}"));
                    continue;
                }
            };
            records += 1;
            let Some(obj) = value.as_object() else {
                emit("FMT002", "record is not a JSON object".into());
                continue;
            };

            schema::check_record(obj, &mut emit);

            let exact = fingerprint(&value);
            let normalized = fingerprint(&normalize(&value));
            let here = Loc { file, line };
            let (own, other, other_name) = match split {
                Split::Train => (&mut self.train, &self.eval, "evaluation"),
                Split::Eval => (&mut self.eval, &self.train, "training"),
            };

            if let Some(first) = own.exact.get(&exact) {
                emit(
                    "DUP001",
                    format!("duplicate of {}", describe(&self.files, *first)),
                );
            } else if let Some(first) = own.normalized.get(&normalized) {
                emit(
                    "DUP002",
                    format!(
                        "same as {} up to case and whitespace",
                        describe(&self.files, *first)
                    ),
                );
            }
            if let Some(first) = other.normalized.get(&normalized) {
                emit(
                    "LEAK001",
                    format!(
                        "also in the {other_name} split at {}",
                        describe(&self.files, *first)
                    ),
                );
            }
            own.exact.entry(exact).or_insert(here);
            own.normalized.entry(normalized).or_insert(here);
        }
        Ok(records)
    }
}

fn describe(files: &[String], loc: Loc) -> String {
    format!("{}:{}", files[loc.file as usize], loc.line)
}

/// Hash of the canonical serialization. `serde_json` keeps object keys sorted,
/// so two records that differ only in key order get the same fingerprint.
fn fingerprint(value: &Value) -> u128 {
    xxh3_128(value.to_string().as_bytes())
}

/// Lowercases every string value and collapses runs of whitespace.
fn normalize(value: &Value) -> Value {
    match value {
        Value::String(s) => Value::String(
            s.split_whitespace()
                .map(str::to_lowercase)
                .collect::<Vec<_>>()
                .join(" "),
        ),
        Value::Array(items) => Value::Array(items.iter().map(normalize).collect()),
        Value::Object(map) => {
            Value::Object(map.iter().map(|(k, v)| (k.clone(), normalize(v))).collect())
        }
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lint(linter: &mut Linter, split: Split, input: &str) -> Vec<(u64, &'static str)> {
        let mut out = Vec::new();
        linter
            .check_reader("mem", split, input.as_bytes(), &mut |d| {
                out.push((d.line, d.code))
            })
            .unwrap();
        out
    }

    fn codes(input: &str) -> Vec<(u64, &'static str)> {
        lint(&mut Linter::new(), Split::Train, input)
    }

    const OK: &str = r#"{"messages":[{"role":"system","content":"s"},{"role":"user","content":"hi"},{"role":"assistant","content":"hello"}]}"#;

    #[test]
    fn clean_record_passes() {
        assert_eq!(codes(&format!("{OK}\n")), vec![]);
        assert_eq!(codes(OK), vec![]);
        assert_eq!(codes(r#"{"prompt":"a","completion":"b"}"#), vec![]);
        assert_eq!(
            codes(r#"{"instruction":"a","input":"","output":"b"}"#),
            vec![]
        );
    }

    #[test]
    fn format_errors() {
        let input = "{not json}\n\n[1,2]\n{\"foo\":1}\n";
        assert_eq!(
            codes(input),
            vec![(1, "FMT001"), (2, "FMT004"), (3, "FMT002"), (4, "FMT003")]
        );
    }

    #[test]
    fn invalid_utf8() {
        let mut out = Vec::new();
        Linter::new()
            .check_reader("mem", Split::Train, &b"\xff\xfe\n"[..], &mut |d| {
                out.push(d.code)
            })
            .unwrap();
        assert_eq!(out, vec!["FMT005"]);
    }

    #[test]
    fn chat_structure() {
        let cases = [
            (r#"{"messages":[]}"#, "CHAT001"),
            (r#"{"messages":"x"}"#, "CHAT001"),
            (
                r#"{"messages":[{"role":"bot","content":"x"},{"role":"assistant","content":"y"}]}"#,
                "CHAT002",
            ),
            (
                r#"{"messages":[{"role":"user","content":" "},{"role":"assistant","content":"y"}]}"#,
                "CHAT003",
            ),
            (
                r#"{"messages":[{"role":"user","content":"a"},{"role":"user","content":"b"},{"role":"assistant","content":"y"}]}"#,
                "CHAT004",
            ),
            (r#"{"messages":[{"role":"user","content":"a"}]}"#, "CHAT005"),
            (
                r#"{"messages":[{"role":"assistant","content":"a"},{"role":"user","content":"b"}]}"#,
                "CHAT006",
            ),
            (
                r#"{"messages":[{"role":"user","content":"a"},{"role":"system","content":"s"},{"role":"assistant","content":"y"}]}"#,
                "CHAT007",
            ),
            (r#"{"prompt":"a","completion":""}"#, "REC001"),
        ];
        for (input, code) in cases {
            assert_eq!(codes(input), vec![(1, code)], "input: {input}");
        }
    }

    #[test]
    fn tool_call_without_content_is_fine() {
        let input = r#"{"messages":[{"role":"user","content":"weather?"},{"role":"assistant","tool_calls":[{"id":"1"}]},{"role":"tool","content":"sunny"},{"role":"assistant","content":"Sunny."}]}"#;
        assert_eq!(codes(input), vec![]);
    }

    #[test]
    fn duplicates() {
        let reordered = r#"{"completion":"b","prompt":"a"}"#;
        let input = format!(
            "{}\n{}\n{}\n",
            r#"{"prompt":"a","completion":"b"}"#, reordered, r#"{"prompt":"A ","completion":"b"}"#
        );
        assert_eq!(codes(&input), vec![(2, "DUP001"), (3, "DUP002")]);
    }

    #[test]
    fn leak_is_found_in_either_order() {
        let train = r#"{"prompt":"a","completion":"b"}"#;
        let eval = r#"{"prompt":"A","completion":"b"}"#;

        let mut linter = Linter::new();
        assert_eq!(lint(&mut linter, Split::Train, train), vec![]);
        assert_eq!(lint(&mut linter, Split::Eval, eval), vec![(1, "LEAK001")]);

        let mut linter = Linter::new();
        assert_eq!(lint(&mut linter, Split::Eval, eval), vec![]);
        assert_eq!(lint(&mut linter, Split::Train, train), vec![(1, "LEAK001")]);
    }

    #[test]
    fn ignored_rules_are_silent() {
        let mut linter = Linter::new();
        linter.ignore("fmt003");
        assert_eq!(lint(&mut linter, Split::Train, r#"{"foo":1}"#), vec![]);
    }
}
