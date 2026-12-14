//! Rule engine behind `tunelint`, a linter for LLM fine-tuning datasets.
//!
//! Files are read as a stream, one JSONL record at a time. The only state kept
//! between records is a pair of 128-bit fingerprints per record, so memory use
//! grows with the number of records, not with the size of the file.

mod near;
mod rules;
mod schema;
mod sensitive;
mod text;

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
pub(crate) struct Loc {
    file: u32,
    line: u64,
}

#[derive(Default)]
struct Seen {
    exact: HashMap<u128, Loc>,
    normalized: HashMap<u128, Loc>,
    near: near::NearIndex,
}

/// Lints any number of files, remembering records across them so duplicates
/// and train/eval leaks are found between files as well as within one.
pub struct Linter {
    ignored: HashSet<String>,
    severities: HashMap<String, Severity>,
    near_threshold: f64,
    files: Vec<String>,
    train: Seen,
    eval: Seen,
    /// Location and text length of every record, for the outlier check.
    lengths: Vec<(Loc, u32)>,
}

impl Default for Linter {
    fn default() -> Self {
        Self {
            ignored: HashSet::new(),
            severities: HashMap::new(),
            near_threshold: Self::DEFAULT_NEAR_THRESHOLD,
            files: Vec::new(),
            train: Seen::default(),
            eval: Seen::default(),
            lengths: Vec::new(),
        }
    }
}

impl Linter {
    pub const DEFAULT_NEAR_THRESHOLD: f64 = 0.8;

    pub fn new() -> Self {
        Self::default()
    }

    /// Sets how similar two records must be (estimated Jaccard similarity of
    /// their three-word shingles, 0 to 1) to count as near-duplicates.
    pub fn set_near_threshold(&mut self, threshold: f64) {
        self.near_threshold = threshold;
    }

    /// Disables a rule by its code, e.g. `DUP002`.
    pub fn ignore(&mut self, code: &str) {
        self.ignored.insert(code.to_ascii_uppercase());
    }

    /// Overrides the severity of a rule.
    pub fn set_severity(&mut self, code: &str, severity: Severity) {
        self.severities.insert(code.to_ascii_uppercase(), severity);
    }

    fn diagnostic(
        &self,
        code: &'static str,
        file: &str,
        line: u64,
        message: String,
    ) -> Option<Diagnostic> {
        diagnostic(&self.ignored, &self.severities, code, file, line, message)
    }

    /// Reports what can only be judged once every file has been read.
    /// Call it after the last `check_*` call.
    pub fn finish(&mut self, sink: &mut dyn FnMut(Diagnostic)) {
        let lengths = std::mem::take(&mut self.lengths);
        let Some((median, limit)) = text::outlier_limit(lengths.iter().map(|(_, len)| *len)) else {
            return;
        };
        for (loc, len) in lengths {
            if f64::from(len) > limit {
                let message = format!(
                    "record has {len} characters, {:.0} times the median of {median:.0}",
                    f64::from(len) / median
                );
                let file = &self.files[loc.file as usize];
                if let Some(d) = self.diagnostic("LEN001", file, loc.line, message) {
                    sink(d);
                }
            }
        }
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

        let near_enabled = !(self.ignored.contains("DUP003") && self.ignored.contains("LEAK002"));
        let near_threshold = self.near_threshold;
        let sensitive_enabled = ["SEC001", "PII001", "PII002", "PII003"]
            .iter()
            .any(|code| !self.ignored.contains(*code));
        let length_enabled = !self.ignored.contains("LEN001");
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
                if let Some(d) =
                    diagnostic(&self.ignored, &self.severities, code, name, line, message)
                {
                    sink(d);
                }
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
            if let Some(reason) = text::truncation(obj) {
                emit("TXT001", reason);
            }
            if length_enabled {
                self.lengths
                    .push((Loc { file, line }, text::length(&value)));
            }
            if sensitive_enabled {
                sensitive::check_record(&value, &mut emit);
            }

            let content = schema::content(obj, &value);
            if content.as_array().is_some_and(Vec::is_empty) {
                // An empty conversation is already reported; it is not a
                // duplicate of every other empty conversation.
                continue;
            }
            let exact = fingerprint(content);
            let normalized = fingerprint(&normalize(content));
            let here = Loc { file, line };
            let (own, other, other_name) = match split {
                Split::Train => (&mut self.train, &self.eval, "evaluation"),
                Split::Eval => (&mut self.eval, &self.train, "training"),
            };

            let mut duplicate = true;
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
            } else {
                duplicate = false;
            }
            let leaked = other.normalized.get(&normalized);
            if let Some(first) = leaked {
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

            if !near_enabled || (duplicate && leaked.is_some()) {
                continue;
            }
            let Some(signature) = near::signature(obj) else {
                continue;
            };
            let similar = |index: &near::NearIndex| {
                index
                    .best_match(&signature)
                    .filter(|(_, similarity)| *similarity >= near_threshold)
                    .map(|(loc, similarity)| {
                        format!(
                            "{} (about {:.0}% similar)",
                            describe(&self.files, loc),
                            similarity * 100.0
                        )
                    })
            };
            if leaked.is_none() {
                if let Some(found) = similar(&other.near) {
                    emit(
                        "LEAK002",
                        format!("near-duplicate in the {other_name} split at {found}"),
                    );
                }
            }
            if !duplicate {
                if let Some(found) = similar(&own.near) {
                    emit("DUP003", format!("near-duplicate of {found}"));
                }
                own.near.insert(&signature, here);
            }
        }
        Ok(records)
    }
}

