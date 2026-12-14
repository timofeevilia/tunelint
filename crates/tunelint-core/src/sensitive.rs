//! Secrets and personal data inside record text.
//!
//! Diagnostics name the kind of finding and where it is, never the value
//! itself: lint output ends up in CI logs.

use std::fmt::Write;
use std::sync::LazyLock;

use regex::{Regex, RegexBuilder, RegexSet, RegexSetBuilder};
use serde_json::Value;

/// Credential formats with a fixed, recognizable shape. Each is specific
/// enough that a match is almost certainly a real credential.
const SECRETS: &[(&str, &str)] = &[
    ("private key", r"-----BEGIN [A-Z ]{0,30}PRIVATE KEY-----"),
    ("AWS access key", r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b"),
    ("GitHub token", r"\bgh[pousr]_[A-Za-z0-9]{36,}"),
    ("GitHub token", r"\bgithub_pat_[A-Za-z0-9_]{22,}"),
    ("Slack token", r"\bxox[abprs]-[A-Za-z0-9-]{10,}"),
    ("Google API key", r"\bAIza[A-Za-z0-9_-]{35}"),
    ("Hugging Face token", r"\bhf_[A-Za-z0-9]{30,}"),
    ("Stripe live key", r"\b[sr]k_live_[A-Za-z0-9]{20,}"),
    ("API key", r"\bsk-[A-Za-z0-9_-]{20,}"),
    (
        "JSON Web Token",
        r"\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}",
    ),
];

fn ascii(pattern: &str) -> Regex {
    RegexBuilder::new(pattern)
        .unicode(false)
        .build()
        .expect("pattern is valid")
}

static SECRET_SET: LazyLock<RegexSet> = LazyLock::new(|| {
    RegexSetBuilder::new(SECRETS.iter().map(|(_, pattern)| pattern))
        .unicode(false)
        .build()
        .expect("patterns are valid")
});

static EMAIL: LazyLock<Regex> =
    LazyLock::new(|| ascii(r"[A-Za-z0-9._%+-]+@((?:[A-Za-z0-9-]+\.)+[A-Za-z]{2,})"));

/// Either an international number (`+` and 10 to 15 digits, checked in code)
/// or a separated 3-3-4 number, with or without parentheses.
static PHONE: LazyLock<Regex> = LazyLock::new(|| {
    ascii(r"\+[0-9][0-9 ().-]{7,18}[0-9]|(?:\([0-9]{3}\) ?|\b[0-9]{3}[ .-])[0-9]{3}[ .-][0-9]{4}\b")
});

/// 15 or 16 digits in a row, or in the usual printed groupings (4-4-4-4 and
/// the 4-6-5 of American Express); confirmed with a Luhn check. Looser spacing
/// is not accepted: it matches ordinary lists of numbers.
static CARD: LazyLock<Regex> = LazyLock::new(|| {
    ascii(
        r"\b(?:[3-6][0-9]{14,15}|[3-6][0-9]{3}[ -][0-9]{4}[ -][0-9]{4}[ -][0-9]{4}|3[47][0-9]{2}[ -][0-9]{6}[ -][0-9]{5})\b",
    )
});

type Emit<'a> = &'a mut dyn FnMut(&'static str, String);

struct Finding {
    code: &'static str,
    kind: &'static str,
    path: String,
}

pub(crate) fn check_record(record: &Value, emit: Emit) {
    let mut findings = Vec::new();
    walk(record, &mut String::new(), &mut findings);

    // One diagnostic per rule and record: the first finding, plus a count.
    for code in ["SEC001", "PII001", "PII002", "PII003"] {
        let mut matching = findings.iter().filter(|f| f.code == code);
        let Some(first) = matching.next() else {
            continue;
        };
        let mut message = format!("{} in `{}`", first.kind, first.path);
        let more = matching.count();
        if more > 0 {
            write!(message, " (and {more} more in this record)").unwrap();
        }
        emit(code, message);
    }
}

fn walk(value: &Value, path: &mut String, findings: &mut Vec<Finding>) {
    let len = path.len();
    match value {
        Value::String(text) => scan(text, path, findings),
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                write!(path, "[{i}]").unwrap();
                walk(item, path, findings);
                path.truncate(len);
            }
        }
        Value::Object(map) => {
            for (key, item) in map {
                if !path.is_empty() {
                    path.push('.');
                }
                path.push_str(key);
                walk(item, path, findings);
                path.truncate(len);
            }
        }
        _ => {}
    }
}

fn scan(text: &str, path: &str, findings: &mut Vec<Finding>) {
    let mut add = |code, kind| {
        findings.push(Finding {
            code,
            kind,
            path: path.to_owned(),
        })
    };

    for index in SECRET_SET.matches(text) {
        add("SEC001", SECRETS[index].0);
    }

    if text.contains('@') {
        for found in EMAIL.captures_iter(text) {
            if !is_placeholder_email(&found[0], &found[1]) {
                add("PII001", "email address");
            }
        }
    }

    // Everything below needs digits; most text has too few to bother.
    if text.bytes().filter(u8::is_ascii_digit).take(10).count() < 10 {
        return;
    }
    for found in PHONE.find_iter(text) {
        let digits = digits_of(found.as_str()).count();
        if (10..=15).contains(&digits) {
            add("PII002", "phone number");
        }
    }
    for found in CARD.find_iter(text) {
        if luhn(found.as_str()) {
            add("PII003", "payment card number");
        }
    }
}

/// Addresses that are documentation conventions, not anyone's mailbox.
fn is_placeholder_email(address: &str, domain: &str) -> bool {
    let domain = domain.to_ascii_lowercase();
    let reserved = ["example.com", "example.org", "example.net"]
        .iter()
        .any(|d| domain == *d || domain.ends_with(&format!(".{d}")));
    reserved
        || domain.ends_with(".example")
        || domain.ends_with(".test")
        || domain.ends_with(".invalid")
        // SSH remotes such as `git@github.com:owner/repo`.
        || address.starts_with("git@")
}

fn digits_of(text: &str) -> impl DoubleEndedIterator<Item = u32> + '_ {
    text.bytes()
        .filter(u8::is_ascii_digit)
        .map(|b| u32::from(b - b'0'))
}

fn luhn(number: &str) -> bool {
    let sum: u32 = digits_of(number)
        .rev()
        .enumerate()
        .map(|(i, digit)| match (i % 2, digit * 2) {
            (0, _) => digit,
            (_, doubled) if doubled > 9 => doubled - 9,
            (_, doubled) => doubled,
        })
        .sum();
    sum % 10 == 0
}