fn diagnostic(
    ignored: &HashSet<String>,
    severities: &HashMap<String, Severity>,
    code: &'static str,
    file: &str,
    line: u64,
    message: String,
) -> Option<Diagnostic> {
    if ignored.contains(code) {
        return None;
    }
    let severity = severities
        .get(code)
        .copied()
        .unwrap_or_else(|| rules::find(code).expect("code is in the catalog").severity);
    Some(Diagnostic {
        code,
        severity,
        file: file.to_owned(),
        line,
        message,
    })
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

    fn prompt(text: &str) -> String {
        serde_json::json!({"messages": [
            {"role": "system", "content": "You are a helpful assistant that answers briefly and politely at all times."},
            {"role": "user", "content": text},
            {"role": "assistant", "content": "ok"},
        ]})
        .to_string()
    }

    const A: &str = "The quick brown fox jumps over the lazy dog while the farmer watches from the old wooden porch and drinks his morning coffee slowly before walking down to the river to check whether the nets he set last night have caught anything worth selling at the market";
    const A_EDITED: &str = "The quick brown fox jumps over the lazy dog while the farmer watches from the old wooden porch and drinks his evening coffee slowly before walking down to the river to check whether the nets he set last night have caught anything worth selling at the market.";
    const B: &str = "Explain how gradient descent updates the weights of a neural network during training and why the learning rate matters so much";

    #[test]
    fn near_duplicates() {
        let input = format!("{}\n{}\n{}\n", prompt(A), prompt(B), prompt(A_EDITED));
        assert_eq!(codes(&input), vec![(3, "DUP003")]);
    }

    #[test]
    fn shared_system_prompt_is_not_similarity() {
        let input = format!("{}\n{}\n", prompt(A), prompt(B));
        assert_eq!(codes(&input), vec![]);
    }

    #[test]
    fn near_leak_is_found_in_either_order() {
        for (first, second) in [(Split::Train, Split::Eval), (Split::Eval, Split::Train)] {
            let mut linter = Linter::new();
            assert_eq!(lint(&mut linter, first, &prompt(A)), vec![]);
            assert_eq!(
                lint(&mut linter, second, &prompt(A_EDITED)),
                vec![(1, "LEAK002")]
            );
        }
    }

    #[test]
    fn shared_context_with_different_answers_is_not_a_duplicate() {
        let context = format!("{A} {B} {A}");
        let record = |question: &str, answer: &str| {
            serde_json::json!({"instruction": question, "context": context, "response": answer})
                .to_string()
        };
        let input = format!(
            "{}\n{}\n{}\n",
            record("Who watches from the porch?", "The farmer does."),
            record("What does the fox jump over?", "A lazy dog."),
            record("Who watches from the old porch?", "The farmer does."),
        );
        assert_eq!(codes(&input), vec![(3, "DUP003")]);
    }

    #[test]
    fn sharegpt_layout() {
        let ok = r#"{"conversations":[{"from":"system","value":"s"},{"from":"human","value":"hi"},{"from":"gpt","value":"hello"}]}"#;
        assert_eq!(codes(ok), vec![]);
        let cases = [
            (
                r#"{"conversations":[{"from":"human","value":"hi"}]}"#,
                "CHAT005",
            ),
            (
                r#"{"conversations":[{"from":"human","value":"a"},{"from":"gpt","value":"b"},{"from":"gpt","value":"c"}]}"#,
                "CHAT004",
            ),
            (
                r#"{"conversations":[{"from":"robot","value":"a"},{"from":"gpt","value":"b"}]}"#,
                "CHAT002",
            ),
            (r#"{"question":"a","answer":" "}"#, "REC001"),
        ];
        for (input, code) in cases {
            assert_eq!(codes(input), vec![(1, code)], "input: {input}");
        }
        assert_eq!(
            codes(r#"{"instruction":"a","context":"","response":"b"}"#),
            vec![]
        );
    }

    #[test]
    fn conversations_are_compared_without_their_metadata() {
        let record = |id: u32| {
            serde_json::json!({"id": id, "messages": [
                {"role": "user", "content": "hi"},
                {"role": "assistant", "content": "hello"},
            ]})
            .to_string()
        };
        let input = format!("{}\n{}\n", record(1), record(2));
        assert_eq!(codes(&input), vec![(2, "DUP001")]);
        // Outside conversations every field counts.
        let input = "{\"id\":1,\"prompt\":\"a\",\"completion\":\"b\"}\n{\"id\":2,\"prompt\":\"a\",\"completion\":\"b\"}\n";
        assert_eq!(codes(input), vec![]);
    }

    #[test]
    fn repeated_problems_in_one_conversation_are_reported_once() {
        let input = r#"{"messages":[{"role":"user","content":"a"},{"role":"user","content":"b"},{"role":"user","content":"c"},{"role":"assistant","content":"d"}]}"#;
        let mut messages = Vec::new();
        Linter::new()
            .check_reader("mem", Split::Train, input.as_bytes(), &mut |d| {
                messages.push(d.message)
            })
            .unwrap();
        assert_eq!(
            messages,
            vec!["messages 1 and 2 are both `user` (and 1 more in this record)"]
        );
    }

    #[test]
    fn near_threshold_is_respected() {
        let mut linter = Linter::new();
        linter.set_near_threshold(0.99);
        let input = format!("{}\n{}\n", prompt(A), prompt(A_EDITED));
        assert_eq!(lint(&mut linter, Split::Train, &input), vec![]);
    }

    fn completion(text: &str) -> String {
        serde_json::json!({"prompt": "Summarize the note.", "completion": text}).to_string()
    }

    #[test]
    fn secrets() {
        // Assembled at run time so the source holds nothing that looks like a credential.
        let samples = [
            format!("ghp_{}", "a1B2".repeat(9)),
            format!("github_pat_{}", "a1B2_".repeat(6)),
            format!("AKIA{}", "Q7".repeat(8)),
            format!("sk-{}", "x9".repeat(20)),
            format!("sk-proj-{}", "x9".repeat(20)),
            format!("hf_{}", "kL".repeat(17)),
            format!("xoxb-{}", "12ab-".repeat(4)),
            format!("AIza{}", "c".repeat(35)),
            format!("sk_live_{}", "d4".repeat(12)),
            format!("-----BEGIN {} KEY-----", "RSA PRIVATE"),
            format!("eyJ{0}.eyJ{0}.{0}", "abc123XYZ_-"),
        ];
        for sample in samples {
            let input = completion(&format!("export TOKEN={sample} and run"));
            assert_eq!(codes(&input), vec![(1, "SEC001")], "sample: {sample}");
        }
        let harmless = [
            "sk-learn is a library",
            "the task-specific loss",
            "ghp_short",
            "AKIA is a prefix",
        ];
        for text in harmless {
            assert_eq!(codes(&completion(text)), vec![], "text: {text}");
        }
    }

    #[test]
    fn personal_data() {
        let cases = [
            ("write to jane.doe@corp-mail.io today", Some("PII001")),
            ("write to jane@example.com today", None),
            ("clone git@github.com:owner/repo.git", None),
            ("the @decorator syntax and a@b", None),
            ("call +44 20 7946 0958 now", Some("PII002")),
            ("call (415) 555-2671 now", Some("PII002")),
            ("call 415-555-2671 now", Some("PII002")),
            ("released on 2024-01-15, build 1234567890123", None),
            ("x = 3.14159 + 2.71828 * 1000000", None),
            ("card 4111 1111 1111 1111 exp 12/29", Some("PII003")),
            ("card 4111 1111 1111 1112 exp 12/29", None),
            ("card 4111111111111111 on file", Some("PII003")),
            ("card 3782 822463 10005 on file", Some("PII003")),
            ("multiples: 4 6 8 10 12 14 16 18 20 22 24", None),
        ];
        for (text, expected) in cases {
            let expected: Vec<_> = expected.into_iter().map(|code| (1, code)).collect();
            assert_eq!(codes(&completion(text)), expected, "text: {text}");
        }
    }

    #[test]
    fn sensitive_findings_are_located_but_not_echoed() {
        let token = format!("ghp_{}", "a1B2".repeat(9));
        let input = serde_json::json!({"messages": [
            {"role": "user", "content": format!("my token is {token}, mail a@corp.io or b@corp.io")},
            {"role": "assistant", "content": "noted"},
        ]})
        .to_string();
        let mut messages = Vec::new();
        Linter::new()
            .check_reader("mem", Split::Train, input.as_bytes(), &mut |d| {
                messages.push(d.message)
            })
            .unwrap();
        assert_eq!(
            messages,
            vec![
                "GitHub token in `messages[0].content`",
                "email address in `messages[0].content` (and 1 more in this record)",
            ]
        );
    }

    #[test]
    fn truncated_answers() {
        let long = "word ".repeat(30);
        let cases = [
            (
                "Here is the code:\n```python\nprint('hi')".to_string(),
                true,
            ),
            (
                "Here is the code:\n```python\nprint('hi')\n```".to_string(),
                false,
            ),
            (format!("{long}and then it goes on,"), true),
            (format!("{long}and then it goes on and"), true),
            (format!("{long}and then it stops."), false),
            (format!("{long}the answer is 42"), false),
            ("Short answers may end with and".to_string(), false),
            (format!("{long}\n\nSincerely,"), false),
            (format!("{long}someone they can really connect with"), false),
            (format!("{long}\nfor x in items: print(x, y),"), false),
        ];
        for (answer, truncated) in cases {
            let expected = if truncated {
                vec![(1, "TXT001")]
            } else {
                vec![]
            };
            assert_eq!(codes(&completion(&answer)), expected, "answer: {answer}");
        }
    }

    #[test]
    fn length_outliers() {
        let mut input = String::new();
        for i in 0..200 {
            // Lengths vary a little, as they do in real data.
            let filler = "lorem ipsum ".repeat(5 + i % 7);
            input.push_str(&completion(&format!("{filler}number {i}.")));
            input.push('\n');
        }
        input.push_str(&completion(&"x".repeat(20_000)));
        input.push('\n');

        let mut linter = Linter::new();
        linter.ignore("DUP003");
        let mut found = lint(&mut linter, Split::Train, &input);
        assert_eq!(found, vec![]);
        linter.finish(&mut |d| found.push((d.line, d.code)));
        assert_eq!(found, vec![(201, "LEN001")]);
    }

    #[test]
    fn severity_can_be_overridden() {
        let mut linter = Linter::new();
        linter.set_severity("fmt003", Severity::Error);
        let mut severities = Vec::new();
        linter
            .check_reader("mem", Split::Train, &br#"{"foo":1}"#[..], &mut |d| {
                severities.push(d.severity)
            })
            .unwrap();
        assert_eq!(severities, vec![Severity::Error]);
    }

    #[test]
    fn ignored_rules_are_silent() {
        let mut linter = Linter::new();
        linter.ignore("fmt003");
        assert_eq!(lint(&mut linter, Split::Train, r#"{"foo":1}"#), vec![]);
    }
}
